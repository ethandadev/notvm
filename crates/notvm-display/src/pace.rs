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

    /// The refresh a picture shown at `at` goes out in and how long one is, once the screen's refreshes are known.
    pub fn refresh_of(&self, at: Instant) -> Option<(i128, Duration)> {
        self.refresh.map(|refresh| (self.turn(refresh, at), self.period))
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

/// How long one report of [`Meter`]'s is about.
const REPORT: Duration = Duration::from_secs(5);

/// A screen that stood still this long was not late with its next picture.
const PAUSE: Duration = Duration::from_millis(250);

/// How pictures fell among the screen's refreshes, said every few seconds where `NOTVM_FRAME_TIMES` is set. It counts
/// what was handed to the window server, which puts it on the glass at a later refresh.
#[derive(Default)]
pub struct Meter {
    began: Option<Instant>,
    /// When the last picture was shown.
    last: Option<Instant>,
    /// Pictures one, two, and three or more refreshes after the one before, and in the same one. Gaps of [`PAUSE`] and
    /// more are not counted.
    after: [u32; 4],
    shown: u32,
    /// The guest's changes that no picture of their own was shown for.
    passed: u64,
    seen: Option<u64>,
    /// How long each picture waited after the change was first noticed, in microseconds.
    waited: Vec<u32>,
}

impl Meter {
    /// A picture was handed over at `now`, having been due since `due`, with the guest's count of `changes`. The
    /// report, when it is time for one.
    pub fn shown(&mut self, pacer: &Pacer, now: Instant, due: Instant, changes: Option<u64>) -> Option<String> {
        let began = *self.began.get_or_insert(now);
        self.shown += 1;
        if let (Some(before), Some(changes)) = (self.seen, changes) {
            self.passed += changes.saturating_sub(before + 1);
        }
        self.seen = changes;
        self.waited.push(now.saturating_duration_since(due).as_micros().min(u128::from(u32::MAX)) as u32);
        // Counted on the screen's own refreshes, so that jitter within one does not matter.
        let turn = pacer.refresh_of(now);
        if let Some(((turn, _), at)) = turn.zip(self.last) {
            if now.saturating_duration_since(at) < PAUSE {
                let before = pacer.refresh_of(at).map_or(turn, |(before, _)| before);
                self.after[match turn - before {
                    1 => 0,
                    2 => 1,
                    0 => 3,
                    _ => 2,
                }] += 1;
            }
        }
        self.last = Some(now);
        let period = turn.map(|(_, period)| period);
        let over = now.saturating_duration_since(began);
        (over >= REPORT).then(|| self.report(over, period))
    }

    fn report(&mut self, over: Duration, period: Option<Duration>) -> String {
        self.waited.sort_unstable();
        let at = |share: usize| self.waited.get((self.waited.len().saturating_sub(1)) * share / 100).copied();
        let ms = |us: Option<u32>| f64::from(us.unwrap_or(0)) / 1000.0;
        let [one, two, more, same] = self.after;
        let report = format!(
            "frames: {} in {:.1} s ({:.1}/s), refresh {:.2} ms; after the one before by 1 refresh {one}, 2 {two}, \
             3+ {more}, same {same}; guest changes passed over {}; waited ms p50 {:.2} p95 {:.2} max {:.2}",
            self.shown,
            over.as_secs_f64(),
            // The clock starts with the first picture, so the time holds one gap fewer than there are pictures.
            f64::from(self.shown.saturating_sub(1)) / over.as_secs_f64(),
            period.map_or(0.0, |p| p.as_secs_f64() * 1000.0),
            self.passed,
            ms(at(50)),
            ms(at(95)),
            ms(at(100)),
        );
        let (seen, last) = (self.seen, self.last);
        *self = Meter { seen, last, ..Meter::default() };
        report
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
    fn the_meter_counts_refreshes_between_pictures_and_the_changes_passed_over() {
        let start = Instant::now();
        let millisecond = Duration::from_millis(1);
        let mut pacer = Pacer::new(PERIOD);
        pacer.tick(start, PERIOD);
        let mut meter = Meter::default();
        // At 1 and 17 ms (one refresh apart), 49 (two), 97 (three) and 98 (the same one).
        for (at, changes) in [(1, 1), (17, 2), (49, 3), (97, 6), (98, 7)] {
            let now = start + millisecond * at;
            assert_eq!(meter.shown(&pacer, now, now - millisecond * 2, Some(changes)), None);
        }
        let now = start + REPORT + millisecond * 2;
        let report = meter.shown(&pacer, now, now, Some(8)).expect("time for a report");
        assert!(report.starts_with("frames: 6 in 5.0 s (1.0/s), refresh 16.00 ms"), "{report}");
        assert!(report.contains("by 1 refresh 1, 2 1, 3+ 1, same 1; guest changes passed over 2"), "{report}");
        assert!(report.ends_with("p50 2.00 p95 2.00 max 2.00"), "{report}");
    }

    #[test]
    fn the_meter_says_the_rate_of_the_pictures_it_was_given() {
        let start = Instant::now();
        let period = Duration::from_nanos(8_333_333);
        let mut pacer = Pacer::new(period);
        pacer.tick(start, period);
        let mut meter = Meter::default();
        // Two reports, one after the other: the second starts its own clock and count.
        let reports: Vec<String> = (0..1300u32)
            .filter_map(|picture| {
                let now = start + period * picture;
                meter.shown(&pacer, now, now, None)
            })
            .collect();
        assert_eq!(reports.len(), 2);
        for report in &reports {
            assert!(report.contains("(120.0/s)"), "{report}");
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
