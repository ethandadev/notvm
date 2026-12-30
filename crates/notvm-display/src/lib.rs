//! A native window showing the guest's framebuffer, and another for each monitor it has beside the first.
//!
//! The framebuffer says when its picture changes. Frames made by the GPU are shown as they are, others are copied;
//! before the guest has a display driver, nothing can be noticed, so it is copied about 120 times a second. macOS only
//! allows windows on the main thread, so [`run`] must be called there, with the VM running on other threads.

pub mod desktop;
pub mod fan_noise;
mod grab;
mod immersive;
mod input;
mod layer;
pub mod lid;
pub mod live;
mod mackeys;
mod pace;
pub mod place;
pub mod record;
mod screen;
mod shortcuts;
mod text;
mod touches;
mod view;
mod vsync;

pub use input::{CommandKey, Finger, Input, MOST_FINGERS, POINTER_MAX, TOUCH_HEIGHT, TOUCH_WIDTH};
pub use shortcuts::{Chord, Shortcuts};
pub use text::{chord, key_events, keystrokes, Layout, Stroke, Typing};

use desktop::Desktop;
use grab::Pointer;
use immersive::{Fit, Immersive};
use input::{guest_position, on_picture, Action, Translator};
use lid::{Lid, Move};
use notvm_core::fb::Framebuffer;
use objc2::{class, msg_send};
use place::{Keeper, Kept, Monitor, Place};
use screen::Screen;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use view::Zoom;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{DeviceEvent, DeviceId, ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::Key;
use winit::platform::macos::{EventLoopBuilderExtMacOS, WindowAttributesExtMacOS};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId, WindowLevel};

const FRAME: Duration = Duration::from_micros(8_333);
/// How long a window has to keep its size before the guest is asked to take it on.
const SETTLE: Duration = Duration::from_millis(400);
/// How long the words about the shortcuts stay.
const HINT: Duration = Duration::from_secs(5);
/// How often the window looks how often its screen refreshes, and immersive mode whether the display has changed or the
/// keyboard has been allowed.
const LOOK: Duration = Duration::from_secs(1);
/// The longest the window sleeps when the guest says when its picture changes.
const IDLE: Duration = Duration::from_millis(100);
/// How long a window has to stay put before its place is kept.
const STAY: Duration = Duration::from_secs(1);

/// What can be asked of the window from another thread, through a [`Remote`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    /// Enter immersive mode, or leave it.
    Immersive(bool),
    /// Stay above all other windows, or no longer.
    OnTop(bool),
    /// Freeze the picture ([`live`]), or let it go.
    Live(bool),
    /// What Command is to the guest, from now on.
    CommandKey(CommandKey),
    /// Close like a laptop's lid ([`close_lid`]).
    CloseLid,
}

/// What was asked and the window has not come to yet, all of it and in order: it may not be open yet, and it looks
/// only a few times a second when nothing else goes on.
#[derive(Default)]
pub struct Remote(Mutex<Vec<Ask>>);

impl Remote {
    pub fn ask(&self, ask: Ask) {
        let mut asked = self.0.lock().unwrap();
        // The same again changes nothing.
        if asked.last() != Some(&ask) {
            asked.push(ask);
        }
    }

