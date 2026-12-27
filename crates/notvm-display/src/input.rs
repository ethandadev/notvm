//! Turning window events into what a USB keyboard and mouse would report.
//!
//! With a tablet as its pointer, the guest's pointer follows the Mac's. With a mouse, which only reports movement,
//! the host pointer has to be captured: click in the window to capture it, press Control+Command to release it.
//! Command+V pastes the host clipboard, Control+Command+F toggles full screen, Control+Command+C copies a picture of
//! the screen and Control+Command+Delete sends Control+Alt+Delete.
//!
//! A tablet's guest that hides its pointer, as a game does, can also be given the Mac's: see [`crate::grab`].
//!
//! Pinching the trackpad is Control and the wheel, which zooms in browsers, editors and viewers on any system.
//!
//! Command's press is held back until another key, button or the wheel needs it, so that Command+V never reaches the
//! guest (a lone Super press opens menus on many desktops). What Command is in the guest is a [`CommandKey`].

//!
//! In immersive mode the whole keyboard is the guest's: none of the above, only the [`Shortcuts`].

use crate::grab::{Grab, Pointer};
use crate::shortcuts::{modifier, Shortcuts, LIVE};
use crate::text::{Stroke, Typing};
use crate::view::Zoom;
use std::collections::BTreeSet;
use std::time::Instant;
use winit::event::TouchPhase;
use winit::keyboard::KeyCode;

/// The virtual input devices. Keys are USB HID usage codes.
pub trait Input {
    /// The window came to the front, or went behind another.
    fn focus(&self, _focused: bool) {}
    fn key(&self, usage: u8, down: bool);
    /// Whether the guest has keys for volume, brightness and the microphone ([`notvm_core::media`], which go to
    /// [`Input::key`] like any other).
    fn media_keys(&self) -> bool {
        false
    }
    /// Relative motion, button mask (bit 0 left, bit 1 right, bit 2 middle) and how far the wheel has turned, in
    /// parts of a [`NOTCH`] (positive scrolls up).
    fn mouse(&self, dx: i8, dy: i8, buttons: u8, wheel: i16);
    /// Whether the pointer is told where it is ([`Input::pointer`]) rather than how far it moved.
    fn absolute(&self) -> bool {
        false
    }
    /// The pointer's place (0 to [`POINTER_MAX`] across and down the screen), buttons, wheel and sideways wheel.
    fn pointer(&self, _x: u16, _y: u16, _buttons: u8, _wheel: i16, _pan: i16) {}
    /// Whether the pointer is a touchpad, which is given the fingers on the Mac's trackpad ([`Input::touch`]) and moves
    /// by what they do, and not by the Mac's pointer or its scrolling.
    fn touchpad(&self) -> bool {
        false
    }
    /// The fingers on the touchpad, and whether its button is down. Each is told a place on a pad of
    /// [`TOUCH_WIDTH`] by [`TOUCH_HEIGHT`].
    fn touch(&self, _fingers: &[Finger], _button: bool) {}
    /// Relative motion of a second, plain mouse beside an absolute pointer, which the guest sees as the pointer being
    /// pushed against an edge of its screen. Nothing happens if the machine has none.
    fn push(&self, _dx: i8, _dy: i8) {}
    /// Whether there is such a mouse.
    fn has_beside(&self) -> bool {
        false
    }
    /// Like [`Input::mouse`], but of that second mouse, which stands in for the absolute pointer while the Mac's is
    /// held ([`crate::grab`]).
    fn beside(&self, _dx: i8, _dy: i8, _buttons: u8, _wheel: i16) {}
    /// The layout the guest reads the keyboard by, and what else it can be typed at with, for typing text on it.
    fn typing(&self) -> Typing {
        Typing::default()
    }
    /// Like [`Input::key`], but after the text and keys given with [`Input::type_keys`] and this before it, which
    /// that may still be typing. Without such a queue, the same.
    fn key_in_order(&self, usage: u8, down: bool) {
        self.key(usage, down);
    }
    /// Press and release these keys in order, without blocking the caller.
    fn type_keys(&self, strokes: Vec<Stroke>);
}

/// The far edge of the screen, as an absolute pointer counts.
pub const POINTER_MAX: u16 = 0x7fff;

/// The size of the touchpad the guest is given, as its places count: 160 by 100 millimetres, 20 steps to each.
pub const TOUCH_WIDTH: u16 = 3200;
pub const TOUCH_HEIGHT: u16 = 2000;
/// At most this many fingers are followed.
pub const MOST_FINGERS: usize = 5;

/// A finger on the guest's touchpad: which of the five it is, and where.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Finger {
    pub id: u8,
    pub x: u16,
    pub y: u16,
}

/// A finger on the Mac's trackpad: which it is (the system's name for it, which holds as long as the finger stays
/// down), and where, from 0 to 1 across and from the top down.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Touch {
    pub key: u64,
    pub x: f64,
    pub y: f64,
}

/// The parts a notch of the wheel is counted in, so that a trackpad's small movements are not lost.
pub const NOTCH: f64 = 120.0;
/// The most one event scrolls, in notches.
const MOST_SCROLL: f64 = 127.0;
/// How many notches of zoom a pinch that doubles the size on the Mac is worth.
const PINCH_NOTCHES: f64 = 8.0;

/// How near an edge of the picture, in pixels, the pointer counts as on it.
const EDGE: f64 = 2.0;

/// Where on the picture a place in the window is: the picture is scaled to fit and centred, so there may be bars
/// beside it, and a place on a bar counts as the nearest edge.
pub fn guest_position(window: (f64, f64), picture: (f64, f64), at: (f64, f64)) -> (u16, u16) {
    let ((x, y), scale) = on_picture(window, picture, at);
    (along(x * scale, picture.0 * scale), along(y * scale, picture.1 * scale))
}

/// The same place in the picture's pixels, outside them if it is on a bar or outside the window, and how many times
/// their size the picture is shown.
pub fn on_picture(window: (f64, f64), picture: (f64, f64), at: (f64, f64)) -> ((f64, f64), f64) {
    let scale = (window.0 / picture.0).min(window.1 / picture.1);
    let within = |window: f64, picture: f64, at: f64| (at - (window - picture * scale) / 2.0) / scale;
    ((within(window.0, picture.0, at.0), within(window.1, picture.1, at.1)), scale)
}

/// The tablet's place for a point `at` along something shown `shown` long.
pub fn along(at: f64, shown: f64) -> u16 {
    // The first pixel is 0 and the last is the far edge, and the pointer within a pixel or two of either (a Retina
    // pixel is half a point) is on it.
    let last = (shown - 1.0).max(1.0);
    if at <= EDGE {
        return 0;
    }
    if at >= last - EDGE {
        return POINTER_MAX;
    }
    ((at / last).clamp(0.0, 1.0) * f64::from(POINTER_MAX)).round() as u16
}

/// The part of a motion that pushes outward against the edge of the screen the pointer is on, if any.
fn edge_push((x, y): (u16, u16), (dx, dy): (f64, f64)) -> (f64, f64) {
    let push = |at: u16, d: f64| if (at == 0 && d < 0.0) || (at == POINTER_MAX && d > 0.0) { d } else { 0.0 };
    (push(x, dx), push(y, dy))
}

/// What the Command keys are to the guest. Whichever it is, the Mac's own shortcuts keep their Mac keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CommandKey {
    /// The Windows or Super key.
    #[default]
    Super,
    /// Control, and Control is Super: Command+C copies as on the Mac.
    Control,
    /// Alt, and Option is Super, as the keys beside a PC's space bar are. The right Command key is AltGr.
    Alt,
    /// Control with another key, a button or the wheel, and Super pressed and let go by itself. Control is Super.
    Auto,
}

impl CommandKey {
    pub const ALL: [CommandKey; 4] = [CommandKey::Super, CommandKey::Control, CommandKey::Alt, CommandKey::Auto];

    /// `super`, `control`, `alt` or `auto`.
    pub fn word(self) -> &'static str {
        match self {
            CommandKey::Super => "super",
            CommandKey::Control => "control",
            CommandKey::Alt => "alt",
            CommandKey::Auto => "auto",
        }
    }

    pub fn parse(text: &str) -> Option<CommandKey> {
        CommandKey::ALL.into_iter().find(|way| way.word() == text)
    }

    /// The key the guest is told of for this one of the Mac's.
    fn guest(self, usage: u8) -> u8 {
        let other = match self {
            CommandKey::Super => return usage,
            CommandKey::Control | CommandKey::Auto => CONTROL,
            CommandKey::Alt => ALTS,
        };
        for (command, other) in COMMAND.into_iter().zip(other) {
            if usage == command {
                return other;
            }
            if usage == other {
                return command;
            }
        }
        usage
    }
}

/// What the window has to do after a key press.
#[derive(Debug, PartialEq)]
pub enum Action {
    ReleaseMouse,
    Paste,
    FullScreen,
    CopyScreen,
    /// Show the picture fitted to the window, at 100% or at 200%.
    Zoom(Zoom),
    /// Enter immersive mode, or leave it.
    Immersive,
    Pause,
    ShutDown,
    /// Hold the picture still, so that things can be taken from it.
    Live,
}

