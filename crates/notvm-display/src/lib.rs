//! A native window showing the guest's framebuffer.
//!
//! The framebuffer says when its picture changes. Frames made by the GPU are shown as they are, others are copied;
//! before the guest has a display driver, nothing can be noticed, so it is copied about 120 times a second. macOS only
//! allows windows on the main thread, so [`run`] must be called there, with the VM running on other threads.

mod input;
mod layer;
mod shortcuts;
mod text;

pub use input::{Input, POINTER_MAX};
pub use shortcuts::{Chord, Shortcuts};
pub use text::{chord, keystrokes, Stroke};

use input::{guest_position, Action, Translator};
use layer::Layer;
use notvm_core::fb::Framebuffer;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::PhysicalKey;
use winit::platform::macos::EventLoopBuilderExtMacOS;
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

const FRAME: Duration = Duration::from_micros(8_333);
/// How long a window has to keep its size before the guest is asked to take it on.
const SETTLE: Duration = Duration::from_millis(400);

struct App<I> {
    input: Translator<I>,
    fb: Arc<Framebuffer>,
    title: String,
    fullscreen: bool,
    on_close: Box<dyn FnMut() -> String>,
    window: Option<(Window, Layer)>,
    /// The picture being read and the one last shown.
    frame: Vec<u32>,
    shown: Vec<u32>,
    next_frame: Instant,
    /// The size the window was last resized to, and when, until the guest has been told.
    resized: Option<(PhysicalSize<u32>, Instant)>,
    /// The framebuffer's change count when it was last shown.
    seen: Option<u64>,
    /// The window shows a frame of the GPU's rather than `shown`.
    showing_surface: bool,
    /// The size of the picture on show, for placing the pointer on it.
    picture: (u32, u32),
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
        let hint = if captured { "Control+Command releases the mouse" } else { "click to capture the mouse" };
        window.set_title(&format!("{} - {hint}", self.title));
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
            Action::Immersive | Action::Pause | Action::ShutDown => {}
            Action::CopyScreen => {
                if let Err(e) = copy_picture(&self.fb) {
                    eprintln!("notvm: cannot copy the screen: {e}");
                }
            }
        }
    }

    fn paste(&mut self) {
        match clipboard() {
            Ok(text) => {
                let skipped = self.input.paste(&text);
                if skipped > 0 {
                    eprintln!("notvm: {skipped} pasted characters are not on a US keyboard and were left out");
                }
            }
            Err(e) => eprintln!("notvm: cannot paste: {e}"),
        }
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
            .with_fullscreen(self.fullscreen.then_some(Fullscreen::Borderless(None)))
            .with_inner_size(PhysicalSize::new(self.fb.width, self.fb.height));
        let window = event_loop.create_window(attributes).expect("cannot open a window");
        let mut layer = Layer::new(&window, self.fb.width, self.fb.height).expect("cannot draw in the window");
        let (width, height) = self.fb.read_pixels(&mut self.shown);
        self.picture = (width, height);
        layer.show(&self.shown, width, height);
        self.window = Some((window, layer));
        self.update_capture();
    }

    fn window_event(&mut self, _event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.title = (self.on_close)();
                self.update_capture();
            }
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    if let Some(action) = self.input.key(code, event.state == ElementState::Pressed) {
                        self.act(action);
                    }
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
            WindowEvent::CursorMoved { position, .. } => {
                if let Some((window, _)) = &self.window {
                    let size = window.inner_size();
                    self.input.moved(guest_position(
                        (f64::from(size.width), f64::from(size.height)),
                        (f64::from(self.picture.0), f64::from(self.picture.1)),
                        (position.x, position.y),
                    ));
                }
            }
            WindowEvent::Resized(size) if size.width > 0 && size.height > 0 => {
                self.resized = Some((size, Instant::now()));
            }
            WindowEvent::Focused(false) => {
                self.input.release_all();
                self.update_capture();
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event {
            self.input.motion(dx, dy);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        if let Some((size, _)) = self.resized.filter(|(_, at)| now - *at >= SETTLE) {
            self.resized = None;
            // Without an adapter that can change, the picture is scaled to the window, as before.
            self.fb.resize(size.width, size.height);
        }
        let changes = self.fb.changes();
        // A change that can be noticed is shown at once.
        let due = if changes.is_some() { changes != self.seen } else { now >= self.next_frame };
        if let Some((_, layer)) = self.window.as_mut().filter(|_| due) {
            self.next_frame = now + FRAME;
            self.seen = changes;
            if let Some(surface) = self.fb.surface() {
                self.picture = self.fb.picture_size();
                layer.show_surface(&surface);
                self.showing_surface = true;
            } else {
                let (width, height) = self.fb.read_pixels(&mut self.frame);
                if self.frame != self.shown || self.showing_surface {
                    std::mem::swap(&mut self.frame, &mut self.shown);
                    self.picture = (width, height);
                    layer.show(&self.shown, width, height);
                    self.showing_surface = false;
                }
            }
        }
        let wait = self.next_frame.max(now + Duration::from_millis(1));
        event_loop.set_control_flow(ControlFlow::WaitUntil(wait));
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
}

/// Show `fb` in a window until the process exits, sending keyboard and mouse input to `input`. `on_close` is called
/// when the user closes the window; if it returns, what it returns becomes the window's title.
pub fn run(
    fb: Arc<Framebuffer>,
    looks: Looks,
    input: impl Input,
    on_close: impl FnMut() -> String + 'static,
) -> Result<(), String> {
    // No application menu: its shortcuts (Command+Q and friends) belong to the guest.
    let event_loop = EventLoop::builder().with_default_menu(false).build().map_err(|e| e.to_string())?;
    let wake = event_loop.create_proxy();
    fb.listen(Box::new(move || {
        let _ = wake.send_event(());
    }));
    let mut app = App {
        input: Translator::new(input),
        fb,
        title: looks.title,
        fullscreen: looks.fullscreen,
        on_close: Box::new(on_close),
        window: None,
        frame: Vec::new(),
        shown: Vec::new(),
        next_frame: Instant::now(),
        resized: None,
        seen: None,
        showing_surface: false,
        picture: (0, 0),
    };
    event_loop.run_app(&mut app).map_err(|e| e.to_string())
}
