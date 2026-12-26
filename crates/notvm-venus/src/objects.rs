//! The Vulkan commands: who may name what, what is made and destroyed, and what the driver is
//! asked.

use crate::command::MAX_COMMAND_BUFFERS;
use crate::context::{Context, Outcome, Source, MAX_WAIT};
use crate::driver::{BufferInfo, Cmd, Driver, VkError};
use crate::generated::{
    Command, EnumeratePhysicalDeviceGroups, EnumeratePhysicalDevices, Reply, VkMemoryAllocateInfoNext,
    VkMemoryResourcePropertiesMESANext, VkPhysicalDeviceGroupProperties,
};
use crate::handles::{Kind, Object, State};
use crate::memory::Resources;
use crate::Error;

const SUCCESS: i32 = 0;
const INCOMPLETE: i32 = 5;
const INITIALIZATION_FAILED: i32 = -3;
const DEVICE_LOST: i32 = -4;

/// Whose objects a command may name: the guest's ids of its device and instance, 0 for none.
#[derive(Clone, Copy, Default)]
struct Scope {
    device: u64,
    instance: u64,
}

impl<D: Driver, R: Resources> Context<D, R> {
    /// What the first parameter of a command says about the rest.
    fn scope(&self, command: &Command) -> Result<Scope, Error> {
        let Some((kind, id)) = command.scope() else {
            return Ok(Scope::default());
        };
        // Destroying `VK_NULL_HANDLE` is allowed and does nothing.
        if id == 0 && command.destroys() == Some((kind, 0)) {
            return Ok(Scope::default());
        }
        let object = self.objects.get(id, kind)?;
        Ok(match kind {
            Kind::Instance => Scope { device: 0, instance: id },
            Kind::PhysicalDevice => Scope { device: 0, instance: object.pool },
            Kind::Device => Scope { device: id, instance: 0 },
            _ => Scope { device: object.device, instance: 0 },
        })
    }

    /// Puts the driver's handles in the place of the guest's ids, each checked for its kind and
    /// for the device or instance it belongs to.
    fn translate(&self, command: &mut Command, scope: Scope) -> Result<(), Error> {
        let objects = &self.objects;
        command.handles(&mut |handle, kind, nullable| {
            let id = *handle;
            if id == 0 {
                return if nullable { Ok(()) } else { Err(Error::Handle(0)) };
            }
            let object = objects.get(id, kind)?;
            let belongs = match kind {
                Kind::Instance => id == scope.instance,
                Kind::PhysicalDevice => object.pool == scope.instance,
                Kind::Device => id == scope.device,
                _ => scope.device != 0 && object.device == scope.device,
            };
            if !belongs {
                return Err(Error::Handle(id));
            }
            *handle = object.handle;
            Ok(())
        })
    }

    pub(crate) fn execute(&mut self, mut command: Command, source: Source) -> Result<Outcome, Error> {
        match &command {
            Command::SubmitVirtqueueSeqnoMESA(c) => {
                if source != Source::Context {
                    return Err(Error::Invalid("virtqueue sequence number inside a stream"));
                }
                self.submit_virtqueue(c.ring, c.seqno)?;
                return Ok(Outcome::Done(None));
            }
            Command::WaitVirtqueueSeqnoMESA(c) => {
                let Source::Ring(ring) = source else {
                    return Err(Error::Invalid("virtqueue wait outside a ring"));
                };
                return Ok(match self.virtqueue_reached(ring) >= c.seqno {
                    true => Outcome::Done(None),
                    false => Outcome::Stall,
                });
            }
            // The ring is run here and now, so that what follows sees what it did. virglrenderer
            // blocks until the number is reached; we have no other thread to get there, so a
            // ring that stops short of it (empty, or at a virtqueue wait) ends the context.
            Command::WaitRingSeqnoMESA(c) => {
                self.manages_rings(source)?;
                self.poll_ring(c.ring)?;
                if !self.ring_reached(c.ring, c.seqno)? {
                    return Err(Error::Invalid("ring sequence number not reached"));
                }
                return Ok(Outcome::Done(None));
            }
            _ => {}
        }
        if let Command::EnumeratePhysicalDevices(c) = &command {
            return Ok(Outcome::Done(Some(self.physical_devices(c)?)));
        }
        if let Command::EnumeratePhysicalDeviceGroups(c) = &command {
            return Ok(Outcome::Done(Some(self.physical_device_groups(c)?)));
        }
        let scope = self.scope(&command)?;
        if command.name().starts_with("vkCmd") {
            return self.recorded(command, scope);
        }
        if let Some((kind, id)) = command.creates() {
            return Ok(Outcome::Done(Some(self.make(command, scope, kind, id)?)));
        }
        if let Some((kind, id)) = command.destroys() {
            self.destroy(command, scope, kind, id)?;
            return Ok(Outcome::Done(None));
        }
        let reply = self.other(&mut command, scope)?;
        Ok(Outcome::Done(Some(reply)))
    }

