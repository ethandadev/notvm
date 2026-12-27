//! A linear framebuffer in its own guest-physical window, like the VRAM aperture of a real graphics adapter.
//!
//! The guest sees plain pixels (32-bit little-endian `x8r8g8b8`): the firmware exposes them as UEFI graphics output
//! and Linux drives them with `simpledrm`/`efifb`, so no guest driver is needed.

use crate::mem::GuestRam;
use crate::surface::Surface;
use std::ffi::{c_int, c_uint, c_ulong};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Guest-physical address of the first pixel. Outside RAM, so no memory map has to reserve it.
pub const FB_BASE: u64 = 0x7_0000_0000;
/// Mapping granularity: the window is rounded up to this.
const FB_ALIGN: usize = 2 << 20;

/// Width and height of a hardware cursor image.
pub const CURSOR_SIZE: u32 = 64;

/// The smallest and largest screens a guest is asked to take on while it runs.
pub const MIN_SIZE: (u32, u32) = (640, 480);
pub const MAX_SIZE: (u32, u32) = (6144, 3456);

/// A hardware cursor, drawn over the picture.
#[derive(Clone)]
pub struct Cursor {
    pub x: u32,
    pub y: u32,
    pub hot_x: u32,
    pub hot_y: u32,
    /// `CURSOR_SIZE`² pixels, `0xAARRGGBB`.
    pub pixels: Vec<u32>,
}

/// The picture of a display adapter that the guest drives with commands instead of writing `mem`.
#[derive(Default)]
struct Scanout {
    /// The size of the adapter's picture, when it is not that of the linear framebuffer.
    size: Option<(u32, u32)>,
    pixels: Option<Vec<u32>>,
    /// The picture, when the adapter hands over whole frames made by the GPU. It includes the cursor.
    surface: Option<Arc<Surface>>,
    cursor: Option<Cursor>,
    /// What the guest's driver shows here: see [`Framebuffer::source`].
    source: Option<(u32, u32, u32)>,
}

type ResizeListener = Box<dyn Fn(u32, u32) + Send>;
type RateListener = Box<dyn Fn(u32) + Send>;

pub struct Framebuffer {
    scanout: Mutex<Scanout>,
    /// Counts changes to the scanout and cursor.
    changes: AtomicU64,
    /// Called after each change.
    listener: Mutex<Option<Box<dyn Fn() + Send>>>,
    /// The display adapter, to be told that the screen it is plugged into changed size.
    resized: Mutex<Option<ResizeListener>>,
    /// The same, to be told how often that screen refreshes.
    refreshes: Mutex<Option<RateListener>>,
    /// The monitors beside this one, on the first monitor's framebuffer. The linear framebuffer of firmware and
    /// early boot is the first's alone: the others are black until the guest's driver shows something on them.
    others: Mutex<Vec<Arc<Framebuffer>>>,
    pub mem: GuestRam,
    pub width: u32,
    pub height: u32,
}

impl Framebuffer {
    pub fn new(width: u32, height: u32) -> Framebuffer {
        let size = (width as usize * height as usize * 4).next_multiple_of(FB_ALIGN);
        Framebuffer {
            scanout: Mutex::default(),
            changes: AtomicU64::new(0),
            listener: Mutex::default(),
            resized: Mutex::default(),
            refreshes: Mutex::default(),
            others: Mutex::default(),
            mem: GuestRam::new(FB_BASE, size),
            width,
            height,
        }
    }

    /// One more monitor beside this one and those there are, of this one's size. For before the adapter is made.
    pub fn add_monitor(&self) -> Arc<Framebuffer> {
        let monitor = Arc::new(Framebuffer::new(self.width, self.height));
        self.others.lock().unwrap().push(monitor.clone());
        monitor
    }

    /// The monitors beside this one, in order: the second, the third and so on.
    pub fn other_monitors(&self) -> Vec<Arc<Framebuffer>> {
        self.others.lock().unwrap().clone()
    }

