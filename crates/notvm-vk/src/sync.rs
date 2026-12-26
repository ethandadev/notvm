//! Fences and semaphores, in the numbers of [`crate::queue::Queue`]'s submits.

use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use notvm_mtl::Gpu;

use crate::queue::Queue;
use crate::{lock, Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FenceState {
    Unsignaled,
    Signaled,
    /// Signaled when the submit with this number is done.
    Submitted(u64),
}

/// `VkFence`.
#[derive(Debug)]
pub struct Fence {
    state: Mutex<FenceState>,
    changed: Condvar,
}

impl Fence {
    pub fn new(signaled: bool) -> Self {
        let state = if signaled { FenceState::Signaled } else { FenceState::Unsignaled };
        Self { state: Mutex::new(state), changed: Condvar::new() }
    }

    pub fn reset(&self) {
        *lock(&self.state) = FenceState::Unsignaled;
    }

    /// Ties the fence to a submit.
    pub(crate) fn submitted(&self, number: u64) {
        *lock(&self.state) = FenceState::Submitted(number);
        self.changed.notify_all();
    }

    pub fn is_signaled<G: Gpu>(&self, queue: &Queue<G>) -> Result<bool> {
        self.wait(queue, 0)
    }

    /// Waits for it; false when the time is up first. One that was never submitted is waited for
    /// too, as another thread may still submit it.
    pub fn wait<G: Gpu>(&self, queue: &Queue<G>, nanoseconds: u64) -> Result<bool> {
        let start = Instant::now();
        let limit = Duration::from_nanos(nanoseconds);
        loop {
            let left = limit.saturating_sub(start.elapsed());
            let state = lock(&self.state);
            match *state {
                FenceState::Signaled => return Ok(true),
                FenceState::Submitted(number) => {
                    // Let go, so that nobody waits for this lock while we wait for the GPU.
                    drop(state);
                    return queue.wait(number, u64::try_from(left.as_nanos()).unwrap_or(u64::MAX));
                }
                FenceState::Unsignaled if left.is_zero() => return Ok(false),
                FenceState::Unsignaled => {
                    // In short sleeps: a device that is lost meanwhile will never submit it.
                    drop(self.changed.wait_timeout(state, left.min(Duration::from_millis(10))));
                    queue.completed()?;
                }
            }
        }
    }
}

/// `VkSemaphore`. A binary one is a timeline of 0 and 1 to its users.
///
/// A submit waits on the processor. With one queue a binary one that an earlier submit signals is
/// signaled by then, and [`Queue::order`] keeps the GPU's work in order.
#[derive(Debug)]
pub struct Semaphore {
    timeline: bool,
    value: Mutex<u64>,
    changed: Condvar,
}

impl Semaphore {
    pub fn binary() -> Self {
        Self { timeline: false, value: Mutex::new(0), changed: Condvar::new() }
    }

    pub fn timeline(value: u64) -> Self {
        Self { timeline: true, value: Mutex::new(value), changed: Condvar::new() }
    }

    /// Whether it is a timeline, whose value the host can see.
    pub fn is_timeline(&self) -> bool {
        self.timeline
    }

    /// The value of a timeline.
    pub fn value(&self) -> u64 {
        *lock(&self.value)
    }

    /// Moves a timeline forward, from the processor or by a submit.
    pub fn signal(&self, value: u64) -> Result<()> {
        let mut now = lock(&self.value);
        if self.timeline && value <= *now {
            return Err(Error::Invalid("semaphore value"));
        }
        *now = if self.timeline { value } else { 1 };
        self.changed.notify_all();
        Ok(())
    }

    /// Waits until a timeline has reached `value`, or a binary one is signaled, which takes the
    /// signal away. False when the time is up first.
    pub fn wait(&self, value: u64, nanoseconds: u64) -> Result<bool> {
        let target = if self.timeline { value } else { 1 };
        let now = lock(&self.value);
        let time = Duration::from_nanos(nanoseconds).min(Duration::from_secs(1 << 30));
        let waited = self.changed.wait_timeout_while(now, time, |now| *now < target);
        let (mut now, _) = waited.unwrap_or_else(std::sync::PoisonError::into_inner);
        if *now < target {
            return Ok(false);
        }
        if !self.timeline {
            *now = 0;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semaphores_move_forward_and_binary_ones_are_taken() {
        let binary = Semaphore::binary();
        assert_eq!(binary.wait(0, 1000), Ok(false));
        binary.signal(0).unwrap();
        assert_eq!(binary.wait(0, 1000), Ok(true));
        assert_eq!(binary.wait(0, 1000), Ok(false));
        let timeline = Semaphore::timeline(5);
        assert_eq!(timeline.signal(5), Err(Error::Invalid("semaphore value")));
        std::thread::scope(|scope| {
            let waiter = scope.spawn(|| timeline.wait(7, u64::MAX));
            timeline.signal(8).unwrap();
            assert_eq!(waiter.join().unwrap(), Ok(true));
        });
        assert_eq!((timeline.value(), timeline.is_timeline(), binary.is_timeline()), (8, true, false));
    }
}
