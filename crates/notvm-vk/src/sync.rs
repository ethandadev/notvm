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
}

impl Fence {
    pub fn new(signaled: bool) -> Self {
        Self { state: Mutex::new(if signaled { FenceState::Signaled } else { FenceState::Unsignaled }) }
    }

    pub fn reset(&self) {
        *lock(&self.state) = FenceState::Unsignaled;
    }

    /// Ties the fence to a submit.
    pub(crate) fn submitted(&self, number: u64) {
        *lock(&self.state) = FenceState::Submitted(number);
    }

    pub fn is_signaled<G: Gpu>(&self, queue: &Queue<G>) -> Result<bool> {
        self.wait(queue, 0)
    }

    /// Waits for it; false when the time is up first. One that was never submitted is waited for
    /// too, as another thread may still submit it.
    pub fn wait<G: Gpu>(&self, queue: &Queue<G>, nanoseconds: u64) -> Result<bool> {
        let end = Instant::now().checked_add(Duration::from_nanos(nanoseconds));
        loop {
            let left = end.map_or(u64::MAX, |end| {
                u64::try_from(end.saturating_duration_since(Instant::now()).as_nanos()).unwrap_or(u64::MAX)
            });
            // Copied out, so that nobody waits for this lock while we wait for the GPU.
            let state = *lock(&self.state);
            match state {
                FenceState::Signaled => return Ok(true),
                FenceState::Submitted(number) => return queue.wait(number, left),
                FenceState::Unsignaled if left == 0 => return Ok(false),
                FenceState::Unsignaled => std::thread::sleep(Duration::from_micros(100)),
            }
        }
    }
}

/// `VkSemaphore`. A binary one is a timeline of 0 and 1 to its users.
///
/// **A simple version:** a submit waits on the processor. That is right for one queue, and enough
/// until milestone V0's queue takes its place.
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
