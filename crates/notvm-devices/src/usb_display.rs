//! A USB display adapter of the kind a laptop's dock has (DisplayLink), showing its picture in the window. It is a
//! real product that Linux drives with its own `udl` driver, so a guest can have a desktop without any adapter that
//! only virtual machines have.
use crate::virtio_gpu::edid::edid;
use crate::xhci::host::{HostDevice, Outcome, Speed};
use notvm_core::fb::Framebuffer;
use notvm_core::state::{damaged, Reader, Writer};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const EP_OUT: u8 = 0x01;

/// The most the adapter of this kind drives: 1920×1200.
const MAX_PIXELS: u32 = 1920 * 1200;
const MAX_SIDE: u32 = 2048;

// Every command on the bulk endpoint starts with this; on its own it is padding.
const MARK: u8 = 0xaf;
const WRITE_REGISTER: u8 = 0x20;
const WRITE_RAW: u8 = 0x68;
const WRITE_RUN: u8 = 0x69;
const COPY: u8 = 0x6a;
const WRITE_RUNS: u8 = 0x6b;

const REG_WIDTH: usize = 0x0f;
const REG_HEIGHT: usize = 0x17;
const REG_BLANK: usize = 0x1f;
const REG_LOCK: usize = 0xff;
const BLANK_OFF: u8 = 0x07;

struct State {
    registers: [u8; 256],
    /// The picture the adapter holds, 16 bits to a pixel, row by row.
    pixels: Vec<u16>,
    width: u32,
    height: u32,
    /// Whether it is driving the screen.
    showing: bool,
    /// The rows written since the screen was last brought up to date.
    dirty: Option<(u32, u32)>,
    /// The start of a command whose end has not arrived.
    partial: Vec<u8>,
}

pub struct UsbDisplay {
    screen: Arc<Framebuffer>,
    edid: Vec<u8>,
    serial: String,
    state: Mutex<State>,
}

/// 5, 6 and 5 bits of red, green and blue to 8 of each.
fn widen(p: u16) -> u32 {
    let (r, g, b) = (u32::from(p >> 11), u32::from(p >> 5 & 0x3f), u32::from(p & 0x1f));
    (r << 3 | r >> 2) << 16 | (g << 2 | g >> 4) << 8 | (b << 3 | b >> 2)
}

impl State {
    fn put(&mut self, at: usize, pixel: u16) {
        if let Some(p) = self.pixels.get_mut(at) {
            *p = pixel;
            let row = (at / self.width as usize) as u32;
            let (from, to) = self.dirty.unwrap_or((row, row));
            self.dirty = Some((from.min(row), to.max(row)));
        }
    }

    /// Carry out the command at the start of `data` and return its length, or `None` if it is not all there yet.
    fn command(&mut self, data: &[u8]) -> Option<usize> {
        let [mark, kind] = *data.first_chunk()?;
        if mark != MARK || kind == MARK {
            return Some(1);
        }
        let mut at = 2;
        let byte = |at: &mut usize| {
            let b = data.get(*at).copied();
            *at += 1;
            b
        };
        // Addresses count bytes of the adapter's memory, two to a pixel; lengths count pixels, 0 meaning 256.
        let address = |at: &mut usize| {
            let [a, b, c] = [byte(at)?, byte(at)?, byte(at)?];
            Some((usize::from(a) << 16 | usize::from(b) << 8 | usize::from(c)) / 2)
        };
        let count = |at: &mut usize| byte(at).map(|n| if n == 0 { 256 } else { usize::from(n) });
        let pixel = |at: &mut usize| Some(u16::from_be_bytes([byte(at)?, byte(at)?]));
        match kind {
            WRITE_REGISTER => {
                let (register, value) = (byte(&mut at)?, byte(&mut at)?);
                self.registers[usize::from(register)] = value;
            }
            WRITE_RAW => {
                let (to, n) = (address(&mut at)?, count(&mut at)?);
                data.get(..at + 2 * n)?;
                for i in 0..n {
                    let p = pixel(&mut at)?;
                    self.put(to + i, p);
                }
            }
            // Runs of one colour: a length and the pixel, until the count is used up.
            WRITE_RUN => {
                let (to, n) = (address(&mut at)?, count(&mut at)?);
                let mut done = 0;
                let mut runs = Vec::new();
                while done < n {
                    let (length, p) = (count(&mut at)?.min(n - done), pixel(&mut at)?);
                    runs.push((length, p));
                    done += length;
                }
                let mut next = to;
                for (length, p) in runs {
                    (next..next + length).for_each(|i| self.put(i, p));
                    next += length;
                }
            }
            // Pixels as they are, and after each stretch how many more times its last one comes.
            WRITE_RUNS => {
                let (to, n) = (address(&mut at)?, count(&mut at)?);
                let mut line = Vec::with_capacity(n);
                while line.len() < n {
                    let raw = count(&mut at)?.min(n - line.len());
                    for _ in 0..raw {
                        line.push(pixel(&mut at)?);
                    }
                    if line.len() < n {
                        let again = usize::from(byte(&mut at)?).min(n - line.len());
                        line.resize(line.len() + again, *line.last()?);
                    }
                }
                line.into_iter().enumerate().for_each(|(i, p)| self.put(to + i, p));
            }
            COPY => {
                let (to, n, from) = (address(&mut at)?, count(&mut at)?, address(&mut at)?);
                let copied: Vec<u16> = self.pixels.iter().skip(from).take(n).copied().collect();
                copied.into_iter().enumerate().for_each(|(i, p)| self.put(to + i, p));
            }
            // Something this does not know: go on from the next mark.
            _ => {}
        }
        Some(at)
    }
}

