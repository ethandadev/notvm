//! The decoder of the Venus stream (`notvm-venus`) joined to the core of our driver (`notvm-vk`),
//! without Vulkan's C interface between them. **Not part of the notvm binary yet.**
//!
//! The decoder checks the bytes and the handles, the core every range and count. Here one's values
//! become the other's: nothing is trusted, and what has no value in the core is refused.
//!
//! A handle of an object of a device is the core's id with the device's number in it (see
//! [`handles`]), so that a command that names one handle and no device still finds its object.

#![forbid(unsafe_code)]

// So that the tests here can use the guest of the integration tests.
#[cfg(test)]
extern crate self as notvm_venus_driver;

mod commands;
mod handles;
mod objects;
mod physical;
mod pipelines;
mod submit;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use notvm_mtl::{Gpu, Info};
use notvm_venus::driver::{BufferInfo, Cmd, Driver, VkError};
use notvm_venus::generated::{Command, Reply};
use notvm_venus::handles::Kind;
use notvm_vk::sync::{Fence, Semaphore};
use notvm_vk::{BufferDesc, CommandBuffer, Device, Error, Table};

use handles::{id, tag};

pub(crate) const SUCCESS: i32 = 0;
pub(crate) const NOT_READY: i32 = 1;
pub(crate) const TIMEOUT: i32 = 2;
pub(crate) const OUT_OF_HOST_MEMORY: VkError = -1;
pub(crate) const OUT_OF_DEVICE_MEMORY: VkError = -2;
pub(crate) const INITIALIZATION_FAILED: VkError = -3;
pub(crate) const DEVICE_LOST: VkError = -4;
pub(crate) const EXTENSION_NOT_PRESENT: VkError = -7;
pub(crate) const FEATURE_NOT_PRESENT: VkError = -8;
pub(crate) const FORMAT_NOT_SUPPORTED: VkError = -11;
pub(crate) const UNKNOWN: VkError = -13;
pub(crate) const OUT_OF_POOL_MEMORY: VkError = -1_000_069_000;

/// What the driver does not offer.
pub(crate) const REFUSED: VkError = FEATURE_NOT_PRESENT;

pub(crate) type VkResult<T = ()> = Result<T, VkError>;

/// The `VkResult` of an error of the core.
pub(crate) fn code(error: Error) -> VkError {
    match error {
        Error::OutOfMemory => OUT_OF_DEVICE_MEMORY,
        Error::OutOfPool => OUT_OF_POOL_MEMORY,
        Error::Lost(_) => DEVICE_LOST,
        Error::Unsupported(_) => FEATURE_NOT_PRESENT,
        Error::Stale | Error::Range | Error::Invalid(_) | Error::Shader(_) => UNKNOWN,
    }
}

/// Makes the GPU of a new device. A guest may make a device more than once.
pub type Open<G> = Box<dyn FnMut() -> notvm_mtl::Result<G> + Send>;

/// How long a device is given to finish its work before it is destroyed.
const LAST_WAIT: Duration = Duration::from_secs(5);

/// A command buffer and what the core does not keep of it.
pub(crate) struct Recording<G: Gpu> {
    pub pool: u64,
    pub core: CommandBuffer<G>,
    /// Why `vkEndCommandBuffer` will fail, when it was refused here and not by the core.
    pub failed: Option<VkError>,
}

/// A device: the core's, and what Vulkan keeps that the core does not.
pub(crate) struct State<G: Gpu> {
    /// Its number in every handle.
    pub slot: u64,
    pub instance: u64,
    pub core: Device<G>,
    pub fences: Table<Arc<Fence>>,
    pub semaphores: Table<Arc<Semaphore>>,
    /// The command buffers of each pool.
    pub command_pools: Table<HashSet<u64>>,
    pub command_buffers: Table<Recording<G>>,
    /// The sets of each descriptor pool.
    pub pool_sets: HashMap<u64, HashSet<u64>>,
    /// Sets that were asked to hold what there is no value for. Binding one fails.
    pub bad_sets: HashSet<u64>,
    /// Pipeline caches hold nothing.
    pub caches: Table<()>,
    /// Kept so that recording does not allocate.
    pub scratch: commands::Scratch<G>,
}

