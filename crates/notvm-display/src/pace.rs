//! Keeping pictures to one for each refresh of the screen: more cannot be seen, and each is work for the window server.
//!
//! A picture that comes too soon is not dropped but waits for its turn, when whatever is newest then is shown.
//!
//! Once a display link has told when the screen refreshes ([`Pacer::tick`]), the turns are the screen's own: one
//! picture from each refresh to the next, and one held back goes as the next begins. Until then, or without a link,
//! they are counted from the pictures themselves.

use std::time::{Duration, Instant};

pub struct Pacer {
    /// The time between two refreshes of the screen.
    period: Duration,
    /// When the next turn falls, once anything has been shown, while the screen's refreshes are not known.
    next: Option<Instant>,
    /// A time at which the screen refreshed, which with the period gives all the others.
    refresh: Option<Instant>,
    /// When a picture was last shown.
    last: Option<Instant>,
}

impl Pacer {
    pub fn new(period: Duration) -> Pacer {
        Pacer { period, next: None, refresh: None, last: None }
    }

    /// The screen refreshes this often from now on.
    pub fn set_period(&mut self, period: Duration) {
        if !period.is_zero() {
            self.period = period;
        }
    }

    /// The screen refreshed at `at`, and does so every `period`.
    pub fn tick(&mut self, at: Instant, period: Duration) {
        self.set_period(period);
        self.refresh = Some(at);
    }

    /// Which refresh a picture shown at `at` goes out in, counted from `refresh`. One handed over just before a
    /// refresh is too late for it, so the last eighth of a period counts as the next one.
    fn turn(&self, refresh: Instant, at: Instant) -> i128 {
        let since = match at.checked_duration_since(refresh) {
            Some(after) => after.as_nanos() as i128,
            None => -(refresh.duration_since(at).as_nanos() as i128),
        };
        let period = self.period.as_nanos() as i128;
        (since + period / 8).div_euclid(period)
    }

    /// The time until which a picture has to wait, if it has to.
    ///
    /// Without the screen's refreshes to go by, a guest drawing at the screen's own rate is not
    /// exactly on time each time, so a turn may be taken an eighth of a refresh early; the turns after it stay where
    /// they were.
    pub fn wait(&self, now: Instant) -> Option<Instant> {
        if let Some(refresh) = self.refresh {
            let next = self.turn(refresh, self.last?) + 1;
            let from_refresh = Duration::from_nanos((next.unsigned_abs() * self.period.as_nanos()) as u64);
            let at = if next < 0 { refresh.checked_sub(from_refresh)? } else { refresh + from_refresh };
            return (now < at).then_some(at);
        }
        let earliest = self.next?.checked_sub(self.period / 8)?;
        (now < earliest).then_some(earliest)
    }

    /// A picture was shown.
    pub fn shown(&mut self, now: Instant) {
        self.last = Some(now);
        self.next = Some(self.next.map_or(now, |next| next.max(now)) + self.period);
    }
}

/// How often to look at a picture that the guest draws by itself, which cannot say when it changes: every look copies
/// and compares the whole screen, so one that has stood still is looked at less often.
pub struct Quiet {
    stirred: Instant,
}

/// Still this long, the picture is looked at [`SLOWER`], and after [`SETTLED`], [`SLOWEST`].
const STILL: Duration = Duration::from_millis(100);
const SETTLED: Duration = Duration::from_secs(3);
/// Two cursor blinks and more fit in `SETTLED`, so a screen with a blinking cursor stays at this one.
const SLOWER: Duration = Duration::from_millis(33);
/// The longest a change can go unseen.
const SLOWEST: Duration = Duration::from_millis(66);

impl Quiet {
    pub fn new(now: Instant) -> Quiet {
        Quiet { stirred: now }
    }

    /// The picture changed, or the user did something it may answer.
    pub fn stir(&mut self, now: Instant) {
        self.stirred = now;
    }

