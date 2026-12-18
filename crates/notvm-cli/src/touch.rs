//! `notvm ctl <disk> touch`: fingers on the touchpad (`--pointer touchpad`), made up from a few gestures, so that a
//! machine can be tried without a trackpad in front of it. Each gesture is a list of frames, a moment apart, as a
//! trackpad reports them: where every finger is, and whether the pad is pressed down.
use notvm_devices::xhci::usb::{Contact, TOUCHPAD_HEIGHT, TOUCHPAD_WIDTH};

/// How long a frame lasts, as long as a trackpad's own.
pub const FRAME_MS: u64 = 10;
/// Steps to a millimetre, as the touchpad counts.
const MM: i32 = 20;
/// How long fingers rest before they move, so that the guest settles on how many they are.
const SETTLE: u64 = 20;
/// The farthest a gesture moves, in millimetres.
const MOST_MM: u32 = 90;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Way {
    Up,
    Down,
    Left,
    Right,
}

impl Way {
    fn parse(word: &str) -> Option<Way> {
        Some(match word {
            "up" => Way::Up,
            "down" => Way::Down,
            "left" => Way::Left,
            "right" => Way::Right,
            _ => return None,
        })
    }

    /// One step along it, on the pad (which counts down and right).
    fn step(self) -> (i32, i32) {
        match self {
            Way::Up => (0, -1),
            Way::Down => (0, 1),
            Way::Left => (-1, 0),
            Way::Right => (1, 0),
        }
    }
}

/// What the fingers do. Directions are the way the fingers move.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Touch {
    /// Two fingers side by side, moved this many millimetres: scrolls.
    Scroll(Way, u32),
    /// Two fingers moved apart (out) or together: pinches.
    Pinch { out: bool },
    /// Three or four fingers moved 50 millimetres: swipes.
    Swipe(Way, u8),
    /// Fingers touching for a moment, as a tap: clicks, if the guest is set to take taps.
    Tap(u8),
    /// Fingers touching, and the pad pressed down and let go.
    Click(u8),
    /// One finger moved this far in millimetres: moves the pointer.
    Move(i32, i32),
}

/// A moment of a gesture: the fingers, the button, and how long it lasts.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Frame {
    pub fingers: Vec<Contact>,
    pub button: bool,
    pub frames: u64,
}

impl Touch {
    /// `scroll up|down|left|right [mm]`, `pinch in|out`, `swipe <way> [fingers]`, `tap [fingers]`, `click [fingers]`
    /// or `move <dx> <dy>`.
    pub fn parse(words: &str) -> Option<Touch> {
        let words: Vec<&str> = words.split(' ').collect();
        let fingers = |word: Option<&&str>, least: u8, default: u8| match word {
            None => Some(default),
            Some(n) => n.parse::<u8>().ok().filter(|n| (least..=5).contains(n)),
        };
        Some(match words[..] {
            ["scroll", way] => Touch::Scroll(Way::parse(way)?, 40),
            ["scroll", way, mm] => {
                Touch::Scroll(Way::parse(way)?, mm.parse().ok().filter(|&mm| (1..=MOST_MM).contains(&mm))?)
            }
            ["pinch", way @ ("in" | "out")] => Touch::Pinch { out: way == "out" },
            ["swipe", way, ..] => Touch::Swipe(Way::parse(way)?, fingers(words.get(2), 3, 3)?),
            ["tap", ..] if words.len() <= 2 => Touch::Tap(fingers(words.get(1), 1, 1)?),
            ["click", ..] if words.len() <= 2 => Touch::Click(fingers(words.get(1), 1, 1)?),
            ["move", dx, dy] => {
                let part = |n: &str| n.parse::<i32>().ok().filter(|n| n.unsigned_abs() <= MOST_MM);
                Touch::Move(part(dx)?, part(dy)?)
            }
            _ => return None,
        })
    }

