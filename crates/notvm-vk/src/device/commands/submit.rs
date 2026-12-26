//! Command buffers on their way to the queue, and the semaphores and fences around them.

use super::{CommandBuffer, State};
use crate::device::Device;
use crate::sync::{Fence, Semaphore};
use crate::{lock, Error, Result};
use notvm_mtl::Gpu;
use std::time::{Duration, Instant};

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
            let queue = self.queue.progress();
            for (semaphore, value) in batch.waits {
                // What an earlier submit will signal is not waited for here: the GPU does.
                if !semaphore.take(&queue, *value)? && !semaphore.wait(*value, 10_000_000_000)? {
                    return Err(Error::Lost("a semaphore was not signaled for ten seconds".into()));
                }
            }
            // From here no set is written or freed until the submit is made.
            let in_use = lock(&self.sets_in_use);
            for (i, (semaphore, value)) in batch.signals.iter().enumerate() {
                let before = batch.signals[..i].iter().rev().find(|(other, _)| std::ptr::eq(*other, *semaphore));
                semaphore.may_promise(&queue, *value, before.map(|&(_, value)| value))?;
            }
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
            if !batch.waits.is_empty() {
                // Metal lets submits overlap.
                self.queue.order();
            }
            let number = self.queue.submit(work)?;
            for stamp in stamps {
                stamp.submitted(number);
            }
            for (semaphore, value) in batch.signals {
                semaphore.promise(queue.clone(), *value, number);
            }
            drop(in_use);
            last = Some(number);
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

    /// Whether a submit that waits for `value` would be made without waiting on the processor.
    pub fn submits_at_once(&self, semaphore: &Semaphore, value: u64) -> Result<bool> {
        semaphore.ready(&self.queue.progress(), value)
    }

    /// `vkGetSemaphoreCounterValue`.
    pub fn semaphore_value(&self, semaphore: &Semaphore) -> Result<u64> {
        self.queue.completed()?;
        Ok(semaphore.value())
    }

    /// `vkWaitSemaphores`: for all, or for any. A lost device ends it, whether or not anything
    /// was ever submitted with the semaphores.
    pub fn wait_semaphores(&self, waits: &[(&Semaphore, u64)], any: bool, nanoseconds: u64) -> Result<bool> {
        if waits.iter().any(|(semaphore, _)| !semaphore.is_timeline()) {
            return Err(Error::Invalid("waiting for a binary semaphore from the host"));
        }
        let start = Instant::now();
        loop {
            self.queue.completed()?;
            let left = nanoseconds.saturating_sub(start.elapsed().as_nanos().try_into().unwrap_or(u64::MAX));
            let slice = left.min(if any && waits.len() > 1 { 100_000 } else { 10_000_000 });
            let mut reached = 0;
            for (semaphore, value) in waits {
                if semaphore.wait(*value, if any { 0 } else { slice })? {
                    reached += 1;
                } else if !any {
                    break;
                }
            }
            if reached == waits.len() || (any && reached > 0) {
                return Ok(true);
            }
            if left == 0 {
                return Ok(false);
            }
            if any {
                std::thread::sleep(Duration::from_nanos(slice.min(100_000)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use notvm_mtl::fake::{Call, Fake};

    use super::*;

    fn device() -> Device<Fake> {
        Device::new(Fake::new()).unwrap()
    }

    fn submit(device: &Device<Fake>, waits: &[(&Semaphore, u64)], signals: &[(&Semaphore, u64)]) -> Result<()> {
        device.submit(vec![Submit { waits, commands: Vec::new(), signals }], None)
    }

    #[test]
    fn a_batch_that_waits_begins_after_all_before_it() {
        let device = device();
        let (binary, timeline) = (Semaphore::binary(), Semaphore::timeline(0));
        submit(&device, &[], &[(&binary, 0), (&timeline, 1)]).unwrap();
        assert!(!device.gpu().log().contains(&Call::Barrier));
        submit(&device, &[(&binary, 0)], &[]).unwrap();
        submit(&device, &[(&timeline, 1)], &[]).unwrap();
        assert_eq!(device.gpu().log(), [Call::Barrier, Call::Barrier]);
    }

    #[test]
    fn a_timeline_has_its_value_only_when_the_gpu_is_there() {
        let device = device();
        let timeline = Semaphore::timeline(3);
        device.gpu().hold(true);
        submit(&device, &[], &[(&timeline, 5)]).unwrap();
        assert_eq!((timeline.value(), timeline.wait(5, 1_000_000)), (3, Ok(false)));
        assert_eq!(device.wait_semaphores(&[(&timeline, 5)], false, 0), Ok(false));
        // The same queue needs no wait of the caller's, or this would never return.
        assert_eq!(device.submits_at_once(&timeline, 5), Ok(true));
        submit(&device, &[(&timeline, 5)], &[(&timeline, 6)]).unwrap();
        assert_eq!(submit(&device, &[], &[(&timeline, 6)]), Err(Error::Invalid("semaphore value")));
        std::thread::scope(|scope| {
            let waiter = scope.spawn(|| timeline.wait(6, u64::MAX));
            std::thread::sleep(Duration::from_millis(20));
            assert!(!waiter.is_finished());
            device.gpu().hold(false);
            assert_eq!(waiter.join().unwrap(), Ok(true));
        });
        assert_eq!((timeline.value(), device.semaphore_value(&timeline)), (6, Ok(6)));
    }

    #[test]
    fn the_host_signals_and_waits_for_what_nobody_has_submitted() {
        let device = device();
        let timeline = Semaphore::timeline(0);
        assert_eq!(device.submits_at_once(&timeline, 2), Ok(false));
        std::thread::scope(|scope| {
            let waiter = scope.spawn(|| device.wait_semaphores(&[(&timeline, 2)], false, u64::MAX));
            let submitter = scope.spawn(|| submit(&device, &[(&timeline, 1)], &[(&timeline, 3)]));
            std::thread::sleep(Duration::from_millis(20));
            timeline.signal(1).unwrap();
            assert_eq!(submitter.join().unwrap(), Ok(()));
            assert_eq!(waiter.join().unwrap(), Ok(true));
        });
        assert_eq!(timeline.value(), 3);
    }

    #[test]
    fn a_lost_device_wakes_a_submit_that_waits_for_what_nobody_has_submitted() {
        for semaphore in [Semaphore::timeline(0), Semaphore::binary()] {
            let device = device();
            std::thread::scope(|scope| {
                let submitter = scope.spawn(|| submit(&device, &[(&semaphore, 1)], &[]));
                std::thread::sleep(Duration::from_millis(20));
                let lost = Instant::now();
                device.gpu().lose();
                assert_eq!(submitter.join().unwrap(), Err(Error::Lost("told to".into())));
                assert!(lost.elapsed() < Duration::from_secs(5));
            });
        }
    }

    #[test]
    fn a_lost_device_wakes_who_waits_for_a_semaphore() {
        let device = device();
        let (promised, never) = (Semaphore::timeline(0), Semaphore::timeline(0));
        device.gpu().hold(true);
        submit(&device, &[], &[(&promised, 1)]).unwrap();
        std::thread::scope(|scope| {
            let one = scope.spawn(|| promised.wait(1, u64::MAX));
            let other = scope.spawn(|| device.wait_semaphores(&[(&never, 1)], false, u64::MAX));
            std::thread::sleep(Duration::from_millis(20));
            device.gpu().lose();
            assert!(matches!(one.join().unwrap(), Err(Error::Lost(_))));
            assert!(matches!(other.join().unwrap(), Err(Error::Lost(_))));
        });
        assert_eq!(promised.value(), 0);
    }
}