    /// How long until the next look, where `frame` is the shortest.
    pub fn wait(&self, now: Instant, frame: Duration) -> Duration {
        match now.saturating_duration_since(self.stirred) {
            still if still < STILL => frame,
            still if still < SETTLED => SLOWER,
            _ => SLOWEST,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PERIOD: Duration = Duration::from_millis(16);

    /// The looks of ten seconds, after the first `from` of them.
    fn looks(mut stir: impl FnMut(Duration) -> bool, from: Duration) -> usize {
        let start = Instant::now();
        let mut quiet = Quiet::new(start);
        let (mut at, mut count) = (Duration::ZERO, 0);
        while at < from + Duration::from_secs(10) {
            if stir(at) {
                quiet.stir(start + at);
            }
            count += usize::from(at >= from);
            at += quiet.wait(start + at, FRAME);
        }
        count
    }

    const FRAME: Duration = Duration::from_micros(8_333);

    #[test]
    fn a_screen_that_stands_still_is_looked_at_less_and_one_that_moves_is_not() {
        assert_eq!(looks(|_| true, Duration::ZERO), 1201);
        // Still: fifteen a second rather than 120.
        assert_eq!(looks(|_| false, SETTLED * 2), 151);
    }

    #[test]
    fn a_blinking_cursor_keeps_the_middle_rate_and_a_key_brings_back_the_fastest() {
        let mut blinks = 0;
        let count = looks(
            |at| {
                let blink = at.as_millis() / 500 > blinks;
                blinks = at.as_millis() / 500;
                blink
            },
            SETTLED,
        );
        // Between the middle rate's 30 a second and the fastest's 120.
        assert!((300..600).contains(&count), "{count}");

        let start = Instant::now();
        let mut quiet = Quiet::new(start);
        let later = start + SETTLED * 2;
        assert_eq!(quiet.wait(later, FRAME), SLOWEST);
        quiet.stir(later);
        assert_eq!(quiet.wait(later, FRAME), FRAME);
    }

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

    #[test]
    fn with_the_screens_refreshes_known_one_picture_goes_in_each() {
        let start = Instant::now();
        let millisecond = Duration::from_millis(1);
        let mut pacer = Pacer::new(Duration::from_millis(10));
        pacer.tick(start, PERIOD);
        // The first goes at once, in the middle of a refresh as at any other time.
        let now = start + millisecond * 5;
        assert_eq!(pacer.wait(now), None);
        pacer.shown(now);
        // The next waits for the screen's next refresh, not a period after the last picture.
        assert_eq!(pacer.wait(now + millisecond), Some(start + PERIOD));
        assert_eq!(pacer.wait(start + PERIOD), None);
        pacer.shown(start + PERIOD);
        assert_eq!(pacer.wait(start + PERIOD + millisecond), Some(start + PERIOD * 2));
        // After a quiet spell there is no wait.
        assert_eq!(pacer.wait(start + PERIOD * 100 + millisecond * 3), None);
    }

    #[test]
    fn a_picture_just_before_a_refresh_takes_the_turn_after_it() {
        let start = Instant::now();
        let millisecond = Duration::from_millis(1);
        let mut pacer = Pacer::new(PERIOD);
        pacer.tick(start, PERIOD);
        pacer.shown(start + PERIOD - millisecond);
        assert_eq!(pacer.wait(start + PERIOD), Some(start + PERIOD * 2));
    }

    #[test]
    fn a_later_tick_than_the_last_picture_moves_the_turns() {
        let start = Instant::now() + PERIOD * 10;
        let millisecond = Duration::from_millis(1);
        let mut pacer = Pacer::new(PERIOD);
        pacer.shown(start);
        // The refreshes are found to fall 4 ms after the picture, and every period from there.
        pacer.tick(start + millisecond * 4 + PERIOD * 3, PERIOD);
        assert_eq!(pacer.wait(start + millisecond), Some(start + millisecond * 4));
        assert_eq!(pacer.wait(start + millisecond * 4), None);
    }

    #[test]
    fn a_flood_and_a_guest_at_the_screens_rate_get_one_picture_a_refresh() {
        let start = Instant::now();
        let millisecond = Duration::from_millis(1);
        // A hundred refreshes of a flood, a picture every millisecond.
        let mut pacer = Pacer::new(PERIOD);
        pacer.tick(start, PERIOD);
        let count = (0..1600)
            .filter(|&at| {
                let now = start + millisecond * at;
                let due = pacer.wait(now).is_none();
                if due {
                    pacer.shown(now);
                }
                due
            })
            .count();
        assert!((100..=101).contains(&count), "{count}");
        // Jitter about the middle of a refresh is never held.
        let mut pacer = Pacer::new(PERIOD);
        pacer.tick(start, PERIOD);
        for frame in 0..100u32 {
            let now = start + PERIOD * frame + millisecond * (7 + frame % 3);
            assert_eq!(pacer.wait(now), None, "frame {frame}");
            pacer.shown(now);
        }
    }

    #[test]
    fn a_period_of_nothing_is_ignored() {
        let start = Instant::now();
        let mut pacer = Pacer::new(PERIOD);
        pacer.tick(start, Duration::ZERO);
        pacer.shown(start);
        assert_eq!(pacer.wait(start), Some(start + PERIOD));
    }
}