impl<G: Gpu> State<G> {
    /// Waits for the GPU to be done with all that was submitted, for `limit` at most. A lost
    /// device has nothing left to do.
    pub fn idle(&self, limit: Duration) -> bool {
        !matches!(self.finish(limit), Ok(false))
    }

    /// True when all that was submitted has run to its end.
    fn finish(&self, limit: Duration) -> notvm_vk::Result<bool> {
        // An empty submit is the one way to a number that all before it are done with.
        let queue = self.core.queue();
        let nanoseconds = u64::try_from(limit.as_nanos()).unwrap_or(u64::MAX);
        queue.wait(queue.submit(Vec::new())?, nanoseconds)
    }
}

/// Ends a device. Metal does not keep what its command buffers use, so what the GPU may still
/// read is never freed: a device that does not finish is left as it is.
fn end<G: Gpu>(state: Box<State<G>>) {
    if !state.idle(LAST_WAIT) {
        std::mem::forget(state);
    }
}

/// The driver a [`Context`](notvm_venus::Context) asks.
pub struct CoreDriver<G: Gpu> {
    open: Open<G>,
    /// What the GPU says of itself, asked once.
    info: Option<Info>,
    instances: HashSet<u64>,
    last_instance: u64,
    /// By their numbers, from 1.
    devices: Vec<Option<Box<State<G>>>>,
}

impl<G: Gpu> Drop for CoreDriver<G> {
    fn drop(&mut self) {
        self.devices.drain(..).flatten().for_each(end);
    }
}

impl<G: Gpu> CoreDriver<G> {
    pub fn new(open: Open<G>) -> Self {
        Self { open, info: None, instances: HashSet::new(), last_instance: 0, devices: Vec::new() }
    }

    /// Where the processor sees a memory object of the decoder's
    /// [`memory_object`](notvm_venus::Context::memory_object), and how much there is: what a render
    /// server shares with the machine, and what a test fills. Good while the memory lives.
    pub fn map(&self, memory: u64) -> Option<(usize, u64)> {
        let state = self.devices.get(handles::slot(memory)?)?.as_deref()?;
        state.core.map(id(memory)).ok()
    }

    /// The device that a handle is of.
    pub(crate) fn state(&mut self, handle: u64) -> VkResult<&mut State<G>> {
        let place = handles::slot(handle).and_then(|slot| self.devices.get_mut(slot));
        place.and_then(|device| device.as_deref_mut()).ok_or(UNKNOWN)
    }

    fn create_device(&mut self, instance: u64, core: Device<G>) -> VkResult<u64> {
        let free = self.devices.iter().position(Option::is_none);
        let place = match free {
            Some(place) => place,
            None if self.devices.len() < handles::MAX_DEVICES => {
                self.devices.push(None);
                self.devices.len() - 1
            }
            None => return Err(OUT_OF_HOST_MEMORY),
        };
        let slot = place as u64 + 1;
        self.devices[place] = Some(Box::new(State {
            slot,
            instance,
            core,
            fences: Table::default(),
            semaphores: Table::default(),
            command_pools: Table::default(),
            command_buffers: Table::default(),
            pool_sets: HashMap::new(),
            bad_sets: HashSet::new(),
            caches: Table::default(),
            scratch: commands::Scratch::default(),
        }));
        Ok(handles::device(slot))
    }

    fn destroy_device(&mut self, handle: u64) {
        let place = handles::slot(handle).and_then(|slot| self.devices.get_mut(slot));
        if let Some(state) = place.and_then(Option::take) {
            end(state);
        }
    }
}

impl<G: Gpu> Driver for CoreDriver<G> {
    fn create_buffer(&mut self, device: u64, info: &BufferInfo) -> Result<u64, VkError> {
        let state = self.state(device)?;
        // Sparse and protected buffers are not offered.
        if info.flags != 0 {
            return Err(REFUSED);
        }
        let buffer = state.core.create_buffer(&BufferDesc { size: info.size }).map_err(code)?;
        Ok(tag(state.slot, buffer))
    }

    fn destroy_buffer(&mut self, _device: u64, buffer: u64) {
        if let Ok(state) = self.state(buffer) {
            let _ = state.core.destroy_buffer(id(buffer));
        }
    }

    fn create_command_pool(&mut self, device: u64, _flags: u32, queue_family: u32) -> Result<u64, VkError> {
        let state = self.state(device)?;
        if queue_family != 0 {
            return Err(UNKNOWN);
        }
        let pool = state.command_pools.insert(HashSet::new()).map_err(code)?;
        Ok(tag(state.slot, pool))
    }

