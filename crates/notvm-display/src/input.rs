//! Turning window events into what a USB keyboard and mouse would report.
//!
//! The guest mouse is a relative one, like real hardware, so the host pointer has to be captured: click in the window
//! to capture it, press Control+Command to release it. Command+V pastes the host clipboard.
//!
//! Command is the guest's Super key, but its press is held back until another key or button needs it, so that
//! Command+V never reaches the guest (a lone Super press opens menus on many desktops).

use crate::text::{keystrokes, Stroke};
use std::collections::BTreeSet;
use winit::keyboard::KeyCode;

/// The virtual input devices. Keys are USB HID usage codes.
pub trait Input {
    fn key(&self, usage: u8, down: bool);
    /// Relative motion, button mask (bit 0 left, bit 1 right, bit 2 middle) and wheel steps (positive scrolls up).
    fn mouse(&self, dx: i8, dy: i8, buttons: u8, wheel: i8);
    /// Press and release these keys in order, without blocking the caller.
    fn type_keys(&self, strokes: Vec<Stroke>);
}

/// What the window has to do after a key press.
#[derive(Debug, PartialEq)]
pub enum Action {
    ReleaseMouse,
    Paste,
}

pub struct Translator<I> {
    sink: I,
    /// Keys down on the host, and the ones the guest has been told are down.
    held: BTreeSet<u8>,
    sent: BTreeSet<u8>,
    /// A Command key the guest has not been told about yet.
    pending_command: Option<u8>,
    buttons: u8,
    captured: bool,
    /// Motion and scrolling not yet worth a whole step.
    motion: (f64, f64),
    scroll: f64,
}

impl<I: Input> Translator<I> {
    pub fn new(sink: I) -> Translator<I> {
        Translator {
            sink,
            held: BTreeSet::new(),
            sent: BTreeSet::new(),
            pending_command: None,
            buttons: 0,
            captured: false,
            motion: (0.0, 0.0),
            scroll: 0.0,
        }
    }

    pub fn captured(&self) -> bool {
        self.captured
    }

    /// A key went down or up.
    pub fn key(&mut self, code: KeyCode, down: bool) -> Option<Action> {
        let usage = usage(code)?;
        if usage == CAPS_LOCK {
            // macOS reports the lock state (down = on, up = off), so each report is one press of the key.
            self.sink.key(usage, true);
            self.sink.key(usage, false);
            return None;
        }
        if !down {
            if !self.held.remove(&usage) {
                return None;
            }
            if self.pending_command == Some(usage) {
                self.flush_command(); // Command was tapped on its own
            }
            if self.sent.contains(&usage) {
                self.send(usage, false);
            }
            return None;
        }
        if !self.held.insert(usage) {
            return None; // auto-repeat, which the guest does itself
        }
        let held = |keys: [u8; 2]| keys.iter().any(|u| self.held.contains(u));
        if self.captured && held(CONTROL) && held(COMMAND) {
            self.release_all();
            return Some(Action::ReleaseMouse);
        }
        if usage == KEY_V && held(COMMAND) {
            self.pending_command = None;
            return Some(Action::Paste);
        }
        if COMMAND.contains(&usage) {
            self.pending_command = Some(usage);
        } else {
            self.flush_command();
            self.send(usage, true);
        }
        None
    }

    /// Type `text` in the guest. Returns how many characters could not be typed.
    pub fn paste(&mut self, text: &str) -> usize {
        // Nothing may stay down while typing, or the letters would act as shortcuts.
        for usage in std::mem::take(&mut self.sent) {
            self.sink.key(usage, false);
        }
        let (strokes, skipped) = keystrokes(text);
        self.sink.type_keys(strokes);
        skipped
    }

    fn send(&mut self, usage: u8, down: bool) {
        if down {
            self.sent.insert(usage);
        } else {
            self.sent.remove(&usage);
        }
        self.sink.key(usage, down);
    }

