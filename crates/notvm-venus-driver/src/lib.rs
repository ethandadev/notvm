//! The decoder of the Venus stream (`notvm-venus`) joined to the core of our driver (`notvm-vk`),
//! without Vulkan's C interface between them. **Not part of the notvm binary yet.**
//!
//! The decoder checks the bytes and the handles, the core every range and count. Here one's values
//! become the other's: nothing is trusted, and what has no value in the core is refused.

#![forbid(unsafe_code)]

use std::time::Duration;

use notvm_mtl::Gpu;
use notvm_venus::driver::{BufferInfo, Cmd, Driver, VkError};
use notvm_venus::generated::{Command, Reply};
use notvm_venus::handles::Kind;

const FEATURE_NOT_PRESENT: VkError = -8;

/// Makes the GPU of a new device. A guest may make a device more than once.
pub type Open<G> = Box<dyn FnMut() -> notvm_mtl::Result<G> + Send>;

/// The driver a [`Context`](notvm_venus::Context) asks. For now it refuses everything.
pub struct CoreDriver<G: Gpu> {
    _open: Open<G>,
}

impl<G: Gpu> CoreDriver<G> {
    pub fn new(open: Open<G>) -> Self {
        Self { _open: open }
    }

    /// Where the processor sees a memory object of the decoder's
    /// [`memory_object`](notvm_venus::Context::memory_object), and how much there is: what a render
    /// server shares with the machine, and what a test fills.
    pub fn map(&self, _memory: u64) -> Option<(usize, u64)> {
        None
    }
}

impl<G: Gpu> Driver for CoreDriver<G> {
    fn create_buffer(&mut self, _device: u64, _info: &BufferInfo) -> Result<u64, VkError> {
        Err(FEATURE_NOT_PRESENT)
    }

    fn destroy_buffer(&mut self, _device: u64, _buffer: u64) {}

    fn create_command_pool(&mut self, _device: u64, _flags: u32, _queue_family: u32) -> Result<u64, VkError> {
        Err(FEATURE_NOT_PRESENT)
    }

    fn destroy_command_pool(&mut self, _device: u64, _pool: u64) {}

    fn allocate_command_buffers(
        &mut self,
        _device: u64,
        _pool: u64,
        _level: u32,
        _count: u32,
    ) -> Result<Vec<u64>, VkError> {
        Err(FEATURE_NOT_PRESENT)
    }

    fn free_command_buffers(&mut self, _device: u64, _pool: u64, _buffers: &[u64]) {}

    fn begin_command_buffer(&mut self, _buffer: u64, _flags: u32) -> Result<(), VkError> {
        Err(FEATURE_NOT_PRESENT)
    }

    fn end_command_buffer(&mut self, _buffer: u64) -> Result<(), VkError> {
        Err(FEATURE_NOT_PRESENT)
    }

    fn record(&mut self, _buffer: u64, _command: Cmd) {}

    fn create(&mut self, _command: &Command) -> Result<u64, VkError> {
        Err(FEATURE_NOT_PRESENT)
    }

    fn create_many(&mut self, command: &Command) -> (Vec<u64>, i32) {
        let count = match command {
            Command::CreateGraphicsPipelines(c) => c.create_infos.len(),
            Command::CreateComputePipelines(c) => c.create_infos.len(),
            Command::AllocateDescriptorSets(c) => c.descriptor_sets.len(),
            _ => 0,
        };
        (vec![0; count], FEATURE_NOT_PRESENT)
    }

    fn destroy(&mut self, _kind: Kind, _handle: u64) {}

    fn physical_devices(&mut self, _instance: u64) -> Result<Vec<u64>, VkError> {
        Ok(Vec::new())
    }

    fn device_queue(&mut self, _device: u64, _family: u32, _index: u32) -> Result<u64, VkError> {
        Err(FEATURE_NOT_PRESENT)
    }

    fn call(&mut self, _command: &Command, _reply: &mut Reply) -> i32 {
        FEATURE_NOT_PRESENT
    }

    fn wait_idle(&mut self, _handle: u64, _limit: Duration) -> bool {
        true
    }
}
