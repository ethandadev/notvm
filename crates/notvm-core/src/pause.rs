//! Holding every processor still, and letting them go again.
//!
//! The guest's counter does not move while it is held: the time spent is added to the offset every processor takes
//! from the host's counter. Otherwise the guest would find that a long time passed between two instructions, and its
//! watchdogs would report processors that are stuck.

use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// Who holds the processors. Each lets go only of its own hold, and they run again when nobody holds them.
pub const USER: u8 = 1;
/// A debugger stopped at a breakpoint, or asked to stop.
pub const DEBUGGER: u8 = 2;

#[derive(Default)]
pub struct Pause {
    /// Who holds them. Read at every exit, so kept apart from the lock.
    holders: AtomicU8,
    /// Host counter ticks spent held, in all.
    held: AtomicU64,
    /// When the current hold began.
    since: Mutex<Option<u64>>,
    released: Condvar,
}

impl Pause {
    /// Ask the processors to stop. They do at their next exit, which the caller has to force.
    pub fn hold(&self, now: u64) {
        self.hold_for(now, USER);
    }

    pub fn release(&self, now: u64) {
        self.release_for(now, USER);
    }

    /// Hold them for `holder`, one of [`USER`] and [`DEBUGGER`].
    pub fn hold_for(&self, now: u64, holder: u8) {
        let mut since = self.since.lock().unwrap();
        since.get_or_insert(now);
        self.holders.fetch_or(holder, Ordering::AcqRel);
    }

    /// Let go of `holder`'s hold. The time held counts only once nobody holds them any more.
    pub fn release_for(&self, now: u64, holder: u8) {
        let mut since = self.since.lock().unwrap();
        if self.holders.fetch_and(!holder, Ordering::AcqRel) & !holder != 0 {
            return;
        }
        if let Some(began) = since.take() {
            self.held.fetch_add(now.saturating_sub(began), Ordering::Release);
        }
        self.released.notify_all();
    }

    pub fn is_held(&self) -> bool {
        self.holders.load(Ordering::Acquire) != 0
    }

    pub fn is_held_by(&self, holder: u8) -> bool {
        self.holders.load(Ordering::Acquire) & holder != 0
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

    /// Start the guest's counter from zero at `now`, as a machine that was just switched on does. A hold already
    /// under way counts from `now` too, or the counter would go below zero when it ends.
    pub fn start_counter(&self, now: u64) {
        let mut since = self.since.lock().unwrap();
        if since.is_some() {
            *since = Some(now);
        }
        self.held.store(now, Ordering::Release);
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
    fn each_holder_lets_go_of_its_own_hold() {
        let pause = Pause::default();
        pause.hold(100);
        pause.hold_for(200, DEBUGGER);
        pause.release(300);
        assert!(pause.is_held() && pause.is_held_by(DEBUGGER) && !pause.is_held_by(USER));
        assert_eq!(pause.offset(), 0);
        pause.release_for(400, DEBUGGER);
        assert_eq!((pause.offset(), pause.is_held()), (300, false));
    }

    #[test]
    fn a_counter_started_at_zero_stays_right_across_holds() {
        let pause = Pause::default();
        pause.start_counter(1000);
        assert_eq!(1000u64.wrapping_sub(pause.offset()), 0);
        pause.hold(1100);
        assert_eq!(pause.counter(), Some(100));
        pause.release(1500);
        assert_eq!(1600u64.wrapping_sub(pause.offset()), 200);
        // Held before the machine started: it starts at zero all the same.
        let held = Pause::default();
        held.hold(10);
        held.start_counter(1000);
        assert_eq!(held.counter(), Some(0));
        held.release(1500);
        assert_eq!(1600u64.wrapping_sub(held.offset()), 100);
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
