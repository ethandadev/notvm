//! Holding every processor still, and letting them go again.
//!
//! The guest's counter does not move while it is held: the time spent is added to the offset every processor takes
//! from the host's counter. Otherwise the guest would find that a long time passed between two instructions, and its
//! watchdogs would report processors that are stuck.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};

#[derive(Default)]
pub struct Pause {
    /// Read at every exit, so kept apart from the lock.
    wanted: AtomicBool,
    /// Host counter ticks spent held, in all.
    held: AtomicU64,
    /// When the current hold began.
    since: Mutex<Option<u64>>,
    released: Condvar,
}

impl Pause {
    /// Ask the processors to stop. They do at their next exit, which the caller has to force.
    pub fn hold(&self, now: u64) {
        let mut since = self.since.lock().unwrap();
        since.get_or_insert(now);
        self.wanted.store(true, Ordering::Release);
    }

    pub fn release(&self, now: u64) {
        let mut since = self.since.lock().unwrap();
        if let Some(began) = since.take() {
            self.held.fetch_add(now.saturating_sub(began), Ordering::Release);
        }
        self.wanted.store(false, Ordering::Release);
        self.released.notify_all();
    }

    pub fn is_held(&self) -> bool {
        self.wanted.load(Ordering::Acquire)
    }

    /// Wait while the processors are held.
    pub fn wait(&self) {
        let mut since = self.since.lock().unwrap();
        while since.is_some() {
            since = self.released.wait(since).unwrap();
        }
    }

    /// The counter offset that hides the time spent held.
    pub fn offset(&self) -> u64 {
        self.held.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_held_is_added_up() {
        let pause = Pause::default();
        assert!(!pause.is_held());
        pause.hold(100);
        pause.hold(150); // holding again does not restart the clock
        assert!(pause.is_held());
        pause.release(300);
        pause.release(900);
        pause.hold(1000);
        pause.release(1010);
        assert_eq!((pause.offset(), pause.is_held()), (210, false));
        pause.wait(); // not held, so it returns at once
    }
}
