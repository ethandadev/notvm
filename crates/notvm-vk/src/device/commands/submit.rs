//! Command buffers on their way to the queue, and the semaphores and fences around them.

use super::{CommandBuffer, State};
use crate::device::Device;
use crate::sync::{Fence, Semaphore};
use crate::{lock, Error, Result};
use notvm_mtl::Gpu;

/// One `VkSubmitInfo`. The numbers are the values of timelines; of binary semaphores they mean
/// nothing.
pub struct Submit<'a, G: Gpu> {
    pub waits: &'a [(&'a Semaphore, u64)],
    pub commands: Vec<&'a mut CommandBuffer<G>>,
    pub signals: &'a [(&'a Semaphore, u64)],
}

impl<G: Gpu> Device<G> {
    /// `vkQueueSubmit`. When it fails nothing of the failing batch was submitted.
    pub fn submit(&self, batches: Vec<Submit<'_, G>>, fence: Option<&Fence>) -> Result<()> {
        let mut last = None;
        for batch in batches {
            // Before anything of the batch is taken, so that a refusal changes nothing.
            if batch.commands.iter().any(|buffer| !matches!(buffer.state, State::Executable { .. })) {
                return Err(Error::Invalid("submitting a command buffer that was not ended"));
            }
            for (semaphore, value) in batch.waits {
                if !semaphore.wait(*value, 10_000_000_000)? {
                    return Err(Error::Lost("a semaphore was not signaled for ten seconds".into()));
                }
            }
            // From here no set is written or freed until the submit is made.
            let in_use = lock(&self.sets_in_use);
            let mut stamps = Vec::new();
            for buffer in &batch.commands {
                if let State::Executable { list, .. } = &buffer.state {
                    list.stamps(&mut stamps)?;
                }
            }
            let mut work = Vec::with_capacity(batch.commands.len());
            for buffer in batch.commands {
                let State::Executable { list, ready } = &mut buffer.state else {
                    return Err(Error::Invalid("submitting a command buffer that was not ended"));
                };
                work.push(match ready.take() {
                    Some(ready) => ready,
                    None => self.encode(list)?,
                });
                if buffer.once {
                    buffer.state = State::Invalid;
                }
            }
            let number = self.queue.submit(work)?;
            for stamp in stamps {
                stamp.submitted(number);
            }
            drop(in_use);
            last = Some(number);
            for (semaphore, value) in batch.signals {
                semaphore.signal(*value)?;
            }
        }
        if let Some(fence) = fence {
            let number = match last {
                Some(number) => number,
                None => self.queue.submit(Vec::new())?,
            };
            fence.submitted(number);
        }
        Ok(())
    }
}