    fn destroy_command_pool(&mut self, _device: u64, pool: u64) {
        let Ok(state) = self.state(pool) else { return };
        if let Ok(buffers) = state.command_pools.remove(id(pool)) {
            for buffer in buffers {
                let _ = state.command_buffers.remove(id(buffer));
            }
        }
    }

    fn allocate_command_buffers(&mut self, device: u64, pool: u64, level: u32, count: u32) -> VkResult<Vec<u64>> {
        let state = self.state(device)?;
        // Secondary command buffers are not offered.
        if level != 0 {
            return Err(REFUSED);
        }
        state.command_pools.get(id(pool)).map_err(code)?;
        let mut made = Vec::new();
        for _ in 0..count {
            let recording = Recording { pool, core: CommandBuffer::default(), failed: None };
            match state.command_buffers.insert(recording) {
                Ok(buffer) => made.push(tag(state.slot, buffer)),
                Err(error) => {
                    for buffer in made {
                        let _ = state.command_buffers.remove(id(buffer));
                    }
                    return Err(code(error));
                }
            }
        }
        state.command_pools.get_mut(id(pool)).map_err(code)?.extend(&made);
        Ok(made)
    }

    fn free_command_buffers(&mut self, _device: u64, pool: u64, buffers: &[u64]) {
        let Ok(state) = self.state(pool) else { return };
        let Ok(members) = state.command_pools.get_mut(id(pool)) else { return };
        for buffer in buffers {
            if members.remove(buffer) {
                let _ = state.command_buffers.remove(id(*buffer));
            }
        }
    }

    fn begin_command_buffer(&mut self, buffer: u64, flags: u32) -> Result<(), VkError> {
        let state = self.state(buffer)?;
        let recording = state.command_buffers.get_mut(id(buffer)).map_err(code)?;
        // The decoder allows beginning anew, which resets.
        recording.core.reset();
        recording.failed = None;
        // `VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT`.
        state.core.begin(&mut recording.core, flags & 1 != 0).map_err(code)
    }

    fn end_command_buffer(&mut self, buffer: u64) -> Result<(), VkError> {
        let state = self.state(buffer)?;
        let recording = state.command_buffers.get_mut(id(buffer)).map_err(code)?;
        if let Some(why) = recording.failed.take() {
            // Nothing of it can be submitted.
            recording.core.reset();
            return Err(why);
        }
        state.core.end(&mut recording.core).map_err(code)
    }

    fn record(&mut self, buffer: u64, command: Cmd) {
        if let Ok(state) = self.state(buffer) {
            commands::record(state, buffer, command);
        }
    }

    fn create(&mut self, command: &Command) -> Result<u64, VkError> {
        match command {
            Command::CreateInstance(c) => {
                physical::check_instance(&c.create_info)?;
                self.last_instance += 1;
                self.instances.insert(self.last_instance);
                Ok(self.last_instance)
            }
            Command::CreateDevice(c) => {
                if !self.instances.contains(&c.physical_device) {
                    return Err(UNKNOWN);
                }
                physical::check_device(&c.create_info)?;
                let gpu = (self.open)().map_err(|_| INITIALIZATION_FAILED)?;
                let core = Device::new(gpu).map_err(code)?;
                self.create_device(c.physical_device, core)
            }
            _ => objects::create(self, command),
        }
    }

    fn create_many(&mut self, command: &Command) -> (Vec<u64>, i32) {
        match command {
            Command::CreateGraphicsPipelines(c) => match self.state(c.device) {
                Ok(state) => pipelines::create(state, &c.create_infos),
                Err(error) => (vec![0; c.create_infos.len()], error),
            },
            Command::AllocateDescriptorSets(c) => {
                let made = self.state(c.device).and_then(|state| objects::allocate_sets(state, &c.allocate_info));
                match made {
                    Ok(made) if made.len() == c.descriptor_sets.len() => (made, SUCCESS),
                    Ok(_) => (vec![0; c.descriptor_sets.len()], UNKNOWN),
                    Err(error) => (vec![0; c.descriptor_sets.len()], error),
                }
            }
            // Compute is not offered.
            Command::CreateComputePipelines(c) => (vec![0; c.create_infos.len()], REFUSED),
            _ => (Vec::new(), REFUSED),
        }
    }