    fn take(&self) -> Vec<Ask> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

/// Have the windows that `remote` belongs to close like a laptop's lid, and say how long that takes: nothing with
/// Reduce Motion, when nothing moves.
pub fn close_lid(remote: &Remote) -> Duration {
    if lid::reduce_motion() {
        return Duration::ZERO;
    }
    remote.ask(Ask::CloseLid);
    // The window looks at `remote` at least this often.
    IDLE + lid::Move::Close.lasts()
}

/// The monitor, from 0, whose window last had the keyboard: the one of the machine's that is in front.
static FRONT: AtomicUsize = AtomicUsize::new(0);

/// Which of the machine's windows is in front, counted by the guest's monitors from 0; 0 without a window.
pub fn front_monitor() -> usize {
    FRONT.load(Ordering::Relaxed)
}

struct App<I> {
    input: Translator<I>,
    /// One for each of the guest's monitors, the first first.
    screens: Vec<Screen>,
    /// The window that last had the keyboard or the pointer, which the shortcuts and the mouse's capture act on.
    current: usize,
    title: String,
    fullscreen: bool,
    on_close: Box<dyn FnMut() -> String>,
    /// Pause the guest, or let it run again, and say whether it is now paused.
    on_pause: Box<dyn FnMut() -> bool>,
    /// Take the files dropped on a window together, and say what to tell the user about them.
    on_drop: Box<dyn FnMut(Vec<PathBuf>) -> String>,
    /// The files of a drop so far: each comes as an event of its own, all before the loop waits again.
    dropped: Vec<PathBuf>,
    /// Immersive mode, which is the first monitor's.
    immersive: Option<Immersive>,
    /// The picture that is held still, in one of the windows ([`live`]).
    frozen: Option<live::Frozen>,
    /// Enter immersive mode once this time has come.
    enter_at: Option<Instant>,
    shortcuts: Shortcuts,
    by_character: bool,
    display: Option<String>,
    fill_notch: bool,
    remote: Arc<Remote>,
    /// The windows stay above all other windows, but for immersive mode, which has a level of its own.
    on_top: bool,
    /// The size of the guest's screen before immersive mode.
    windowed: Option<(u32, u32)>,
    /// What immersive mode last fitted to.
    fit: Option<Fit>,
    /// Until when the words over a window stay, and which window.
    hint_until: Option<(Instant, usize)>,
    looked: Instant,
    ticked: Instant,
    /// The movement of the lid under way, and when it began.
    lid: Option<(Move, Instant)>,
    /// The machine is one that is resumed, so its windows open as a lid does.
    opening: bool,
    /// A window of several has lost the keyboard, which another of them may be about to get.
    blurred: bool,
    /// The keyboard has gone from one window to another with keys held, which may come up unseen.
    handed: bool,
    /// The window whose pointer is held for a tablet's guest ([`grab`]).
    locked: Option<usize>,
    /// Where in which window the Mac's pointer was last, to tell how far it moves.
    hovered: Option<(usize, (f64, f64))>,
    /// Wakes the loop, for the fingers on the trackpad.
    wake: winit::event_loop::EventLoopProxy<()>,
    /// Where the windows' places are kept, and what was read from there.
    keeper: Option<Keeper>,
    kept: Kept,
}

impl<I: Input> App<I> {
    /// Hold or free the host pointer to match the input state, and say how to change it in the titles.
    fn update_capture(&mut self) {
        let absolute = self.input.absolute();
        let captured = !absolute && self.input.captured();
        // A tablet's guest has the pointer held only while it looks around by the mouse.
        let grabbed = (absolute && self.input.grabbed()).then_some(self.current);
        if grabbed != self.locked {
            for (number, mode) in [(self.locked, CursorGrabMode::None), (grabbed, CursorGrabMode::Locked)] {
                let Some((window, _)) = number.and_then(|n| self.screens[n].window.as_ref()) else { continue };
                if let Err(e) = window.set_cursor_grab(mode) {
                    eprintln!("notvm: cannot capture the mouse: {e}");
                }
            }
            self.locked = grabbed;
        }
        if self.frozen.is_some() {
            return self.show_pointer();
        }
        for (number, screen) in self.screens.iter().enumerate() {
            let Some((window, _)) = &screen.window else { continue };
            let title = screen::title(&self.title, number);
            if absolute {
                // The guest draws its own pointer where the Mac's is, but for on a monitor it shows nothing on.
                let held = grabbed == Some(number);
                window.set_cursor_visible(!held && !screen.in_use());
                if held {
                    window.set_title(&format!("{title} - Control+Command releases the mouse"));
                } else if self.input.given_back() {
                    window.set_title(&format!("{title} - click and move to give the game the mouse"));
                } else {
                    window.set_title(&title);
                }
                continue;
            }
            let held = captured && number == self.current;
            let mode = if held { CursorGrabMode::Locked } else { CursorGrabMode::None };
            // Only one window can hold the pointer, and letting another go would let go of it.
            if held || number == self.current {
                if let Err(e) = window.set_cursor_grab(mode) {
                    eprintln!("notvm: cannot capture the mouse: {e}");
                }
            }
            window.set_cursor_visible(!held);
            let what = if self.input.touchpad() { "trackpad" } else { "mouse" };
            let hint = if captured {
                format!("Control+Command releases the {what}")
            } else {
                format!("click to capture the {what}")
            };
            window.set_title(&format!("{title} - {hint}"));
        }
    }

    /// The first time the mouse is captured, say over the picture how to have it back.
    fn explain_capture(&mut self) {
        // Immersive mode holds the mouse until it is left, and says so itself.
        if self.kept.told || self.immersive.is_some() || !(self.input.captured() || self.input.grabbed()) {
            return;
        }
        self.kept.told = true;
        if let Some(keeper) = &self.keeper {
            (keeper.tell)("told");
        }
        let what = if self.input.touchpad() { "trackpad" } else { "mouse" };
        self.hint(self.current, format!("Press ⌃⌘ (Control+Command) to release the {what}"));
    }

    fn set_zoom(&mut self, zoom: Zoom) {
        let number = self.current;
        if self.immersive.is_some() && number == 0 {
            return;
        }
        let screen = &mut self.screens[number];
        screen.zoom = zoom;
        if let Some((window, _)) = &screen.window {
            screen.resized = Some((window.inner_size(), Instant::now()));
        }
        screen.moved_at = Some(Instant::now());
        self.lay_out(number);
        self.hint(number, zoom.words().to_string());
    }

    /// What immersive mode fitted the window of `number` to, which is only ever the first.
    fn fit_of(&self, number: usize) -> Option<Fit> {
        self.fit.filter(|_| number == 0)
    }

    fn immersed(&self, number: usize) -> bool {
        number == 0 && self.immersive.is_some()
    }

    fn lay_out(&self, number: usize) {
        let (fit, immersed) = (self.fit_of(number), self.immersed(number));
        self.screens[number].lay_out(fit, immersed);
        if let Some(frozen) = self.frozen.as_ref().filter(|frozen| frozen.number == number) {
            self.screens[number].exact_area(fit, immersed).into_iter().for_each(|area| frozen.place(area));
        }
    }

    /// Note a picture's size, and lay it out again if that has changed.
    fn pictured(&mut self, number: usize, size: (u32, u32)) {
        if self.screens[number].picture != size {
            self.screens[number].picture = size;
            self.lay_out(number);
        }
    }