    fn flush_command(&mut self) {
        if let Some(usage) = self.pending_command.take() {
            self.send(usage, true);
        }
    }

    /// A mouse button (mask bit) went down or up. Returns true if this captured the mouse.
    pub fn button(&mut self, bit: u8, down: bool) -> bool {
        if !self.captured {
            self.captured = down;
            return down; // the capturing click is not passed on
        }
        let buttons = if down { self.buttons | bit } else { self.buttons & !bit };
        if buttons != self.buttons {
            self.flush_command(); // e.g. Super+drag
            self.buttons = buttons;
            self.sink.mouse(0, 0, buttons, 0);
        }
        false
    }

    pub fn motion(&mut self, dx: f64, dy: f64) {
        if !self.captured {
            return;
        }
        self.motion = (self.motion.0 + dx, self.motion.1 + dy);
        let (mut x, mut y) = (self.motion.0.trunc() as i32, self.motion.1.trunc() as i32);
        self.motion = (self.motion.0.fract(), self.motion.1.fract());
        while x != 0 || y != 0 {
            let (sx, sy) = (x.clamp(-127, 127), y.clamp(-127, 127));
            self.sink.mouse(sx as i8, sy as i8, self.buttons, 0);
            (x, y) = (x - sx, y - sy);
        }
    }

    pub fn scroll(&mut self, steps: f64) {
        if !self.captured {
            return;
        }
        self.scroll += steps;
        let whole = self.scroll.trunc().clamp(-127.0, 127.0);
        self.scroll -= whole;
        if whole != 0.0 {
            self.sink.mouse(0, 0, self.buttons, whole as i8);
        }
    }

    /// Let go of everything, so nothing stays pressed in the guest, and free the mouse.
    pub fn release_all(&mut self) {
        for usage in std::mem::take(&mut self.sent) {
            self.sink.key(usage, false);
        }
        self.held.clear();
        self.pending_command = None;
        if std::mem::take(&mut self.buttons) != 0 {
            self.sink.mouse(0, 0, 0, 0);
        }
        self.captured = false;
        self.motion = (0.0, 0.0);
        self.scroll = 0.0;
    }
}

const CAPS_LOCK: u8 = 57;
const KEY_V: u8 = 25;
const CONTROL: [u8; 2] = [0xe0, 0xe4];
const COMMAND: [u8; 2] = [0xe3, 0xe7];