impl UsbDisplay {
    /// An adapter drawing on `screen`, with a monitor of that size or the largest it can drive.
    pub fn new(screen: Arc<Framebuffer>, serial: u64) -> UsbDisplay {
        let fits = screen.width <= MAX_SIDE && screen.height <= MAX_SIDE && screen.width * screen.height <= MAX_PIXELS;
        let (width, height) = if fits { (screen.width, screen.height) } else { (1920, 1080) };
        let state = State {
            registers: [0; 256],
            pixels: Vec::new(),
            width: 0,
            height: 0,
            showing: false,
            dirty: None,
            partial: Vec::new(),
        };
        UsbDisplay {
            screen,
            edid: edid(width, height, 60).expect("a size the adapter drives has a description"),
            serial: format!("{serial:012X}"),
            state: Mutex::new(state),
        }
    }

    /// Take on what the registers say, now that the guest has finished writing them.
    fn apply(&self, state: &mut State) {
        let word = |at: usize| u32::from(state.registers[at]) << 8 | u32::from(state.registers[at + 1]);
        let (width, height) = (word(REG_WIDTH), word(REG_HEIGHT));
        let blank = state.registers[REG_BLANK];
        if blank == BLANK_OFF {
            // The screen goes back to what the firmware's own adapter shows: the text console.
            if std::mem::take(&mut state.showing) {
                self.screen.end_scanout();
            }
            return;
        }
        if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE || width * height > MAX_PIXELS {
            return;
        }
        if (width, height) != (state.width, state.height) {
            (state.width, state.height) = (width, height);
            state.pixels = vec![0; (width * height) as usize];
        }
        state.showing = true;
        self.screen.set_picture_size(width, height);
        state.dirty = Some((0, height - 1));
    }

    /// Bring the screen up to date with the rows written.
    fn show(&self, state: &mut State) {
        let Some((from, to)) = state.dirty.take() else { return };
        if !state.showing {
            return;
        }
        let width = state.width as usize;
        let dark = state.registers[REG_BLANK] != 0;
        let rows = &state.pixels[from as usize * width..(to as usize + 1) * width];
        let wide: Vec<u32> = rows.iter().map(|&p| if dark { 0 } else { widen(p) }).collect();
        self.screen.write_scanout(0, from, state.width, &wide);
    }

    fn receive(&self, data: &[u8]) {
        let mut state = self.state.lock().unwrap();
        let mut stream = std::mem::take(&mut state.partial);
        stream.extend_from_slice(data);
        let mut at = 0;
        while at < stream.len() {
            let Some(length) = state.command(&stream[at..]) else { break };
            // Unlocking the video registers is what puts a new mode into effect.
            if stream[at..].starts_with(&[MARK, WRITE_REGISTER, REG_LOCK as u8, 0xff]) {
                self.apply(&mut state);
            }
            at += length;
        }
        stream.drain(..at);
        state.partial = stream;
        self.show(&mut state);
    }

