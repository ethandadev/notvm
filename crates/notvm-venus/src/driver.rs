//! Where a driver plugs in, and a stand-in that writes down what it was asked.
//!
//! A driver only ever sees handles that it returned itself (or that were given to
//! [`Context::adopt`](crate::Context::adopt)), of the right kind and of the same device. Sizes,
//! offsets and counts are the guest's own and **not checked against any object**: that is the
//! driver's work (but for an imported resource and for a memory binding's offset). The one handle it
//! did not return is 0, where Vulkan allows `VK_NULL_HANDLE`.
//!
//! What a driver gets is plain values: the structures of [`crate::generated`], with the driver's
//! handles in place of the guest's ids. No pointers, and no memory of the guest.
//!
//! **A driver must never block for long.** Waits on fences and semaphores are passed to it with a
//! timeout of 0, and the guest asks again; [`Driver::wait_idle`] is given its limit.

use std::time::Duration;

use crate::generated::{Command, Reply};
use crate::handles::Kind;

/// A `VkResult` other than success.
pub type VkError = i32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferInfo {
    pub flags: u32,
    pub size: u64,
    pub usage: u32,
    pub sharing_mode: u32,
}

/// A command recorded into a command buffer. All handles are the driver's.
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    BindPipeline {
        bind_point: u32,
        pipeline: u64,
    },
    /// A buffer of 0 is `VK_NULL_HANDLE`, which the driver must refuse when `nullDescriptor` is
    /// off.
    BindVertexBuffers {
        first: u32,
        buffers: Vec<u64>,
        offsets: Vec<u64>,
    },
    BindDescriptorSets {
        bind_point: u32,
        layout: u64,
        first: u32,
        sets: Vec<u64>,
        dynamic_offsets: Vec<u32>,
    },
    PushConstants {
        layout: u64,
        stages: u32,
        offset: u32,
        data: Vec<u8>,
    },
    Draw {
        vertex_count: u32,
        instance_count: u32,
        first_vertex: u32,
        first_instance: u32,
    },
    /// Every other `vkCmd*`, with the driver's handles in it.
    Other(Box<Command>),
}

pub trait Driver {
    /// A buffer, without its chain; [`create`](Self::create) is not asked.
    fn create_buffer(&mut self, device: u64, info: &BufferInfo) -> Result<u64, VkError>;
    fn destroy_buffer(&mut self, device: u64, buffer: u64);
    fn create_command_pool(&mut self, device: u64, flags: u32, queue_family: u32) -> Result<u64, VkError>;
    /// Frees the pool's command buffers with it.
    fn destroy_command_pool(&mut self, device: u64, pool: u64);
    /// Returns exactly `count` handles.
    fn allocate_command_buffers(&mut self, device: u64, pool: u64, level: u32, count: u32)
        -> Result<Vec<u64>, VkError>;
    fn free_command_buffers(&mut self, device: u64, pool: u64, buffers: &[u64]);
    fn begin_command_buffer(&mut self, buffer: u64, flags: u32) -> Result<(), VkError>;
    fn end_command_buffer(&mut self, buffer: u64) -> Result<(), VkError>;
    fn record(&mut self, buffer: u64, command: Cmd);

    /// Makes the one object of a `vkCreate*` (instance, device and the rest) or of
    /// `vkAllocateMemory`. Buffers and command pools have functions of their own.
    fn create(&mut self, command: &Command) -> Result<u64, VkError>;
    /// Makes the pipelines or descriptor sets of a command: one handle for each the guest named,
    /// 0 for one that could not be made, and the `VkResult` of the whole call. With `VK_SUCCESS`
    /// no handle may be 0; with an error those that are not 0 still exist.
    fn create_many(&mut self, command: &Command) -> (Vec<u64>, i32);
    /// Destroys an object that [`create`](Self::create) or [`create_many`](Self::create_many) made.
    /// Destroying an instance, a device or a descriptor pool takes all that is in it along: nothing
    /// of that is destroyed again, one by one.
    fn destroy(&mut self, kind: Kind, handle: u64);
    /// The physical devices of an instance, in an order that stays.
    fn physical_devices(&mut self, instance: u64) -> Result<Vec<u64>, VkError>;
    /// The queue `index` of a family of a device: the same handle each time it is asked.
    fn device_queue(&mut self, device: u64, family: u32, index: u32) -> Result<u64, VkError>;
    /// Every command that is none of the above. `reply` comes with what the guest asked for in it
    /// (the chains of the structures to fill, for one): fill it, and return the `VkResult`. Of a
    /// list, give all there is; the context cuts it to the room the guest has.
    fn call(&mut self, command: &Command, reply: &mut Reply) -> i32;
    /// Waits for a queue or a whole device to be idle, for `limit` at most. `false` if it is not.
    fn wait_idle(&mut self, handle: u64, limit: Duration) -> bool;
}

/// One call a [`Recorder`] received.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    CreateBuffer(u64, BufferInfo),
    DestroyBuffer(u64),
    CreateCommandPool(u64),
    DestroyCommandPool(u64),
    Allocate(Vec<u64>),
    Free(Vec<u64>),
    Begin(u64),
    End(u64),
    Record(u64, Cmd),
    Create(u64, Box<Command>),
    CreateMany(Vec<u64>, Box<Command>),
    Destroy(Kind, u64),
    PhysicalDevices(u64),
    Queue(u64, u64),
    Command(Box<Command>),
    WaitIdle(u64),
}