/// A pinch under way.
#[derive(Default)]
struct Pinch {
    /// Zooming not yet worth a notch.
    left: f64,
    /// Control is held down for it.
    control: bool,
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
    /// Motion not yet worth a whole step, and scrolling not yet worth a part of a notch.
    motion: (f64, f64),
    scroll: (f64, f64),
    pinch: Option<Pinch>,
    /// The fingers on the Mac's trackpad that the guest's touchpad has been given, by the Mac's name for each, and
    /// whether the guest has been told of any.
    fingers: Vec<(u64, Finger)>,
    /// Where an absolute pointer is.
    position: (u16, u16),
    /// Whether the Mac's pointer is held although the guest has a tablet.
    grab: Grab,
    shortcuts: Shortcuts,
    immersive: bool,
    command_key: CommandKey,
    /// The key that was pressed with nothing else down, while nothing else has happened: letting it go is a tap.
    lone: Option<u8>,
    /// A key that types a character on the Mac types that character in the guest, whatever the two layouts.
    by_character: bool,
    /// Shift and Alt keys down on the host that the guest is not told of, as their effect is in the characters.
    withheld: BTreeSet<u8>,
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
            scroll: (0.0, 0.0),
            pinch: None,
            fingers: Vec::new(),
            position: (0, 0),
            grab: Grab::default(),
            shortcuts: Shortcuts::default(),
            immersive: false,
            command_key: CommandKey::Super,
            lone: None,
            by_character: false,
            withheld: BTreeSet::new(),
        }
    }

    /// Send what a key types on the Mac as the keys that type it on the guest's layout, rather than the key's place
    /// (the keys that type nothing, and the characters the guest cannot type, still go by place). The shortcuts of
    /// Control and Command stay by place.
    pub fn set_by_character(&mut self, on: bool) {
        self.release_all();
        self.by_character = on;
    }

    pub fn set_shortcuts(&mut self, shortcuts: Shortcuts) {
        self.shortcuts = shortcuts;
    }

    /// Change what Command is to the guest. No key stays pressed across; the mouse stays as it is.
    pub fn set_command_key(&mut self, way: CommandKey) {
        self.let_go();
        self.held.clear();
        self.withheld.clear();
        self.command_key = way;
    }

    /// Tell the guest about a key of the Mac's, as the guest is to see it.
    fn tell(&mut self, usage: u8, down: bool) {
        self.put(self.command_key.guest(usage), down);
    }

    /// Tell the guest about a key of its own.
    fn put(&self, usage: u8, down: bool) {
        if self.by_character {
            self.sink.key_in_order(usage, down);
        } else {
            self.sink.key(usage, down);
        }
    }

    /// Whether the guest has been told that one of these keys of its own is down.
    fn guest_holds(&self, keys: [u8; 2]) -> bool {
        self.sent.iter().any(|&u| keys.contains(&self.command_key.guest(u)))
    }

    /// Let the guest have every key up. Super is not left to be let go of by itself, which would open a menu.
    fn lift(&mut self) {
        // A tap of a Control that is not down is enough to stop that.
        if self.guest_holds(COMMAND) {
            let down: Vec<u8> = self.sent.iter().map(|&u| self.command_key.guest(u)).collect();
            if let Some(spare) = CONTROL.into_iter().find(|key| !down.contains(key)) {
                self.put(spare, true);
                self.put(spare, false);
            }
        }
        for usage in std::mem::take(&mut self.sent) {
            self.tell(usage, false);
        }
    }

    pub fn media_keys(&self) -> bool {
        self.sink.media_keys()
    }

    /// One of the Mac's keys for volume, brightness or the microphone went down or up, as the usage of
    /// [`notvm_core::media`]. They are not keys of the keyboard: no shortcut is made of them.
    pub fn media(&mut self, usage: u8, down: bool) {
        if down {
            // Command held with it is not to reach the guest as a tap on its own.
            self.flush_command();
            self.send(usage, true);
        } else if self.sent.contains(&usage) {
            self.send(usage, false);
        }
    }

    /// Give the guest the whole keyboard and hold the mouse, or stop doing so. Nothing stays pressed across.
    pub fn set_immersive(&mut self, on: bool) {
        self.release_all();
        self.immersive = on;
        self.captured = on && !self.sink.absolute();
    }

    pub fn captured(&self) -> bool {
        self.captured
    }

    pub fn absolute(&self) -> bool {
        self.sink.absolute()
    }

    /// Whether the Mac's pointer is to be held for a tablet's guest that looks around by the mouse.
    pub fn grabbed(&self) -> bool {
        self.grab.held()
    }

    /// Whether the user has the mouse back from a game that would have it again on a click.
    pub fn given_back(&self) -> bool {
        self.grab.given_back()
    }

    /// What the guest now shows of a pointer. True if that lets go of the mouse.
    pub fn guest_pointer(&mut self, pointer: Pointer, now: Instant) -> bool {
        let lets_go = self.grab.held() && pointer != Pointer::Hidden;
        if lets_go {
            self.lift_beside();
        }
        self.grab.guest(pointer, now);
        lets_go
    }

    /// The Mac's pointer moved this far over the picture, in the window's pixels. True if the mouse is now held.
    pub fn hover(&mut self, distance: f64, now: Instant) -> bool {
        // Not with a button down: the guest would be left with it pressed on the tablet.
        let can = self.sink.absolute() && self.sink.has_beside() && self.buttons == 0;
        let taken = can && self.grab.moved(distance, now);
        if taken {
            (self.motion, self.scroll) = ((0.0, 0.0), (0.0, 0.0));
        }
        taken
    }

    /// Let the buttons of the mouse beside the tablet come up, before it stops standing in for it.
    fn lift_beside(&mut self) {
        if std::mem::take(&mut self.buttons) != 0 {
            self.sink.beside(0, 0, 0, 0);
        }
        self.motion = (0.0, 0.0);
    }

    /// Whether the pointer is a touchpad.
    pub fn touchpad(&self) -> bool {
        self.sink.touchpad()
    }

    /// A key went down or up. `typed` is what the Mac's layout has on it: the shortcuts go by the letters printed on
    /// the keys, while the guest is sent the key's place.
    #[cfg(test)]
    pub fn key(&mut self, code: KeyCode, typed: Option<char>, down: bool) -> Option<Action> {
        self.key_typing(code, typed, None, false, down)
    }

    /// [`Translator::key`], told also the text the Mac made of the key press (with Shift and Option, and the accent
    /// of a dead key before it, taken into account) and whether it is the keyboard repeating a key held down.
    pub fn key_typing(
        &mut self,
        code: KeyCode,
        typed: Option<char>,
        text: Option<&str>,
        repeat: bool,
        down: bool,
    ) -> Option<Action> {
        let usage = usage(code)?;
        let letter = lettered(usage, typed);
        if usage == CAPS_LOCK && self.by_character {
            return None; // the Mac's Caps Lock is in the text it types already
        }
        if usage == CAPS_LOCK {
            self.lone = None;
            // macOS reports the lock state (down = on, up = off), so each report is one press of the key.
            self.tell(usage, true);
            self.tell(usage, false);
            return None;
        }
        if !down {
            self.up(usage);
            return None;
        }
        // The Mac still repeating a key that ended something here, as Escape does a frozen picture: no press of it.
        if repeat && !self.held.contains(&usage) {
            return None;
        }
        let fresh = self.held.insert(usage);
        // A key that is typed, not held down in the guest, is not repeated by the guest either.
        if !(fresh || repeat && self.by_character && text.is_some()) {
            return None; // auto-repeat, which the guest does itself
        }
        if fresh {
            self.lone = (self.held.len() == 1 && self.buttons == 0).then_some(usage);
        }
        // A key is not to be read as Control and that key because fingers rest on the trackpad.
        self.end_pinch();
        let modifiers = self.held.iter().fold(0, |all, &u| all | modifier(u));
        let Shortcuts { immersive, pause, shut_down } = self.shortcuts;
        let ours = [(immersive, Action::Immersive), (pause, Action::Pause), (shut_down, Action::ShutDown)];
        let pressed = ours
            .into_iter()
            .chain([(LIVE, Action::Live)])
            .find(|(chord, _)| chord.key == letter && chord.modifiers == modifiers);
        if let Some((_, action)) = pressed {
            // The guest must not see the shortcut: let go of what it was told is down.
            self.let_go();
            return Some(action);
        }
        let held = |keys: [u8; 2]| keys.iter().any(|u| self.held.contains(u));
        let (control, command) = (held(CONTROL), held(COMMAND));
        if self.by_character && !control && !command {
            if let Some(text) = text {
                if self.type_text(text) {
                    return None;
                }
            }
            if !fresh {
                return None;
            }
            if SHIFT.contains(&usage) || ALTS.contains(&usage) {
                self.withheld.insert(usage);
                return None;
            }
        }
        // Also in immersive mode, where the keys are otherwise all the guest's.
        if self.grab.held() && control && command {
            self.let_go();
            self.lift_beside();
            self.grab.give_back(Instant::now());
            return Some(Action::ReleaseMouse);
        }
        if self.immersive {
            self.press(usage);
            return None;
        }
        if self.captured && control && command {
            self.release_all();
            return Some(Action::ReleaseMouse);
        }
        if control && command {
            let action = match letter {
                KEY_F => Some(Action::FullScreen),
                KEY_C => Some(Action::CopyScreen),
                KEY_0 => Some(Action::Zoom(Zoom::Fit)),
                KEY_1 => Some(Action::Zoom(Zoom::Actual)),
                KEY_2 => Some(Action::Zoom(Zoom::Double)),
                KEY_BACKSPACE => None,
                _ => None,
            };
            if action.is_some() || usage == KEY_BACKSPACE {
                self.let_go();
            }
            if usage == KEY_BACKSPACE {
                for down in [true, false] {
                    for key in [CONTROL[0], ALT, DELETE] {
                        self.sink.key(key, down); // made here, so never swapped
                    }
                }
            }
            if action.is_some() || usage == KEY_BACKSPACE {
                return action;
            }
        }
        if letter == KEY_V && command {
            // Command is still held: it is the guest's again if another key needs it before it comes up.
            self.let_go();
            self.pending_command = COMMAND.into_iter().find(|u| self.held.contains(u));
            return Some(Action::Paste);
        }
        self.press(usage);
        None
    }

    /// A key the guest is to have went down.
    fn press(&mut self, usage: u8) {
        if !COMMAND.contains(&usage) {
            self.flush_command();
            self.send(usage, true);
            return;
        }
        if let Some(other) = self.pending_command.replace(usage) {
            self.send(other, true);
        }
        // Not pressed by itself, so it cannot be the tap that is Super: it is Control at once, as a drag may need.
        if self.command_key == CommandKey::Auto && self.lone != Some(usage) {
            self.flush_command();
        }
    }

    /// A key came up.
    fn up(&mut self, usage: u8) {
        if !self.held.remove(&usage) {
            return;
        }
        let tapped = self.lone.take() == Some(usage);
        if self.pending_command == Some(usage) {
            self.pending_command = None;
            // Command was tapped on its own. Otherwise the guest never needed it, and is not told.
            if tapped && self.command_key == CommandKey::Auto {
                // Super, which is this key of the guest's own, not what the key is with others.
                self.put(usage, true);
                self.put(usage, false);
            } else if tapped {
                self.send(usage, true);
            }
        }
        if self.withheld.remove(&usage) {
            // Option is Super then, and its tap types nothing on the Mac.
            if tapped && self.command_key == CommandKey::Alt && ALTS.contains(&usage) {
                self.tell(usage, true);
                self.tell(usage, false);
            }
        } else if self.sent.contains(&usage) {
            self.send(usage, false);
        }
    }

    /// Let go of the modifiers held here that the Mac no longer has down, by the flags of `+[NSEvent modifierFlags]`:
    /// the release of one pressed in another window is not told to anyone. Says whether any is still held.
    pub fn release_modifiers(&mut self, flags: usize) -> bool {
        let gone: Vec<u8> =
            self.held.iter().copied().filter(|&u| mac_flag(u).is_some_and(|flag| flags & flag == 0)).collect();
        self.lone = None; // let go of out of sight: not a tap
        for usage in gone {
            self.up(usage);
        }
        self.held.iter().any(|&u| mac_flag(u).is_some())
    }

    /// Type `text` in the guest as what a key made of its press, if that is characters and the guest's layout can type
    /// all of them. False, and nothing typed, if not.
    fn type_text(&mut self, text: &str) -> bool {
        if text.is_empty() || text.chars().any(char::is_control) {
            return false;
        }
        let (strokes, skipped) = self.sink.typing().keystrokes(text);
        if skipped > 0 {
            return false;
        }
        // What was told to the guest is let go first, as it is for a paste, so that the letters are not shortcuts.
        self.end_pinch();
        for usage in std::mem::take(&mut self.sent) {
            self.tell(usage, false);
        }
        self.sink.type_keys(strokes);
        true
    }

    /// Type `text` in the guest. Returns how many characters could not be typed.
    pub fn paste(&mut self, text: &str) -> usize {
        // Nothing may stay down while typing, or the letters would act as shortcuts.
        self.end_pinch();
        for usage in std::mem::take(&mut self.sent) {
            self.tell(usage, false);
        }
        let (strokes, skipped) = self.sink.typing().keystrokes(text);
        self.sink.type_keys(strokes);
        skipped
    }

    /// Tell the guest that no key is down.
    fn let_go(&mut self) {
        self.pending_command = None;
        self.lone = None;
        self.end_pinch();
        self.lift();
    }

    fn send(&mut self, usage: u8, down: bool) {
        if down {
            self.sent.insert(usage);
        } else {
            self.sent.remove(&usage);
        }
        self.tell(usage, down);
    }

    fn flush_command(&mut self) {
        if let Some(usage) = self.pending_command.take() {
            self.send(usage, true);
        }
        for usage in std::mem::take(&mut self.withheld) {
            self.send(usage, true);
        }
    }

    /// A mouse button (mask bit) went down or up. Returns true if this captured the mouse.
    pub fn button(&mut self, bit: u8, down: bool) -> bool {
        if down {
            self.lone = None; // also for the click that only captures the mouse
        }
        if self.sink.absolute() {
            if down {
                self.grab.click(Instant::now());
            }
            let buttons = if down { self.buttons | bit } else { self.buttons & !bit };
            if buttons != self.buttons {
                self.flush_command();
                self.buttons = buttons;
                self.point(self.position, 0, 0);
            }
            return false;
        }
        if !self.captured {
            self.captured = down;
            return down; // the capturing click is not passed on
        }
        let buttons = if down { self.buttons | bit } else { self.buttons & !bit };
        if buttons != self.buttons {
            self.flush_command(); // e.g. Super+drag
            self.buttons = buttons;
            if self.sink.touchpad() {
                // The pad is pressed whichever button the Mac made of it: the guest tells the click's kind by where
                // the fingers are, as it does for a laptop's.
                self.sink.touch(&self.told(), buttons != 0);
            } else {
                self.sink.mouse(0, 0, buttons, 0);
            }
        }
        false
    }

    pub fn motion(&mut self, dx: f64, dy: f64) {
        // The Mac's pointer is held where it is: the guest's moves by what the fingers do.
        if self.sink.touchpad() {
            return;
        }
        if self.grab.held() {
            self.send_motion(dx, dy, false);
            return;
        }
        if self.sink.absolute() {
            // The guest's pointer is where the Mac's is, and an edge of the screen stops it there. The Mac's pointer
            // goes on pushing, which the guest learns of from a second mouse, as many desktops need for their screen
            // edges and corners.
            if self.immersive {
                let (dx, dy) = edge_push(self.position, (dx, dy));
                self.send_motion(dx, dy, true);
            }
            return;
        }
        if self.captured {
            self.send_motion(dx, dy, false);
        }
    }

    /// Tell the guest of motion, in steps of whole units, through the mouse or the one beside the tablet.
    fn send_motion(&mut self, dx: f64, dy: f64, beside_tablet: bool) {
        // What was left over of a motion that has stopped is of no use to the next one.
        let keep = |left: f64, d: f64| if beside_tablet && d == 0.0 { 0.0 } else { left + d };
        self.motion = (keep(self.motion.0, dx), keep(self.motion.1, dy));
        let (mut x, mut y) = (self.motion.0.trunc() as i32, self.motion.1.trunc() as i32);
        self.motion = (self.motion.0.fract(), self.motion.1.fract());
        while x != 0 || y != 0 {
            let (sx, sy) = (x.clamp(-127, 127) as i8, y.clamp(-127, 127) as i8);
            if beside_tablet {
                self.sink.push(sx, sy);
            } else if self.grab.held() {
                self.sink.beside(sx, sy, self.buttons, 0);
            } else {
                self.sink.mouse(sx, sy, self.buttons, 0);
            }
            (x, y) = (x - i32::from(sx), y - i32::from(sy));
        }
    }

    /// The Mac's pointer is now over this place of the guest's screen.
    pub fn moved(&mut self, position: (u16, u16)) {
        if self.sink.absolute() && !self.grab.held() && position != self.position {
            self.position = position;
            self.point(position, 0, 0);
        }
    }

    fn point(&self, (x, y): (u16, u16), wheel: i16, pan: i16) {
        if self.grab.held() {
            // A place would move nothing, and a mouse has no wheel sideways.
            self.sink.beside(0, 0, self.buttons, wheel);
        } else {
            self.sink.pointer(x, y, self.buttons, wheel, pan);
        }
    }

    /// Scrolling, in notches of a wheel, fractions and all: positive `steps` scrolls up, positive `sideways` to the
    /// right.
    pub fn scroll(&mut self, sideways: f64, steps: f64) {
        // The guest has the fingers themselves, and scrolls as it does for a laptop's touchpad.
        if self.sink.touchpad() {
            return;
        }
        let absolute = self.sink.absolute();
        if !self.captured && !absolute {
            return;
        }
        self.scroll = (self.scroll.0 + sideways * NOTCH, self.scroll.1 + steps * NOTCH);
        let take = |left: &mut f64| {
            let whole = left.trunc().clamp(-MOST_SCROLL * NOTCH, MOST_SCROLL * NOTCH);
            *left = left.fract();
            whole as i16
        };
        let (pan, wheel) = (take(&mut self.scroll.0), take(&mut self.scroll.1));
        if (pan, wheel) != (0, 0) {
            self.lone = None;
            self.flush_command(); // e.g. Command+wheel
        }
        if absolute && (pan, wheel) != (0, 0) {
            self.point(self.position, wheel, pan);
        } else if wheel != 0 {
            self.sink.mouse(0, 0, self.buttons, wheel);
        }
    }

    /// Two fingers moved apart (positive `magnification`, the part by which the size grows) or together. The guest
    /// gets Control and whole notches of the wheel: finer steps would each count as one in some programs.
    pub fn pinch(&mut self, magnification: f64, phase: TouchPhase) {
        if self.sink.touchpad() || (!self.captured && !self.sink.absolute()) {
            return;
        }
        self.lone = None;
        let mut pinch = self.pinch.take().unwrap_or_default();
        if magnification.is_finite() {
            pinch.left = (pinch.left + magnification * PINCH_NOTCHES).clamp(-MOST_SCROLL, MOST_SCROLL);
        }
        // Control goes down before the first notch is due, to be there when it arrives, and not for a mere twitch.
        let user_holds_it = self.guest_holds(CONTROL);
        if !pinch.control && !user_holds_it && pinch.left.abs() >= 0.5 {
            self.sink.key(CONTROL[0], true); // made here, so never swapped
            pinch.control = true;
        }
        let notches = pinch.left.trunc();
        if notches != 0.0 {
            pinch.left -= notches;
            let wheel = (notches * NOTCH) as i16;
            if self.sink.absolute() {
                self.point(self.position, wheel, 0);
            } else {
                self.sink.mouse(0, 0, self.buttons, wheel);
            }
        }
        self.pinch = Some(pinch);
        if matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            self.end_pinch();
        }
    }

    fn end_pinch(&mut self) {
        if self.pinch.take().is_some_and(|p| p.control) && !self.guest_holds(CONTROL) {
            self.sink.key(CONTROL[0], false);
        }
    }

    /// What the guest has been told of the fingers.
    fn told(&self) -> Vec<Finger> {
        self.fingers.iter().map(|&(_, finger)| finger).collect()
    }

    /// The fingers now on the Mac's trackpad, whose width is `aspect` times its height. They are the guest's too once
    /// the mouse is captured, on a pad of the shape of the guest's own, the Mac's in the middle of it or filling it
    /// where it can: a finger moves the same distance in the guest as on the Mac.
    pub fn touches(&mut self, touches: &[Touch], aspect: f64) {
        if !self.sink.touchpad() {
            return;
        }
        let aspect = if aspect.is_finite() && aspect > 0.0 { aspect } else { 1.6 };
        let (width, height) = (f64::from(TOUCH_WIDTH), f64::from(TOUCH_HEIGHT));
        // The size on the guest's pad of a Mac trackpad that fits it, the widest or the tallest it can be.
        let (across, down) = if aspect >= width / height { (width, width / aspect) } else { (height * aspect, height) };
        let place = |touch: &Touch| {
            let at = |n: f64, size: f64, whole: f64| ((whole - size) / 2.0 + n.clamp(0.0, 1.0) * size).round() as u16;
            (at(touch.x, across, width), at(touch.y, down, height))
        };
        let mut now: Vec<(u64, Finger)> = Vec::new();
        if self.captured {
            // A finger keeps its number as long as it is down; a new one takes the lowest that is not in use.
            let mut used: Vec<u8> = self
                .fingers
                .iter()
                .filter(|(key, _)| touches.iter().any(|t| t.key == *key))
                .map(|(_, f)| f.id)
                .collect();
            for touch in touches.iter().filter(|t| t.x.is_finite() && t.y.is_finite()) {
                if now.len() >= MOST_FINGERS || now.iter().any(|(key, _)| *key == touch.key) {
                    continue;
                }
                let id = match self.fingers.iter().find(|(key, _)| *key == touch.key) {
                    Some((_, finger)) => finger.id,
                    None => {
                        let Some(id) = (0..MOST_FINGERS as u8).find(|id| !used.contains(id)) else { continue };
                        used.push(id);
                        id
                    }
                };
                let (x, y) = place(touch);
                now.push((touch.key, Finger { id, x, y }));
            }
        }
        if now.len() > 1 && now != self.fingers {
            // A gesture, such as Command and a scroll: not a tap of Command.
            self.lone = None;
            self.flush_command();
        }
        if now != self.fingers {
            self.fingers = now;
            self.sink.touch(&self.told(), self.buttons != 0);
        }
    }

    /// Let go of everything, so nothing stays pressed in the guest, and free the mouse.
    /// The window came to the front, or went behind another.
    pub fn focus(&mut self, focused: bool) {
        self.sink.focus(focused);
    }

    pub fn release_all(&mut self) {
        self.end_pinch();
        self.lift();
        self.lone = None;
        self.held.clear();
        self.pending_command = None;
        self.withheld.clear();
        let fingers = !std::mem::take(&mut self.fingers).is_empty();
        if self.sink.touchpad() {
            if std::mem::take(&mut self.buttons) != 0 || fingers {
                self.sink.touch(&[], false);
            }
        } else if std::mem::take(&mut self.buttons) != 0 {
            if self.sink.absolute() {
                self.point(self.position, 0, 0);
            } else {
                self.sink.mouse(0, 0, 0, 0);
            }
        }
        self.captured = false;
        self.grab.release(Instant::now());
        self.motion = (0.0, 0.0);
        self.scroll = (0.0, 0.0);
    }
}

