//! The window of one of the guest's monitors, and what drawing it takes.

use crate::desktop::takes_pointer;
use crate::immersive::Fit;
use crate::layer::Layer;
use crate::lid::Lid;
use crate::live;
use crate::pace::{Meter, Pacer, Quiet};
use crate::view::{self, Area, Zoom};
use crate::vsync::Vsync;
use crate::{FRAME, IDLE, SETTLE};
use notvm_core::fb::Framebuffer;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::dpi::PhysicalSize;
use winit::window::Window;

pub struct Screen {
    /// The first monitor's: firmware and early boot draw on it.
    first: bool,
    pub fb: Arc<Framebuffer>,
    pub window: Option<(Window, Layer)>,
    /// The picture being read and the one last shown.
    frame: Vec<u32>,
    shown: Vec<u32>,
    next_frame: Instant,
    /// Times the pictures, where `NOTVM_FRAME_TIMES` asks for it.
    meter: Option<Meter>,
    /// When the change that is waiting was first noticed.
    due_since: Option<Instant>,
    /// Keeps pictures to the screen's refresh.
    pacer: Pacer,
    /// Says when the screen refreshes; without it the pacer counts from the pictures.
    vsync: Option<Vsync>,
    /// The size the window was last resized to, and when, until the guest has been told.
    pub resized: Option<(PhysicalSize<u32>, Instant)>,
    /// The framebuffer's change count when it was last shown.
    seen: Option<u64>,
    /// For a picture that cannot say when it changes.
    quiet: Quiet,
    /// The window shows a frame of the GPU's rather than `shown`.
    showing_surface: bool,
    /// The size of the picture on show, for placing the pointer on it.
    pub picture: (u32, u32),
    pub zoom: Zoom,
    /// The window was moved, resized or zoomed at this time, and its place is still to be kept.
    pub moved_at: Option<Instant>,
    /// Whether the guest showed something here when last looked.
    lit: bool,
    /// None of the window can be seen, so no picture is read for it.
    pub hidden: bool,
    /// The picture is held as it is, whatever the guest draws ([`crate::live`]).
    held: bool,
}

/// What the window of monitor `number` is called, the machine being called `title`.
pub fn title(title: &str, number: usize) -> String {
    match number {
        0 => title.to_string(),
        n => format!("{title} (display {})", n + 1),
    }
}

impl Screen {
    pub fn new(fb: Arc<Framebuffer>, first: bool, now: Instant) -> Screen {
        Screen {
            first,
            fb,
            window: None,
            frame: Vec::new(),
            shown: Vec::new(),
            next_frame: now,
            meter: std::env::var_os("NOTVM_FRAME_TIMES").map(|_| Meter::default()),
            due_since: None,
            pacer: Pacer::new(FRAME),
            vsync: None,
            resized: None,
            seen: None,
            quiet: Quiet::new(now),
            showing_surface: false,
            picture: (0, 0),
            zoom: Zoom::Fit,
            moved_at: None,
            lit: false,
            hidden: false,
            held: false,
        }
    }

    /// Whether the pointer can be in the guest's monitor. The first also while the guest shows nothing on any, as
    /// firmware draws on it.
    pub fn in_use(&self) -> bool {
        let own = self.fb.source().is_some();
        let any = own || (self.first && self.fb.other_monitors().iter().any(|fb| fb.source().is_some()));
        takes_pointer(usize::from(!self.first), own, any)
    }

    /// Draw in `window` from now on, starting with the picture as it is.
    pub fn show_first(&mut self, window: Window) {
        let mut layer = Layer::new(&window, self.fb.width, self.fb.height).expect("cannot draw in the window");
        let (width, height) = self.fb.read_pixels(&mut self.shown);
        self.picture = (width, height);
        layer.show(&self.shown, width, height);
        // `NOTVM_VSYNC=0` paces without the display link, to compare.
        if std::env::var_os("NOTVM_VSYNC").is_none_or(|v| v != "0") {
            self.vsync = Vsync::new(&window);
        }
        self.window = Some((window, layer));
    }

