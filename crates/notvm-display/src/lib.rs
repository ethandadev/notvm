//! A native window showing the guest's framebuffer.
//!
//! The framebuffer says when its picture changes. Frames made by the GPU are shown as they are, others are copied;
//! before the guest has a display driver, nothing can be noticed, so it is copied about 120 times a second. macOS only
//! allows windows on the main thread, so [`run`] must be called there, with the VM running on other threads.

pub mod fan_noise;
mod immersive;
mod input;
mod layer;
pub mod lid;
mod mackeys;
mod pace;
pub mod place;
pub mod record;
mod shortcuts;
mod text;
mod touches;
mod view;
mod vsync;

pub use input::{Finger, Input, MOST_FINGERS, POINTER_MAX, TOUCH_HEIGHT, TOUCH_WIDTH};
pub use shortcuts::{Chord, Shortcuts};
pub use text::{chord, key_events, keystrokes, Layout, Stroke, Typing};

use immersive::{Fit, Immersive};
use input::{guest_position, Action, Translator};
use layer::Layer;
use notvm_core::fb::Framebuffer;
use pace::{Pacer, Quiet};
use place::{Keeper, Kept, Monitor, Place};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use view::{Area, Zoom};
use vsync::Vsync;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalSize};
use winit::event::{DeviceEvent, DeviceId, ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::Key;
use winit::platform::macos::EventLoopBuilderExtMacOS;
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

/// What can be asked of the window from another thread, through [`Looks::remote`].
pub const IMMERSIVE_ON: u8 = 1;
pub const IMMERSIVE_OFF: u8 = 2;
pub const ON_TOP: u8 = 3;
pub const NOT_ON_TOP: u8 = 4;

struct App<I> {
    input: Translator<I>,
    fb: Arc<Framebuffer>,
    title: String,
    fullscreen: bool,
    on_close: Box<dyn FnMut() -> String>,
    /// Pause the guest, or let it run again, and say whether it is now paused.
    on_pause: Box<dyn FnMut() -> bool>,
    window: Option<(Window, Layer)>,
    /// Take the files dropped on the window together, and say what to tell the user about them.
    on_drop: Box<dyn FnMut(Vec<PathBuf>) -> String>,
    /// The files of a drop so far: each comes as an event of its own, all before the loop waits again.
    dropped: Vec<PathBuf>,
    immersive: Option<Immersive>,
    /// Enter immersive mode once this time has come.
    enter_at: Option<Instant>,
    shortcuts: Shortcuts,
    by_character: bool,
    display: Option<String>,
    fill_notch: bool,
    remote: Arc<AtomicU8>,
    /// The window stays above all other windows, but for immersive mode, which has a level of its own.
    on_top: bool,
    /// The size of the guest's screen before immersive mode.
    windowed: Option<(u32, u32)>,
    /// What immersive mode last fitted to.
    fit: Option<Fit>,
    hint_until: Option<Instant>,
    looked: Instant,
    ticked: Instant,
    /// The picture being read and the one last shown.
    frame: Vec<u32>,
    shown: Vec<u32>,
    next_frame: Instant,
    /// Keeps pictures to the screen's refresh.
    pacer: Pacer,
    /// Says when the screen refreshes; without it the pacer counts from the pictures.
    vsync: Option<Vsync>,
    /// The size the window was last resized to, and when, until the guest has been told.
    resized: Option<(PhysicalSize<u32>, Instant)>,
    /// The framebuffer's change count when it was last shown.
    seen: Option<u64>,
    /// For a picture that cannot say when it changes.
    quiet: Quiet,
    /// The window shows a frame of the GPU's rather than `shown`.
    showing_surface: bool,
    /// The size of the picture on show, for placing the pointer on it.
    picture: (u32, u32),
    /// Wakes the loop, for the fingers on the trackpad.
    wake: winit::event_loop::EventLoopProxy<()>,
    zoom: Zoom,
    /// Where the window's place is kept, and what was read from there.
    keeper: Option<Keeper>,
    kept: Kept,
    /// The window was moved, resized or zoomed at this time, and its place is still to be kept.
    moved_at: Option<Instant>,
}

impl<I: Input> App<I> {
    /// Hold or free the host pointer to match the input state, and say how to change it in the title.
    fn update_capture(&self) {
        let Some((window, _)) = &self.window else { return };
        if self.input.absolute() {
            // The guest draws its own pointer where the Mac's is.
            window.set_cursor_visible(false);
            window.set_title(&self.title);
            return;
        }
        let captured = self.input.captured();
        let mode = if captured { CursorGrabMode::Locked } else { CursorGrabMode::None };
        if let Err(e) = window.set_cursor_grab(mode) {
            eprintln!("notvm: cannot capture the mouse: {e}");
        }
        window.set_cursor_visible(!captured);
        let what = if self.input.touchpad() { "trackpad" } else { "mouse" };
        let hint = if captured {
            format!("Control+Command releases the {what}")
        } else {
            format!("click to capture the {what}")
        };
        window.set_title(&format!("{} - {hint}", self.title));
    }

    /// The first time the mouse is captured, say over the picture how to have it back.
    fn explain_capture(&mut self) {
        // Immersive mode holds the mouse until it is left, and says so itself.
        if self.kept.told || self.immersive.is_some() || !self.input.captured() {
            return;
        }
        self.kept.told = true;
        if let Some(keeper) = &self.keeper {
            (keeper.tell)("told");
        }
        let what = if self.input.touchpad() { "trackpad" } else { "mouse" };
        self.hint(format!("Press ⌃⌘ (Control+Command) to release the {what}"));
    }

    fn set_zoom(&mut self, zoom: Zoom) {
        if self.immersive.is_some() {
            return;
        }
        self.zoom = zoom;
        if let Some((window, _)) = &self.window {
            self.resized = Some((window.inner_size(), Instant::now()));
        }
        self.moved_at = Some(Instant::now());
        self.lay_out();
        self.hint(zoom.words().to_string());
    }

    /// Where the picture shows, in the window's pixels.
    fn picture_area(&self, size: PhysicalSize<u32>) -> Area {
        // The picture starts below the strip beside a notch.
        let top = self.fit.map_or(0.0, |f| f.top * f.scale);
        let area = Area { x: 0.0, y: top, width: f64::from(size.width), height: f64::from(size.height) - top };
        view::shown(area, self.picture, self.zoom_in(area))
    }

    /// The zoom in force in `area`.
    fn zoom_in(&self, area: Area) -> Zoom {
        if self.immersive.is_some() {
            Zoom::Fit
        } else {
            self.zoom.in_area(area, self.picture)
        }
    }

    /// Put the picture's layer where the pointer takes it to be.
    fn lay_out(&self) {
        let Some((window, layer)) = &self.window else { return };
        let size = window.inner_size();
        let whole = Area { x: 0.0, y: 0.0, width: f64::from(size.width), height: f64::from(size.height) };
        if self.zoom_in(whole) == Zoom::Fit {
            layer.arrange(self.fit.map_or(0.0, |f| f.top));
        } else {
            let area = self.picture_area(size);
            let scale = window.scale_factor();
            layer.frame(area.x / scale, area.y / scale, area.width / scale, area.height / scale);
        }
    }

    /// Note the picture's size, and lay it out again if that has changed.
    fn pictured(&mut self, size: (u32, u32)) {
        if self.picture != size {
            self.picture = size;
            self.lay_out();
        }
    }

    /// Keep where the window is, unless it fills a screen, which is not a place to come back to.
    fn keep_place(&mut self) {
        let Some((window, _)) = &self.window else { return };
        if self.immersive.is_some() || self.enter_at.is_some() || window.fullscreen().is_some() {
            return;
        }
        if window.is_minimized() == Some(true) {
            return;
        }
        let (Some(monitor), Ok(corner)) = (window.current_monitor(), window.outer_position()) else { return };
        let scale = window.scale_factor();
        let corner = corner.to_logical::<f64>(scale);
        let size = window.inner_size().to_logical::<f64>(scale);
        let on = measured(&monitor);
        let all = all_measured(window.available_monitors());
        let on = all.into_iter().find(|m| (m.x, m.y) == (on.x, on.y)).unwrap_or(on);
        let place = Place::of(&on, (corner.x, corner.y), (size.width, size.height), self.zoom);
        let line = place.line();
        for line in [line, Place::screen_line((self.fb.width, self.fb.height))] {
            self.kept.take(&line);
            if let Some(keeper) = &self.keeper {
                (keeper.tell)(&line);
            }
        }
    }

    fn act(&mut self, action: Action) {
        match action {
            Action::ReleaseMouse => self.update_capture(),
            Action::Paste => self.paste(),
            Action::FullScreen => {
                if let Some((window, _)) = &self.window {
                    let full = window.fullscreen().is_none().then_some(Fullscreen::Borderless(None));
                    window.set_fullscreen(full);
                }
            }
            Action::Zoom(zoom) => self.set_zoom(zoom),
            Action::Immersive if self.immersive.is_some() => self.leave(),
            Action::Immersive => self.enter(),
            Action::Pause => {
                let paused = (self.on_pause)();
                self.hint_until = None;
                let resume = format!("Paused. {} carries on.", self.shortcuts.pause.symbols());
                self.say(paused.then_some(resume));
            }
            Action::ShutDown => {
                self.title = (self.on_close)();
                self.update_capture();
                let again = format!("Shutting down. {} again cuts the power.", self.shortcuts.shut_down.symbols());
                self.hint(again);
            }
            Action::CopyScreen => {
                if let Err(e) = copy_picture(&self.fb) {
                    eprintln!("notvm: cannot copy the screen: {e}");
                }
            }
        }
    }

    fn say(&self, text: Option<String>) {
        if let Some((window, layer)) = &self.window {
            layer.say(text.as_deref(), window.scale_factor());
        }
    }

    /// Say something for a few seconds.
    fn hint(&mut self, text: String) {
        self.hint_until = Some(Instant::now() + HINT);
        self.say(Some(text));
    }

    fn enter(&mut self) {
        let Some((window, _)) = &self.window else { return };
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
        self.input.set_immersive(true);
        self.update_capture();
        self.windowed = Some(self.fb.picture_size());
        self.resized = None;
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
        self.hint(text);
    }

    fn leave(&mut self) {
        self.enter_at = None;
        let Some(immersive) = self.immersive.take() else { return };
        immersive.exit();
        // Leaving puts back the level there was on the way in, which may have been asked to change since.
        self.set_level();
        self.fit = None;
        // The size the guest had, without waiting for the window to settle.
        if let Some((width, height)) = self.windowed.take() {
            self.fb.resize(width, height);
        }
        self.input.set_immersive(false);
        self.lay_out();
        self.hint_until = None;
        self.say(None);
        self.update_capture();
    }

    /// Have the window stay above the others, or not. Immersive mode's own level is left alone.
    fn set_level(&self) {
        if let (Some((window, _)), None) = (&self.window, &self.immersive) {
            window.set_window_level(if self.on_top { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal });
        }
    }

    /// Follow the display: its size, scale and notch.
    fn refit(&mut self) {
        let Some(fit) = self.immersive.as_mut().and_then(Immersive::fit) else { return };
        self.fit = Some(fit);
        if let Some((_, layer)) = &self.window {
            layer.arrange(fit.top);
        }
        // At once: there is no dragging of a window's edge to wait out.
        self.fb.resize(fit.width, fit.height);
    }

    /// The things to do as time passes.
    fn tend(&mut self, now: Instant) {
        // A long gap is the Mac having slept: whatever was held down then is not any more.
        if now - self.ticked > Duration::from_secs(5) {
            self.input.release_all();
            if self.immersive.is_some() {
                self.input.set_immersive(true);
                self.update_capture();
            }
        }
        self.ticked = now;
        let hide = self.input.absolute() || self.input.captured();
        if let Some(immersive) = &mut self.immersive {
            immersive.hide_pointer(hide);
        }
        match self.remote.swap(0, Ordering::SeqCst) {
            IMMERSIVE_ON => self.enter(),
            IMMERSIVE_OFF => self.leave(),
            what @ (ON_TOP | NOT_ON_TOP) => {
                self.on_top = what == ON_TOP;
                self.set_level();
            }
            _ => {}
        }
        if self.enter_at.is_some_and(|at| now >= at) {
            self.enter_at = None;
            self.enter();
        }
        let look = now - self.looked >= LOOK;
        if look {
            self.looked = now;
            self.pace_to_screen();
        }
        if look && self.immersive.is_some() {
            self.refit();
            if let Some(immersive) = &mut self.immersive {
                immersive.retry_keyboard();
            }
        }
        if self.moved_at.is_some_and(|at| now >= at + STAY) {
            self.moved_at = None;
            self.keep_place();
        }
        if self.hint_until.is_some_and(|until| now >= until) {
            self.hint_until = None;
            self.say(None);
        }
    }

    /// Take the refresh rate of the screen the window is on, where it says, and have the guest's monitor do the same.
    fn pace_to_screen(&mut self) {
        let rate = self.window.as_ref().and_then(|(window, _)| window.current_monitor()?.refresh_rate_millihertz());
        if let Some(rate) = rate.filter(|&rate| rate > 0) {
            self.pacer.set_period(Duration::from_secs(1000) / rate);
            self.fb.set_screen_rate(rate);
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
}

impl<I: Input> App<I> {
    /// The user did something, which the screen is likely to answer: look at it soon again.
    fn stir(&mut self) {
        let now = Instant::now();
        self.quiet.stir(now);
        self.next_frame = self.next_frame.min(now + FRAME);
    }
}

impl<I: Input> ApplicationHandler for App<I> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        // One window pixel per guest pixel, which on a Retina display is half the size in points.
        let attributes = Window::default_attributes()
            .with_title(&self.title)
            .with_inner_size(PhysicalSize::new(self.fb.width, self.fb.height));
        let window = event_loop.create_window(attributes).expect("cannot open a window");
        let monitors = all_measured(event_loop.available_monitors());
        let scale = window.scale_factor();
        let bar = f64::from(window.outer_size().height.saturating_sub(window.inner_size().height)) / scale;
        if let Some((monitor, place)) = self.kept.open(&monitors, bar, (self.fb.width, self.fb.height)) {
            // The size first, since a new size can move the corner.
            let _ = window.request_inner_size(LogicalSize::new(place.width, place.height));
            window.set_outer_position(LogicalPosition::new(monitor.x + place.x, monitor.y + place.y));
            self.zoom = place.zoom;
        }
        // Only now: the size and place above are a window's, and full screen then opens on that monitor.
        if self.fullscreen {
            window.set_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        let mut layer = Layer::new(&window, self.fb.width, self.fb.height).expect("cannot draw in the window");
        let (width, height) = self.fb.read_pixels(&mut self.shown);
        self.picture = (width, height);
        layer.show(&self.shown, width, height);
        // `NOTVM_VSYNC=0` paces without the display link, to compare.
        if std::env::var_os("NOTVM_VSYNC").is_none_or(|v| v != "0") {
            self.vsync = Vsync::new(&window);
        }
        // Dead keys and input methods are the Mac's, and the guest is typed what they made.
        window.set_ime_allowed(self.by_character);
        if self.input.touchpad() {
            let wake = self.wake.clone();
            if let Err(e) = touches::install(&window, move || {
                let _ = wake.send_event(());
            }) {
                eprintln!("notvm: the trackpad's fingers cannot be had: {e}");
            }
        }
        self.window = Some((window, layer));
        self.pace_to_screen();
        self.update_capture();
    }

    fn window_event(&mut self, _event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        // The window being redrawn is not the user.
        if !matches!(event, WindowEvent::RedrawRequested) {
            self.stir();
        }
        match event {
            WindowEvent::CloseRequested => {
                self.title = (self.on_close)();
                self.update_capture();
            }
            WindowEvent::DroppedFile(path) => self.dropped.push(path),
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } => {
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
                if self.input.button(bit, state == ElementState::Pressed) {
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
                if let Some((window, _)) = &self.window {
                    let area = self.picture_area(window.inner_size());
                    self.input.moved(guest_position(
                        (area.width, area.height),
                        (f64::from(self.picture.0), f64::from(self.picture.1)),
                        (position.x - area.x, position.y - area.y),
                    ));
                }
            }
            // In immersive mode the display says what size the guest should be, not the window.
            WindowEvent::Resized(size) if size.width > 0 && size.height > 0 && self.immersive.is_none() => {
                self.resized = Some((size, Instant::now()));
                self.moved_at = Some(Instant::now());
                self.lay_out();
            }
            WindowEvent::Moved(_) => self.moved_at = Some(Instant::now()),
            WindowEvent::Focused(focused) => {
                self.input.release_all();
                self.input.focus(focused);
                if let Some(immersive) = &mut self.immersive {
                    immersive.focus(focused);
                    self.input.set_immersive(focused);
                }
                self.update_capture();
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        self.stir();
        if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event {
            self.input.motion(dx, dy);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if !self.dropped.is_empty() {
            let what = (self.on_drop)(std::mem::take(&mut self.dropped));
            self.hint(what);
        }
        let now = Instant::now();
        if let Some(fingers) = touches::take() {
            self.input.touches(&fingers.touches, fingers.aspect);
            self.stir();
        }
        self.tend(now);
        if let Some((size, _)) = self.resized.filter(|(_, at)| now - *at >= SETTLE) {
            self.resized = None;
            // Without an adapter that can change, the picture is scaled to the window, as before.
            let (width, height) = self.zoom.guest_size(size.width, size.height);
            self.fb.resize(width, height);
        }
        let changes = self.fb.changes();
        // A change that can be noticed is shown at once, unless one was in this refresh of the screen already.
        let due = if changes.is_some() { changes != self.seen } else { now >= self.next_frame };
        if let Some((at, period)) = self.vsync.as_mut().and_then(|v| v.poll(now)) {
            self.pacer.tick(at, period);
        }
        let held = self.pacer.wait(now).filter(|_| due);
        let mut shown = false;
        let mut picture = self.picture;
        if let Some((_, layer)) = self.window.as_mut().filter(|_| due && held.is_none()) {
            self.next_frame = now + FRAME;
            self.seen = changes;
            if let Some(surface) = self.fb.surface() {
                picture = self.fb.picture_size();
                layer.show_surface(&surface);
                shown = true;
                self.showing_surface = true;
            } else {
                let (width, height) = self.fb.read_pixels(&mut self.frame);
                if self.frame != self.shown || self.showing_surface {
                    std::mem::swap(&mut self.frame, &mut self.shown);
                    picture = (width, height);
                    layer.show(&self.shown, width, height);
                    shown = true;
                    self.showing_surface = false;
                }
            }
            if changes.is_none() {
                if shown {
                    self.quiet.stir(now);
                }
                self.next_frame = now + self.quiet.wait(now, FRAME);
            }
        }
        self.pictured(picture);
        if shown {
            self.pacer.shown(now);
            if let Some(vsync) = &mut self.vsync {
                vsync.shown(now);
            }
        }
        // A change wakes the loop by itself; without that, the picture is read again when the next frame is due.
        let wait = if changes.is_some() { now + IDLE } else { self.next_frame.max(now + Duration::from_millis(1)) };
        // One held back is shown when its turn comes, whether or not anything wakes the loop.
        event_loop.set_control_flow(ControlFlow::WaitUntil(held.unwrap_or(wait)));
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
    /// Send Command as Control and Control as Command.
    pub swap_command: bool,
    /// Send what keys type on the Mac as the keys that type it on the guest's layout.
    pub by_character: bool,
    /// Set to [`IMMERSIVE_ON`], [`IMMERSIVE_OFF`], [`ON_TOP`] or [`NOT_ON_TOP`] by whoever wants that.
    pub remote: Arc<AtomicU8>,
}

/// Show `fb` in a window until the process exits, sending keyboard and mouse input to `input`. `on_close` is called
/// when the user closes the window or presses the shortcut to shut down; if it returns, what it returns becomes the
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
    let proxy = wake.clone();
    fb.listen(Box::new(move || {
        let _ = proxy.send_event(());
    }));
    let mut translator = Translator::new(input);
    translator.set_shortcuts(looks.shortcuts);
    translator.set_swap_command(looks.swap_command);
    translator.set_by_character(looks.by_character);
    let now = Instant::now();
    let keeper = place::keeper();
    let kept = keeper.as_ref().map(|k| place::read(&k.file)).unwrap_or_default();
    let mut app = App {
        zoom: Zoom::Fit,
        keeper,
        kept,
        moved_at: None,
        input: translator,
        on_pause: Box::new(on_pause),
        on_drop: Box::new(on_drop),
        dropped: Vec::new(),
        immersive: None,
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
        fb,
        title: looks.title,
        fullscreen: looks.fullscreen && !looks.immersive,
        on_close: Box::new(on_close),
        window: None,
        frame: Vec::new(),
        shown: Vec::new(),
        next_frame: Instant::now(),
        pacer: Pacer::new(FRAME),
        vsync: None,
        resized: None,
        seen: None,
        quiet: Quiet::new(now),
        showing_surface: false,
        picture: (0, 0),
        wake: wake.clone(),
    };
    event_loop.run_app(&mut app).map_err(|e| e.to_string())
}