    /// Every `vkCmd*` but those of a draw.
    fn recorded(&mut self, mut command: Command, scope: Scope) -> Result<Outcome, Error> {
        let Some((Kind::CommandBuffer, id)) = command.scope() else {
            return Err(Error::Invalid("command without a command buffer"));
        };
        let (buffer, _) = self.recording(id)?;
        if let Command::CmdExecuteCommands(c) = &command {
            for &secondary in &c.command_buffers {
                if self.objects.get(secondary, Kind::CommandBuffer)?.state != State::Executable {
                    return Err(Error::Invalid("secondary command buffer is not executable"));
                }
            }
        }
        self.translate(&mut command, scope)?;
        self.driver.record(buffer, Cmd::Other(Box::new(command)));
        Ok(Outcome::Done(None))
    }

    /// A command that makes one object.
    fn make(&mut self, mut command: Command, scope: Scope, kind: Kind, id: u64) -> Result<Reply, Error> {
        self.objects.check_new(&[id])?;
        let mut size = 0;
        let mut pool = 0;
        match &command {
            Command::AllocateMemory(c) => {
                size = c.allocate_info.allocation_size;
                for next in &c.allocate_info.next {
                    if let VkMemoryAllocateInfoNext::ImportMemoryResourceInfoMESA(import) = next {
                        // The one size that is ours to know.
                        if size > self.memory(import.resource_id)?.len() {
                            return Err(Error::Memory);
                        }
                    }
                }
            }
            Command::CreateDevice(c) => pool = c.physical_device,
            _ => {}
        }
        self.translate(&mut command, scope)?;
        // The driver is not told what the guest calls it.
        command.set_created(0);
        let made: Result<u64, VkError> = match &command {
            Command::CreateBuffer(c) => {
                let info = &c.create_info;
                let info = BufferInfo {
                    flags: info.flags,
                    size: info.size,
                    usage: info.usage,
                    sharing_mode: info.sharing_mode as u32,
                };
                self.driver.create_buffer(c.device, &info)
            }
            Command::CreateCommandPool(c) => {
                let info = &c.create_info;
                self.driver.create_command_pool(c.device, info.flags, info.queue_family_index)
            }
            _ => self.driver.create(&command),
        };
        let result = match made {
            Ok(handle) => {
                let device = match kind {
                    Kind::Instance | Kind::Device => 0,
                    _ => scope.device,
                };
                let object = Object { kind, handle, device, pool, size, state: State::Initial };
                self.objects.insert(id, object)?;
                command.set_created(id);
                SUCCESS
            }
            Err(error) => error,
        };
        let mut reply = command.reply();
        reply.set_result(result);
        Ok(reply)
    }

    fn destroy(&mut self, mut command: Command, scope: Scope, kind: Kind, id: u64) -> Result<(), Error> {
        // Destroying `VK_NULL_HANDLE` is allowed and does nothing.
        if id == 0 {
            return Ok(());
        }
        let object = *self.objects.get(id, kind)?;
        self.translate(&mut command, scope)?;
        let device = match kind {
            Kind::Instance | Kind::Device => 0,
            _ => self.objects.get(scope.device, Kind::Device)?.handle,
        };
        match kind {
            Kind::Buffer => self.driver.destroy_buffer(device, object.handle),
            Kind::CommandPool => self.driver.destroy_command_pool(device, object.handle),
            _ => self.driver.destroy(kind, object.handle),
        }
        self.objects.remove(id);
        match kind {
            Kind::Instance => self.objects.remove_instance_members(id),
            Kind::Device => self.objects.remove_device_members(id),
            Kind::CommandPool | Kind::DescriptorPool => self.objects.remove_pool_members(id),
            _ => {}
        }
        Ok(())
    }