    /// The frames of the gesture, which begins and ends with the pad empty.
    pub fn frames(self) -> Vec<Frame> {
        // Where the fingers start: about the middle of the pad.
        let (cx, cy) = (i32::from(TOUCHPAD_WIDTH) / 2, i32::from(TOUCHPAD_HEIGHT) / 2);
        let contact = |id: usize, x: i32, y: i32| Contact {
            id: id as u8,
            x: x.clamp(0, i32::from(TOUCHPAD_WIDTH)) as u16,
            y: y.clamp(0, i32::from(TOUCHPAD_HEIGHT)) as u16,
        };
        let frame = |fingers: Vec<Contact>, button: bool, frames: u64| Frame { fingers, button, frames };
        // `n` fingers `apart` millimetres from each other across the way they will go, moved by `by(step)` each.
        let spread = |n: usize, apart: i32, across: (i32, i32), offset: (i32, i32)| -> Vec<(i32, i32)> {
            (0..n)
                .map(|i| {
                    let side = (2 * i as i32 - (n as i32 - 1)) * apart * MM / 2;
                    (cx + side * across.0 + offset.0, cy + side * across.1 + offset.1)
                })
                .collect()
        };
        let place = |at: &[(i32, i32)], by: &dyn Fn(usize) -> (i32, i32)| -> Vec<Contact> {
            at.iter().enumerate().map(|(i, &(x, y))| contact(i, x + by(i).0, y + by(i).1)).collect()
        };
        let mut out = Vec::new();
        // Fingers go down, rest, do something, rest, and go up.
        let mut go = |at: Vec<(i32, i32)>, steps: i32, by: &dyn Fn(usize, i32) -> (i32, i32), button_for: u64| {
            // They land one after another, as fingers do.
            for n in 1..at.len() {
                out.push(frame(place(&at[..n], &|_| (0, 0)), false, 1));
            }
            out.push(frame(place(&at, &|_| (0, 0)), false, SETTLE));
            for step in 1..=steps {
                out.push(frame(place(&at, &|i| by(i, step)), false, 1));
            }
            let end = place(&at, &|i| by(i, steps));
            if button_for > 0 {
                out.push(frame(end.clone(), true, button_for));
            }
            out.push(frame(end, false, SETTLE / 2));
            out.push(frame(Vec::new(), false, SETTLE));
        };
        match self {
            Touch::Scroll(way, mm) => {
                let (sx, sy) = way.step();
                // Side by side across the way they go, 20 millimetres apart.
                let at = spread(2, 20, (sy.abs(), sx.abs()), (0, 0));
                go(at, mm as i32, &|_, step| (sx * step * MM, sy * step * MM), 0);
            }
            Touch::Pinch { out: apart } => {
                let sign = if apart { 1 } else { -1 };
                let (from, steps) = if apart { (20, 40) } else { (60, 40) };
                let at = spread(2, from, (1, 0), (0, 0));
                go(at, steps, &|i, step| ((if i == 0 { -1 } else { 1 }) * sign * step * MM / 2, 0), 0);
            }
            Touch::Swipe(way, n) => {
                let (sx, sy) = way.step();
                let at = spread(usize::from(n), 15, (sy.abs(), sx.abs()), (0, 0));
                go(at, 50, &|_, step| (sx * step * MM, sy * step * MM), 0);
            }
            Touch::Tap(n) => {
                let at = spread(usize::from(n), 15, (1, 0), (0, 0));
                out.push(frame(place(&at, &|_| (0, 0)), false, 4));
                out.push(frame(Vec::new(), false, SETTLE));
            }
            Touch::Click(n) => {
                let at = spread(usize::from(n), 15, (1, 0), (0, 0));
                go(at, 0, &|_, _| (0, 0), 8);
            }
            Touch::Move(dx, dy) => {
                let steps = dx.abs().max(dy.abs()).max(1);
                go(
                    vec![(cx - dx * MM / 2, cy - dy * MM / 2)],
                    steps,
                    &|_, step| (dx * MM * step / steps, dy * MM * step / steps),
                    0,
                );
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gestures_are_told_by_their_words() {
        assert_eq!(Touch::parse("scroll down"), Some(Touch::Scroll(Way::Down, 40)));
        assert_eq!(Touch::parse("scroll left 25"), Some(Touch::Scroll(Way::Left, 25)));
        assert_eq!(Touch::parse("scroll left 0"), None);
        assert_eq!(Touch::parse("pinch out"), Some(Touch::Pinch { out: true }));
        assert_eq!(Touch::parse("swipe up"), Some(Touch::Swipe(Way::Up, 3)));
        assert_eq!(Touch::parse("swipe up 4"), Some(Touch::Swipe(Way::Up, 4)));
        assert_eq!(Touch::parse("swipe up 2"), None);
        assert_eq!(Touch::parse("tap"), Some(Touch::Tap(1)));
        assert_eq!(Touch::parse("tap 2"), Some(Touch::Tap(2)));
        assert_eq!(Touch::parse("tap 6"), None);
        assert_eq!(Touch::parse("click 2"), Some(Touch::Click(2)));
        assert_eq!(Touch::parse("move -10 5"), Some(Touch::Move(-10, 5)));
        assert_eq!(Touch::parse("move 500 5"), None);
        assert_eq!(Touch::parse("wiggle"), None);
        assert_eq!(Touch::parse(""), None);
    }

    #[test]
    fn every_gesture_starts_and_ends_with_nothing_touching_and_stays_on_the_pad() {
        let all = [
            Touch::Scroll(Way::Up, 90),
            Touch::Scroll(Way::Right, 40),
            Touch::Pinch { out: true },
            Touch::Pinch { out: false },
            Touch::Swipe(Way::Left, 3),
            Touch::Swipe(Way::Down, 4),
            Touch::Tap(1),
            Touch::Tap(3),
            Touch::Click(2),
            Touch::Move(-30, 20),
        ];
        for touch in all {
            let frames = touch.frames();
            assert!(frames.last().unwrap().fingers.is_empty(), "{touch:?}");
            assert!(frames.iter().all(|f| f.fingers.len() <= 5), "{touch:?}");
            for f in &frames {
                for c in &f.fingers {
                    assert!(c.x <= TOUCHPAD_WIDTH && c.y <= TOUCHPAD_HEIGHT && c.id < 5, "{touch:?}");
                }
            }
        }
    }

    #[test]
    fn a_scroll_moves_two_fingers_the_same_way_and_a_pinch_moves_them_apart() {
        let frames = Touch::Scroll(Way::Down, 40).frames();
        let (first, last) = (&frames[1].fingers, &frames[frames.len() - 3].fingers);
        assert_eq!(first.len(), 2);
        assert!(last.iter().zip(first).all(|(l, f)| l.y == f.y + 40 * 20 && l.x == f.x));
        let frames = Touch::Pinch { out: true }.frames();
        let gap = |f: &Frame| f.fingers[1].x - f.fingers[0].x;
        assert!(gap(&frames[frames.len() - 3]) > gap(&frames[1]) * 2);
        let frames = Touch::Pinch { out: false }.frames();
        assert!(gap(&frames[frames.len() - 3]) < gap(&frames[1]) / 2);
    }

    #[test]
    fn a_click_presses_the_pad_while_the_fingers_are_on_it() {
        let frames = Touch::Click(2).frames();
        let pressed: Vec<_> = frames.iter().filter(|f| f.button).collect();
        assert_eq!(pressed.len(), 1);
        assert_eq!(pressed[0].fingers.len(), 2);
    }
}