    /// Keep where a window is, unless it fills a screen, which is not a place to come back to.
    fn keep_place(&mut self, number: usize) {
        if self.immersed(number) || (number == 0 && self.enter_at.is_some()) {
            return;
        }
        let screen = &self.screens[number];
        let Some((window, _)) = &screen.window else { return };
        if window.fullscreen().is_some() || window.is_minimized() == Some(true) {
            return;
        }
        let (Some(monitor), Ok(corner)) = (window.current_monitor(), window.outer_position()) else { return };
        let scale = window.scale_factor();
        let corner = corner.to_logical::<f64>(scale);
        let size = window.inner_size().to_logical::<f64>(scale);
        let on = measured(&monitor);
        let all = all_measured(window.available_monitors());
        let on = all.into_iter().find(|m| (m.x, m.y) == (on.x, on.y)).unwrap_or(on);
        let place = Place::of(number, &on, (corner.x, corner.y), (size.width, size.height), screen.zoom);
        let line = place.line();
        for line in [line, Place::screen_line((screen.fb.width, screen.fb.height))] {
            self.kept.take(&line);
            if let Some(keeper) = &self.keeper {
                (keeper.tell)(&line);
            }
        }
    }

    fn act(&mut self, action: Action) {
        let number = self.current;
        match action {
            Action::ReleaseMouse => self.update_capture(),
            Action::Paste => self.paste(),
            Action::FullScreen => {
                if let Some((window, _)) = &self.screens[number].window {
                    let full = window.fullscreen().is_none().then_some(Fullscreen::Borderless(None));
                    window.set_fullscreen(full);
                }
            }
            Action::Zoom(zoom) => self.set_zoom(zoom),
            Action::Immersive if self.immersive.is_some() => self.leave(),
            Action::Immersive => self.enter(),
            Action::Pause => {
                let paused = (self.on_pause)();
                // A guest that stands still has no use for a pointer held for it.
                if paused && self.input.grabbed() {
                    self.input.release_all();
                    self.update_capture();
                }
                self.hint_until = None;
                let resume = format!("Paused. {} carries on.", self.shortcuts.pause.symbols());
                for screen in &self.screens {
                    screen.say(paused.then_some(resume.as_str()));
                }
            }
            Action::Live => self.freeze(true),
            Action::ShutDown => {
                self.title = (self.on_close)();
                self.update_capture();
                let again = format!("Shutting down. {} again cuts the power.", self.shortcuts.shut_down.symbols());
                self.hint(number, again);
            }
            Action::CopyScreen => {
                if let Err(e) = copy_picture(&self.screens[number].fb) {
                    eprintln!("notvm: cannot copy the screen: {e}");
                }
            }
        }
    }

    /// Say something over a window for a few seconds.
    fn hint(&mut self, number: usize, text: String) {
        if let Some((_, before)) = self.hint_until.filter(|&(_, before)| before != number) {
            self.screens[before].say(None);
        }
        self.hint_until = Some((Instant::now() + HINT, number));
        self.screens[number].say(Some(&text));
    }

    fn enter(&mut self) {
        self.thaw();
        let Some((window, _)) = &self.screens[0].window else { return };
        if self.immersive.is_some() {
            return;
        }
        // macOS's own full screen has to be left first, which takes it a moment.
        if window.fullscreen().is_some() {
            window.set_fullscreen(None);
            self.enter_at = Some(Instant::now() + Duration::from_secs(1));
            return;
        }
        self.immersive = Immersive::enter(window, self.display.as_deref(), self.fill_notch);
        if self.immersive.is_none() {
            eprintln!("notvm: cannot enter immersive mode: no display");
            return;
        }
        self.current = 0;
        self.input.set_immersive(true);
        if let Some(immersive) = self.immersive.as_ref().filter(|_| self.input.media_keys()) {
            let wake = self.wake.clone();
            immersive.take_media_keys(Box::new(move || {
                let _ = wake.send_event(());
            }));
        }
        self.update_capture();
        self.windowed = Some(self.screens[0].fb.picture_size());
        self.screens[0].resized = None;
        self.refit();
        self.explain();
    }

    /// The words shown on the way in.
    fn explain(&mut self) {
        let Shortcuts { immersive, pause, shut_down } = self.shortcuts;
        let mut text = format!(
            "{} leaves immersive mode\n{} pauses · {} shuts down",
            immersive.symbols(),
            pause.symbols(),
            shut_down.symbols()
        );
        if self.immersive.as_ref().is_some_and(|i| !i.has_keyboard()) {
            text.push_str(
                "\n\nFor macOS shortcuts to reach the machine too, allow notvm in\n\
                 System Settings › Privacy & Security › Accessibility.",
            );
        }
        self.hint(0, text);
    }

    fn leave(&mut self) {
        self.thaw();
        self.enter_at = None;
        let Some(immersive) = self.immersive.take() else { return };
        immersive.exit();
        // Leaving puts back the level there was on the way in, which may have been asked to change since.
        self.set_level();
        self.fit = None;
        // The size the guest had, without waiting for the window to settle.
        if let Some((width, height)) = self.windowed.take() {
            self.screens[0].fb.resize(width, height);
        }
        self.input.set_immersive(false);
        self.lay_out(0);
        self.hint_until = None;
        self.screens[0].say(None);
        self.update_capture();
    }

    /// Have the machine's windows stay above the others, or not. Immersive mode's own level is left alone, which only
    /// the first can have.
    fn set_level(&self) {
        let level = if self.on_top { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal };
        for (number, screen) in self.screens.iter().enumerate() {
            if let Some((window, _)) = screen.window.as_ref().filter(|_| !self.immersed(number)) {
                window.set_window_level(level);
            }
        }
    }

