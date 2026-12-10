//! A native window showing the guest's framebuffer.
//!
//! The picture is copied from the framebuffer about 60 times a second and only presented when it changed. macOS only
//! allows windows on the main thread, so [`run`] must be called there, with the VM running on other threads.

mod input;
mod scale;
mod text;

pub use input::Input;
pub use text::{keystrokes, Stroke};

use input::{Action, Translator};
use notvm_core::fb::Framebuffer;
use std::num::NonZeroU32;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::PhysicalKey;
use winit::platform::macos::EventLoopBuilderExtMacOS;
use winit::window::{CursorGrabMode, Window, WindowId};

const FRAME: Duration = Duration::from_millis(16);

type Surface = softbuffer::Surface<Arc<Window>, Arc<Window>>;

struct App<I> {
    input: Translator<I>,
    fb: Arc<Framebuffer>,
    title: String,
    on_close: Box<dyn FnMut()>,
    window: Option<(Arc<Window>, Surface)>,
    /// The picture being read and the one last shown.
    frame: Vec<u32>,
    shown: Vec<u32>,
    next_frame: Instant,
}

impl<I: Input> App<I> {
    /// Hold or free the host pointer to match the input state, and say how to change it in the title.
    fn update_capture(&self) {
        let Some((window, _)) = &self.window else { return };
        let captured = self.input.captured();
        let mode = if captured { CursorGrabMode::Locked } else { CursorGrabMode::None };
        if let Err(e) = window.set_cursor_grab(mode) {
            eprintln!("notvm: cannot capture the mouse: {e}");
        }
        window.set_cursor_visible(!captured);
        let hint = if captured { "Control+Command releases the mouse" } else { "click to capture the mouse" };
        window.set_title(&format!("{} - {hint}", self.title));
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

    fn present(&mut self) -> Result<(), softbuffer::SoftBufferError> {
        let Some((window, surface)) = &mut self.window else { return Ok(()) };
        let size = window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return Ok(()); // minimized
        };
        surface.resize(w, h)?;
        let mut buffer = surface.buffer_mut()?;
        let source = (self.fb.width as usize, self.fb.height as usize);
        scale::letterbox(&self.shown, source, &mut buffer, (w.get() as usize, h.get() as usize));
        buffer.present()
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
        let window = Arc::new(event_loop.create_window(attributes).expect("cannot open a window"));
        let context = softbuffer::Context::new(window.clone()).expect("cannot draw on this display");
        let surface = Surface::new(&context, window.clone()).expect("cannot draw in the window");
        self.window = Some((window, surface));
        self.update_capture();
    }

    fn window_event(&mut self, _event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => (self.on_close)(),
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.present() {
                    eprintln!("notvm: cannot update the window: {e}");
                }
            }
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    match self.input.key(code, event.state == ElementState::Pressed) {
                        Some(Action::ReleaseMouse) => self.update_capture(),
                        Some(Action::Paste) => self.paste(),
                        None => {}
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
            WindowEvent::MouseWheel { delta, .. } => self.input.scroll(match delta {
                MouseScrollDelta::LineDelta(_, y) => f64::from(y),
                MouseScrollDelta::PixelDelta(p) => p.y / 40.0, // trackpads report pixels
            }),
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
        if now >= self.next_frame {
            self.next_frame = now + FRAME;
            self.fb.read_pixels(&mut self.frame);
            if self.frame != self.shown {
                std::mem::swap(&mut self.frame, &mut self.shown);
                if let Some((window, _)) = &self.window {
                    window.request_redraw();
                }
            }
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
    }
}

/// The most that one paste types.
const PASTE_LIMIT: usize = 16 << 10;

/// The text on the host clipboard.
fn clipboard() -> Result<String, String> {
    let out = Command::new("pbpaste").env("LANG", "en_US.UTF-8").output().map_err(|e| e.to_string())?;
    if out.stdout.len() > PASTE_LIMIT {
        return Err(format!("the clipboard holds more than {} KiB", PASTE_LIMIT >> 10));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Show `fb` in a window until the process exits, sending keyboard and mouse input to `input`. `on_close` is called
/// when the user closes the window.
pub fn run(
    fb: Arc<Framebuffer>,
    title: &str,
    input: impl Input,
    on_close: impl FnMut() + 'static,
) -> Result<(), String> {
    // No application menu: its shortcuts (Command+Q and friends) belong to the guest.
    let event_loop = EventLoop::builder().with_default_menu(false).build().map_err(|e| e.to_string())?;
    let pixels = fb.pixel_count();
    let mut app = App {
        input: Translator::new(input),
        fb,
        title: title.into(),
        on_close: Box::new(on_close),
        window: None,
        frame: vec![0; pixels],
        shown: vec![0; pixels],
        next_frame: Instant::now(),
    };
    event_loop.run_app(&mut app).map_err(|e| e.to_string())
}