    fn descriptor(&self, kind: u8, index: u8) -> Option<Vec<u8>> {
        let text = |s: &str| {
            let mut d = vec![0, 3];
            d.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
            d[0] = d.len() as u8;
            d
        };
        match kind {
            // DisplayLink's vendor number, one vendor-specific interface.
            1 => Some(vec![18, 1, 0, 2, 0, 0, 0, 64, 0xe9, 0x17, 0x9e, 0x01, 0, 1, 1, 2, 3, 1]),
            6 => Some(vec![10, 6, 0, 2, 0, 0, 0, 64, 1, 0]),
            2 => Some(vec![
                9, 2, 25, 0, 1, 1, 0, 0x80, 250, //
                9, 4, 0, 0, 1, 0xff, 0, 0, 0, //
                7, 5, EP_OUT, 2, 0, 2, 0,
            ]),
            3 => match index {
                0 => Some(vec![4, 3, 9, 4]),
                1 => Some(text("DisplayLink")),
                2 => Some(text("USB VGA Adapter")),
                3 => Some(text(&self.serial)),
                _ => None,
            },
            // The vendor's own: how many pixels this model drives, then an empty entry. Linux has two drivers for
            // these adapters, and the one that only draws a console takes 0 to mean that no mode fits and lets go.
            // The one a desktop can use takes it to mean that there is no limit.
            0x5f => Some(vec![15, 0x5f, 1, 0, 13, 0x00, 0x02, 4, 0, 0, 0, 0, 0, 0, 0]),
            _ => None,
        }
    }
}

impl HostDevice for UsbDisplay {
    fn speed(&self) -> Speed {
        Speed::High
    }

    fn control(&self, setup: [u8; 8], data: &mut [u8]) -> Outcome {
        let reply = |bytes: &[u8], data: &mut [u8]| {
            let n = bytes.len().min(data.len());
            data[..n].copy_from_slice(&bytes[..n]);
            Outcome::Done(n)
        };
        match (setup[0], setup[1]) {
            (0x80, 6) => match self.descriptor(setup[3], setup[2]) {
                Some(d) => reply(&d, data),
                None => Outcome::Stall,
            },
            (0x80..=0x82, 0) => reply(&[0, 0], data),
            (0x80, 8) => reply(&[1], data),
            (0x81, 10) => reply(&[0], data),
            (0x00, 5) | (0x00, 9) | (0x01, 11) | (0x00..=0x02, 1) => Outcome::Done(0),
            // Select the channel the commands go to.
            (0x40, 0x12) => Outcome::Done(data.len()),
            // One byte of the monitor's description, after a byte of status.
            (0xc0, 0x02) if setup[4] == 0xa1 => {
                let byte = self.edid.get(usize::from(setup[3])).copied().unwrap_or(0);
                reply(&[0, byte], data)
            }
            _ => Outcome::Stall,
        }
    }

    fn transfer(&self, endpoint: u8, _interrupt: bool, data: &mut [u8], cancelled: &dyn Fn() -> bool) -> Outcome {
        if endpoint != EP_OUT {
            while !cancelled() {
                std::thread::sleep(Duration::from_millis(20));
            }
            return Outcome::Failed;
        }
        self.receive(data);
        Outcome::Done(data.len())
    }

    // The registers and the picture: the guest sends only what changes, and would not send the rest again.
    fn save(&self) -> Option<Vec<u8>> {
        let state = self.state.lock().unwrap();
        let mut w = Writer::default();
        w.bytes(b"udl");
        w.bytes(&state.registers);
        w.u32(state.width);
        w.u32(state.height);
        w.bool(state.showing);
        w.bytes(&state.pixels.iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<_>>());
        w.bytes(&state.partial);
        Some(w.0)
    }

