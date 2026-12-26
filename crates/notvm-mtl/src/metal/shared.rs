//! A queue's counter, and the loss of a device, which wakes everyone who waits on any queue.

use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_metal::MTLSharedEvent;

use crate::api::{Error, Result};

/// The longest single sleep, in milliseconds; longer waits sleep again.
const LONGEST: u64 = 1 << 30;

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A queue's counter.
pub(super) struct QueueShared {
    /// The GPU sets it to the value of each commit, in order.
    pub(super) event: Retained<ProtocolObject<dyn MTLSharedEvent>>,
    /// The value of the last commit. Its lock also keeps commits and their signals in order.
    pub(super) given: Mutex<u64>,
    /// What the GPU had reached when the device was lost, before the event was set past everything.
    reached_at_loss: OnceLock<u64>,
}

impl QueueShared {
    pub(super) fn reached(&self) -> u64 {
        self.event.signaledValue()
    }

    /// Whether the GPU is known to be done with `value`, after sleeping for it as `wait` does.
    /// A loss wakes the sleeper but says nothing about what was still in flight.
    pub(super) fn finished(&self, value: u64, nanoseconds: u64) -> bool {
        let woken = self.wait(value, nanoseconds);
        // After the wait: a loss records this before it signals the event.
        self.reached_at_loss.get().map_or(woken, |&reached| value <= reached)
    }

    /// Sleeps until the event is at least `value`, which a loss makes it too. False when the time
    /// is up first.
    ///
    /// The feedback of a commit, which holds its errors, is not waited for: Metal delivers it some
    /// 0.15 ms after the event has woken us, on every frame. So work that failed may pass as done
    /// for that long, which Vulkan allows of a lost device; every call after it is refused.
    pub(super) fn wait(&self, value: u64, nanoseconds: u64) -> bool {
        let start = Instant::now();
        let limit = Duration::from_nanos(nanoseconds);
        loop {
            let left = limit.saturating_sub(start.elapsed());
            let milliseconds = u64::try_from(left.as_nanos().div_ceil(1_000_000)).unwrap_or(LONGEST).min(LONGEST);
            if self.event.waitUntilSignaledValue_timeoutMS(value, milliseconds) {
                return true;
            }
            if left.is_zero() {
                return false;
            }
        }
    }
}

/// Whether the device is lost, and whom to wake when it becomes so.
#[derive(Default)]
pub(super) struct Loss {
    why: Mutex<Option<String>>,
    queues: Mutex<Vec<Weak<QueueShared>>>,
}

impl Loss {
    pub(super) fn queue(&self, event: Retained<ProtocolObject<dyn MTLSharedEvent>>) -> Arc<QueueShared> {
        let shared = Arc::new(QueueShared { event, given: Mutex::new(0), reached_at_loss: OnceLock::new() });
        let mut queues = lock(&self.queues);
        queues.retain(|queue| queue.strong_count() > 0);
        queues.push(Arc::downgrade(&shared));
        shared
    }

    pub(super) fn check(&self) -> Result<()> {
        match &*lock(&self.why) {
            Some(why) => Err(Error::Lost(why.clone())),
            None => Ok(()),
        }
    }

    /// Loses the device for good, and wakes every waiter of every queue.
    pub(super) fn lose(&self, why: String) {
        lock(&self.why).get_or_insert(why);
        let queues: Vec<_> = lock(&self.queues).iter().filter_map(Weak::upgrade).collect();
        for queue in queues {
            queue.reached_at_loss.get_or_init(|| queue.reached());
            // Past every value, so that sleeping on the event ends.
            queue.event.setSignaledValue(u64::MAX);
        }
    }
}