const CAPS_LOCK: u8 = 57;
const KEY_V: u8 = 25;
// The digits of the top row, by place or by what they type.
const KEY_1: u8 = 30;
const KEY_2: u8 = 31;
const KEY_0: u8 = 39;
const KEY_C: u8 = 6;
const KEY_F: u8 = 9;
const KEY_BACKSPACE: u8 = 42;
const DELETE: u8 = 76;
const ALT: u8 = 0xe2;
const CONTROL: [u8; 2] = [0xe0, 0xe4];
const SHIFT: [u8; 2] = [0xe1, 0xe5];
const ALTS: [u8; 2] = [0xe2, 0xe6];
const COMMAND: [u8; 2] = [0xe3, 0xe7];

/// The bit of `NSEventModifierFlags` that is set while a modifier key of the Mac's is down.
fn mac_flag(usage: u8) -> Option<usize> {
    [(SHIFT, 1 << 17), (CONTROL, 1 << 18), (ALTS, 1 << 19), (COMMAND, 1 << 20)]
        .into_iter()
        .find_map(|(keys, flag)| keys.contains(&usage).then_some(flag))
}

/// The key a shortcut takes this one to be, as the usage code of its letter on a US keyboard: on a Dvorak or AZERTY
/// layout the letter is elsewhere. Where the layout has no Latin letters at all, the key's place counts.
fn lettered(usage: u8, typed: Option<char>) -> u8 {
    const LETTERS: std::ops::RangeInclusive<u8> = 4..=29;
    match typed {
        Some(c) if c.is_ascii_alphabetic() => 4 + (c.to_ascii_lowercase() as u8 - b'a'),
        // Punctuation where US keyboards have a letter: that letter is somewhere else.
        Some(c) if c.is_ascii() && LETTERS.contains(&usage) => 0,
        _ => usage,
    }
}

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
        // What European, Brazilian and Japanese keyboards and number pads have besides.
        (103, &[NumpadEqual]),
        (133, &[NumpadComma]),
        (135, &[IntlRo]),
        (137, &[IntlYen]),
        (144, &[Lang1, Lang2]),
        (0xe0, &[ControlLeft, ShiftLeft, AltLeft, SuperLeft, ControlRight, ShiftRight, AltRight, SuperRight]),
    ];
    RUNS.iter().find_map(|(first, keys)| keys.iter().position(|k| *k == code).map(|i| first + i as u8))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::Layout;
    use std::cell::RefCell;
    use std::time::Duration;

    #[derive(Default)]
    struct Log(RefCell<Vec<String>>);

    impl Input for &Log {
        fn key(&self, usage: u8, down: bool) {
            self.0.borrow_mut().push(format!("key {usage} {down}"));
        }
        fn mouse(&self, dx: i8, dy: i8, buttons: u8, wheel: i16) {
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
        let abroad = [(KeyCode::IntlBackslash, 0x64), (KeyCode::IntlRo, 0x87), (KeyCode::IntlYen, 0x89)];
        for (code, hid) in abroad.into_iter().chain([(KeyCode::Lang1, 0x90), (KeyCode::Lang2, 0x91)]) {
            assert_eq!(usage(code), Some(hid), "{code:?}");
        }
        assert_eq!(usage(KeyCode::Fn), None);
    }

    /// A keyboard whose strokes are written down as they would be typed, on the layout and Unicode setting given.
    struct Typist(RefCell<Vec<String>>, Typing);

    impl Input for &Typist {
        fn key(&self, usage: u8, down: bool) {
            self.0.borrow_mut().push(format!("key {usage} {down}"));
        }
        fn key_in_order(&self, usage: u8, down: bool) {
            self.0.borrow_mut().push(format!("ordered {usage} {down}"));
        }
        fn mouse(&self, _: i8, _: i8, _: u8, _: i16) {}
        fn typing(&self) -> Typing {
            self.1
        }
        fn type_keys(&self, strokes: Vec<Stroke>) {
            let mark = |s: &Stroke| {
                let (c, sh, g) =
                    (if s.ctrl { "!" } else { "" }, if s.shift { "^" } else { "" }, if s.altgr { "*" } else { "" });
                format!("{c}{sh}{g}{}", s.usage)
            };
            self.0.borrow_mut().push(format!("type {}", strokes.iter().map(mark).collect::<Vec<_>>().join(" ")));
        }
    }

    fn typist(layout: Layout, unicode: bool) -> Typist {
        Typist(RefCell::default(), Typing { layout, unicode })
    }

    fn events(typist: &Typist) -> Vec<String> {
        typist.0.take()
    }

    /// A key of the Mac, with the text the Mac made of it.
    fn press(t: &mut Translator<&Typist>, code: KeyCode, text: Option<&str>) {
        t.key_typing(code, None, text, false, true);
        t.key_typing(code, None, None, false, false);
    }

    #[test]
    fn a_key_types_its_character_on_the_guests_layout() {
        let pad = typist(Layout::Fr, false);
        let mut t = Translator::new(&pad);
        t.set_by_character(true);
        // A US Mac keyboard, an AZERTY guest: the key with the A on it is the Q one of the guest.
        press(&mut t, KeyCode::KeyA, Some("a"));
        press(&mut t, KeyCode::KeyM, Some("M"));
        press(&mut t, KeyCode::Digit1, Some("1"));
        assert_eq!(events(&pad), ["type 20", "type ^51", "type ^30"]);
        // And by place when it is not asked for.
        let pad = typist(Layout::Fr, false);
        let mut t = Translator::new(&pad);
        press(&mut t, KeyCode::KeyA, Some("a"));
        assert_eq!(events(&pad), ["key 4 true", "key 4 false"]);
    }

    #[test]
    fn option_and_shift_are_in_the_characters_not_sent_as_keys() {
        let pad = typist(Layout::De, false);
        let mut t = Translator::new(&pad);
        t.set_by_character(true);
        // Option+L is the @ on a German Mac, AltGr+Q on the guest's keyboard.
        t.key_typing(KeyCode::AltLeft, None, None, false, true);
        press(&mut t, KeyCode::KeyL, Some("@"));
        t.key_typing(KeyCode::AltLeft, None, None, false, false);
        t.key_typing(KeyCode::ShiftLeft, None, None, false, true);
        press(&mut t, KeyCode::KeyZ, Some("Z"));
        t.key_typing(KeyCode::ShiftLeft, None, None, false, false);
        assert_eq!(events(&pad), ["type *20", "type ^28"]);
    }

    /// What the Mac types where its layout differs from the guest's PC one: the characters, whatever keys they are on.
    #[test]
    fn mac_keyboards_of_other_countries_type_the_same_in_a_guest_of_that_layout() {
        // (guest layout, Mac key, Option held, what the Mac types, what the guest is sent)
        let cases = [
            // German Mac: Option+5 is [, Option+7 is |, Option+N is ~, Shift+7 is /.
            (Layout::De, KeyCode::Digit5, true, "[", "*37"),
            (Layout::De, KeyCode::Digit7, true, "|", "*100"),
            (Layout::De, KeyCode::KeyN, true, "~", "*48"),
            (Layout::De, KeyCode::Digit7, false, "/", "^36"),
            // French Mac: Option+Shift+/ is \, Option+( is {, and the caret is a dead key plus a vowel.
            (Layout::Fr, KeyCode::Slash, true, "\\", "*37"),
            (Layout::Fr, KeyCode::Digit5, true, "{", "*33"),
            (Layout::Fr, KeyCode::BracketLeft, false, "\u{ea}", "47 8"),
            // Spanish Mac: Option+1 is |, Option+2 is @, the ISO key's < and >.
            (Layout::Es, KeyCode::Digit1, true, "|", "*30"),
            (Layout::Es, KeyCode::Digit2, true, "@", "*31"),
            (Layout::Es, KeyCode::IntlBackslash, false, "<", "100"),
            // British Mac: Option+3 is #, the section sign key is a backquote on the PC.
            (Layout::Gb, KeyCode::Digit3, true, "#", "49"),
            (Layout::Gb, KeyCode::Backquote, false, "`", "53"),
            // Japanese Mac: Shift+2 is the quote, the key with ^ is the PC's, the yen key's bar.
            (Layout::Jp, KeyCode::Digit2, false, "\"", "^31"),
            (Layout::Jp, KeyCode::Equal, false, "^", "46"),
            (Layout::Jp, KeyCode::IntlYen, false, "|", "^137"),
        ];
        for (layout, key, option, text, expect) in cases {
            let pad = typist(layout, false);
            let mut t = Translator::new(&pad);
            t.set_by_character(true);
            if option {
                t.key_typing(KeyCode::AltRight, None, None, false, true);
            }
            // The Mac told the shift and option state through the text; the guest is told by strokes only.
            press(&mut t, key, Some(text));
            let strokes = events(&pad);
            assert_eq!(strokes.len(), 1, "{layout:?} {text}: {strokes:?}");
            assert_eq!(strokes[0], format!("type {expect}"), "{layout:?} {text}");
        }
    }

    #[test]
    fn keys_that_type_nothing_go_by_place_with_the_modifiers_held() {
        let pad = typist(Layout::Us, false);
        let mut t = Translator::new(&pad);
        t.set_by_character(true);
        // Shift+Left selects: the guest is told of Shift when the arrow needs it, in order with the typed text.
        t.key_typing(KeyCode::ShiftLeft, None, None, false, true);
        t.key_typing(KeyCode::ArrowLeft, None, None, false, true);
        t.key_typing(KeyCode::ArrowLeft, None, None, false, false);
        t.key_typing(KeyCode::ShiftLeft, None, None, false, false);
        assert_eq!(events(&pad), ["ordered 225 true", "ordered 80 true", "ordered 80 false", "ordered 225 false"]);
        // Enter is not text.
        press(&mut t, KeyCode::Enter, Some("\r"));
        assert_eq!(events(&pad), ["ordered 40 true", "ordered 40 false"]);
    }

    #[test]
    fn control_and_command_shortcuts_keep_their_keys() {
        let pad = typist(Layout::Fr, false);
        let mut t = Translator::new(&pad);
        t.set_by_character(true);
        t.key_typing(KeyCode::ControlLeft, None, None, false, true);
        press(&mut t, KeyCode::KeyC, Some("c"));
        t.key_typing(KeyCode::ControlLeft, None, None, false, false);
        assert_eq!(events(&pad), ["ordered 224 true", "ordered 6 true", "ordered 6 false", "ordered 224 false"]);
    }

    #[test]
    fn what_the_layout_cannot_type_is_typed_by_code_if_asked_to_and_by_place_if_not() {
        let key = |unicode| {
            let pad = typist(Layout::Us, unicode);
            let mut t = Translator::new(&pad);
            t.set_by_character(true);
            press(&mut t, KeyCode::KeyE, Some("\u{e9}"));
            events(&pad)
        };
        assert_eq!(key(true), ["type !^24 8 38 44"]);
        assert_eq!(key(false), ["ordered 8 true", "ordered 8 false"]);
    }

    #[test]
    fn a_key_held_down_types_again_and_caps_lock_is_left_to_the_text() {
        let pad = typist(Layout::Us, false);
        let mut t = Translator::new(&pad);
        t.set_by_character(true);
        t.key_typing(KeyCode::KeyX, None, Some("x"), false, true);
        t.key_typing(KeyCode::KeyX, None, Some("x"), true, true);
        t.key_typing(KeyCode::KeyX, None, None, false, false);
        t.key(KeyCode::CapsLock, None, false);
        assert_eq!(events(&pad), ["type 27", "type 27"]);
    }

    #[test]
    fn composed_text_from_the_mac_is_typed_on_the_guest_layout() {
        let pad = typist(Layout::Fr, true);
        let mut t = Translator::new(&pad);
        t.set_by_character(true);
        // What a dead key and a letter made on the Mac (commit of the input method): the é is a key on AZERTY, the
        // ï is a dead key and a letter, and the euro is AltGr+E; the Cyrillic and the emoji by code.
        assert_eq!(t.paste("\u{e9}\u{ef}\u{20ac}"), 0);
        assert_eq!(t.paste("\u{416}"), 0);
        assert_eq!(events(&pad), ["type 31 ^47 12 *8", "type !^24 ^33 ^30 ^35 0"].map(String::from));
    }

    #[test]
    fn command_and_control_can_trade_places() {
        let log = Log::default();
        let mut t = Translator::new(&log);
        t.set_command_key(CommandKey::Control);
        t.key(KeyCode::SuperLeft, None, true);
        t.key(KeyCode::KeyC, None, true);
        t.key(KeyCode::KeyC, None, false);
        t.key(KeyCode::SuperLeft, None, false);
        assert_eq!(taken(&log), ["key 224 true", "key 6 true", "key 6 false", "key 224 false"]);
        t.key(KeyCode::ControlLeft, None, true);
        t.key(KeyCode::ControlLeft, None, false);
        assert_eq!(taken(&log), ["key 227 true", "key 227 false"]);
    }

    use KeyCode::{AltLeft, AltRight, ControlLeft, KeyA, KeyC, KeyF, KeyT, KeyV, ShiftLeft, SuperLeft, SuperRight};

    fn way<I: Input>(input: I, way: CommandKey) -> Translator<I> {
        let mut t = Translator::new(input);
        t.set_command_key(way);
        t
    }

    /// Press and let go, in the order written: `+` is down, `-` is up.
    fn play<I: Input>(t: &mut Translator<I>, keys: &[(char, KeyCode)]) {
        for &(sign, code) in keys {
            t.key(code, None, sign == '+');
        }
    }

    /// What the guest is told, as `+227 -227`.
    fn told_of(log: &Log) -> String {
        let short = |line: &String| match line.split(' ').collect::<Vec<_>>()[..] {
            ["key", usage, down] => format!("{}{usage}", if down == "true" { '+' } else { '-' }),
            _ => line.clone(),
        };
        taken(log).iter().map(short).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn each_way_names_its_keys_left_and_right() {
        // What Command, Control and Option of each side are when held for another key.
        for (way_of, expect) in [
            (CommandKey::Super, [227, 231, 224, 228, 226, 230]),
            (CommandKey::Control, [224, 228, 227, 231, 226, 230]),
            (CommandKey::Alt, [226, 230, 224, 228, 227, 231]),
            (CommandKey::Auto, [224, 228, 227, 231, 226, 230]),
        ] {
            let keys = [SuperLeft, SuperRight, ControlLeft, KeyCode::ControlRight, AltLeft, AltRight];
            for (key, guest) in keys.into_iter().zip(expect) {
                let log = Log::default();
                let mut t = way(&log, way_of);
                play(&mut t, &[('+', key), ('+', KeyA), ('-', KeyA), ('-', key)]);
                assert_eq!(told_of(&log), format!("+{guest} +4 -4 -{guest}"), "{way_of:?} {key:?}");
            }
        }
    }

    #[test]
    fn a_tap_of_command_is_what_the_way_says() {
        for (way_of, expect) in [
            (CommandKey::Super, "+227 -227"),
            (CommandKey::Control, "+224 -224"),
            (CommandKey::Alt, "+226 -226"),
            (CommandKey::Auto, "+227 -227"),
        ] {
            let log = Log::default();
            let mut t = way(&log, way_of);
            play(&mut t, &[('+', SuperLeft), ('-', SuperLeft)]);
            assert_eq!(told_of(&log), expect, "{way_of:?}");
        }
        let log = Log::default();
        let mut t = way(&log, CommandKey::Auto);
        play(&mut t, &[('+', SuperRight), ('-', SuperRight)]);
        assert_eq!(told_of(&log), "+231 -231");
    }

    #[test]
    fn automatic_is_control_with_other_keys() {
        let log = Log::default();
        let mut t = way(&log, CommandKey::Auto);
        play(&mut t, &[('+', SuperLeft), ('+', KeyC), ('-', KeyC), ('+', KeyT), ('-', KeyT), ('-', SuperLeft)]);
        assert_eq!(told_of(&log), "+224 +6 -6 +23 -23 -224");
        play(&mut t, &[('+', SuperLeft), ('+', ShiftLeft), ('+', KeyT), ('-', KeyT)]);
        play(&mut t, &[('-', ShiftLeft), ('-', SuperLeft)]);
        assert_eq!(told_of(&log), "+224 +225 +23 -23 -225 -224");
        // Quick typing: Command is up before the letter is.
        play(&mut t, &[('+', SuperLeft), ('+', KeyC), ('-', SuperLeft), ('-', KeyC)]);
        assert_eq!(told_of(&log), "+224 +6 -224 -6");
        // The Control key is Super, by itself and with others.
        play(&mut t, &[('+', ControlLeft), ('+', KeyA), ('-', KeyA), ('-', ControlLeft)]);
        assert_eq!(told_of(&log), "+227 +4 -4 -227");
    }

    #[test]
    fn automatic_opens_no_menu_for_command_tapped_among_other_things() {
        let log = Log::default();
        let mut t = way(&log, CommandKey::Auto);
        // A letter still down when Command is pressed, and let go of before or after it.
        play(&mut t, &[('+', KeyA), ('+', SuperLeft), ('-', SuperLeft), ('-', KeyA)]);
        assert_eq!(told_of(&log), "+4 +224 -224 -4");
        play(&mut t, &[('+', KeyA), ('+', SuperLeft), ('-', KeyA), ('-', SuperLeft)]);
        assert_eq!(told_of(&log), "+4 +224 -4 -224");
        // Both Command keys.
        play(&mut t, &[('+', SuperLeft), ('+', SuperRight), ('-', SuperRight), ('-', SuperLeft)]);
        assert_eq!(told_of(&log), "+224 +228 -228 -224");
    }

    #[test]
    fn command_with_a_click_or_the_wheel_is_not_a_tap() {
        for (way_of, guest) in
            [(CommandKey::Super, 227), (CommandKey::Control, 224), (CommandKey::Alt, 226), (CommandKey::Auto, 224)]
        {
            let log = Log::default();
            let mut t = way(Tablet(&log), way_of);
            play(&mut t, &[('+', SuperLeft)]);
            t.button(1, true);
            t.button(1, false);
            play(&mut t, &[('-', SuperLeft)]);
            let click = format!("+{guest} at 0 0 1 0 0 at 0 0 0 0 0 -{guest}");
            assert_eq!(told_of(&log), click, "{way_of:?}");
            play(&mut t, &[('+', SuperLeft)]);
            t.scroll(0.0, 1.0);
            play(&mut t, &[('-', SuperLeft)]);
            assert_eq!(told_of(&log), format!("+{guest} at 0 0 0 120 0 -{guest}"), "{way_of:?}");
        }
        // Command pressed during a drag is Control at once, and the click that captures a mouse spoils a tap.
        let log = Log::default();
        let mut t = way(Tablet(&log), CommandKey::Auto);
        t.button(1, true);
        play(&mut t, &[('+', SuperLeft), ('-', SuperLeft)]);
        t.button(1, false);
        assert_eq!(told_of(&log), "at 0 0 1 0 0 +224 -224 at 0 0 0 0 0");
        let log = Log::default();
        let mut t = way(&log, CommandKey::Auto);
        play(&mut t, &[('+', SuperLeft)]);
        assert!(t.button(1, true));
        play(&mut t, &[('-', SuperLeft)]);
        assert_eq!(told_of(&log), "");
    }

    #[test]
    fn a_pinch_leaves_commands_control_alone() {
        let log = Log::default();
        let mut t = way(Tablet(&log), CommandKey::Control);
        play(&mut t, &[('+', SuperLeft), ('+', KeyA), ('-', KeyA)]);
        t.pinch(0.125, TouchPhase::Moved);
        t.pinch(0.0, TouchPhase::Ended);
        play(&mut t, &[('-', SuperLeft)]);
        assert_eq!(told_of(&log), "+224 +4 -4 at 0 0 0 120 0 -224");
    }

    #[test]
    fn command_v_pastes_in_every_way_and_command_stays_usable() {
        for (way_of, guest) in
            [(CommandKey::Super, 227), (CommandKey::Control, 224), (CommandKey::Alt, 226), (CommandKey::Auto, 224)]
        {
            let log = Log::default();
            let mut t = way(&log, way_of);
            t.key(SuperLeft, None, true);
            assert_eq!(t.key(KeyV, None, true), Some(Action::Paste), "{way_of:?}");
            t.paste("x");
            play(&mut t, &[('-', KeyV), ('-', SuperLeft)]);
            assert_eq!(told_of(&log), "type 1", "{way_of:?}");
            // Copy, paste and copy with Command held all along.
            play(&mut t, &[('+', SuperLeft), ('+', KeyC), ('-', KeyC), ('+', KeyV)]);
            t.paste("x");
            play(&mut t, &[('-', KeyV), ('+', KeyC), ('-', KeyC), ('-', SuperLeft)]);
            let mask = if way_of == CommandKey::Super { "+224 -224 " } else { "" };
            let expect = format!("+{guest} +6 -6 {mask}-{guest} type 1 +{guest} +6 -6 -{guest}");
            assert_eq!(told_of(&log), expect, "{way_of:?}");
        }
    }

    #[test]
    fn a_command_tap_is_forgotten_when_the_window_loses_the_keyboard() {
        for way_of in [CommandKey::Super, CommandKey::Control, CommandKey::Alt, CommandKey::Auto] {
            let log = Log::default();
            let mut t = way(&log, way_of);
            t.key(SuperLeft, None, true);
            t.release_all();
            t.key(SuperLeft, None, false);
            assert_eq!(told_of(&log), "", "{way_of:?}");
            // Nor is one let go of out of sight, in another of the machine's windows.
            t.key(SuperLeft, None, true);
            t.release_modifiers(0);
            assert_eq!(told_of(&log), "", "{way_of:?}");
        }
    }

    #[test]
    fn super_is_never_left_to_be_let_go_of_by_itself() {
        // The Control key is Super in these two: a shortcut of the Mac's must not open the guest's menu.
        for way_of in [CommandKey::Control, CommandKey::Auto] {
            let log = Log::default();
            let mut t = way(&log, way_of);
            play(&mut t, &[('+', ControlLeft), ('+', SuperLeft)]);
            assert_eq!(t.key(KeyF, None, true), Some(Action::FullScreen));
            let expect = match way_of {
                CommandKey::Auto => "+227 +224 +228 -228 -227 -224",
                _ => "+227 +224 -224 -227",
            };
            assert_eq!(told_of(&log), expect, "{way_of:?}");
            // The same when the window loses the keyboard.
            t.release_all();
            play(&mut t, &[('+', ControlLeft)]);
            t.release_all();
            assert_eq!(told_of(&log), "+227 +224 -224 -227", "{way_of:?}");
        }
    }

    #[test]
    fn every_way_keeps_the_macs_shortcuts_and_lets_go_of_a_games_mouse() {
        for way_of in [CommandKey::Super, CommandKey::Control, CommandKey::Alt, CommandKey::Auto] {
            for first in [[ControlLeft, SuperLeft], [SuperLeft, ControlLeft]] {
                let log = Log::default();
                let mut t = way(Both(&log), way_of);
                t.set_immersive(true);
                assert!(take(&mut t));
                t.key(first[0], None, true);
                assert_eq!(t.key(first[1], None, true), Some(Action::ReleaseMouse), "{way_of:?} {first:?}");
                play(&mut t, &[('-', first[0]), ('-', first[1])]);
                assert!(t.sent.is_empty() && t.held.is_empty() && t.pending_command.is_none());
                // Immersive mode's own chord.
                t.key(ControlLeft, None, true);
                t.key(AltLeft, None, true);
                assert_eq!(t.key(KeyCode::Enter, None, true), Some(Action::Immersive), "{way_of:?}");
                assert!(t.sent.is_empty());
            }
        }
    }

    #[test]
    fn immersive_automatic_pastes_inside_the_guest() {
        let log = Log::default();
        let mut t = way(&log, CommandKey::Auto);
        t.set_immersive(true);
        play(
            &mut t,
            &[('+', SuperLeft), ('+', KeyV), ('-', KeyV), ('-', SuperLeft), ('+', SuperLeft), ('-', SuperLeft)],
        );
        assert_eq!(told_of(&log), "+224 +25 -25 -224 +227 -227");
    }

    #[test]
    fn typing_by_character_works_in_every_way() {
        for way_of in [CommandKey::Super, CommandKey::Control, CommandKey::Alt, CommandKey::Auto] {
            let pad = typist(Layout::De, false);
            let mut t = way(&pad, way_of);
            t.set_by_character(true);
            // Option still types the Mac's characters.
            t.key_typing(AltRight, None, None, false, true);
            press(&mut t, KeyCode::KeyL, Some("@"));
            t.key_typing(AltRight, None, None, false, false);
            assert_eq!(events(&pad), ["type *20"], "{way_of:?}");
        }
        let tap = |way_of, key| {
            let pad = typist(Layout::Us, false);
            let mut t = way(&pad, way_of);
            t.set_by_character(true);
            play(&mut t, &[('+', key), ('-', key)]);
            events(&pad)
        };
        assert_eq!(tap(CommandKey::Auto, SuperLeft), ["ordered 227 true", "ordered 227 false"]);
        assert_eq!(tap(CommandKey::Alt, AltLeft), ["ordered 227 true", "ordered 227 false"]);
        assert_eq!(tap(CommandKey::Super, AltLeft), [""; 0]);
    }

    #[test]
    fn a_change_of_way_leaves_no_key_down() {
        let log = Log::default();
        let mut t = way(&log, CommandKey::Auto);
        play(&mut t, &[('+', SuperLeft), ('+', KeyA)]);
        t.set_command_key(CommandKey::Alt);
        play(&mut t, &[('-', KeyA), ('-', SuperLeft)]);
        assert_eq!(told_of(&log), "+224 +4 -4 -224");
        assert_eq!(CommandKey::parse("auto"), Some(CommandKey::Auto));
        assert_eq!(CommandKey::parse("ctrl"), None);
    }

    #[test]
    fn ignores_repeats_and_taps_caps_lock() {
        let log = Log::default();
        let mut t = Translator::new(&log);
        t.key(KeyCode::KeyA, None, true);
        t.key(KeyCode::KeyA, None, true);
        t.key(KeyCode::KeyA, None, false);
        assert_eq!(taken(&log), ["key 4 true", "key 4 false"]);
        t.key(KeyCode::CapsLock, None, false);
        assert_eq!(taken(&log), ["key 57 true", "key 57 false"]);
    }

    #[test]
    fn a_key_that_was_let_go_of_here_does_not_come_back_by_repeating() {
        for by_character in [false, true] {
            let pad = typist(Layout::Us, false);
            let mut t = Translator::new(&pad);
            t.set_by_character(by_character);
            t.key_typing(KeyCode::KeyL, None, Some("l"), false, true);
            t.release_all();
            events(&pad);
            t.key_typing(KeyCode::KeyL, None, Some("l"), true, true);
            t.key_typing(KeyCode::KeyL, None, None, false, false);
            assert!(events(&pad).is_empty());
            // Pressed anew it is a key again.
            t.key_typing(KeyCode::KeyL, None, Some("l"), false, true);
            assert_eq!(events(&pad).len(), 1);
        }
    }

    #[test]
    fn a_modifier_released_unseen_is_let_go_of() {
        let log = Log::default();
        let mut t = Translator::new(&log);
        t.key(KeyCode::ControlLeft, None, true);
        t.key(KeyCode::ShiftRight, None, true);
        t.key(KeyCode::KeyA, None, true);
        taken(&log);
        // Both still down on the Mac.
        assert!(t.release_modifiers(1 << 17 | 1 << 18));
        assert!(taken(&log).is_empty());
        // Control came up where nothing was told of it. Other keys are not the flags' business.
        assert!(t.release_modifiers(1 << 17));
        assert_eq!(taken(&log), ["key 224 false"]);
        assert!(!t.release_modifiers(0));
        assert_eq!(taken(&log), ["key 229 false"]);
        // A release that does arrive afterwards says nothing more.
        t.key(KeyCode::ControlLeft, None, false);
        assert!(taken(&log).is_empty());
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
        t.scroll(0.0, 0.6);
        t.scroll(0.0, 0.6);
        assert_eq!(
            taken(&log),
            [
                "mouse 127 -1 0 0",
                "mouse 73 0 0 0",
                "mouse 1 0 0 0",
                "mouse 0 0 1 0",
                "mouse 0 0 1 72",
                "mouse 0 0 1 72"
            ]
        );
    }

    #[test]
    fn command_v_pastes_without_touching_the_guest_keys() {
        let log = Log::default();
        let mut t = Translator::new(&log);
        assert_eq!(t.key(KeyCode::SuperLeft, None, true), None);
        assert_eq!(t.key(KeyCode::KeyV, None, true), Some(Action::Paste));
        assert_eq!(t.paste("ls\n"), 0);
        t.key(KeyCode::KeyV, None, false);
        t.key(KeyCode::SuperLeft, None, false);
        assert_eq!(taken(&log), ["type 3"]);
    }

    #[test]
    fn command_is_still_the_super_key() {
        let log = Log::default();
        let mut t = Translator::new(&log);
        t.key(KeyCode::SuperLeft, None, true);
        t.key(KeyCode::SuperLeft, None, false);
        assert_eq!(taken(&log), ["key 227 true", "key 227 false"]);
        t.key(KeyCode::SuperLeft, None, true);
        t.key(KeyCode::KeyC, None, true);
        assert_eq!(taken(&log), ["key 227 true", "key 6 true"]);
    }

    #[test]
    fn control_command_releases_the_mouse_and_every_key() {
        let log = Log::default();
        let mut t = Translator::new(&log);
        t.button(1, true);
        t.button(2, true);
        t.key(KeyCode::ControlLeft, None, true);
        taken(&log);
        assert_eq!(t.key(KeyCode::SuperLeft, None, true), Some(Action::ReleaseMouse));
        assert!(!t.captured());
        assert_eq!(taken(&log), ["key 224 false", "mouse 0 0 0 0"]);
    }

    /// A tablet: the log, and a pointer that is told where it is.
    struct Tablet<'a>(&'a Log);

    impl Input for Tablet<'_> {
        fn key(&self, usage: u8, down: bool) {
            self.0 .0.borrow_mut().push(format!("key {usage} {down}"));
        }
        fn mouse(&self, _: i8, _: i8, _: u8, _: i16) {
            panic!("a tablet is not a mouse");
        }
        fn absolute(&self) -> bool {
            true
        }
        fn pointer(&self, x: u16, y: u16, buttons: u8, wheel: i16, pan: i16) {
            self.0 .0.borrow_mut().push(format!("at {x} {y} {buttons} {wheel} {pan}"));
        }
        fn type_keys(&self, _: Vec<Stroke>) {}
    }

    /// A tablet with a plain mouse beside it.
    struct Both<'a>(&'a Log);

    impl Input for Both<'_> {
        fn key(&self, usage: u8, down: bool) {
            self.0 .0.borrow_mut().push(format!("key {usage} {down}"));
        }
        fn mouse(&self, _: i8, _: i8, _: u8, _: i16) {
            panic!("a tablet is not a mouse");
        }
        fn absolute(&self) -> bool {
            true
        }
        fn pointer(&self, x: u16, y: u16, buttons: u8, wheel: i16, _: i16) {
            self.0 .0.borrow_mut().push(format!("at {x} {y} {buttons} {wheel}"));
        }
        fn has_beside(&self) -> bool {
            true
        }
        fn beside(&self, dx: i8, dy: i8, buttons: u8, wheel: i16) {
            self.0 .0.borrow_mut().push(format!("beside {dx} {dy} {buttons} {wheel}"));
        }
        fn type_keys(&self, _: Vec<Stroke>) {}
    }

    /// Hide the guest's pointer, click and move until the mouse is taken.
    fn take<I: Input>(t: &mut Translator<I>) -> bool {
        let start = Instant::now();
        t.guest_pointer(Pointer::Shown, start);
        t.guest_pointer(Pointer::Hidden, start);
        t.button(1, true);
        t.button(1, false);
        (0..50).any(|n| t.hover(8.0, start + Duration::from_millis(20 * n)))
    }

    #[test]
    fn a_held_mouse_moves_clicks_and_scrolls_beside_the_tablet() {
        let log = Log::default();
        let mut t = Translator::new(Both(&log));
        t.moved((10, 20));
        assert!(take(&mut t) && t.grabbed());
        taken(&log);
        t.moved((30, 40));
        t.motion(3.0, -200.0);
        t.button(1, true);
        t.scroll(1.0, 1.0);
        assert_eq!(taken(&log), ["beside 3 -127 0 0", "beside 0 -73 0 0", "beside 0 0 1 0", "beside 0 0 1 120"]);
        // The guest's menu comes up with the button still down: nothing stays pressed, and the tablet is back.
        assert!(t.guest_pointer(Pointer::Shown, Instant::now()));
        assert!(!t.grabbed());
        t.button(1, false);
        t.moved((30, 40));
        assert_eq!(taken(&log), ["beside 0 0 0 0", "at 30 40 0 0"]);
    }

    #[test]
    fn control_command_and_losing_the_window_let_the_mouse_go() {
        for immersive in [false, true] {
            let log = Log::default();
            let mut t = Translator::new(Both(&log));
            t.set_immersive(immersive);
            assert!(take(&mut t));
            t.key(KeyCode::ControlLeft, None, true);
            assert_eq!(t.key(KeyCode::SuperLeft, None, true), Some(Action::ReleaseMouse));
            assert!(!t.grabbed() && t.given_back(), "immersive: {immersive}");
            assert!(!(0..100).any(|n| t.hover(8.0, Instant::now() + Duration::from_millis(20 * n))));
        }
        let log = Log::default();
        let mut t = Translator::new(Both(&log));
        assert!(take(&mut t));
        t.button(2, true);
        taken(&log);
        t.release_all();
        assert!(!t.grabbed());
        assert_eq!(taken(&log), ["beside 0 0 0 0"]);
    }

    #[test]
    fn without_a_mouse_beside_the_tablet_nothing_is_held() {
        let log = Log::default();
        let mut t = Translator::new(Tablet(&log));
        assert!(!take(&mut t));
    }

    #[test]
    fn nothing_is_held_while_a_button_is_down() {
        let log = Log::default();
        let mut t = Translator::new(Both(&log));
        let start = Instant::now();
        t.guest_pointer(Pointer::Shown, start);
        t.button(1, true);
        t.guest_pointer(Pointer::Hidden, start);
        assert!(!(0..100).any(|n| t.hover(8.0, start + Duration::from_millis(20 * n))));
    }

    #[test]
    fn a_tablet_follows_the_pointer_without_capturing_it() {
        let log = Log::default();
        let mut t = Translator::new(Tablet(&log));
        t.moved((10, 20));
        t.moved((10, 20));
        assert!(!t.button(1, true), "nothing is captured");
        t.scroll(1.0, -2.5);
        t.button(1, false);
        t.motion(5.0, 5.0);
        assert_eq!(taken(&log), ["at 10 20 0 0 0", "at 10 20 1 0 0", "at 10 20 1 -300 120", "at 10 20 0 0 0"]);
    }

    #[test]
    fn small_scrolls_are_not_lost() {
        let log = Log::default();
        let mut t = Translator::new(Tablet(&log));
        // Two thirds of a part of a notch: nothing yet, then both.
        t.scroll(0.0, 2.0 / 3.0 / NOTCH);
        assert_eq!(taken(&log), [""; 0]);
        t.scroll(0.0, 2.0 / 3.0 / NOTCH);
        assert_eq!(taken(&log), ["at 0 0 0 1 0"]);
        t.scroll(0.0, -0.05);
        assert_eq!(taken(&log), ["at 0 0 0 -5 0"]);
    }

    #[test]
    fn host_shortcuts_stay_on_the_mac() {
        let log = Log::default();
        let mut t = Translator::new(Tablet(&log));
        t.key(KeyCode::ControlLeft, None, true);
        t.key(KeyCode::SuperLeft, None, true);
        assert_eq!(t.key(KeyCode::KeyF, None, true), Some(Action::FullScreen));
        t.key(KeyCode::KeyF, None, false);
        t.key(KeyCode::SuperLeft, None, false);
        t.key(KeyCode::ControlLeft, None, false);
        assert_eq!(taken(&log), ["key 224 true", "key 224 false"]);
    }

    #[test]
    fn control_command_and_a_digit_choose_the_size_of_the_picture() {
        let log = Log::default();
        let mut t = Translator::new(Tablet(&log));
        t.key(KeyCode::ControlLeft, None, true);
        t.key(KeyCode::SuperLeft, None, true);
        for (code, zoom) in
            [(KeyCode::Digit0, Zoom::Fit), (KeyCode::Digit1, Zoom::Actual), (KeyCode::Digit2, Zoom::Double)]
        {
            assert_eq!(t.key(code, None, true), Some(Action::Zoom(zoom)));
            t.key(code, None, false);
        }
    }

    #[test]
    fn control_command_delete_is_control_alt_delete() {
        let log = Log::default();
        let mut t = Translator::new(Tablet(&log));
        t.key(KeyCode::ControlLeft, None, true);
        t.key(KeyCode::SuperLeft, None, true);
        t.key(KeyCode::Backspace, None, true);
        let sent = taken(&log);
        assert_eq!(sent[2..5], ["key 224 true", "key 226 true", "key 76 true"]);
        assert_eq!(sent[5..], ["key 224 false", "key 226 false", "key 76 false"]);
    }

    #[test]
    fn immersive_gives_the_guest_every_shortcut_but_its_own() {
        let log = Log::default();
        let mut t = Translator::new(Tablet(&log));
        t.set_immersive(true);
        // Command+V and Control+Command+F are the guest's now.
        t.key(KeyCode::SuperLeft, None, true);
        assert_eq!(t.key(KeyCode::KeyV, None, true), None);
        t.key(KeyCode::KeyV, None, false);
        t.key(KeyCode::ControlLeft, None, true);
        assert_eq!(t.key(KeyCode::KeyF, None, true), None);
        t.set_immersive(true);
        taken(&log);
        t.key(KeyCode::ControlLeft, None, true);
        t.key(KeyCode::AltLeft, None, true);
        assert_eq!(t.key(KeyCode::Enter, None, true), Some(Action::Immersive));
        t.key(KeyCode::Enter, None, false);
        assert_eq!(t.key(KeyCode::KeyP, None, true), Some(Action::Pause));
        assert_eq!(t.key(KeyCode::KeyQ, None, true), Some(Action::ShutDown));
        let sent = taken(&log);
        assert!(
            !sent.iter().any(|s| s.contains("key 40") || s.contains("key 19 ") || s.contains("key 20 ")),
            "{sent:?}"
        );
    }

    #[test]
    fn the_shortcut_of_live_screen_leaves_nothing_pressed_in_the_guest() {
        for immersive in [false, true] {
            let log = Log::default();
            let mut t = Translator::new(&log);
            t.set_immersive(immersive);
            t.key(KeyCode::ControlLeft, None, true);
            t.key(KeyCode::AltLeft, None, true);
            assert_eq!(t.key(KeyCode::KeyL, Some('l'), true), Some(Action::Live));
            t.release_all();
            taken(&log);
            // The keys come up in the picture, or after it: the guest hears of neither.
            for code in [KeyCode::KeyL, KeyCode::AltLeft, KeyCode::ControlLeft] {
                assert_eq!(t.key(code, None, false), None);
            }
            assert!(taken(&log).is_empty());
        }
    }

    #[test]
    fn freezing_while_a_game_has_the_mouse_frees_it_until_the_next_click() {
        let log = Log::default();
        let mut t = Translator::new(Both(&log));
        assert!(take(&mut t));
        t.key(KeyCode::KeyW, None, true);
        t.button(1, true);
        taken(&log);
        // As `App::freeze` does.
        t.release_all();
        assert!(!t.grabbed());
        let mut sent = taken(&log);
        sent.sort();
        assert_eq!(sent, ["beside 0 0 0 0", "key 26 false"]);
        // What comes up over the picture is not the guest's.
        t.key(KeyCode::KeyW, None, false);
        t.button(1, false);
        assert!(taken(&log).is_empty());
        // Live again, with the game still hiding its pointer: moving does nothing, a click and moving does.
        t.guest_pointer(Pointer::Hidden, Instant::now());
        assert!(!(0..200).any(|n| t.hover(8.0, Instant::now() + Duration::from_millis(20 * n))));
        t.button(1, true);
        t.button(1, false);
        assert!((0..50).any(|n| t.hover(8.0, Instant::now() + Duration::from_millis(20 * n))));
    }

    #[test]
    fn freezing_while_the_mouse_is_captured_frees_it_until_a_click() {
        let log = Log::default();
        let mut t = Translator::new(&log);
        assert!(t.button(1, true) && t.captured());
        t.button(1, false);
        t.button(2, true);
        taken(&log);
        t.release_all();
        assert!(!t.captured());
        assert_eq!(taken(&log), ["mouse 0 0 0 0"]);
        t.motion(9.0, 9.0);
        assert!(taken(&log).is_empty());
        assert!(t.button(1, true) && t.captured());
        // In immersive mode it is captured at once again, as it was.
        t.set_immersive(true);
        t.release_all();
        assert!(!t.captured());
        t.set_immersive(true);
        assert!(t.captured());
    }

    #[test]
    fn freezing_lifts_the_fingers_and_the_button_of_a_touchpad() {
        let log = Log::default();
        let mut t = Translator::new(Pad(&log));
        t.button(1, true);
        t.button(1, false);
        t.button(1, true);
        taken(&log);
        t.release_all();
        assert_eq!(taken(&log).last().map(String::as_str), Some("fingers [] false"));
        assert!(!t.captured());
        assert!(t.button(1, true) && t.captured());
    }

    #[test]
    fn a_shortcut_set_to_the_keys_of_live_screen_goes_first() {
        let log = Log::default();
        let mut t = Translator::new(&log);
        t.set_shortcuts(Shortcuts::parse("pause=ctrl+option+l").unwrap());
        t.key(KeyCode::ControlLeft, None, true);
        t.key(KeyCode::AltLeft, None, true);
        assert_eq!(t.key(KeyCode::KeyL, Some('l'), true), Some(Action::Pause));
    }

    #[test]
    fn a_pinch_is_control_and_the_wheel() {
        let log = Log::default();
        let mut t = Translator::new(Tablet(&log));
        t.pinch(0.0, TouchPhase::Started);
        t.pinch(0.03, TouchPhase::Moved);
        assert_eq!(taken(&log), [""; 0]);
        t.pinch(0.05, TouchPhase::Moved);
        assert_eq!(taken(&log), ["key 224 true"]);
        t.pinch(0.2, TouchPhase::Moved);
        t.pinch(f64::NAN, TouchPhase::Moved);
        t.pinch(-0.5, TouchPhase::Moved);
        t.pinch(0.0, TouchPhase::Ended);
        assert_eq!(taken(&log), ["at 0 0 0 240 0", "at 0 0 0 -360 0", "key 224 false"]);
        // A pinch that goes nowhere presses nothing.
        t.pinch(0.01, TouchPhase::Started);
        t.pinch(0.0, TouchPhase::Cancelled);
        assert_eq!(taken(&log), [""; 0]);
    }

    #[test]
    fn a_pinch_leaves_the_control_key_as_it_found_it() {
        let log = Log::default();
        let mut t = Translator::new(Tablet(&log));
        t.key(KeyCode::ControlLeft, None, true);
        t.pinch(0.125, TouchPhase::Moved);
        t.pinch(0.0, TouchPhase::Ended);
        t.key(KeyCode::ControlLeft, None, false);
        assert_eq!(taken(&log), ["key 224 true", "at 0 0 0 120 0", "key 224 false"]);
        // Typing, or losing the window, lets go of the pinch's Control.
        t.pinch(0.125, TouchPhase::Moved);
        t.key(KeyCode::KeyA, None, true);
        t.pinch(0.125, TouchPhase::Moved);
        t.release_all();
        assert_eq!(
            taken(&log),
            [
                "key 224 true",
                "at 0 0 0 120 0",
                "key 224 false",
                "key 4 true",
                "key 224 true",
                "at 0 0 0 120 0",
                "key 224 false",
                "key 4 false"
            ]
        );
    }

    #[test]
    fn shortcuts_go_by_the_letter_on_the_key() {
        let log = Log::default();
        let mut t = Translator::new(&log);
        // Dvorak: V is where US keyboards have the period, and K where they have V.
        t.key(KeyCode::SuperLeft, None, true);
        assert_eq!(t.key(KeyCode::Period, Some('v'), true), Some(Action::Paste));
        t.key(KeyCode::Period, Some('v'), false);
        t.key(KeyCode::SuperLeft, None, false);
        t.key(KeyCode::SuperLeft, None, true);
        assert_eq!(t.key(KeyCode::KeyV, Some('k'), true), None);
        // The guest is told the key's place, whatever the Mac has on it.
        assert_eq!(taken(&log), ["key 227 true", "key 25 true"]);
        assert_eq!(lettered(16, Some(',')), 0);
        assert_eq!(lettered(25, Some('м')), 25);
        assert_eq!(lettered(30, Some('&')), 30);
    }

    #[test]
    fn places_in_the_window_are_places_on_the_picture() {
        let middle = guest_position((800.0, 600.0), (1600.0, 1200.0), (400.0, 300.0));
        assert_eq!(middle, (16404, 16411));
        // A window wider than the picture has bars at the sides.
        assert_eq!(guest_position((1000.0, 500.0), (500.0, 500.0), (250.0, 0.0)), (0, 0));
        assert_eq!(guest_position((1000.0, 500.0), (500.0, 500.0), (100.0, 600.0)), (0, POINTER_MAX));
        assert_eq!(guest_position((1000.0, 500.0), (500.0, 500.0), (750.0, 250.0)), (POINTER_MAX, 16416));
    }

    #[test]
    fn the_first_and_last_pixel_are_exactly_the_ends() {
        // A 1920 by 1080 picture in a window of the same size.
        let at = |x, y| guest_position((1920.0, 1080.0), (1920.0, 1080.0), (x, y));
        assert_eq!(at(0.0, 0.0), (0, 0));
        assert_eq!(at(1919.0, 1079.0), (POINTER_MAX, POINTER_MAX));
        assert_eq!(at(1919.5, 1079.9), (POINTER_MAX, POINTER_MAX));
        // The Retina pixel next to the last still counts as the last.
        assert_eq!(at(1918.0, 1078.0), (POINTER_MAX, POINTER_MAX));
        assert_eq!(at(1.0, 1.0), (0, 0));
        // Past the window it stays on the edge; a little in is not.
        assert_eq!(at(-30.0, 5000.0), (0, POINTER_MAX));
        let (x, y) = at(10.0, 10.0);
        assert!(x > 0 && y > 0);
        let (x, _) = at(1909.0, 500.0);
        assert!(x < POINTER_MAX);
        // Steps stay in order across the picture.
        let mut last = 0;
        for i in 0..1920 {
            let (x, _) = at(f64::from(i), 0.0);
            assert!(x >= last);
            last = x;
        }
        // A picture of one pixel does not divide by nothing.
        assert_eq!(guest_position((1.0, 1.0), (1.0, 1.0), (0.0, 0.0)), (0, 0));
    }

    /// A touchpad: the log, and the fingers it is told of.
    struct Pad<'a>(&'a Log);

    impl Input for Pad<'_> {
        fn key(&self, usage: u8, down: bool) {
            self.0 .0.borrow_mut().push(format!("key {usage} {down}"));
        }
        fn mouse(&self, _: i8, _: i8, _: u8, _: i16) {
            panic!("a touchpad is not a mouse");
        }
        fn touchpad(&self) -> bool {
            true
        }
        fn touch(&self, fingers: &[Finger], button: bool) {
            let fingers: Vec<String> = fingers.iter().map(|f| format!("{}@{},{}", f.id, f.x, f.y)).collect();
            self.0 .0.borrow_mut().push(format!("fingers [{}] {button}", fingers.join(" ")));
        }
        fn type_keys(&self, _: Vec<Stroke>) {}
    }

    fn at(key: u64, x: f64, y: f64) -> Touch {
        Touch { key, x, y }
    }

    #[test]
    fn a_touchpad_is_given_the_fingers_once_the_mouse_is_captured() {
        let log = Log::default();
        let mut t = Translator::new(Pad(&log));
        // The same shape as the guest's pad (1.6): the Mac's fills it.
        t.touches(&[at(7, 0.5, 0.5)], 1.6);
        assert!(taken(&log).is_empty(), "before the click that captures the mouse");
        assert!(t.button(1, true));
        assert!(taken(&log).is_empty());
        t.touches(&[at(7, 0.5, 0.5), at(9, 0.0, 1.0)], 1.6);
        assert_eq!(taken(&log), ["fingers [0@1600,1000 1@0,2000] false"]);
        // A finger keeps its number while it is down, and moving is told once for each change.
        t.touches(&[at(9, 0.25, 1.0), at(7, 0.5, 0.5)], 1.6);
        assert_eq!(taken(&log), ["fingers [1@800,2000 0@1600,1000] false"]);
        t.touches(&[at(9, 0.25, 1.0), at(7, 0.5, 0.5)], 1.6);
        assert!(taken(&log).is_empty(), "nothing moved");
        // The first lifts, and a new one takes its number.
        t.touches(&[at(9, 0.25, 1.0), at(3, 1.0, 0.0)], 1.6);
        assert_eq!(taken(&log), ["fingers [1@800,2000 0@3200,0] false"]);
        t.touches(&[], 1.6);
        assert_eq!(taken(&log), ["fingers [] false"]);
    }

    #[test]
    fn a_trackpad_of_another_shape_keeps_distances_the_same() {
        let log = Log::default();
        let mut t = Translator::new(Pad(&log));
        t.button(1, true);
        // Squarer than the guest's pad: as tall, and in the middle of its width.
        t.touches(&[at(1, 0.0, 0.0), at(2, 1.0, 1.0)], 1.0);
        assert_eq!(taken(&log), ["fingers [0@600,0 1@2600,2000] false"]);
        // Wider: as wide, and in the middle of its height.
        t.touches(&[at(1, 0.0, 0.0), at(2, 1.0, 1.0)], 3.2);
        assert_eq!(taken(&log), ["fingers [0@0,500 1@3200,1500] false"]);
        // A shape that makes no sense is the guest's own.
        t.touches(&[at(1, 0.0, 0.0), at(2, 1.0, 1.0)], f64::NAN);
        assert_eq!(taken(&log), ["fingers [0@0,0 1@3200,2000] false"]);
    }

    #[test]
    fn six_fingers_are_five_and_the_pad_is_pressed_by_any_button() {
        let log = Log::default();
        let mut t = Translator::new(Pad(&log));
        t.button(1, true);
        let six: Vec<Touch> = (0..6).map(|i| at(i, 0.1 * i as f64, 0.5)).collect();
        t.touches(&six, 1.6);
        assert_eq!(taken(&log)[0].matches('@').count(), 5);
        // The Mac's right button, or its left, press the pad all the same; the fingers say which it is.
        t.button(2, true);
        assert!(taken(&log)[0].ends_with("] true"));
        t.button(1, true);
        t.button(2, false);
        taken(&log);
        t.button(1, false);
        assert!(taken(&log)[0].ends_with("] false"), "only when the last button is up");
    }

    #[test]
    fn a_touchpad_has_its_own_motion_scrolling_and_pinching() {
        let log = Log::default();
        let mut t = Translator::new(Pad(&log));
        t.button(1, true);
        t.motion(10.0, 5.0);
        t.scroll(1.0, 3.0);
        t.pinch(0.5, TouchPhase::Started);
        t.pinch(0.0, TouchPhase::Ended);
        assert!(taken(&log).is_empty(), "the Mac's own motion, scrolling and zoom are not told");
    }

    #[test]
    fn letting_go_lifts_the_fingers_and_the_button() {
        let log = Log::default();
        let mut t = Translator::new(Pad(&log));
        t.button(1, true);
        t.touches(&[at(1, 0.5, 0.5)], 1.6);
        t.button(1, true);
        taken(&log);
        t.release_all();
        assert_eq!(taken(&log), ["fingers [] false"]);
        assert!(!t.captured());
        t.release_all();
        assert!(taken(&log).is_empty());
        // Fingers on the Mac's trackpad while the mouse is free are the Mac's.
        t.touches(&[at(1, 0.5, 0.5)], 1.6);
        assert!(taken(&log).is_empty());
    }

    /// A tablet with a plain mouse beside it.
    struct Pair<'a>(&'a Log);

    impl Input for Pair<'_> {
        fn key(&self, _: u8, _: bool) {}
        fn mouse(&self, _: i8, _: i8, _: u8, _: i16) {
            panic!("the mouse beside a tablet is pushed, not moved");
        }
        fn absolute(&self) -> bool {
            true
        }
        fn pointer(&self, x: u16, y: u16, _: u8, _: i16, _: i16) {
            self.0 .0.borrow_mut().push(format!("at {x} {y}"));
        }
        fn push(&self, dx: i8, dy: i8) {
            self.0 .0.borrow_mut().push(format!("push {dx} {dy}"));
        }
        fn type_keys(&self, _: Vec<Stroke>) {}
    }

    #[test]
    fn only_motion_into_the_edge_the_pointer_is_on_pushes() {
        assert_eq!(edge_push((0, 100), (-5.0, 3.0)), (-5.0, 0.0));
        assert_eq!(edge_push((POINTER_MAX, POINTER_MAX), (5.0, 3.0)), (5.0, 3.0));
        assert_eq!(edge_push((POINTER_MAX, 0), (-5.0, -3.0)), (0.0, -3.0));
        assert_eq!(edge_push((0, 100), (5.0, 3.0)), (0.0, 0.0));
        assert_eq!(edge_push((100, 200), (-9.0, 9.0)), (0.0, 0.0));
    }

    #[test]
    fn pushing_an_edge_in_immersive_mode_moves_the_mouse_beside_the_tablet() {
        let log = Log::default();
        let mut t = Translator::new(Pair(&log));
        t.set_immersive(true);
        t.moved((0, 500));
        taken(&log);
        t.motion(-4.0, 7.0);
        t.motion(-2.5, 0.0);
        t.motion(3.0, 0.0);
        assert_eq!(taken(&log), ["push -4 0", "push -2 0"]);
        // The half left over is not carried to a push far from now.
        t.moved((20, 500));
        t.motion(-1.0, 0.0);
        t.moved((0, 500));
        taken(&log);
        t.motion(-0.6, 0.0);
        assert_eq!(taken(&log), Vec::<String>::new());
        // A long push is sent in steps a mouse report holds.
        t.motion(-300.0, 0.0);
        assert_eq!(taken(&log), ["push -127 0", "push -127 0", "push -46 0"]);
    }

    #[test]
    fn nothing_is_pushed_in_the_middle_of_the_screen_or_outside_immersive_mode() {
        let log = Log::default();
        let mut t = Translator::new(Pair(&log));
        t.moved((0, 0));
        taken(&log);
        t.motion(-10.0, -10.0);
        assert_eq!(taken(&log), Vec::<String>::new(), "not immersive");
        t.set_immersive(true);
        t.moved((16000, 16000));
        taken(&log);
        t.motion(-10.0, 10.0);
        assert_eq!(taken(&log), Vec::<String>::new(), "in the middle");
        t.moved((POINTER_MAX, 16000));
        taken(&log);
        t.motion(10.0, 10.0);
        assert_eq!(taken(&log), ["push 10 0"]);
        // A tablet alone is never given a push.
        let log = Log::default();
        let mut t = Translator::new(Tablet(&log));
        t.set_immersive(true);
        t.moved((0, 0));
        taken(&log);
        t.motion(-5.0, -5.0);
        assert_eq!(taken(&log), Vec::<String>::new());
    }
}