    /// Bytes per row.
    pub fn stride(&self) -> u32 {
        self.width * 4
    }

    fn size_of(&self, s: &Scanout) -> (u32, u32) {
        s.size.unwrap_or((self.width, self.height))
    }

    /// The size of the current picture: the adapter's once it has set one, else the linear framebuffer's.
    pub fn picture_size(&self) -> (u32, u32) {
        self.size_of(&self.scanout.lock().unwrap())
    }

    /// The adapter shows a picture of another size from now on. It starts out black.
    pub fn set_picture_size(&self, width: u32, height: u32) {
        let mut s = self.scanout.lock().unwrap();
        if self.size_of(&s) == (width, height) {
            return;
        }
        s.size = Some((width, height));
        s.pixels = Some(vec![0; width as usize * height as usize]);
        s.surface = None;
        drop(s);
        self.changed();
    }

    /// Have `adapter` called when the screen changes size. Without one the size cannot change.
    pub fn on_resize(&self, adapter: ResizeListener) {
        *self.resized.lock().unwrap() = Some(adapter);
    }

    /// The screen is now `width` by `height`, as when its window is resized. The size asked of the guest is the
    /// nearest it can take. False if its adapter cannot be told.
    pub fn resize(&self, width: u32, height: u32) -> bool {
        // Widths that are not multiples of eight upset some drivers.
        let width = (width & !7).clamp(MIN_SIZE.0, MAX_SIZE.0);
        let height = (height & !1).clamp(MIN_SIZE.1, MAX_SIZE.1);
        match &*self.resized.lock().unwrap() {
            Some(adapter) => {
                adapter(width, height);
                true
            }
            None => false,
        }
    }

    /// Have `adapter` told how often the screen refreshes, in thousandths of a hertz.
    pub fn on_screen_rate(&self, adapter: RateListener) {
        *self.refreshes.lock().unwrap() = Some(adapter);
    }

    /// The screen the picture is shown on refreshes `millihertz` thousandths of a time a second. Told again and again,
    /// as a window moves from screen to screen.
    pub fn set_screen_rate(&self, millihertz: u32) {
        if let Some(adapter) = self.refreshes.lock().unwrap().as_ref().filter(|_| millihertz > 0) {
            adapter(millihertz);
        }
    }

    /// Copy the current picture into `out`, one `0x00RRGGBB` word per pixel, row by row, and return its size. That
    /// is the adapter's scanout once the guest has set one up, and the linear framebuffer (firmware, early boot)
    /// before that.
    pub fn read_pixels(&self, out: &mut Vec<u32>) -> (u32, u32) {
        let s = self.scanout.lock().unwrap();
        let (width, height) = self.size_of(&s);
        out.resize(width as usize * height as usize, 0);
        if let Some(surface) = &s.surface {
            surface.read_into(out);
            return (width, height);
        }
        if let Some(pixels) = &s.pixels {
            out.copy_from_slice(pixels);
        } else {
            // SAFETY: any byte pattern is a valid u32, and the slice covers exactly the same bytes.
            let bytes = unsafe { std::slice::from_raw_parts_mut(out.as_mut_ptr() as *mut u8, out.len() * 4) };
            self.mem.read(FB_BASE, bytes);
        }
        if let Some(c) = &s.cursor {
            draw_cursor(c, out, width as usize, (width, height));
        }
        (width, height)
    }

    /// Show a frame the GPU has drawn, which becomes ours: the cursor is drawn into it.
    pub fn present(&self, surface: Arc<Surface>) {
        let mut s = self.scanout.lock().unwrap();
        let size = self.size_of(&s);
        if let Some(c) = &s.cursor {
            surface.with_pixels(|out, stride| draw_cursor(c, out, stride, size));
        }
        s.surface = Some(surface);
        s.pixels = None;
        drop(s);
        self.changed();
    }

    /// The frame on show, if the picture is made of whole frames.
    pub fn surface(&self) -> Option<Arc<Surface>> {
        self.scanout.lock().unwrap().surface.clone()
    }