    /// Everything that neither records, makes one object nor destroys one.
    fn other(&mut self, command: &mut Command, scope: Scope) -> Result<Reply, Error> {
        match command {
            Command::GetDeviceQueue(c) => {
                let reply = self.queue(c.device, c.queue_family_index, c.queue_index, c.queue)?;
                c.queue = reply;
                Ok(command.reply())
            }
            Command::GetDeviceQueue2(c) => {
                let info = &c.queue_info;
                c.queue = self.queue(c.device, info.queue_family_index, info.queue_index, c.queue)?;
                Ok(command.reply())
            }
            Command::AllocateCommandBuffers(_) => self.allocate_command_buffers(command),
            Command::FreeCommandBuffers(c) => {
                let device = self.objects.get(c.device, Kind::Device)?.handle;
                let pool = self.objects.child(c.command_pool, Kind::CommandPool, c.device)?.handle;
                let (ids, handles) = self.pool_members(&c.command_buffers, Kind::CommandBuffer, c.command_pool)?;
                self.driver.free_command_buffers(device, pool, &handles);
                for id in ids {
                    self.objects.remove(id);
                }
                Ok(command.reply())
            }
            Command::BeginCommandBuffer(c) => {
                let id = c.command_buffer;
                let object = *self.objects.get(id, Kind::CommandBuffer)?;
                if object.state == State::Recording {
                    return Err(Error::Invalid("command buffer is already recording"));
                }
                let flags = c.begin_info.flags;
                let inherits = c.begin_info.inheritance_info.is_some();
                self.translate(command, scope)?;
                let result = self.driver.begin_command_buffer(object.handle, flags);
                if result.is_ok() {
                    self.objects.set_state(id, State::Recording);
                    // What a secondary command buffer inherits is its first command.
                    if inherits {
                        self.driver.record(object.handle, Cmd::Other(Box::new(command.clone())));
                    }
                }
                let mut reply = command.reply();
                reply.set_result(result.err().unwrap_or(SUCCESS));
                Ok(reply)
            }
            Command::EndCommandBuffer(c) => {
                let (handle, _) = self.recording(c.command_buffer)?;
                let result = self.driver.end_command_buffer(handle);
                let state = if result.is_ok() { State::Executable } else { State::Initial };
                self.objects.set_state(c.command_buffer, state);
                let mut reply = command.reply();
                reply.set_result(result.err().unwrap_or(SUCCESS));
                Ok(reply)
            }
            Command::ResetCommandBuffer(c) => {
                let id = c.command_buffer;
                let reply = self.pass(command, scope)?;
                self.objects.set_state(id, State::Initial);
                Ok(reply)
            }
            Command::ResetCommandPool(c) => {
                let id = c.command_pool;
                let reply = self.pass(command, scope)?;
                self.objects.reset_pool_members(id);
                Ok(reply)
            }
            Command::ResetDescriptorPool(c) => {
                let id = c.descriptor_pool;
                let reply = self.pass(command, scope)?;
                self.objects.remove_pool_members(id);
                Ok(reply)
            }
            Command::AllocateDescriptorSets(_) | Command::CreateGraphicsPipelines(_) => self.make_many(command, scope),
            Command::CreateComputePipelines(_) => self.make_many(command, scope),
            Command::FreeDescriptorSets(c) => {
                let pool = c.descriptor_pool;
                self.objects.child(pool, Kind::DescriptorPool, c.device)?;
                let (ids, _) = self.pool_members(&c.descriptor_sets, Kind::DescriptorSet, pool)?;
                // The driver is given each set once, without the nulls the guest may send.
                c.descriptor_sets.clone_from(&ids);
                c.descriptor_set_count = c.descriptor_sets.len() as u32;
                let reply = self.pass(command, scope)?;
                for id in ids {
                    self.objects.remove(id);
                }
                Ok(reply)
            }
            Command::QueueSubmit(c) => {
                for submit in &c.submits {
                    self.executable(&submit.command_buffers)?;
                }
                self.pass(command, scope)
            }
            Command::QueueSubmit2(c) => {
                for submit in &c.submits {
                    let buffers: Vec<u64> = submit.command_buffer_infos.iter().map(|i| i.command_buffer).collect();
                    self.executable(&buffers)?;
                }
                self.pass(command, scope)
            }
            // No wait of a guest keeps the context: the answer is what there is now.
            Command::WaitForFences(c) => {
                c.timeout = 0;
                self.pass(command, scope)
            }
            Command::WaitSemaphores(c) => {
                c.timeout = 0;
                self.pass(command, scope)
            }
            Command::QueueWaitIdle(c) => {
                let handle = self.objects.get(c.queue, Kind::Queue)?.handle;
                Ok(self.idle(command, handle))
            }
            Command::DeviceWaitIdle(c) => {
                let handle = self.objects.get(c.device, Kind::Device)?.handle;
                Ok(self.idle(command, handle))
            }
            Command::BindBufferMemory(c) => {
                self.bound(c.device, c.memory, c.memory_offset)?;
                self.pass(command, scope)
            }
            Command::BindImageMemory(c) => {
                self.bound(c.device, c.memory, c.memory_offset)?;
                self.pass(command, scope)
            }
            Command::BindBufferMemory2(c) => {
                for bind in &c.bind_infos {
                    self.bound(c.device, bind.memory, bind.memory_offset)?;
                }
                self.pass(command, scope)
            }
            Command::BindImageMemory2(c) => {
                for bind in &c.bind_infos {
                    // A swapchain's image is bound to no memory of the guest's.
                    if bind.memory != 0 {
                        self.bound(c.device, bind.memory, bind.memory_offset)?;
                    }
                }
                self.pass(command, scope)
            }
            Command::GetMemoryResourcePropertiesMESA(c) => {
                let size = self.memory(c.resource_id)?.len();
                let mut reply = self.pass(command, scope)?;
                if let Reply::GetMemoryResourcePropertiesMESA(reply) = &mut reply {
                    for next in &mut reply.memory_resource_properties.next {
                        let VkMemoryResourcePropertiesMESANext::MemoryResourceAllocationSizePropertiesMESA(p) = next;
                        p.allocation_size = size;
                    }
                }
                Ok(reply)
            }
            _ => self.pass(command, scope),
        }
    }

