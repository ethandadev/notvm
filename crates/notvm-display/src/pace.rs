//! Keeping pictures to one for each refresh of the screen: more cannot be seen, and each is work for the window server.
//!
//! A picture that comes too soon is not dropped but waits for its turn, when whatever is newest then is shown.

use std::time::{Duration, Instant};

pub struct Pacer {
    /// The time between two refreshes of the screen.
    period: Duration,
    /// When the next turn falls, once anything has been shown.
    next: Option<Instant>,
}

impl Pacer {
    pub fn new(period: Duration) -> Pacer {
        Pacer { period, next: None }
    }

    /// The screen refreshes this often from now on.
    pub fn set_period(&mut self, period: Duration) {
        self.period = period;
    }

    /// The time until which a picture has to wait, if it has to. A guest drawing at the screen's own rate is not
    /// exactly on time each time, so a turn may be taken an eighth of a refresh early; the turns after it stay where
    /// they were.
    pub fn wait(&self, now: Instant) -> Option<Instant> {
        let earliest = self.next?.checked_sub(self.period / 8)?;
        (now < earliest).then_some(earliest)
    }

    /// A picture was shown.
    pub fn shown(&mut self, now: Instant) {
        self.next = Some(self.next.map_or(now, |next| next.max(now)) + self.period);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PERIOD: Duration = Duration::from_millis(16);

    #[test]
    fn a_picture_after_a_quiet_spell_is_shown_at_once() {
        let start = Instant::now();
        let mut pacer = Pacer::new(PERIOD);
        assert_eq!(pacer.wait(start), None);
        pacer.shown(start);
        assert_eq!(pacer.wait(start + PERIOD * 10), None);
    }

    #[test]
    fn a_picture_that_comes_too_soon_waits_for_the_next_turn() {
        let start = Instant::now();
        let mut pacer = Pacer::new(PERIOD);
        pacer.shown(start);
        let turn = pacer.wait(start + PERIOD / 4).expect("too soon");
        assert_eq!(turn, start + PERIOD - PERIOD / 8);
        assert_eq!(pacer.wait(turn), None);
    }

    #[test]
    fn a_flood_is_shown_once_a_refresh_and_jitter_at_the_screens_rate_is_not_held() {
        let start = Instant::now();
        let millisecond = Duration::from_millis(1);
        let mut pacer = Pacer::new(PERIOD);
        let mut count = 0;
        for at in 0..1600 {
            let now = start + millisecond * at;
            if pacer.wait(now).is_none() {
                pacer.shown(now);
                count += 1;
            }
        }
        // A hundred refreshes, and the one the early turn lets in at the end.
        assert!((100..=101).contains(&count), "{count}");

        let mut pacer = Pacer::new(PERIOD);
        for frame in 0..100u32 {
            let now = start + PERIOD * frame + millisecond * (frame % 2);
            assert_eq!(pacer.wait(now), None, "frame {frame}");
            pacer.shown(now);
        }
    }
}