    /// Have `listener` called after every change (on the thread that made it).
    pub fn listen(&self, listener: Box<dyn Fn() + Send>) {
        *self.listener.lock().unwrap() = Some(listener);
    }

    /// Start showing a black scanout in place of the linear framebuffer.
    pub fn blank_scanout(&self) {
        let mut s = self.scanout.lock().unwrap();
        let (width, height) = self.size_of(&s);
        s.pixels = Some(vec![0; width as usize * height as usize]);
        s.surface = None;
        drop(s);
        self.changed();
    }

    /// The guest's driver shows the part of its picture `resource` that starts at `x`, `y` on this monitor.
    pub fn set_source(&self, resource: u32, x: u32, y: u32) {
        self.scanout.lock().unwrap().source = Some((resource, x, y));
    }

    /// The guest's picture and the corner of the part of it shown here, or `None` while the guest's driver shows
    /// nothing on this monitor. Monitors that show parts of one picture lie in the guest's desktop as those parts do.
    pub fn source(&self) -> Option<(u32, u32, u32)> {
        self.scanout.lock().unwrap().source
    }

    /// The guest switched this monitor off: it shows black.
    pub fn turn_off(&self) {
        self.scanout.lock().unwrap().source = None;
        self.blank_scanout();
    }

    /// A number that moves whenever the picture does, or `None` while the guest draws into `mem` directly, which
    /// cannot be noticed.
    pub fn changes(&self) -> Option<u64> {
        let s = self.scanout.lock().unwrap();
        let active = s.pixels.is_some() || s.surface.is_some();
        active.then(|| self.changes.load(Ordering::Acquire))
    }

    fn changed(&self) {
        self.changes.fetch_add(1, Ordering::Release);
        if let Some(listener) = &*self.listener.lock().unwrap() {
            listener();
        }
    }

    /// Replace a rectangle of the scanout in one step, so a reader never sees half of an update. `pixels` holds the
    /// rectangle row by row, `width` to a row, and is clipped to the screen. What was never written is black.
    pub fn write_scanout(&self, x: u32, y: u32, width: u32, pixels: &[u32]) {
        let mut s = self.scanout.lock().unwrap();
        let (wide, high) = self.size_of(&s);
        if x >= wide || y >= high || width == 0 {
            return;
        }
        s.surface = None;
        let screen = s.pixels.get_or_insert_with(|| vec![0; wide as usize * high as usize]);
        let n = width.min(wide - x) as usize;
        for (row, line) in pixels.chunks_exact(width as usize).take((high - y) as usize).enumerate() {
            let at = (y as usize + row) * wide as usize + x as usize;
            screen[at..at + n].copy_from_slice(&line[..n]);
        }
        drop(s);
        self.changed();
    }

    /// Go back to the linear framebuffer (the adapter was reset).
    pub fn end_scanout(&self) {
        *self.scanout.lock().unwrap() = Scanout::default();
        self.changed();
    }

    pub fn set_cursor(&self, cursor: Option<Cursor>) {
        self.scanout.lock().unwrap().cursor = cursor;
        self.changed();
    }

    /// Where the cursor is and its hot spot, if one is shown.
    /// The cursor shown, if one is.
    pub fn cursor(&self) -> Option<Cursor> {
        self.scanout.lock().unwrap().cursor.clone()
    }

    /// Whether a cursor is shown that can be seen: a guest may hide its pointer by showing an empty picture as well.
    pub fn shows_cursor(&self) -> bool {
        let scanout = self.scanout.lock().unwrap();
        scanout.cursor.as_ref().is_some_and(|c| c.pixels.iter().any(|p| p >> 24 != 0))
    }

    pub fn cursor_at(&self) -> Option<(u32, u32, u32, u32)> {
        self.scanout.lock().unwrap().cursor.as_ref().map(|c| (c.x, c.y, c.hot_x, c.hot_y))
    }

    pub fn move_cursor(&self, x: u32, y: u32) {
        if let Some(c) = &mut self.scanout.lock().unwrap().cursor {
            (c.x, c.y) = (x, y);
        }
        self.changed();
    }