    /// Hands a command to the driver as it is, but for the handles.
    fn pass(&mut self, command: &mut Command, scope: Scope) -> Result<Reply, Error> {
        self.translate(command, scope)?;
        let mut reply = command.reply();
        let mut result = self.driver.call(command, &mut reply);
        if !reply.fit(command) && result == SUCCESS {
            result = INCOMPLETE;
        }
        reply.set_result(result);
        Ok(reply)
    }

    fn idle(&mut self, command: &Command, handle: u64) -> Reply {
        let mut reply = command.reply();
        reply.set_result(if self.driver.wait_idle(handle, MAX_WAIT) { SUCCESS } else { DEVICE_LOST });
        reply
    }

    /// Command buffers that are submitted have been recorded to their end.
    fn executable(&self, ids: &[u64]) -> Result<(), Error> {
        for &id in ids {
            if self.objects.get(id, Kind::CommandBuffer)?.state != State::Executable {
                return Err(Error::Invalid("command buffer is not executable"));
            }
        }
        Ok(())
    }

    fn bound(&self, device: u64, memory: u64, offset: u64) -> Result<(), Error> {
        if offset < self.objects.child(memory, Kind::DeviceMemory, device)?.size {
            Ok(())
        } else {
            Err(Error::Memory)
        }
    }

