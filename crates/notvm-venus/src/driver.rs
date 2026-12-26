//! Where a driver plugs in, and a stand-in that writes down what it was asked.
//!
//! A driver only ever sees handles that it returned itself (or that were given to
//! [`Context::adopt`](crate::Context::adopt)), of the right kind and of the same device. Sizes,
//! offsets and counts are the guest's own and **not checked against any object**: that is the
//! driver's work. The one handle it did not return is 0, for no vertex buffer.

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
#[derive(Clone, Debug, PartialEq, Eq)]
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
}

pub trait Driver {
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
}

/// One call a [`Recorder`] received.
#[derive(Clone, Debug, PartialEq, Eq)]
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
}

/// The stand-in driver: it does nothing but remember. It keeps the first
/// [`Recorder::LIMIT`] calls, so that a fuzzer cannot fill memory with it.
#[derive(Debug, Default)]
pub struct Recorder {
    pub calls: Vec<Call>,
    /// The next `create_buffer` fails with this.
    pub fail_next: Option<VkError>,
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
}

impl Driver for Recorder {
    fn create_buffer(&mut self, _device: u64, info: &BufferInfo) -> Result<u64, VkError> {
        if let Some(error) = self.fail_next.take() {
            return Err(error);
        }
        let handle = self.handle();
        self.note(Call::CreateBuffer(handle, *info));
        Ok(handle)
    }

    fn destroy_buffer(&mut self, _device: u64, buffer: u64) {
        self.note(Call::DestroyBuffer(buffer));
    }

    fn create_command_pool(&mut self, _device: u64, _flags: u32, _queue_family: u32) -> Result<u64, VkError> {
        let handle = self.handle();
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
}