    /// The current picture as a PNG file.
    pub fn to_png(&self) -> Vec<u8> {
        self.picture_within(u32::MAX).png()
    }

    /// The current picture, made smaller by a whole factor until it is no wider than `width`.
    pub fn picture_within(&self, width: u32) -> Picture {
        let mut pixels = Vec::new();
        let (wide, high) = self.read_pixels(&mut pixels);
        let factor = wide.div_ceil(width.max(1)).clamp(1, wide.min(high).max(1));
        if factor == 1 {
            return Picture { width: wide, height: high, pixels };
        }
        let pixels = shrink(&pixels, wide as usize, (wide / factor) as usize, (high / factor) as usize, factor);
        Picture { width: wide / factor, height: high / factor, pixels }
    }
}

/// A copy of the screen. Two that hash alike make the same file.
#[derive(Hash)]
pub struct Picture {
    width: u32,
    height: u32,
    pixels: Vec<u32>,
}

impl Picture {
    /// As a PNG file.
    pub fn png(&self) -> Vec<u8> {
        png(self.width, self.height, &self.pixels)
    }
}

/// Average each `factor`×`factor` block of pixels into one.
fn shrink(pixels: &[u32], stride: usize, width: usize, height: usize, factor: u32) -> Vec<u32> {
    let side = factor as usize;
    let count = factor * factor;
    let mut out = vec![0; width * height];
    for (y, row) in out.chunks_exact_mut(width).enumerate() {
        for (x, pixel) in row.iter_mut().enumerate() {
            let mut sum = [0u32; 3];
            for line in 0..side {
                let at = (y * side + line) * stride + x * side;
                for &p in &pixels[at..at + side] {
                    sum = [sum[0] + (p >> 16 & 0xff), sum[1] + (p >> 8 & 0xff), sum[2] + (p & 0xff)];
                }
            }
            *pixel = (sum[0] / count) << 16 | (sum[1] / count) << 8 | (sum[2] / count);
        }
    }
    out
}

fn draw_cursor(c: &Cursor, out: &mut [u32], stride: usize, (width, height): (u32, u32)) {
    for (i, &p) in c.pixels.iter().enumerate() {
        let (dx, dy) = (i as u32 % CURSOR_SIZE, i as u32 / CURSOR_SIZE);
        // `x`/`y` are where the image's corner goes; the guest has already subtracted the hot spot.
        let (x, y) = ((c.x as i32).wrapping_add(dx as i32), (c.y as i32).wrapping_add(dy as i32));
        if x < 0 || y < 0 || x as u32 >= width || y as u32 >= height {
            continue;
        }
        let at = y as usize * stride + x as usize;
        let a = p >> 24;
        let blend = |shift: u32| {
            let (src, dst) = ((p >> shift) & 0xff, (out[at] >> shift) & 0xff);
            // Cursor images have premultiplied alpha.
            (src + dst * (255 - a) / 255).min(255) << shift
        };
        out[at] = (out[at] & 0xff00_0000) | blend(16) | blend(8) | blend(0);
    }
}

// The system's zlib.
#[link(name = "z")]
extern "C" {
    fn compress2(out: *mut u8, out_len: *mut c_ulong, data: *const u8, len: c_ulong, level: c_int) -> c_int;
    fn compressBound(len: c_ulong) -> c_ulong;
    fn crc32(crc: c_ulong, data: *const u8, len: c_uint) -> c_ulong;
}

/// `data` as a zlib stream. Level 0 only stores it.
fn zlib(data: &[u8], level: c_int) -> Vec<u8> {
    // SAFETY: reads only the number given.
    let mut len = unsafe { compressBound(data.len() as c_ulong) };
    let mut out = vec![0; len as usize];
    // SAFETY: `len` says how much room there is, and `data` is as long as told.
    let done = unsafe { compress2(out.as_mut_ptr(), &mut len, data.as_ptr(), data.len() as c_ulong, level) };
    // It can only fail for want of memory, which ends a Rust program elsewhere too.
    assert_eq!(done, 0, "zlib");
    out.truncate(len as usize);
    out
}