    /// Where the picture shows, in the window's pixels.
    pub fn picture_area(&self, size: PhysicalSize<u32>, fit: Option<Fit>, immersed: bool) -> Area {
        // The picture starts below the strip beside a notch.
        let top = fit.map_or(0.0, |f| f.top * f.scale);
        let area = Area { x: 0.0, y: top, width: f64::from(size.width), height: f64::from(size.height) - top };
        view::shown(area, self.picture, self.zoom_in(area, immersed))
    }

    /// The zoom in force in `area`.
    fn zoom_in(&self, area: Area, immersed: bool) -> Zoom {
        if immersed {
            Zoom::Fit
        } else {
            self.zoom.in_area(area, self.picture)
        }
    }

    /// Put the picture's layer where the pointer takes it to be.
    pub fn lay_out(&self, fit: Option<Fit>, immersed: bool) {
        let Some((window, layer)) = &self.window else { return };
        let size = window.inner_size();
        let whole = Area { x: 0.0, y: 0.0, width: f64::from(size.width), height: f64::from(size.height) };
        if self.zoom_in(whole, immersed) == Zoom::Fit {
            layer.arrange(fit.map_or(0.0, |f| f.top));
        } else {
            let area = self.picture_area(size, fit, immersed);
            let scale = window.scale_factor();
            layer.frame(area.x / scale, area.y / scale, area.width / scale, area.height / scale);
        }
    }

    /// Show the picture as it is now until [`Screen::let_go`]: a copy, as the renderer goes on drawing in its own.
    pub fn hold(&mut self) {
        self.picture = self.fb.read_pixels(&mut self.shown);
        if let Some((_, layer)) = &mut self.window {
            layer.show(&self.shown, self.picture.0, self.picture.1);
        }
        self.showing_surface = false;
        self.held = true;
    }

    /// Follow the guest again, starting with what it shows by now.
    pub fn let_go(&mut self) {
        self.held = false;
        self.seen = None;
        self.next_frame = Instant::now();
    }

    /// The pixels that [`Screen::hold`] holds.
    pub fn on_show(&self) -> &[u32] {
        &self.shown
    }

    /// Where the pixels of the picture are in the window, in points.
    pub fn exact_area(&self, fit: Option<Fit>, immersed: bool) -> Option<Area> {
        let (window, _) = self.window.as_ref()?;
        let size = window.inner_size();
        let whole = Area { x: 0.0, y: 0.0, width: f64::from(size.width), height: f64::from(size.height) };
        // As in `lay_out`.
        let zoom = self.zoom_in(whole, immersed);
        Some(live::exactly(self.picture_area(size, fit, immersed), self.picture, zoom, window.scale_factor()))
    }

    /// Where the inside of the window is on the Mac, in points.
    pub fn content(&self) -> Option<Area> {
        let (window, _) = self.window.as_ref()?;
        let scale = window.scale_factor();
        let corner = window.inner_position().ok()?.to_logical::<f64>(scale);
        let size = window.inner_size().to_logical::<f64>(scale);
        Some(Area { x: corner.x, y: corner.y, width: size.width, height: size.height })
    }

    /// Show the window's picture as a lid that far shut, or upright.
    pub fn pose(&self, lid: Option<Lid>) {
        if let Some((_, layer)) = &self.window {
            layer.pose(lid);
        }
    }

    pub fn say(&self, text: Option<&str>) {
        if let Some((window, layer)) = &self.window {
            layer.say(text, window.scale_factor());
        }
    }

    /// Take the refresh rate of the screen the window is on, where it says, and have the guest's monitor do the same.
    pub fn pace_to_screen(&mut self) {
        let rate = self.window.as_ref().and_then(|(window, _)| window.current_monitor()?.refresh_rate_millihertz());
        if let Some(rate) = rate.filter(|&rate| rate > 0) {
            self.pacer.set_period(Duration::from_secs(1000) / rate);
            self.fb.set_screen_rate(rate);
        }
    }

    pub fn stir(&mut self, now: Instant) {
        self.quiet.stir(now);
        self.next_frame = self.next_frame.min(now + FRAME);
    }

    /// Ask the guest to take on the size of the window, once it has kept it a while.
    pub fn settle(&mut self, now: Instant) {
        if let Some((size, _)) = self.resized.filter(|(_, at)| now - *at >= SETTLE) {
            self.resized = None;
            // Without an adapter that can change, the picture is scaled to the window, as before.
            let (width, height) = self.zoom.guest_size(size.width, size.height);
            self.fb.resize(width, height);
        }
    }