    /// Follow the display: its size, scale and notch.
    fn refit(&mut self) {
        let Some(fit) = self.immersive.as_mut().and_then(Immersive::fit) else { return };
        self.fit = Some(fit);
        if let Some((_, layer)) = &self.screens[0].window {
            layer.arrange(fit.top);
        }
        // At once: there is no dragging of a window's edge to wait out.
        self.screens[0].fb.resize(fit.width, fit.height);
    }

    /// Show the lid where it has got to, and say when to look again.
    fn swing(&mut self, now: Instant) -> Option<Instant> {
        let (movement, began) = self.lid?;
        let mut since = now.saturating_duration_since(began);
        // A lid that has closed stays closed: the machine is about to end.
        let held = movement == Move::Close && since >= movement.lasts();
        if held {
            since = movement.lasts() - Duration::from_millis(1);
        }
        let lid = Lid::at(movement, since, false);
        self.screens.iter().for_each(|screen| screen.pose(lid));
        if lid.is_none() {
            self.lid = None;
        }
        (lid.is_some() && !held).then(|| now + FRAME)
    }

    /// The things to do as time passes.
    fn tend(&mut self, now: Instant) {
        // A long gap is the Mac having slept: whatever was held down then is not any more.
        if now - self.ticked > Duration::from_secs(5) {
            self.input.release_all();
            if self.immersive.is_some() {
                self.input.set_immersive(self.current == 0);
            }
            self.update_capture();
        }
        self.ticked = now;
        self.tend_frozen();
        // On a monitor the guest shows nothing on, it draws no pointer either.
        let hide = if self.input.absolute() { self.screens[0].in_use() } else { self.input.captured() };
        if let Some(immersive) = &mut self.immersive {
            immersive.hide_pointer(hide && self.frozen.is_none());
        }
        for ask in self.remote.take() {
            match ask {
                Ask::Immersive(true) => self.enter(),
                Ask::Immersive(false) => self.leave(),
                Ask::OnTop(on) => {
                    self.on_top = on;
                    self.set_level();
                }
                Ask::Live(true) if self.frozen.is_some() => {}
                Ask::Live(true) => self.freeze(false),
                Ask::Live(false) => self.thaw(),
                Ask::CommandKey(way) => self.input.set_command_key(way),
                Ask::CloseLid => self.lid = Some((Move::Close, now)),
            }
        }
        if self.enter_at.is_some_and(|at| now >= at) {
            self.enter_at = None;
            self.enter();
        }
        let look = now - self.looked >= LOOK;
        if look {
            self.looked = now;
            self.screens.iter_mut().for_each(Screen::pace_to_screen);
        }
        if look && self.immersive.is_some() {
            self.refit();
            if let Some(immersive) = &mut self.immersive {
                immersive.retry_keyboard();
            }
        }
        for number in 0..self.screens.len() {
            if self.screens[number].moved_at.is_some_and(|at| now >= at + STAY) {
                self.screens[number].moved_at = None;
                self.keep_place(number);
            }
        }
        if let Some((_, number)) = self.hint_until.filter(|&(until, _)| now >= until) {
            self.hint_until = None;
            self.screens[number].say(None);
        }
    }

    fn paste(&mut self) {
        match clipboard() {
            Ok(text) => {
                let skipped = self.input.paste(&text);
                if skipped > 0 {
                    eprintln!("notvm: {skipped} pasted characters have no key on the guest's layout (--guest-layout) and were left out");
                }
            }
            Err(e) => eprintln!("notvm: cannot paste: {e}"),
        }
    }

    /// The user did something, which the screen is likely to answer: look at it soon again.
    fn stir(&mut self) {
        let now = Instant::now();
        self.screens.iter_mut().for_each(|screen| screen.stir(now));
    }

    fn number_of(&self, id: WindowId) -> Option<usize> {
        self.screens.iter().position(|s| s.window.as_ref().is_some_and(|(w, _)| w.id() == id))
    }

    /// Whether the guest shows nothing on any monitor.
    fn asleep(&self) -> bool {
        self.screens.iter().all(|screen| screen.fb.source().is_none())
    }

    /// The pointer is at `position` in the window of `number`, or beyond it.
    fn pointed(&mut self, number: usize, position: (f64, f64)) {
        // With every monitor off there is no desktop to have a place in: the window says one, so that the guest sees
        // the pointer move and wakes.
        if self.screens.len() == 1 || self.asleep() {
            let screen = &self.screens[number];
            let Some((window, _)) = &screen.window else { return };
            let area = screen.picture_area(window.inner_size(), self.fit_of(number), self.immersed(number));
            let picture = (f64::from(screen.picture.0), f64::from(screen.picture.1));
            let at = (position.0 - area.x, position.1 - area.y);
            self.input.moved(guest_position((area.width, area.height), picture, at));
            return;
        }
        // Dragged out of its window, the pointer may be over another of the machine's, which then says where it is.
        let Some((number, position)) = self.under(number, position) else { return };
        let screen = &self.screens[number];
        let Some((window, _)) = &screen.window else { return };
        let size = window.inner_size();
        let area = screen.picture_area(size, self.fit_of(number), self.immersed(number));
        let within =
            (0.0..f64::from(size.width)).contains(&position.0) && (0.0..f64::from(size.height)).contains(&position.1);
        let picture = (f64::from(screen.picture.0), f64::from(screen.picture.1));
        let (at, scale) = on_picture((area.width, area.height), picture, (position.0 - area.x, position.1 - area.y));
        if let Some(place) = Desktop::read(&self.screens[0].fb).pointer(number, at, scale, within) {
            self.input.moved(place);
        }
    }

