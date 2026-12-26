//! A queue's counter, and the loss of a device, which wakes everyone who waits on any queue.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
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

/// Shared by a queue and the feedback handlers of its commits.
pub(super) struct QueueShared {
    /// The GPU sets it to the value of each commit, in order.
    pub(super) event: Retained<ProtocolObject<dyn MTLSharedEvent>>,
    pub(super) progress: Mutex<Progress>,
    fed: Condvar,
    loss: Arc<Loss>,
}

#[derive(Default)]
pub(super) struct Progress {
    /// The value of the last commit.
    pub(super) given: u64,
    /// The commits whose feedback, which may hold an error, has not come yet.
    pub(super) pending: VecDeque<u64>,
}

impl QueueShared {
    /// The highest value that is done and known to be done without an error.
    pub(super) fn reached(&self) -> u64 {
        let value = self.event.signaledValue();
        match lock(&self.progress).pending.front() {
            Some(&first) => value.min(first - 1),
            None => value,
        }
    }

    pub(super) fn fed_back(&self, value: u64) {
        lock(&self.progress).pending.retain(|&pending| pending != value);
        self.fed.notify_all();
    }

    /// Sleeps until `value` is reached or the device is lost. False when the time is up first.
    pub(super) fn wait(&self, value: u64, nanoseconds: u64) -> bool {
        let start = Instant::now();
        let limit = Duration::from_nanos(nanoseconds);
        let left = || limit.saturating_sub(start.elapsed());
        loop {
            let now = left();
            let milliseconds = u64::try_from(now.as_nanos().div_ceil(1_000_000)).unwrap_or(LONGEST).min(LONGEST);
            if self.event.waitUntilSignaledValue_timeoutMS(value, milliseconds) {
                break;
            }
            if now.is_zero() {
                return false;
            }
        }
        // The event is set by the GPU; the feedback with its errors comes just after.
        let mut progress = lock(&self.progress);
        while !self.loss.is_lost() && progress.pending.front().is_some_and(|&first| first <= value) {
            let now = left();
            if now.is_zero() {
                return false;
            }
            progress = self.fed.wait_timeout(progress, now).unwrap_or_else(PoisonError::into_inner).0;
        }
        true
    }
}

/// Whether the device is lost, and whom to wake when it becomes so.
#[derive(Default)]
pub(super) struct Loss {
    why: Mutex<Option<String>>,
    queues: Mutex<Vec<Weak<QueueShared>>>,
}

impl Loss {
    pub(super) fn queue(self: &Arc<Self>, event: Retained<ProtocolObject<dyn MTLSharedEvent>>) -> Arc<QueueShared> {
        let shared =
            Arc::new(QueueShared { event, progress: Mutex::default(), fed: Condvar::new(), loss: self.clone() });
        let mut queues = lock(&self.queues);
        queues.retain(|queue| queue.strong_count() > 0);
        queues.push(Arc::downgrade(&shared));
        shared
    }

    pub(super) fn is_lost(&self) -> bool {
        lock(&self.why).is_some()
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
            // Past every value, so that sleeping on the event ends.
            queue.event.setSignaledValue(u64::MAX);
            // Taken and let go, so that nobody is between its check and its sleep.
            drop(lock(&queue.progress));
            queue.fed.notify_all();
        }
    }
}
