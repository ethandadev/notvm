//! Holding every processor still, and letting them go again.
//!
//! The guest's counter does not move while it is held: the time spent is added to the offset every processor takes
//! from the host's counter. Otherwise the guest would find that a long time passed between two instructions, and its
//! watchdogs would report processors that are stuck.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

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

    /// Wait while the processors are held, but not for long: the caller has things to check while it waits, and calls
    /// again for as long as [`Pause::is_held`].
    pub fn wait(&self) {
        let since = self.since.lock().unwrap();
        if since.is_some() {
            drop(self.released.wait_timeout(since, Duration::from_millis(5)).unwrap());
        }
    }

    /// What the guest's counter reads while held: the host's at the moment of holding, less the time held before.
    pub fn counter(&self) -> Option<u64> {
        let since = *self.since.lock().unwrap();
        since.map(|began| began.wrapping_sub(self.offset()))
    }

    /// Make the guest's counter read `counter` when the host's reads `now`, as when carrying on from a saved state.
    pub fn set_counter(&self, counter: u64, now: u64) {
        self.held.store(now.wrapping_sub(counter), Ordering::Release);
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

    #[test]
    fn the_counter_stands_still_while_held_and_carries_on_from_a_saved_one() {
        let pause = Pause::default();
        assert_eq!(pause.counter(), None);
        pause.hold(100);
        pause.release(130);
        pause.hold(500);
        assert_eq!(pause.counter(), Some(470));
        // A new host, whose own counter started again: the guest's must not.
        let later = Pause::default();
        later.set_counter(470, 20);
        assert_eq!(20u64.wrapping_sub(later.offset()), 470);
    }
}