    /// Whether the guest has begun or stopped showing something here since this was last asked.
    pub fn lit_changed(&mut self) -> bool {
        let lit = self.in_use();
        std::mem::replace(&mut self.lit, lit) != lit
    }

    /// Show the picture if it is due. Says when to look again, and the size of the picture on show.
    pub fn draw(&mut self, now: Instant) -> (Instant, (u32, u32)) {
        if self.held {
            return (now + IDLE, self.picture);
        }
        let changes = self.fb.changes();
        // The first monitor alone can be drawn on without saying so, by firmware and early boot.
        let polled = changes.is_none() && self.first;
        // A change that can be noticed is shown at once, unless one was in this refresh of the screen already.
        // `seen` stays behind while hidden, so that the newest picture is shown as soon as it is not.
        let due = !self.hidden && if polled { now >= self.next_frame } else { changes != self.seen };
        if let Some((at, period)) = self.vsync.as_mut().and_then(|v| v.poll(now)) {
            self.pacer.tick(at, period);
        }
        if due {
            self.due_since.get_or_insert(now);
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
            if polled {
                if shown {
                    self.quiet.stir(now);
                }
                self.next_frame = now + self.quiet.wait(now, FRAME);
            }
        }
        if shown {
            let since = self.due_since.unwrap_or(now);
            if let Some(report) = self.meter.as_mut().and_then(|m| m.shown(&self.pacer, now, since, changes)) {
                eprintln!("notvm: {report}");
            }
            self.pacer.shown(now);
            if let Some(vsync) = &mut self.vsync {
                vsync.shown(now);
            }
        }
        // Nothing is waiting once the picture was shown, or the window went out of sight while one was held.
        if !due || held.is_none() {
            self.due_since = None;
        }
        // A change wakes the loop by itself; without that, the picture is read again when the next frame is due.
        let wait =
            if polled && !self.hidden { self.next_frame.max(now + Duration::from_millis(1)) } else { now + IDLE };
        // One held back is shown when its turn comes, whether or not anything wakes the loop.
        (held.unwrap_or(wait), picture)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_out_of_sight_is_not_read_for() {
        let now = Instant::now();
        // Before a driver the first is read again and again, which a hidden one is not.
        let mut screen = Screen::new(Arc::new(Framebuffer::new(64, 64)), true, now);
        screen.hidden = true;
        assert_eq!(screen.draw(now).0, now + IDLE);
    }

    #[test]
    fn a_picture_that_is_held_stays_while_the_guest_draws_on_and_the_newest_follows() {
        let fb = Arc::new(Framebuffer::new(64, 64));
        let now = Instant::now();
        let mut screen = Screen::new(fb.clone(), true, now);
        fb.blank_scanout();
        fb.write_scanout(0, 0, 1, &[0x11]);
        screen.hold();
        fb.write_scanout(0, 0, 1, &[0x22]);
        assert_eq!(screen.draw(now), (now + IDLE, (64, 64)));
        assert_eq!(screen.on_show()[0], 0x11);
        screen.let_go();
        assert!(fb.changes() != screen.seen, "the newest picture is due");
    }

    #[test]
    fn a_window_hidden_while_a_picture_is_held_back_forgets_since_when() {
        let now = Instant::now();
        let mut screen = Screen::new(Arc::new(Framebuffer::new(64, 64)), true, now);
        screen.due_since = Some(now);
        screen.hidden = true;
        screen.draw(now);
        assert_eq!(screen.due_since, None);
    }

    #[test]
    fn the_first_window_is_out_of_use_while_only_another_monitor_is_lit() {
        let fb = Arc::new(Framebuffer::new(64, 64));
        let second = fb.add_monitor();
        let now = Instant::now();
        let (one, two) = (Screen::new(fb.clone(), true, now), Screen::new(second.clone(), false, now));
        assert!(one.in_use() && !two.in_use());
        second.set_source(2, 0, 0);
        assert!(!one.in_use() && two.in_use());
        fb.set_source(1, 0, 0);
        assert!(one.in_use() && two.in_use());
    }
}