/// What a test would have a [`Recorder`] answer.
pub type Answer = fn(&Command, &mut Reply) -> i32;

/// The stand-in driver: it does nothing but remember. It keeps the first
/// [`Recorder::LIMIT`] calls, so that a fuzzer cannot fill memory with it.
#[derive(Debug, Default)]
pub struct Recorder {
    pub calls: Vec<Call>,
    /// The next `create_buffer` or `create` fails with this.
    pub fail_next: Option<VkError>,
    /// The next `create_many` makes all but its last object and answers this.
    pub fail_last_of_many: Option<VkError>,
    /// Fills replies; without it every command succeeds and says nothing.
    pub answer: Option<Answer>,
    last: u64,
}

impl Recorder {
    pub const LIMIT: usize = 1 << 16;

    fn handle(&mut self) -> u64 {
        self.last += 1;
        0x1000 + self.last
    }

    fn note(&mut self, call: Call) {
        if self.calls.len() < Self::LIMIT {
            self.calls.push(call);
        }
    }

    fn make(&mut self) -> Result<u64, VkError> {
        match self.fail_next.take() {
            Some(error) => Err(error),
            None => Ok(self.handle()),
        }
    }
}

impl Driver for Recorder {
    fn create_buffer(&mut self, _device: u64, info: &BufferInfo) -> Result<u64, VkError> {
        let handle = self.make()?;
        self.note(Call::CreateBuffer(handle, *info));
        Ok(handle)
    }

    fn destroy_buffer(&mut self, _device: u64, buffer: u64) {
        self.note(Call::DestroyBuffer(buffer));
    }

    fn create_command_pool(&mut self, _device: u64, _flags: u32, _queue_family: u32) -> Result<u64, VkError> {
        let handle = self.make()?;
        self.note(Call::CreateCommandPool(handle));
        Ok(handle)
    }

    fn destroy_command_pool(&mut self, _device: u64, pool: u64) {
        self.note(Call::DestroyCommandPool(pool));
    }

    fn allocate_command_buffers(
        &mut self,
        _device: u64,
        _pool: u64,
        _level: u32,
        count: u32,
    ) -> Result<Vec<u64>, VkError> {
        let handles: Vec<u64> = (0..count).map(|_| self.handle()).collect();
        self.note(Call::Allocate(handles.clone()));
        Ok(handles)
    }

    fn free_command_buffers(&mut self, _device: u64, _pool: u64, buffers: &[u64]) {
        self.note(Call::Free(buffers.to_vec()));
    }

    fn begin_command_buffer(&mut self, buffer: u64, _flags: u32) -> Result<(), VkError> {
        self.note(Call::Begin(buffer));
        Ok(())
    }

    fn end_command_buffer(&mut self, buffer: u64) -> Result<(), VkError> {
        self.note(Call::End(buffer));
        Ok(())
    }

    fn record(&mut self, buffer: u64, command: Cmd) {
        self.note(Call::Record(buffer, command));
    }

    fn create(&mut self, command: &Command) -> Result<u64, VkError> {
        let handle = self.make()?;
        self.note(Call::Create(handle, Box::new(command.clone())));
        Ok(handle)
    }

    fn create_many(&mut self, command: &Command) -> (Vec<u64>, i32) {
        let count = match command {
            Command::CreateGraphicsPipelines(c) => c.create_infos.len(),
            Command::CreateComputePipelines(c) => c.create_infos.len(),
            Command::AllocateDescriptorSets(c) => c.descriptor_sets.len(),
            _ => 0,
        };
        let mut handles: Vec<u64> = (0..count).map(|_| self.handle()).collect();
        let result = match (self.fail_last_of_many.take(), handles.last_mut()) {
            (Some(error), Some(last)) => {
                *last = 0;
                error
            }
            _ => 0,
        };
        self.note(Call::CreateMany(handles.clone(), Box::new(command.clone())));
        (handles, result)
    }

    fn destroy(&mut self, kind: Kind, handle: u64) {
        self.note(Call::Destroy(kind, handle));
    }

    fn physical_devices(&mut self, instance: u64) -> Result<Vec<u64>, VkError> {
        self.note(Call::PhysicalDevices(instance));
        // One, and the same one every time.
        Ok(vec![0x0d15_0000])
    }

    fn device_queue(&mut self, device: u64, family: u32, index: u32) -> Result<u64, VkError> {
        let handle = 0x0c00_0000 + (u64::from(family) << 16) + u64::from(index);
        self.note(Call::Queue(device, handle));
        Ok(handle)
    }

    fn call(&mut self, command: &Command, reply: &mut Reply) -> i32 {
        self.note(Call::Command(Box::new(command.clone())));
        self.answer.map_or(0, |answer| answer(command, reply))
    }

    fn wait_idle(&mut self, handle: u64, _limit: Duration) -> bool {
        self.note(Call::WaitIdle(handle));
        true
    }
}