/// USB HID usage code (keyboard page) of a physical key.
fn usage(code: KeyCode) -> Option<u8> {
    use KeyCode::*;
    // Runs of keys whose usage codes are consecutive, starting at the given code.
    const RUNS: &[(u8, &[KeyCode])] = &[
        (4, &[KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM]),
        (17, &[KeyN, KeyO, KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ]),
        (30, &[Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9, Digit0]),
        (40, &[Enter, Escape, Backspace, Tab, Space, Minus, Equal, BracketLeft, BracketRight, Backslash]),
        (51, &[Semicolon, Quote, Backquote, Comma, Period, Slash, CapsLock]),
        (58, &[F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12]),
        (70, &[PrintScreen, ScrollLock, Pause, Insert, Home, PageUp, Delete, End, PageDown]),
        (79, &[ArrowRight, ArrowLeft, ArrowDown, ArrowUp]),
        (83, &[NumLock, NumpadDivide, NumpadMultiply, NumpadSubtract, NumpadAdd, NumpadEnter]),
        (89, &[Numpad1, Numpad2, Numpad3, Numpad4, Numpad5, Numpad6, Numpad7, Numpad8, Numpad9, Numpad0]),
        (99, &[NumpadDecimal, IntlBackslash, ContextMenu]),
        (0xe0, &[ControlLeft, ShiftLeft, AltLeft, SuperLeft, ControlRight, ShiftRight, AltRight, SuperRight]),
    ];
    RUNS.iter().find_map(|(first, keys)| keys.iter().position(|k| *k == code).map(|i| first + i as u8))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Log(RefCell<Vec<String>>);

    impl Input for &Log {
        fn key(&self, usage: u8, down: bool) {
            self.0.borrow_mut().push(format!("key {usage} {down}"));
        }
        fn mouse(&self, dx: i8, dy: i8, buttons: u8, wheel: i8) {
            self.0.borrow_mut().push(format!("mouse {dx} {dy} {buttons} {wheel}"));
        }
        fn type_keys(&self, strokes: Vec<Stroke>) {
            self.0.borrow_mut().push(format!("type {}", strokes.len()));
        }
    }

    fn taken(log: &Log) -> Vec<String> {
        log.0.take()
    }

    #[test]
    fn maps_keys_to_hid_usages() {
        let expect = [(KeyCode::KeyA, 4), (KeyCode::KeyZ, 29), (KeyCode::Digit0, 39), (KeyCode::Enter, 40)];
        let more = [(KeyCode::Slash, 56), (KeyCode::F12, 69), (KeyCode::ArrowUp, 82), (KeyCode::SuperRight, 0xe7)];
        for (code, hid) in expect.into_iter().chain(more) {
            assert_eq!(usage(code), Some(hid), "{code:?}");
        }
        assert_eq!(usage(KeyCode::Fn), None);
    }

    #[test]
    fn ignores_repeats_and_taps_caps_lock() {
        let log = Log::default();
        let mut t = Translator::new(&log);
        t.key(KeyCode::KeyA, true);
        t.key(KeyCode::KeyA, true);
        t.key(KeyCode::KeyA, false);
        assert_eq!(taken(&log), ["key 4 true", "key 4 false"]);
        t.key(KeyCode::CapsLock, false);
        assert_eq!(taken(&log), ["key 57 true", "key 57 false"]);
    }

    #[test]
    fn mouse_works_only_while_captured() {
        let log = Log::default();
        let mut t = Translator::new(&log);
        t.motion(5.0, 5.0);
        assert!(t.button(1, true), "first click captures");
        t.button(1, false);
        assert_eq!(taken(&log), [""; 0]);

        t.motion(200.5, -1.0);
        t.motion(0.5, 0.0);
        t.button(1, true);
        t.scroll(0.6);
        t.scroll(0.6);
        assert_eq!(
            taken(&log),
            ["mouse 127 -1 0 0", "mouse 73 0 0 0", "mouse 1 0 0 0", "mouse 0 0 1 0", "mouse 0 0 1 1"]
        );
    }

    #[test]
    fn command_v_pastes_without_touching_the_guest_keys() {
        let log = Log::default();
        let mut t = Translator::new(&log);
        assert_eq!(t.key(KeyCode::SuperLeft, true), None);
        assert_eq!(t.key(KeyCode::KeyV, true), Some(Action::Paste));
        assert_eq!(t.paste("ls\n"), 0);
        t.key(KeyCode::KeyV, false);
        t.key(KeyCode::SuperLeft, false);
        assert_eq!(taken(&log), ["type 3"]);
    }

    #[test]
    fn command_is_still_the_super_key() {
        let log = Log::default();
        let mut t = Translator::new(&log);
        t.key(KeyCode::SuperLeft, true);
        t.key(KeyCode::SuperLeft, false);
        assert_eq!(taken(&log), ["key 227 true", "key 227 false"]);
        t.key(KeyCode::SuperLeft, true);
        t.key(KeyCode::KeyC, true);
        assert_eq!(taken(&log), ["key 227 true", "key 6 true"]);
    }

    #[test]
    fn control_command_releases_the_mouse_and_every_key() {
        let log = Log::default();
        let mut t = Translator::new(&log);
        t.button(1, true);
        t.button(2, true);
        t.key(KeyCode::ControlLeft, true);
        taken(&log);
        assert_eq!(t.key(KeyCode::SuperLeft, true), Some(Action::ReleaseMouse));
        assert!(!t.captured());
        assert_eq!(taken(&log), ["key 224 false", "mouse 0 0 0 0"]);
    }
}