    /// The ids and handles of the members of a pool that a command frees; nulls and repeats
    /// are left out.
    fn pool_members(&self, ids: &[u64], kind: Kind, pool: u64) -> Result<(Vec<u64>, Vec<u64>), Error> {
        let mut ids: Vec<u64> = ids.iter().copied().filter(|&id| id != 0).collect();
        ids.sort_unstable();
        ids.dedup();
        let handles = ids
            .iter()
            .map(|&id| {
                let object = self.objects.get(id, kind)?;
                if object.pool == pool {
                    Ok(object.handle)
                } else {
                    Err(Error::Handle(id))
                }
            })
            .collect::<Result<_, _>>()?;
        Ok((ids, handles))
    }

    /// Names the queue, which the guest may ask for again, and returns its id.
    fn queue(&mut self, device: u64, family: u32, index: u32, id: u64) -> Result<u64, Error> {
        let handle = self.objects.get(device, Kind::Device)?.handle;
        let size = u64::from(family) << 32 | u64::from(index);
        if let Some(known) = self.objects.find(id) {
            return if known.kind == Kind::Queue && known.device == device && known.size == size {
                Ok(id)
            } else {
                Err(Error::Handle(id))
            };
        }
        self.objects.check_new(&[id])?;
        let queue = self.driver.device_queue(handle, family, index).map_err(|_| Error::Invalid("queue"))?;
        self.objects
            .insert(id, Object { kind: Kind::Queue, handle: queue, device, pool: 0, size, state: State::Initial })?;
        Ok(id)
    }

    fn allocate_command_buffers(&mut self, command: &mut Command) -> Result<Reply, Error> {
        let Command::AllocateCommandBuffers(c) = command else {
            return Err(Error::Invalid("command"));
        };
        let device = self.objects.get(c.device, Kind::Device)?.handle;
        let (id, level, count) = (c.device, c.allocate_info.level, c.allocate_info.command_buffer_count);
        let pool = c.allocate_info.command_pool;
        let pool_handle = self.objects.child(pool, Kind::CommandPool, id)?.handle;
        self.objects.check_new(&c.command_buffers)?;
        if count == 0 || count > MAX_COMMAND_BUFFERS || !(0..=1).contains(&level) {
            return Err(Error::Invalid("command buffer allocation"));
        }
        let result = match self.driver.allocate_command_buffers(device, pool_handle, level as u32, count) {
            Ok(handles) => {
                if handles.len() != c.command_buffers.len() {
                    return Err(Error::Invalid("driver's command buffer count"));
                }
                for (&member, handle) in c.command_buffers.iter().zip(handles) {
                    let object =
                        Object { kind: Kind::CommandBuffer, handle, device: id, pool, size: 0, state: State::Initial };
                    self.objects.insert(member, object)?;
                }
                SUCCESS
            }
            Err(error) => {
                c.command_buffers.fill(0);
                error
            }
        };
        let mut reply = command.reply();
        reply.set_result(result);
        Ok(reply)
    }

    /// Pipelines and descriptor sets: several objects from one command.
    fn make_many(&mut self, command: &mut Command, scope: Scope) -> Result<Reply, Error> {
        let (kind, pool, ids) = match command {
            Command::CreateGraphicsPipelines(c) => (Kind::Pipeline, 0, std::mem::take(&mut c.pipelines)),
            Command::CreateComputePipelines(c) => (Kind::Pipeline, 0, std::mem::take(&mut c.pipelines)),
            Command::AllocateDescriptorSets(c) => {
                let pool = c.allocate_info.descriptor_pool;
                self.objects.child(pool, Kind::DescriptorPool, c.device)?;
                (Kind::DescriptorSet, pool, std::mem::take(&mut c.descriptor_sets))
            }
            _ => return Err(Error::Invalid("command")),
        };
        self.objects.check_new(&ids)?;
        self.translate(command, scope)?;
        // The driver is told how many, not what the guest calls them.
        set_ids(command, vec![0; ids.len()]);
        let (made, result) = self.driver.create_many(command);
        if made.len() != ids.len() {
            return Err(Error::Invalid("driver's object count"));
        }
        if result == SUCCESS && made.contains(&0) {
            return Err(Error::Invalid("driver's result"));
        }
        let mut named = ids;
        for (id, handle) in named.iter_mut().zip(made) {
            if handle == 0 {
                *id = 0;
                continue;
            }
            let object = Object { kind, handle, device: scope.device, pool, size: 0, state: State::Initial };
            self.objects.insert(*id, object)?;
        }
        set_ids(command, named);
        let mut reply = command.reply();
        reply.set_result(result);
        Ok(reply)
    }