    /// Which window the pointer is over, and where in it: the one that said so if it is within it, or else another of
    /// the machine's that it is over, or else still the one that said so, beyond its edge.
    fn under(&self, number: usize, position: (f64, f64)) -> Option<(usize, (f64, f64))> {
        let from = &self.screens[number];
        let (window, _) = from.window.as_ref()?;
        let size = window.inner_size();
        let within =
            (0.0..f64::from(size.width)).contains(&position.0) && (0.0..f64::from(size.height)).contains(&position.1);
        if within {
            return Some((number, position));
        }
        let (Some(here), scale) = (from.content(), window.scale_factor()) else { return Some((number, position)) };
        // In points from the main screen's corner, which every window's place is counted from.
        let at = (here.x + position.0 / scale, here.y + position.1 / scale);
        for (other, screen) in self.screens.iter().enumerate().filter(|&(other, _)| other != number) {
            let Some((theirs, _)) = &screen.window else { continue };
            // One that fills the display this one is on is on a Space of its own, out of sight.
            let hidden = theirs.is_minimized() == Some(true)
                || (theirs.fullscreen().is_some() && theirs.current_monitor() == window.current_monitor());
            let Some(area) = screen.content().filter(|_| !hidden) else { continue };
            let (x, y) = (at.0 - area.x, at.1 - area.y);
            if (0.0..area.width).contains(&x) && (0.0..area.height).contains(&y) {
                let scale = theirs.scale_factor();
                return Some((other, (x * scale, y * scale)));
            }
        }
        Some((number, position))
    }

    /// The Mac's pointer is at `position` in the window of `number`: enough of that with the guest's pointer hidden,
    /// and it is held ([`grab`]).
    fn hovering(&mut self, number: usize, position: (f64, f64)) {
        self.watch_pointer();
        let last = self.hovered.replace((number, position));
        let Some((window, _)) = &self.screens[number].window else { return };
        let size = window.inner_size();
        let within =
            (0.0..f64::from(size.width)).contains(&position.0) && (0.0..f64::from(size.height)).contains(&position.1);
        let Some((_, from)) = last.filter(|&(at, _)| at == number && within && window.has_focus()) else { return };
        let distance = (position.0 - from.0).hypot(position.1 - from.1);
        if self.input.hover(distance, Instant::now()) {
            self.current = number;
            self.update_capture();
            self.explain_capture();
        }
    }

    /// Note what the guest shows of a pointer, which may give the Mac's back.
    fn watch_pointer(&mut self) {
        if !self.input.absolute() {
            return;
        }
        let pointer = if self.asleep() {
            Pointer::NoScreen
        } else if self.screens.iter().any(|screen| screen.fb.shows_cursor()) {
            Pointer::Shown
        } else {
            Pointer::Hidden
        };
        let given_back = self.input.given_back();
        let lets_go = self.input.guest_pointer(pointer, Instant::now());
        if lets_go || given_back != self.input.given_back() {
            self.update_capture();
        }
        if lets_go {
            self.follow_guest();
        }
    }

    /// Put the Mac's pointer where the guest's is, having held it, so that neither jumps when it moves next.
    fn follow_guest(&mut self) {
        self.hovered = None;
        let Some((number, cursor)) = self
            .screens
            .iter()
            .enumerate()
            .find_map(|(n, screen)| Some((n, screen.fb.cursor().filter(|_| screen.fb.shows_cursor())?)))
        else {
            return;
        };
        let screen = &self.screens[number];
        let Some((window, _)) = &screen.window else { return };
        // Someone who has gone to another program keeps the pointer where it is.
        if !self.screens.iter().any(|s| s.window.as_ref().is_some_and(|(w, _)| w.has_focus())) {
            return;
        }
        let (width, height) = screen.fb.picture_size();
        // The cursor's place is its picture's corner, which may be off the screen's left or top.
        let at = |corner: u32, hot: u32, size: u32| corner.wrapping_add(hot).min(size.saturating_sub(1));
        let (x, y) = (at(cursor.x, cursor.hot_x, width), at(cursor.y, cursor.hot_y, height));
        let area = screen.picture_area(window.inner_size(), self.fit_of(number), self.immersed(number));
        let on = |at: u32, size: u32, from: f64, shown: f64| from + (f64::from(at) + 0.5) * shown / f64::from(size);
        let position = PhysicalPosition::new(on(x, width, area.x, area.width), on(y, height, area.y, area.height));
        if let Err(e) = window.set_cursor_position(position) {
            eprintln!("notvm: cannot move the pointer: {e}");
        }
        if let Some(place) = Desktop::read(&self.screens[0].fb).pixel(number, (x, y)) {
            self.input.moved(place);
        }
    }

    /// The window of `number` got the keyboard, or lost it.
    fn focused(&mut self, number: usize, focused: bool) {
        let immersed = self.immersed(number);
        if let Some(immersive) = self.immersive.as_mut().filter(|_| immersed) {
            immersive.focus(focused);
        }
        if focused {
            self.current = number;
            FRONT.store(number, Ordering::Relaxed);
        }
        // Going from one of the machine's windows to another is not leaving it: the keys held stay held.
        if self.screens.len() > 1 && !focused {
            self.blurred = true;
            return;
        }
        if focused && std::mem::take(&mut self.blurred) {
            self.handed = true;
            if self.immersive.is_some() {
                self.input.set_immersive(number == 0);
            }
        } else {
            self.input.release_all();
            self.input.focus(focused);
            if self.immersive.is_some() {
                self.input.set_immersive(focused && number == 0);
            }
        }
        self.update_capture();
        if let Some(frozen) = self.frozen.as_ref().filter(|frozen| focused && frozen.number == number) {
            frozen.focus();
        }
    }