    fn restore(&self, saved: &[u8]) -> Result<(), String> {
        let mut r = Reader::new(saved);
        if r.bytes()? != b"udl" {
            return Err("this is not a display adapter's state".into());
        }
        let registers: [u8; 256] = r.bytes()?.try_into().map_err(|_| damaged())?;
        let (width, height, showing) = (r.u32()?, r.u32()?, r.bool()?);
        let pixels: Vec<u16> = r.bytes()?.as_chunks().0.iter().map(|&b| u16::from_le_bytes(b)).collect();
        let partial = r.bytes()?.to_vec();
        r.finish()?;
        let sized = width <= MAX_SIDE && height <= MAX_SIDE && pixels.len() == (width * height) as usize;
        if !sized || showing && pixels.is_empty() {
            return Err(damaged());
        }
        let mut state = self.state.lock().unwrap();
        *state = State { registers, pixels, width, height, showing, dirty: None, partial };
        if showing {
            self.screen.set_picture_size(width, height);
            state.dirty = Some((0, height - 1));
            self.show(&mut state);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_is_pinned() {
        let (_, display) = adapter(2, 2);
        *display.state.lock().unwrap() = State {
            registers: std::array::from_fn(|i| i as u8),
            pixels: vec![1, 2, 3, 4, 5, 6],
            width: 3,
            height: 2,
            showing: true,
            dirty: None,
            partial: vec![7, 8],
        };
        crate::pci::saved::pinned("the USB display adapter", &display.save().unwrap(), (314, 0x61dd_f0fa_b9a9_7f54));
    }

    fn adapter(width: u32, height: u32) -> (Arc<Framebuffer>, UsbDisplay) {
        let screen = Arc::new(Framebuffer::new(64, 64));
        let display = UsbDisplay::new(screen.clone(), 7);
        let mut set = Vec::new();
        let mut register = |r: u8, v: u8| set.extend_from_slice(&[MARK, WRITE_REGISTER, r, v]);
        register(0xff, 0x00);
        register(0x0f, (width >> 8) as u8);
        register(0x10, width as u8);
        register(0x17, (height >> 8) as u8);
        register(0x18, height as u8);
        register(0x1f, 0x00);
        register(0xff, 0xff);
        display.receive(&set);
        (screen, display)
    }

    fn pixels(screen: &Framebuffer) -> Vec<u32> {
        let mut out = Vec::new();
        screen.read_pixels(&mut out);
        out
    }

    #[test]
    fn setting_a_mode_takes_the_screen_and_powering_down_gives_it_back() {
        let (screen, display) = adapter(8, 2);
        assert_eq!(screen.picture_size(), (8, 2));
        display.receive(&[MARK, WRITE_REGISTER, 0xff, 0, MARK, WRITE_REGISTER, 0x1f, 7]);
        display.receive(&[MARK, WRITE_REGISTER, 0xff, 0xff]);
        assert_eq!(screen.picture_size(), (64, 64));
    }

    #[test]
    fn pixels_arrive_in_runs_and_copies_even_in_pieces() {
        let (screen, display) = adapter(8, 2);
        // Red, then green and three more of it, then blue: six pixels from the second on.
        let commands = [
            MARK, WRITE_RUNS, 0, 0, 2, 6, 2, 0xf8, 0x00, 0x07, 0xe0, 3, 1, 0x00, 0x1f, //
            // Padding, then the first three of that row copied to the next.
            MARK, MARK, COPY, 0, 0, 16, 3, 0, 0, 0,
        ];
        let (first, rest) = commands.split_at(9);
        display.receive(first);
        display.receive(rest);
        let (red, green, blue) = (0xff0000, 0x00ff00, 0x0000ff);
        let out = pixels(&screen);
        assert_eq!(out[..8], [0, red, green, green, green, green, blue, 0]);
        assert_eq!(out[8..12], [0, red, green, 0]);
    }

    #[test]
    fn the_driver_can_read_the_monitor_and_the_adapter() {
        let (_, display) = adapter(8, 2);
        let mut two = [0; 2];
        let header: Vec<u8> = (0..8)
            .map(|i| {
                assert_eq!(display.control([0xc0, 2, 0, i, 0xa1, 0, 2, 0], &mut two), Outcome::Done(2));
                two[1]
            })
            .collect();
        assert_eq!(header, [0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
        let vendor = display.descriptor(0x5f, 0).unwrap();
        assert_eq!((vendor[0] as usize, vendor[4] as usize), (vendor.len(), vendor.len() - 2));
        let config = display.descriptor(2, 0).unwrap();
        assert_eq!(config.len(), config[2] as usize);
    }

    #[test]
    fn the_picture_survives_a_suspend() {
        let (screen, display) = adapter(8, 2);
        display.receive(&[MARK, WRITE_RAW, 0, 0, 0, 1, 0xf8, 0x00]);
        let after = UsbDisplay::new(Arc::new(Framebuffer::new(64, 64)), 7);
        after.restore(&display.save().unwrap()).unwrap();
        assert_eq!(pixels(&after.screen), pixels(&screen));
    }

    #[test]
    fn survives_anything_the_guest_sends() {
        use crate::fuzz::Rng;
        let (_, display) = adapter(64, 4);
        for seed in 0..5_000 {
            let mut rng = Rng::new(seed);
            let n = rng.below(600) as usize;
            let mut stream = rng.bytes(n);
            // Mostly with the marks and commands in place.
            for at in (0..stream.len().saturating_sub(1)).step_by(11) {
                if rng.below(4) != 0 {
                    stream[at..at + 2].copy_from_slice(&[MARK, [0x20, 0x68, 0x69, 0x6a, 0x6b][rng.below(5) as usize]]);
                }
            }
            display.receive(&stream);
            assert!(display.state.lock().unwrap().partial.len() < 1100);
        }
    }
}
