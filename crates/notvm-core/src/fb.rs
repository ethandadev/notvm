//! A linear framebuffer in its own guest-physical window, like the VRAM aperture of a real graphics adapter.
//!
//! The guest sees plain pixels (32-bit little-endian `x8r8g8b8`): the firmware exposes them as UEFI graphics output
//! and Linux drives them with `simpledrm`/`efifb`, so no guest driver is needed.

use crate::mem::GuestRam;
use crate::surface::Surface;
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
            mem: GuestRam::new(FB_BASE, size),
            width,
            height,
        }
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

    pub fn cursor_at(&self) -> Option<(u32, u32, u32, u32)> {
        self.scanout.lock().unwrap().cursor.as_ref().map(|c| (c.x, c.y, c.hot_x, c.hot_y))
    }

    pub fn move_cursor(&self, x: u32, y: u32) {
        if let Some(c) = &mut self.scanout.lock().unwrap().cursor {
            (c.x, c.y) = (x, y);
        }
        self.changed();
    }

    /// The current picture as a PNG file (uncompressed, which keeps this free of dependencies).
    pub fn to_png(&self) -> Vec<u8> {
        self.to_png_within(u32::MAX)
    }

    /// The same, made smaller by a whole factor until it is no wider than `width`.
    pub fn to_png_within(&self, width: u32) -> Vec<u8> {
        let mut pixels = Vec::new();
        let (wide, high) = self.read_pixels(&mut pixels);
        let factor = wide.div_ceil(width.max(1)).clamp(1, wide.min(high).max(1));
        if factor == 1 {
            return png(wide, high, &pixels);
        }
        let small = shrink(&pixels, wide as usize, (wide / factor) as usize, (high / factor) as usize, factor);
        png(wide / factor, high / factor, &small)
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

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (n, e) in table.iter_mut().enumerate() {
        *e = (0..8).fold(n as u32, |c, _| if c & 1 == 1 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 });
    }
    !data.iter().fold(!0u32, |c, b| table[((c ^ *b as u32) & 0xff) as usize] ^ (c >> 8))
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    // 5552 is the longest run that cannot overflow before reducing.
    for chunk in data.chunks(5552) {
        for byte in chunk {
            a += *byte as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    b << 16 | a
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn png(width: u32, height: u32, pixels: &[u32]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(height as usize * (1 + 3 * width as usize));
    for row in pixels.chunks(width as usize) {
        raw.push(0); // no filter
        for p in row {
            raw.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
        }
    }
    // A zlib stream of "stored" deflate blocks.
    let mut z = vec![0x78, 0x01];
    let blocks = raw.chunks(0xffff).count();
    for (i, block) in raw.chunks(0xffff).enumerate() {
        z.push((i + 1 == blocks) as u8);
        z.extend_from_slice(&(block.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(block.len() as u16)).to_le_bytes());
        z.extend_from_slice(block);
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = [width.to_be_bytes(), height.to_be_bytes()].concat();
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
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

    #[test]
    fn checksums_match_known_values() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11e6_0398);
    }

    #[test]
    fn png_holds_the_guest_pixels() {
        let fb = Framebuffer::new(2, 1);
        fb.mem.write(FB_BASE, &[0x33, 0x22, 0x11, 0x00, 0xff, 0x00, 0x00, 0x00]); // x8r8g8b8, little endian
        let p = fb.to_png();
        assert_eq!(&p[1..4], b"PNG");
        let raw = [0u8, 0x11, 0x22, 0x33, 0x00, 0x00, 0xff];
        assert!(p.windows(raw.len()).any(|w| w == raw));
    }

    #[test]
    fn a_small_picture_averages_blocks() {
        let pixels = [0x000000, 0x020406, 0x0a0a0a, 0x0a0a0a, 0x040404, 0x020406, 0x0a0a0a, 0x0a0a0a];
        assert_eq!(shrink(&pixels, 4, 2, 1, 2), [0x020304, 0x0a0a0a]);
    }
}