    /// Let go of a modifier that came up unseen after [`App::focused`] handed the keyboard on: each window of winit's
    /// only says a modifier is released if the same window saw it pressed.
    fn check_modifiers(&mut self) {
        // In immersive mode the keys come by way of an event tap, ahead of which the Mac's flags are not known to be.
        if !self.handed || self.immersive.as_ref().is_some_and(|i| self.current == 0 && i.has_keyboard()) {
            return;
        }
        // SAFETY: a class method that only reads the keyboard's state.
        let flags: usize = unsafe { msg_send![class!(NSEvent), modifierFlags] };
        self.handed = self.input.release_modifiers(flags);
    }

    /// The keyboard has gone from the machine's windows altogether.
    fn left(&mut self) {
        if !std::mem::take(&mut self.blurred) {
            return;
        }
        self.input.release_all();
        self.input.focus(false);
        if self.immersive.is_some() {
            self.input.set_immersive(false);
        }
        self.update_capture();
    }

    /// Open the window of the guest's monitor `number`, and say whether it has a display of the Mac's to itself.
    fn open(&mut self, event_loop: &ActiveEventLoop, number: usize) {
        let screen = &self.screens[number];
        let size = (screen.fb.width, screen.fb.height);
        // One window pixel per guest pixel, which on a Retina display is half the size in points.
        let attributes = Window::default_attributes()
            .with_title(screen::title(&self.title, number))
            .with_inner_size(PhysicalSize::new(size.0, size.1));
        // macOS would otherwise make tabs of them for someone who prefers tabs, with one monitor in sight at a time.
        let attributes = attributes.with_tabbing_identifier(&format!("notvm-monitor-{number}"));
        let window = event_loop.create_window(attributes).expect("cannot open a window");
        let monitors = all_measured(event_loop.available_monitors());
        let scale = window.scale_factor();
        let bar = f64::from(window.outer_size().height.saturating_sub(window.inner_size().height)) / scale;
        let mut own = number == 0;
        if let Some((monitor, place)) = self.kept.open(number, &monitors, bar, size) {
            // The size first, since a new size can move the corner.
            let _ = window.request_inner_size(LogicalSize::new(place.width, place.height));
            window.set_outer_position(LogicalPosition::new(monitor.x + place.x, monitor.y + place.y));
            self.screens[number].zoom = place.zoom;
            let taken = self.screens[..number].iter().any(|s| {
                let on = s.window.as_ref().and_then(|(w, _)| w.current_monitor());
                on.is_some_and(|m| {
                    let m = measured(&m);
                    (m.x, m.y) == (monitor.x, monitor.y)
                })
            });
            own |= !taken;
        } else if number > 0 {
            if let Some((on, corner, first)) = self.first_window(&monitors) {
                let size = window.inner_size().to_logical::<f64>(scale);
                let size = (size.width, size.height);
                let (_, at, alone) = place::beside(&monitors, (on, corner, first), number, size);
                window.set_outer_position(LogicalPosition::new(at.0, at.1));
                own = alone;
            }
        }
        // Only now: the size and place above are a window's, and full screen then opens on that monitor. Two on one
        // display would each want it to itself.
        if self.fullscreen && own {
            window.set_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        self.screens[number].show_first(window);
        let Some((window, _)) = &self.screens[number].window else { return };
        // Dead keys and input methods are the Mac's, and the guest is typed what they made.
        window.set_ime_allowed(self.by_character);
        if self.input.touchpad() {
            let wake = self.wake.clone();
            if let Err(e) = touches::install(window, move || {
                let _ = wake.send_event(());
            }) {
                eprintln!("notvm: the trackpad's fingers cannot be had: {e}");
            }
        }
        // The other windows hear of the pointer too, not only the one with the keyboard.
        if self.screens.len() > 1 {
            layer::follow_pointer(window);
        }
    }

    /// The first window's monitor among `monitors`, its corner and its size, in points.
    fn first_window(&self, monitors: &[Monitor]) -> Option<place::First> {
        let (window, _) = self.screens[0].window.as_ref()?;
        let on = measured(&window.current_monitor()?);
        let on = monitors.iter().position(|m| (m.x, m.y) == (on.x, on.y))?;
        let scale = window.scale_factor();
        let corner = window.outer_position().ok()?.to_logical::<f64>(scale);
        let size = window.outer_size().to_logical::<f64>(scale);
        Some((on, (corner.x, corner.y), (size.width, size.height)))
    }
}

impl<I: Input> ApplicationHandler for App<I> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.screens[0].window.is_some() {
            return;
        }
        for number in 0..self.screens.len() {
            self.open(event_loop, number);
        }
        // The first is the one in front.
        if let Some((window, _)) = self.screens[0].window.as_ref().filter(|_| self.screens.len() > 1) {
            window.focus_window();
        }
        self.screens.iter_mut().for_each(Screen::pace_to_screen);
        self.update_capture();
        if std::mem::take(&mut self.opening) && !lid::reduce_motion() {
            let now = Instant::now();
            self.lid = Some((Move::Open, now));
            self.swing(now);
        }
    }