    /// A physical device under the id the guest gave it, which it may give again.
    fn name_physical_device(&mut self, instance: u64, id: u64, handle: u64) -> Result<(), Error> {
        if let Some(known) = self.objects.find(id) {
            return if known.kind == Kind::PhysicalDevice && known.pool == instance && known.handle == handle {
                Ok(())
            } else {
                Err(Error::Handle(id))
            };
        }
        let object =
            Object { kind: Kind::PhysicalDevice, handle, device: 0, pool: instance, size: 0, state: State::Initial };
        self.objects.insert(id, object)
    }

    fn physical_devices(&mut self, c: &EnumeratePhysicalDevices) -> Result<Reply, Error> {
        let instance = self.objects.get(c.instance, Kind::Instance)?.handle;
        let mut reply = c.reply();
        match self.driver.physical_devices(instance) {
            Ok(physical) => {
                let ids = match c.physical_devices {
                    Some(_) => {
                        let mut ids = Vec::new();
                        for (&id, &handle) in c.physical_devices_ids.iter().zip(&physical) {
                            self.name_physical_device(c.instance, id, handle)?;
                            ids.push(id);
                        }
                        // More than there is room for still counts.
                        ids.resize(physical.len(), 0);
                        ids
                    }
                    None => vec![0; physical.len()],
                };
                reply.physical_devices = Some(ids);
                reply.ret = if reply.fit(c) { SUCCESS } else { INCOMPLETE };
            }
            Err(error) => {
                reply.ret = error;
                reply.physical_devices = None;
                reply.physical_device_count = 0;
            }
        }
        Ok(Reply::EnumeratePhysicalDevices(Box::new(reply)))
    }

    /// Every physical device is a group of its own. The guest sends ids of 0 and is told the
    /// ids it gave with `vkEnumeratePhysicalDevices`, as virglrenderer does it.
    fn physical_device_groups(&mut self, c: &EnumeratePhysicalDeviceGroups) -> Result<Reply, Error> {
        let instance = self.objects.get(c.instance, Kind::Instance)?.handle;
        let mut reply = c.reply();
        match self.driver.physical_devices(instance) {
            Ok(physical) => {
                let mut groups = vec![VkPhysicalDeviceGroupProperties::default(); physical.len()];
                let mut unnamed = false;
                for (group, &handle) in
                    groups.iter_mut().zip(&physical).take(c.physical_device_group_properties_asked.len())
                {
                    match self.objects.physical_device(c.instance, handle) {
                        Some(id) => {
                            group.physical_device_count = 1;
                            group.physical_devices = vec![id];
                        }
                        None => unnamed = true,
                    }
                }
                if unnamed {
                    reply.ret = INITIALIZATION_FAILED;
                    reply.physical_device_group_properties = None;
                    reply.physical_device_group_count = 0;
                } else {
                    reply.physical_device_group_properties = Some(groups);
                    reply.ret = if reply.fit(c) { SUCCESS } else { INCOMPLETE };
                }
            }
            Err(error) => {
                reply.ret = error;
                reply.physical_device_group_properties = None;
                reply.physical_device_group_count = 0;
            }
        }
        Ok(Reply::EnumeratePhysicalDeviceGroups(Box::new(reply)))
    }
}

fn set_ids(command: &mut Command, ids: Vec<u64>) {
    match command {
        Command::CreateGraphicsPipelines(c) => c.pipelines = ids,
        Command::CreateComputePipelines(c) => c.pipelines = ids,
        Command::AllocateDescriptorSets(c) => c.descriptor_sets = ids,
        _ => {}
    }
}
