//! A native window showing the guest's framebuffer.
//!
//! The picture is copied from the framebuffer about 60 times a second and only presented when it changed. macOS only
//! allows windows on the main thread, so [`run`] must be called there, with the VM running on other threads.

mod scale;

use notvm_core::fb::Framebuffer;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

const FRAME: Duration = Duration::from_millis(16);

type Surface = softbuffer::Surface<Arc<Window>, Arc<Window>>;

struct App {
    fb: Arc<Framebuffer>,
    title: String,
    on_close: Box<dyn FnMut()>,
    window: Option<(Arc<Window>, Surface)>,
    /// The picture being read and the one last shown.
    frame: Vec<u32>,
    shown: Vec<u32>,
    next_frame: Instant,
}

impl App {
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

impl ApplicationHandler for App {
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
    }

    fn window_event(&mut self, _event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => (self.on_close)(),
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.present() {
                    eprintln!("notvm: cannot update the window: {e}");
                }
            }
            _ => {}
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

/// Show `fb` in a window until the process exits. `on_close` is called when the user closes the window.
pub fn run(fb: Arc<Framebuffer>, title: &str, on_close: impl FnMut() + 'static) -> Result<(), String> {
    let event_loop = EventLoop::new().map_err(|e| e.to_string())?;
    let pixels = fb.pixel_count();
    let mut app = App {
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