    fn destroy(&mut self, kind: Kind, handle: u64) {
        match kind {
            Kind::Instance => {
                self.instances.remove(&handle);
                let gone: Vec<u64> =
                    self.devices.iter().flatten().filter(|d| d.instance == handle).map(|d| d.slot).collect();
                for slot in gone {
                    self.destroy_device(handles::device(slot));
                }
            }
            Kind::Device => self.destroy_device(handle),
            _ => {
                if let Ok(state) = self.state(handle) {
                    objects::destroy(state, kind, handle);
                }
            }
        }
    }

    fn physical_devices(&mut self, instance: u64) -> Result<Vec<u64>, VkError> {
        if !self.instances.contains(&instance) {
            return Err(UNKNOWN);
        }
        // The one physical device of an instance has the instance's number.
        Ok(match self.info() {
            Some(_) => vec![instance],
            None => Vec::new(),
        })
    }

    fn device_queue(&mut self, device: u64, family: u32, index: u32) -> Result<u64, VkError> {
        let state = self.state(device)?;
        if family != 0 || index != 0 {
            return Err(UNKNOWN);
        }
        Ok(handles::queue(state.slot))
    }

    fn call(&mut self, command: &Command, reply: &mut Reply) -> i32 {
        match self.answer(command, reply) {
            Ok(result) => result,
            Err(error) => error,
        }
    }

    fn wait_idle(&mut self, handle: u64, limit: Duration) -> bool {
        // Work that failed is not done: the guest must not read its memory as good.
        self.state(handle).is_ok_and(|state| matches!(state.finish(limit), Ok(true)))
    }
}

impl<G: Gpu> CoreDriver<G> {
    fn answer(&mut self, command: &Command, reply: &mut Reply) -> VkResult<i32> {
        if let Some(result) = physical::answer(self, command, reply)? {
            return Ok(result);
        }
        if let Some(result) = submit::answer(self, command, reply)? {
            return Ok(result);
        }
        objects::answer(self, command, reply)
    }
}

#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod common;

#[cfg(test)]
mod tests {
    use notvm_mtl::fake::Fake;
    use notvm_venus::generated::*;

    use super::common::{frame, setup, submit, Guest, Row, Step, *};
    use super::*;

    fn gpu(driver: &CoreDriver<Fake>) -> &Fake {
        driver.devices[0].as_ref().expect("a device").core.gpu()
    }

    #[test]
    fn a_lost_device_is_not_idle() {
        let mut driver = CoreDriver::new(Box::new(|| Ok(Fake::new())));
        let device = driver.create_device(1, Device::new(Fake::new()).expect("a device")).expect("room");
        assert!(driver.wait_idle(device, Duration::from_millis(1)));
        gpu(&driver).lose();
        assert!(!driver.wait_idle(device, Duration::from_millis(1)));
    }

    /// Another image, of two levels, with memory of its own.
    fn two_levels(flags: u32) -> Vec<Step> {
        let asks = |command| Step { command, reply: true };
        vec![
            asks(Command::CreateImage(Box::new(CreateImage {
                device: DEVICE,
                create_info: VkImageCreateInfo {
                    flags,
                    image_type: 1,
                    format: 44,
                    extent: VkExtent3D { width: 8, height: 8, depth: 1 },
                    mip_levels: 2,
                    array_layers: 1,
                    samples: 1,
                    usage: 0x4 | 0x10,
                    ..Default::default()
                },
                image: 0x80,
            }))),
            asks(Command::AllocateMemory(Box::new(AllocateMemory {
                device: DEVICE,
                allocate_info: VkMemoryAllocateInfo { allocation_size: 1 << 20, ..Default::default() },
                memory: 0x81,
            }))),
            asks(Command::BindImageMemory2(Box::new(BindImageMemory2 {
                device: DEVICE,
                bind_info_count: 1,
                bind_infos: vec![VkBindImageMemoryInfo { image: 0x80, memory: 0x81, ..Default::default() }],
            }))),
        ]
    }