    fn window_event(&mut self, _event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(number) = self.number_of(id) else { return };
        // The window being redrawn is not the user.
        if !matches!(event, WindowEvent::RedrawRequested) {
            self.stir();
        }
        if self.frozen.is_some() && live::withheld(&event) {
            return;
        }
        match event {
            // Any of the windows is the machine's: closing it asks the machine to shut down.
            WindowEvent::CloseRequested => {
                self.title = (self.on_close)();
                self.update_capture();
            }
            WindowEvent::DroppedFile(path) => {
                self.current = number;
                self.dropped.push(path);
            }
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } => {
                self.current = number;
                if let Some(code) = mackeys::key_code(event.physical_key) {
                    let typed = match event.key_without_modifiers() {
                        Key::Character(c) => c.chars().next(),
                        _ => None,
                    };
                    let down = event.state == ElementState::Pressed;
                    // What the Mac made of the press, for the keys that are sent by what they type.
                    let text = event.text.as_deref().filter(|_| down);
                    if let Some(action) = self.input.key_typing(code, typed, text, event.repeat, down) {
                        self.act(action);
                    }
                }
            }
            // Text the Mac made of several key presses (an accent and a letter, or an input method's choice).
            WindowEvent::Ime(Ime::Commit(text)) => {
                let skipped = self.input.paste(&text);
                if skipped > 0 {
                    eprintln!("notvm: {skipped} typed characters have no key on the guest's layout (--guest-layout, --unicode-input) and were left out");
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let bit = match button {
                    MouseButton::Left => 1,
                    MouseButton::Right => 2,
                    MouseButton::Middle => 4,
                    _ => return,
                };
                let down = state == ElementState::Pressed;
                // A press on a monitor the guest shows nothing on would land wherever its pointer was left.
                // With every monitor off, as when the guest's screens sleep, a press anywhere is to wake it.
                if down && self.input.absolute() && !self.screens[number].in_use() && !self.asleep() {
                    return;
                }
                self.watch_pointer();
                // The capture goes to the window clicked.
                if down && !self.input.captured() {
                    self.current = number;
                }
                if self.input.button(bit, down) {
                    self.update_capture();
                    self.explain_capture();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (x, y) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (f64::from(x), f64::from(y)),
                    MouseScrollDelta::PixelDelta(p) => (p.x / 40.0, p.y / 40.0), // trackpads report pixels
                };
                // The Mac counts how far the page moves; a wheel counts the way the view does, which across is the
                // opposite.
                self.input.scroll(-x, y);
            }
            WindowEvent::PinchGesture { delta, phase, .. } => self.input.pinch(delta, phase),
            WindowEvent::CursorMoved { position, .. } => {
                self.hovering(number, (position.x, position.y));
                self.pointed(number, (position.x, position.y));
            }
            // In immersive mode the display says what size the guest should be, not the window.
            WindowEvent::Resized(size) if size.width > 0 && size.height > 0 && !self.immersed(number) => {
                self.screens[number].resized = Some((size, Instant::now()));
                self.screens[number].moved_at = Some(Instant::now());
                self.lay_out(number);
            }
            WindowEvent::Moved(_) => self.screens[number].moved_at = Some(Instant::now()),
            WindowEvent::Focused(focused) => self.focused(number, focused),
            WindowEvent::Occluded(hidden) => self.screens[number].hidden = hidden,
            _ => {}
        }
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        self.stir();
        if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event {
            if self.frozen.is_some() {
                return;
            }
            self.input.motion(dx, dy);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.left();
        self.check_modifiers();
        self.watch_pointer();
        if !self.dropped.is_empty() {
            let what = (self.on_drop)(std::mem::take(&mut self.dropped));
            self.hint(self.current, what);
        }
        let now = Instant::now();
        for (usage, down) in immersive::for_guest(immersive::take_media(), self.frozen.is_some()) {
            self.input.media(usage, down);
            self.stir();
        }
        if let Some(fingers) = touches::take().filter(|_| self.frozen.is_none()) {
            self.input.touches(&fingers.touches, fingers.aspect);
            self.stir();
        }
        self.tend(now);
        // The loop sleeps until the earliest of the windows' turns, so that a still one costs no wake-ups.
        let mut wake: Option<Instant> = self.swing(now);
        let mut lit = false;
        for number in 0..self.screens.len() {
            let screen = &mut self.screens[number];
            screen.settle(now);
            let (next, picture) = screen.draw(now);
            lit |= screen.lit_changed();
            wake = Some(wake.map_or(next, |other| other.min(next)));
            self.pictured(number, picture);
        }
        if lit {
            self.update_capture();
        }
        if let Some(wake) = wake {
            event_loop.set_control_flow(ControlFlow::WaitUntil(wake));
        }
    }
}

/// Every monitor there is, with those of one kind told apart.
fn all_measured(monitors: impl Iterator<Item = winit::monitor::MonitorHandle>) -> Vec<Monitor> {
    let mut all: Vec<Monitor> = monitors.map(|m| measured(&m)).collect();
    place::tell_apart(&mut all);
    all
}

/// A monitor in points, each counted by its own density, as macOS arranges them.
fn measured(monitor: &winit::monitor::MonitorHandle) -> Monitor {
    let scale = monitor.scale_factor();
    let corner = monitor.position().to_logical::<f64>(scale);
    let size = monitor.size().to_logical::<f64>(scale);
    Monitor {
        name: monitor.name().unwrap_or_default(),
        x: corner.x,
        y: corner.y,
        width: size.width,
        height: size.height,
        scale,
        nth: 0,
    }
}

/// The most that one paste types.
const PASTE_LIMIT: usize = 16 << 10;

/// Put a picture of the screen on the Mac's clipboard.
fn copy_picture(fb: &Framebuffer) -> Result<(), String> {
    let file = std::env::temp_dir().join(format!("notvm-screen-{}.png", std::process::id()));
    std::fs::write(&file, fb.to_png()).map_err(|e| e.to_string())?;
    // The path is handed over as an argument, so that nothing in it is read as script.
    let script = "on run argv\nset the clipboard to (read (POSIX file (item 1 of argv)) as «class PNGf»)\nend run";
    let status = Command::new("osascript").arg("-e").arg(script).arg(&file).status().map_err(|e| e.to_string());
    let _ = std::fs::remove_file(&file);
    match status? {
        status if status.success() => Ok(()),
        status => Err(format!("osascript {status}")),
    }
}

/// The text on the host clipboard.
fn clipboard() -> Result<String, String> {
    let out = Command::new("pbpaste").env("LANG", "en_US.UTF-8").output().map_err(|e| e.to_string())?;
    if out.stdout.len() > PASTE_LIMIT {
        return Err(format!("the clipboard holds more than {} KiB", PASTE_LIMIT >> 10));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// What the window is called, and how it opens.
pub struct Looks {
    pub title: String,
    pub fullscreen: bool,
    /// Open in immersive mode.
    pub immersive: bool,
    /// The name of the display for immersive mode, as macOS shows it; otherwise the window's.
    pub display: Option<String>,
    /// In immersive mode, give the guest the strips beside a notch too, rather than leave them black.
    pub fill_notch: bool,
    pub shortcuts: Shortcuts,
    /// What Command is to the guest.
    pub command_key: CommandKey,
    /// Send what keys type on the Mac as the keys that type it on the guest's layout.
    pub by_character: bool,
    /// By which another thread asks things of the window.
    pub remote: Arc<Remote>,
    /// The machine is resumed rather than started: its windows open as a laptop's lid does.
    pub resumed: bool,
}

/// Show `fb` in a window, and each monitor beside it in another, until the process exits, sending keyboard and mouse input to `input`. `on_close` is called
/// when the user closes a window or presses the shortcut to shut down; if it returns, what it returns becomes the
/// window's title. `on_pause` is called for the shortcut to pause, and `on_drop` with the files dropped on the window together.
pub fn run(
    fb: Arc<Framebuffer>,
    looks: Looks,
    input: impl Input,
    on_close: impl FnMut() -> String + 'static,
    on_pause: impl FnMut() -> bool + 'static,
    on_drop: impl FnMut(Vec<PathBuf>) -> String + 'static,
) -> Result<(), String> {
    // No application menu: its shortcuts (Command+Q and friends) belong to the guest.
    let event_loop = EventLoop::builder().with_default_menu(false).build().map_err(|e| e.to_string())?;
    let wake = event_loop.create_proxy();
    let monitors: Vec<Arc<Framebuffer>> = std::iter::once(fb.clone()).chain(fb.other_monitors()).collect();
    for monitor in &monitors {
        let proxy = wake.clone();
        monitor.listen(Box::new(move || {
            let _ = proxy.send_event(());
        }));
    }
    let mut translator = Translator::new(input);
    translator.set_shortcuts(looks.shortcuts);
    translator.set_command_key(looks.command_key);
    translator.set_by_character(looks.by_character);
    let now = Instant::now();
    let keeper = place::keeper();
    let kept = keeper.as_ref().map(|k| place::read(&k.file)).unwrap_or_default();
    let mut app = App {
        keeper,
        kept,
        input: translator,
        screens: monitors.into_iter().enumerate().map(|(n, fb)| Screen::new(fb, n == 0, now)).collect(),
        current: 0,
        on_pause: Box::new(on_pause),
        on_drop: Box::new(on_drop),
        dropped: Vec::new(),
        immersive: None,
        frozen: None,
        // Once the window has had a moment to appear.
        enter_at: looks.immersive.then(|| now + Duration::from_millis(300)),
        shortcuts: looks.shortcuts,
        by_character: looks.by_character,
        display: looks.display,
        fill_notch: looks.fill_notch,
        remote: looks.remote,
        on_top: false,
        windowed: None,
        fit: None,
        hint_until: None,
        looked: now,
        ticked: now,
        blurred: false,
        lid: None,
        opening: looks.resumed,
        handed: false,
        locked: None,
        hovered: None,
        title: looks.title,
        fullscreen: looks.fullscreen && !looks.immersive,
        on_close: Box::new(on_close),
        wake: wake.clone(),
    };
    event_loop.run_app(&mut app).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The app tells a machine the Command key and Keep on Top within a moment of each other.
    #[test]
    fn everything_asked_of_the_window_is_kept_in_order_until_it_looks() {
        let remote = Remote::default();
        let asked = [Ask::OnTop(true), Ask::CommandKey(CommandKey::Auto), Ask::Live(true), Ask::Live(false)];
        for ask in asked {
            remote.ask(ask);
            remote.ask(ask);
        }
        assert_eq!(remote.take(), asked);
        assert!(remote.take().is_empty());
    }
}