/// The level for filtered rows of `line` bytes: the fastest, unless a sixteenth of them (8 rows in every 128) shows
/// that they hardly compress, as a photograph does. Compressing those takes several times as long as storing them,
/// for half the size at best.
fn level_for(raw: &[u8], line: usize) -> c_int {
    let sample: Vec<u8> = raw.chunks(line * 8).step_by(16).flatten().copied().collect();
    c_int::from(zlib(&sample, 1).len() * 6 < sample.len())
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let typed = &out[start..];
    // SAFETY: the slice is as long as told; no screen is large enough to overflow the length.
    let crc = unsafe { crc32(0, typed.as_ptr(), typed.len() as c_uint) } as u32;
    out.extend_from_slice(&crc.to_be_bytes());
}

fn png(width: u32, height: u32, pixels: &[u32]) -> Vec<u8> {
    let line = 1 + 3 * width as usize;
    let mut raw = vec![0; line * height as usize];
    for (row, out) in pixels.chunks_exact(width as usize).zip(raw.chunks_exact_mut(line)) {
        for (p, out) in row.iter().zip(out[1..].as_chunks_mut::<3>().0) {
            *out = [(p >> 16) as u8, (p >> 8) as u8, *p as u8];
        }
    }
    // Each row as its difference from the one above (PNG's Up filter), which is mostly nothing on a desktop. From
    // the bottom, so that the row above is still as it was.
    for at in (0..height as usize).rev() {
        let (above, rest) = raw.split_at_mut(at * line);
        rest[0] = 2;
        if let Some(above) = above.rchunks_exact(line).next() {
            for (byte, up) in rest[1..line].iter_mut().zip(&above[1..]) {
                *byte = byte.wrapping_sub(*up);
            }
        }
    }

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = [width.to_be_bytes(), height.to_be_bytes()].concat();
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &zlib(&raw, level_for(&raw, line)));
    chunk(&mut out, b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_are_counted_once_the_adapter_drives_the_screen() {
        let fb = Framebuffer::new(2, 1);
        assert_eq!(fb.changes(), None);
        fb.write_scanout(0, 0, 2, &[1, 2]);
        let first = fb.changes();
        assert!(first.is_some());
        assert_eq!(fb.changes(), first);
        fb.move_cursor(1, 0);
        assert_ne!(fb.changes(), first);
    }

    #[test]
    fn shows_a_whole_frame_with_the_cursor_in_it() {
        let fb = Framebuffer::new(2, 2);
        let frame = Arc::new(Surface::new(2, 2).unwrap());
        frame.fill(&[1, 2, 3, 4]);
        let mut pixels = vec![0; (CURSOR_SIZE * CURSOR_SIZE) as usize];
        pixels[0] = 0xff00_00ff;
        fb.set_cursor(Some(Cursor { x: 1, y: 1, hot_x: 0, hot_y: 0, pixels }));
        fb.present(frame);
        let mut out = Vec::new();
        fb.read_pixels(&mut out);
        assert_eq!(out, [1, 2, 3, 0xff]);
        assert!(fb.changes().is_some());
    }

    #[test]
    fn the_picture_can_change_size_and_a_screen_without_an_adapter_cannot() {
        let fb = Framebuffer::new(1024, 768);
        assert!(!fb.resize(800, 600));
        let asked = Arc::new(Mutex::new((0, 0)));
        let told = asked.clone();
        fb.on_resize(Box::new(move |w, h| *told.lock().unwrap() = (w, h)));
        assert!(fb.resize(1005, 100));
        assert_eq!(*asked.lock().unwrap(), (1000, MIN_SIZE.1));
        fb.set_picture_size(800, 600);
        fb.write_scanout(799, 599, 1, &[7]);
        let mut out = Vec::new();
        assert_eq!(fb.read_pixels(&mut out), (800, 600));
        assert_eq!(out.last(), Some(&7));
        fb.end_scanout();
        assert_eq!(fb.picture_size(), (1024, 768));
    }

    #[test]
    fn the_adapter_is_told_the_screens_rate_and_not_a_rate_of_nothing() {
        let fb = Framebuffer::new(2, 1);
        fb.set_screen_rate(60_000);
        let told = Arc::new(Mutex::new(Vec::new()));
        let heard = told.clone();
        fb.on_screen_rate(Box::new(move |rate| heard.lock().unwrap().push(rate)));
        fb.set_screen_rate(0);
        fb.set_screen_rate(120_000);
        assert_eq!(*told.lock().unwrap(), [120_000]);
    }

    #[test]
    fn a_monitor_beside_the_first_starts_black_and_has_a_picture_of_its_own() {
        let first = Framebuffer::new(2, 1);
        first.mem.write(FB_BASE, &[1, 0, 0, 0]);
        let second = first.add_monitor();
        assert_eq!(first.other_monitors().len(), 1);
        let mut out = Vec::new();
        assert_eq!(second.read_pixels(&mut out), (2, 1));
        assert_eq!(out, [0, 0]);
        second.write_scanout(0, 0, 2, &[7, 8]);
        first.read_pixels(&mut out);
        assert_eq!(out, [1, 0]);
    }

    #[test]
    fn an_update_changes_only_its_rectangle_and_is_clipped() {
        let fb = Framebuffer::new(4, 3);
        fb.write_scanout(0, 0, 4, &[1; 12]);
        fb.write_scanout(3, 2, 2, &[2; 4]);
        let mut out = Vec::new();
        fb.read_pixels(&mut out);
        assert_eq!(out, [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2]);
    }

    /// What a window does each time it looks at a screen the guest draws into itself, when nothing has changed:
    /// `cargo test --release -p notvm-core idle_poll -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn idle_poll_cost() {
        for (width, height) in [(1280, 800), (1920, 1080), (2560, 1600)] {
            let fb = Framebuffer::new(width, height);
            let (mut frame, mut shown) = (Vec::new(), Vec::new());
            fb.read_pixels(&mut shown);
            let start = std::time::Instant::now();
            for _ in 0..600 {
                fb.read_pixels(&mut frame);
                assert!(std::hint::black_box(&frame) == std::hint::black_box(&shown));
            }
            println!("{width}x{height}: {:.0} us a poll", start.elapsed().as_secs_f64() * 1e6 / 600.0);
        }
    }

    /// The pixels of a PNG as macOS reads it: `sips` makes a bitmap of it, whose rows run from the bottom up.
    fn decoded(png: &[u8], name: &str) -> (u32, u32, Vec<u32>) {
        let at = std::env::temp_dir().join(format!("notvm-fb-{}-{name}", std::process::id()));
        let (from, to) = (at.with_extension("png"), at.with_extension("bmp"));
        std::fs::write(&from, png).unwrap();
        let mut sips = std::process::Command::new("/usr/bin/sips");
        sips.args(["-s", "format", "bmp"]).arg(&from).arg("--out").arg(&to);
        assert!(sips.output().unwrap().status.success());
        let bmp = std::fs::read(&to).unwrap();
        std::fs::remove_file(from).unwrap();
        std::fs::remove_file(to).unwrap();
        let word = |at: usize| i32::from_le_bytes([bmp[at], bmp[at + 1], bmp[at + 2], bmp[at + 3]]);
        let (start, width, height) = (word(10) as usize, word(18) as usize, word(22));
        let (deep, rows) = (usize::from(bmp[28] / 8), height.unsigned_abs() as usize);
        let line = (width * deep).next_multiple_of(4);
        let mut pixels = Vec::new();
        for y in 0..rows {
            let row = start + line * if height > 0 { rows - 1 - y } else { y };
            for p in bmp[row..row + width * deep].chunks(deep) {
                pixels.push(u32::from_le_bytes([p[0], p[1], p[2], 0]));
            }
        }
        (width as u32, rows as u32, pixels)
    }

    /// A sequence that looks like noise to zlib.
    fn noise(count: usize) -> Vec<u32> {
        let mut seed = 0x9e37_79b9u32;
        (0..count)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed & 0xff_ffff
            })
            .collect()
    }

    #[test]
    fn a_png_decodes_to_the_same_pixels() {
        for (width, height) in [(1, 1), (3, 5), (961, 601)] {
            let flat: Vec<u32> = (0..width * height).map(|i| 0x20_40_60 + (i / 97) % 7 * 0x01_02_03).collect();
            for (kind, pixels) in [("flat", flat), ("noise", noise((width * height) as usize))] {
                let file = png(width, height, &pixels);
                assert!(decoded(&file, &format!("{width}x{height}-{kind}")) == (width, height, pixels));
            }
        }
    }

    #[test]
    fn a_desktop_is_compressed_and_noise_is_stored() {
        assert!(png(960, 600, &vec![0x20_40_60; 960 * 600]).len() < 20_000);
        let stored = png(960, 600, &noise(960 * 600)).len();
        assert!((1_728_000..1_730_000).contains(&stored), "{stored}");
    }

    #[test]
    fn png_holds_the_guest_pixels() {
        let fb = Framebuffer::new(2, 1);
        fb.mem.write(FB_BASE, &[0x33, 0x22, 0x11, 0x00, 0xff, 0x00, 0x00, 0x00]); // x8r8g8b8, little endian
        assert_eq!(decoded(&fb.picture_within(u32::MAX).png(), "guest"), (2, 1, vec![0x11_22_33, 0x00_00ff]));
    }

    /// The time and size of a picture:
    /// `cargo test --release -p notvm-core png_cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn png_cost() {
        for (width, height) in [(960u32, 600u32), (1920, 1200), (3840, 2160)] {
            let (w, h) = (width as usize, height as usize);
            let noise = noise(w * h);
            let mut desktop = vec![0; w * h];
            let mut text = vec![0x10_1010; w * h];
            let mut photo = vec![0; w * h];
            for (at, &n) in noise.iter().enumerate() {
                let (x, y) = (at % w, at / w);
                desktop[at] = if (w / 8..w / 2).contains(&x) && (h / 8..h / 2).contains(&y) {
                    0xf0_f0f0
                } else {
                    ((40 + y * 80 / h) << 16 | (60 + x * 60 / w) << 8 | 160) as u32
                };
                // Characters of 8 by 16, most cells filled.
                let cell = noise[(y / 16) * w + x / 8];
                if !cell.is_multiple_of(3) && (2..13).contains(&(y % 16)) && (1..7).contains(&(x % 8)) && n & 1 == 1 {
                    text[at] = 0xc0_c0c0;
                }
                let grain = |shift: u32| (n >> shift & 0xff) % 24;
                photo[at] = ((x * 200 / w) as u32 + grain(0)) << 16
                    | ((y * 200 / h) as u32 + grain(8)) << 8
                    | (((x + y) * 100 / (w + h)) as u32 + grain(16));
            }
            for (kind, pixels) in [("desktop", desktop), ("text", text), ("photo", photo)] {
                let mut best = f64::MAX;
                let mut size = 0;
                for _ in 0..9 {
                    let start = std::time::Instant::now();
                    size = std::hint::black_box(png(width, height, &pixels)).len();
                    best = best.min(start.elapsed().as_secs_f64() * 1e3);
                }
                println!("{width}x{height} {kind}: {best:.1} ms, {size} bytes");
            }
        }
    }

    #[test]
    fn a_small_picture_averages_blocks() {
        let pixels = [0x000000, 0x020406, 0x0a0a0a, 0x0a0a0a, 0x040404, 0x020406, 0x0a0a0a, 0x0a0a0a];
        assert_eq!(shrink(&pixels, 4, 2, 1, 2), [0x020304, 0x0a0a0a]);
    }
}