    #[test]
    fn a_clear_of_one_level_of_two_is_refused() {
        let mut guest = Guest::new(CoreDriver::new(Box::new(|| Ok(Fake::new()))));
        guest.must(&setup());
        guest.must(&two_levels(0));
        for (level_count, result) in [(1, REFUSED), (2, SUCCESS), (u32::MAX, SUCCESS)] {
            let clear = Command::CmdClearColorImage(Box::new(CmdClearColorImage {
                command_buffer: COMMAND_BUFFER,
                image: 0x80,
                image_layout: 1,
                color: Some(Box::new(notvm_venus::codec::VkClearColorValue::Float32([1.0; 4]))),
                range_count: 1,
                ranges: vec![VkImageSubresourceRange {
                    aspect_mask: 1,
                    level_count,
                    layer_count: 1,
                    ..Default::default()
                }],
            }));
            let mut steps = copy();
            steps[1] = Step { command: clear, reply: false };
            assert_eq!(guest.run(&steps), [SUCCESS, result], "{level_count} levels");
        }
    }

    #[test]
    fn a_view_has_another_format_where_the_image_is_mutable() {
        for (flags, result) in [(0, false), (0x8, true)] {
            let mut guest = Guest::new(CoreDriver::new(Box::new(|| Ok(Fake::new()))));
            guest.must(&setup());
            guest.must(&two_levels(flags));
            let view = Command::CreateImageView(Box::new(CreateImageView {
                device: DEVICE,
                create_info: VkImageViewCreateInfo {
                    image: 0x80,
                    view_type: 1,
                    // `R32_SFLOAT`, of as many bytes as `B8G8R8A8_UNORM`.
                    format: 100,
                    subresource_range: VkImageSubresourceRange {
                        aspect_mask: 1,
                        level_count: 1,
                        layer_count: 1,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                view: 0x82,
            }));
            let results = guest.run(&[Step { command: view, reply: true }]);
            assert_eq!(results == [SUCCESS], result, "flags {flags}: {results:?}");
        }
    }

    #[test]
    fn a_set_that_could_not_be_freed_is_freed_by_a_later_reset() {
        let asks = |command| Step { command, reply: true };
        let reset = || {
            let pool = ResetDescriptorPool { device: DEVICE, descriptor_pool: DESCRIPTOR_POOL, ..Default::default() };
            asks(Command::ResetDescriptorPool(Box::new(pool)))
        };
        let free = || {
            asks(Command::FreeDescriptorSets(Box::new(FreeDescriptorSets {
                device: DEVICE,
                descriptor_pool: DESCRIPTOR_POOL,
                descriptor_set_count: 1,
                descriptor_sets: vec![DESCRIPTOR_SET],
            })))
        };
        let allocate = || {
            asks(Command::AllocateDescriptorSets(Box::new(AllocateDescriptorSets {
                device: DEVICE,
                allocate_info: VkDescriptorSetAllocateInfo {
                    descriptor_pool: DESCRIPTOR_POOL,
                    descriptor_set_count: 1,
                    set_layouts: vec![SET_LAYOUT],
                    ..Default::default()
                },
                descriptor_sets: vec![DESCRIPTOR_SET],
            })))
        };
        for refused in [free(), reset()] {
            let mut guest = Guest::new(CoreDriver::new(Box::new(|| Ok(Fake::new()))));
            guest.must(&setup());
            guest.must(&frame(Row::Triangle));
            gpu(guest.context.driver()).hold(true);
            guest.must(&[submit()]);
            // The GPU still reads the set.
            assert_eq!(guest.run(&[refused]), [UNKNOWN]);
            gpu(guest.context.driver()).hold(false);
            // The pool has room for one set.
            guest.must(&[reset(), allocate()]);
        }
    }

    #[test]
    fn a_primary_command_buffer_ignores_what_it_is_said_to_inherit() {
        let mut guest = Guest::new(CoreDriver::new(Box::new(|| Ok(Fake::new()))));
        guest.must(&setup());
        let begin = BeginCommandBuffer {
            command_buffer: COMMAND_BUFFER,
            begin_info: VkCommandBufferBeginInfo { inheritance_info: Some(Default::default()), ..Default::default() },
        };
        let end = EndCommandBuffer { command_buffer: COMMAND_BUFFER };
        guest.must(&[
            Step { command: Command::BeginCommandBuffer(Box::new(begin)), reply: true },
            Step { command: Command::EndCommandBuffer(Box::new(end)), reply: true },
        ]);
    }
}
