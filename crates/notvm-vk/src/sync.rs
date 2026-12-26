//! Fences and semaphores, in the numbers of [`crate::queue::Queue`]'s submits.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use notvm_mtl::Gpu;

use crate::queue::{Progress, Queue};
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
/// A submit does not move a timeline: it promises a value, and the value is there once the GPU is
/// done with the submit. A later submit to the same queue needs only the promise, as
/// [`Queue::order`] keeps the GPU's work in order. A binary one has no value anybody can see, so a
/// submit signals it at once.
pub struct Semaphore {
    timeline: bool,
    state: Mutex<Counted>,
    changed: Condvar,
}

impl std::fmt::Debug for Semaphore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Semaphore").field("timeline", &self.timeline).finish_non_exhaustive()
    }
}

#[derive(Default)]
struct Counted {
    value: u64,
    /// Values that submits will signal, each with the number of its submit. Both only grow.
    promised: VecDeque<(u64, u64)>,
    /// The queue that was last submitted to with this semaphore: the numbers above are its, and
    /// its loss ends every wait.
    queue: Option<Arc<dyn Progress>>,
}

impl Counted {
    /// Takes over what the GPU has reached. Fails once the device is lost.
    fn settle(&mut self) -> Result<()> {
        let Some(queue) = &self.queue else { return Ok(()) };
        let done = queue.completed()?;
        while let Some(&(value, _)) = self.promised.front().filter(|&&(_, number)| number <= done) {
            // The host may have gone further meanwhile.
            self.value = self.value.max(value);
            self.promised.pop_front();
        }
        Ok(())
    }

    /// The highest value that is there or is promised.
    fn last(&self) -> u64 {
        self.promised.back().map_or(self.value, |&(value, _)| value.max(self.value))
    }

    fn of(&self, queue: &Arc<dyn Progress>) -> bool {
        self.queue.as_ref().is_some_and(|mine| std::ptr::addr_eq(Arc::as_ptr(mine), Arc::as_ptr(queue)))
    }
}

/// The longest a wait sleeps before it looks again for a signal of the host or a lost device.
const SLICE: Duration = Duration::from_millis(10);

impl Semaphore {
    fn new(timeline: bool, value: u64) -> Self {
        Self { timeline, state: Mutex::new(Counted { value, ..Counted::default() }), changed: Condvar::new() }
    }

    pub fn binary() -> Self {
        Self::new(false, 0)
    }

    pub fn timeline(value: u64) -> Self {
        Self::new(true, value)
    }

    /// Whether it is a timeline, whose value the host can see.
    pub fn is_timeline(&self) -> bool {
        self.timeline
    }

    /// The value of a timeline: what the GPU has reached, or the host has set. After a loss it
    /// stays where it was.
    pub fn value(&self) -> u64 {
        let mut state = lock(&self.state);
        // [`Device::semaphore_value`](crate::Device::semaphore_value) tells of a loss.
        let _ = state.settle();
        state.value
    }

    /// Moves a timeline forward from the processor, or signals a binary one.
    pub fn signal(&self, value: u64) -> Result<()> {
        let mut state = lock(&self.state);
        let _ = state.settle();
        if self.timeline && value <= state.value {
            return Err(Error::Invalid("semaphore value"));
        }
        state.value = if self.timeline { value } else { 1 };
        self.changed.notify_all();
        Ok(())
    }

    /// Waits until a timeline has reached `value`, or a binary one is signaled, which takes the
    /// signal away. False when the time is up first.
    pub fn wait(&self, value: u64, nanoseconds: u64) -> Result<bool> {
        let target = if self.timeline { value } else { 1 };
        let start = Instant::now();
        let limit = Duration::from_nanos(nanoseconds);
        loop {
            let left = limit.saturating_sub(start.elapsed());
            let mut state = lock(&self.state);
            state.settle()?;
            if state.value >= target {
                if !self.timeline {
                    state.value = 0;
                }
                return Ok(true);
            }
            if left.is_zero() {
                return Ok(false);
            }
            let promise = state.promised.iter().find(|&&(value, _)| value >= target).map(|&(_, number)| number);
            match (promise, state.queue.clone()) {
                // Sleeps on the GPU, which wakes it when it is there.
                (Some(number), Some(queue)) => {
                    drop(state);
                    queue.wait(number, u64::try_from(left.min(SLICE).as_nanos()).unwrap_or(u64::MAX))?;
                }
                // Nobody has submitted it yet: the host may, or a later submit.
                (_, queue) => {
                    drop(self.changed.wait_timeout(state, left.min(SLICE)));
                    if let Some(queue) = queue {
                        queue.completed()?;
                    }
                }
            }
        }
    }

    /// Whether a submit to `queue` that waits for `value` can be made now: the value is there, or
    /// an earlier submit to that queue has promised it.
    pub(crate) fn ready(&self, queue: &Arc<dyn Progress>, value: u64) -> Result<bool> {
        let target = if self.timeline { value } else { 1 };
        let mut state = lock(&self.state);
        state.settle()?;
        Ok(state.value >= target || (state.of(queue) && state.last() >= target))
    }

    /// A submit's wait, without waiting for the GPU: true when [`ready`](Self::ready), and a
    /// binary one's signal is taken away.
    pub(crate) fn take(&self, queue: &Arc<dyn Progress>, value: u64) -> Result<bool> {
        let ready = self.ready(queue, value)?;
        if ready && !self.timeline {
            lock(&self.state).value = 0;
        }
        if !ready {
            // The wait that follows looks at this queue, so that the loss of the device ends it
            // even when nothing was ever submitted with the semaphore.
            lock(&self.state).queue.get_or_insert_with(|| queue.clone());
        }
        Ok(ready)
    }

    /// Whether a submit to `queue` may signal `value`; `before` is what the same batch signals
    /// earlier on this semaphore.
    pub(crate) fn may_promise(&self, queue: &Arc<dyn Progress>, value: u64, before: Option<u64>) -> Result<()> {
        if !self.timeline {
            return Ok(());
        }
        let mut state = lock(&self.state);
        state.settle()?;
        if !state.promised.is_empty() && !state.of(queue) {
            return Err(Error::Invalid("semaphore of another device"));
        }
        if value <= state.last().max(before.unwrap_or(0)) {
            return Err(Error::Invalid("semaphore value"));
        }
        Ok(())
    }

    /// The signal of submit `number`, which [`may_promise`](Self::may_promise) has allowed.
    pub(crate) fn promise(&self, queue: Arc<dyn Progress>, value: u64, number: u64) {
        let mut state = lock(&self.state);
        state.queue = Some(queue);
        if self.timeline {
            state.promised.push_back((value, number));
        } else {
            state.value = 1;
        }
        self.changed.notify_all();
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
