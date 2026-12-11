//! Intel High Definition Audio: a controller with one playback stream and a codec with one speaker, which Linux and
//! Windows drive with the drivers they come with. The guest's samples are taken from its memory when the Mac's
//! sound output asks for more, so the guest plays at the speed of the real hardware.
mod codec;
mod coreaudio;

use crate::pci::{PciConfig, PciFunction};
use codec::Codec;
use notvm_core::mem::GuestRam;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Instant;

const GCTL: usize = 0x08;
const STATESTS: usize = 0x0e;
const INTCTL: usize = 0x20;
const INTSTS: usize = 0x24;
const WALCLK: usize = 0x30;
const CORBLBASE: usize = 0x40;
const CORBWP: usize = 0x48;
const CORBRP: usize = 0x4a;
const CORBCTL: usize = 0x4c;
const CORBSIZE: usize = 0x4e;
const RIRBLBASE: usize = 0x50;
const RIRBWP: usize = 0x58;
const RIRBCTL: usize = 0x5c;
const RIRBSTS: usize = 0x5d;
const RIRBSIZE: usize = 0x5e;
const DPLBASE: usize = 0x70;
/// The playback stream's descriptor.
const SD: usize = 0x80;
const SDCTL: usize = SD;
const SDSTS: usize = SD + 0x03;
const SDLPIB: usize = SD + 0x04;
const SDCBL: usize = SD + 0x08;
const SDLVI: usize = SD + 0x0c;
const SDFIFOS: usize = SD + 0x10;
const SDFMT: usize = SD + 0x12;
const SDBDPL: usize = SD + 0x18;
const REGISTERS: usize = 0xa0;

const RUN: u8 = 1 << 1;
const BUFFER_DONE_ENABLE: u8 = 1 << 2;
const BUFFER_DONE: u8 = 1 << 2;

/// How the samples of the running stream are laid out: 16 bits each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub rate: u32,
    pub channels: u32,
}

/// What the thread that owns the sound output is told.
pub enum Command {
    Play(Format),
    Stop,
}

pub struct State {
    ram: Arc<GuestRam>,
    line: Box<dyn Fn(bool) + Send>,
    level: bool,
    regs: [u8; REGISTERS],
    codec: Codec,
    /// Where in the buffer list playback is: the entry, and the byte within it.
    entry: u32,
    offset: u32,
    started: Instant,
    output: Sender<Command>,
    playing: bool,
}

impl State {
    fn new(ram: Arc<GuestRam>, line: Box<dyn Fn(bool) + Send>, output: Sender<Command>) -> State {
        let mut state = State {
            ram,
            line,
            level: false,
            regs: [0; REGISTERS],
            codec: Codec::default(),
            entry: 0,
            offset: 0,
            started: Instant::now(),
            output,
            playing: false,
        };
        state.reset();
        state
    }

    /// What the registers hold after a controller reset.
    fn reset(&mut self) {
        self.regs = [0; REGISTERS];
        // One output stream, no input streams, 64-bit addresses; version 1.0.
        self.set16(0x00, 0x1001);
        self.regs[0x03] = 1;
        self.set16(0x04, 0x3c);
        self.set16(0x06, 0x1d);
        // The stream's FIFO. Windows does not start a stream that has none.
        self.set16(SDFIFOS, 0x100);
        // 256 entries, the only size.
        self.regs[CORBSIZE] = 0x42;
        self.regs[RIRBSIZE] = 0x42;
        self.codec = Codec::default();
        (self.entry, self.offset) = (0, 0);
        self.follow_run();
        self.update_irq();
    }

    fn get16(&self, at: usize) -> u16 {
        u16::from_le_bytes(self.regs[at..at + 2].try_into().unwrap())
    }

    fn get32(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.regs[at..at + 4].try_into().unwrap())
    }

    fn set16(&mut self, at: usize, value: u16) {
        self.regs[at..at + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn set32(&mut self, at: usize, value: u32) {
        self.regs[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn base(&self, at: usize) -> u64 {
        self.get32(at) as u64 | (self.get32(at + 4) as u64) << 32
    }

    pub fn format(&self) -> Format {
        let f = self.get16(SDFMT) as u32;
        let base = if f & 1 << 14 != 0 { 44100 } else { 48000 };
        let (multiply, divide) = (((f >> 11) & 7) + 1, ((f >> 8) & 7) + 1);
        Format { rate: base * multiply / divide, channels: (f & 15) + 1 }
    }

    /// Start or stop the sound output when the stream's run bit has changed.
    fn follow_run(&mut self) {
        let run = self.regs[SDCTL] & RUN != 0;
        if run != self.playing {
            self.playing = run;
            // The thread only ends with the device.
            let _ = self.output.send(if run { Command::Play(self.format()) } else { Command::Stop });
        }
    }

    fn update_irq(&mut self) {
        let stream = self.regs[SDSTS] & BUFFER_DONE != 0 && self.regs[SDCTL] & BUFFER_DONE_ENABLE != 0;
        let controller = self.regs[RIRBSTS] & 1 != 0 && self.regs[RIRBCTL] & 1 != 0;
        let enabled = self.get32(INTCTL);
        let mut status = stream as u32 | (controller as u32) << 30;
        if status != 0 {
            status |= 1 << 31;
        }
        self.set32(INTSTS, status);
        let level = enabled & 1 << 31 != 0 && enabled & status & 0x7fff_ffff != 0;
        if level != self.level {
            self.level = level;
            (self.line)(level);
        }
    }

    /// Carry out the verbs the guest has put in its command ring.
    fn run_commands(&mut self) {
        if self.regs[CORBCTL] & RUN == 0 {
            return;
        }
        let (corb, rirb) = (self.base(CORBLBASE), self.base(RIRBLBASE));
        while self.get16(CORBRP) as u8 != self.get16(CORBWP) as u8 {
            let next = (self.get16(CORBRP) as u8).wrapping_add(1);
            let at = corb.wrapping_add(next as u64 * 4);
            if !self.ram.contains(at, 4) {
                break;
            }
            let mut word = [0; 4];
            self.ram.read(at, &mut word);
            self.set16(CORBRP, next as u16);
            let command = u32::from_le_bytes(word);
            let response = self.codec.verb(command);
            let slot = (self.get16(RIRBWP) as u8).wrapping_add(1);
            let at = rirb.wrapping_add(slot as u64 * 8);
            if self.ram.contains(at, 8) {
                self.ram.write(at, &response.to_le_bytes());
                self.ram.write(at + 4, &(command >> 28).to_le_bytes());
                self.set16(RIRBWP, slot as u16);
                self.regs[RIRBSTS] |= 1;
            }
        }
    }

    /// Take the next `out.len()` bytes of the stream, silence if it is not running.
    pub fn pull(&mut self, out: &mut [u8]) {
        out.fill(0);
        if !self.playing {
            return;
        }
        let list = self.base(SDBDPL) & !127;
        let (length, last) = (self.get32(SDCBL), self.get16(SDLVI) as u32 & 255);
        let mut done = 0;
        // Bounded, so that a list of empty buffers cannot hold us.
        for _ in 0..1024 {
            let at = list.wrapping_add(self.entry as u64 * 16);
            if done == out.len() || !self.ram.contains(at, 16) {
                break;
            }
            let mut d = [0; 16];
            self.ram.read(at, &mut d);
            let address = u64::from_le_bytes(d[..8].try_into().unwrap());
            let size = u32::from_le_bytes(d[8..12].try_into().unwrap());
            let n = (size.saturating_sub(self.offset) as usize).min(out.len() - done);
            let from = address.wrapping_add(self.offset as u64);
            if n > 0 && self.ram.contains(from, n) {
                self.ram.read(from, &mut out[done..done + n]);
            }
            done += n;
            self.offset += n as u32;
            let position = self.get32(SDLPIB).wrapping_add(n as u32);
            self.set32(SDLPIB, if length == 0 { 0 } else { position % length });
            if self.offset >= size {
                if d[12] & 1 != 0 {
                    self.regs[SDSTS] |= BUFFER_DONE;
                }
                self.entry = if self.entry >= last { 0 } else { self.entry + 1 };
                self.offset = 0;
            }
        }
        let positions = self.base(DPLBASE);
        if positions & 1 != 0 && self.ram.contains(positions & !127, 4) {
            self.ram.write(positions & !127, &self.get32(SDLPIB).to_le_bytes());
        }
        self.codec.apply_volume(out);
        self.update_irq();
    }

    fn read(&mut self, offset: usize, size: usize) -> u64 {
        if offset == WALCLK {
            // 24 MHz.
            return (self.started.elapsed().as_nanos() * 24 / 1000) as u32 as u64;
        }
        (0..size.min(8))
            .filter(|i| offset + i < REGISTERS)
            .fold(0, |v, i| v | (self.regs[offset + i] as u64) << (8 * i))
    }

    fn write(&mut self, offset: usize, size: usize, value: u64) {
        for i in 0..size.min(8) {
            self.write_byte(offset + i, (value >> (8 * i)) as u8);
        }
        if self.regs[GCTL] & 1 == 0 {
            return;
        }
        // The codec announces itself once the controller is out of reset.
        if offset == GCTL {
            self.regs[STATESTS] |= 1;
        }
        self.run_commands();
        self.follow_run();
        self.update_irq();
    }

    fn write_byte(&mut self, at: usize, value: u8) {
        match at {
            GCTL if value & 1 == 0 => self.reset(),
            // Write one to clear.
            STATESTS | RIRBSTS | SDSTS => self.regs[at] &= !value,
            // Read-only.
            0x00..=0x07 | CORBSIZE | RIRBSIZE => {}
            _ if (INTSTS..INTSTS + 4).contains(&at) => {}
            _ if (SDLPIB..SDLPIB + 4).contains(&at) || (SDFIFOS..SDFIFOS + 2).contains(&at) => {}
            // Setting the top bit sets the write pointer back to the start.
            _ if at == RIRBWP + 1 && value & 0x80 != 0 => self.set16(RIRBWP, 0),
            RIRBWP => {}
            // A stream reset forgets where the stream was.
            SDCTL if value & 1 != 0 => {
                self.regs[at] = value;
                self.regs[SDSTS] = 0;
                self.set32(SDLPIB, 0);
                (self.entry, self.offset) = (0, 0);
            }
            _ if at < REGISTERS => self.regs[at] = value,
            _ => {}
        }
    }
}

pub struct Hda {
    cfg: PciConfig,
    state: Arc<Mutex<State>>,
}

impl Hda {
    /// A sound card that plays through the Mac's default output. `line` drives its interrupt.
    pub fn new(ram: Arc<GuestRam>, line: Box<dyn Fn(bool) + Send>) -> Hda {
        let (output, commands) = std::sync::mpsc::channel();
        let state = Arc::new(Mutex::new(State::new(ram, line, output)));
        coreaudio::spawn(state.clone(), commands);
        let mut cfg = PciConfig::new(0x8086, 0x293e, 0x040300, 0x17aa, 0x2315, 1);
        cfg.add_bar64(0, 0x4000);
        Hda { cfg, state }
    }
}

impl PciFunction for Hda {
    fn config(&mut self) -> &mut PciConfig {
        &mut self.cfg
    }

    fn bar_read(&mut self, _bar: usize, offset: u64, size: usize) -> u64 {
        self.state.lock().unwrap().read(offset as usize, size)
    }

    fn bar_write(&mut self, _bar: usize, offset: u64, size: usize, value: u64) {
        self.state.lock().unwrap().write(offset as usize, size, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    const BASE: u64 = 0x4000_0000;

    #[test]
    fn answers_verbs_and_plays_a_buffer_list() {
        let ram = Arc::new(GuestRam::new(BASE, 1 << 20));
        let raised = Arc::new(AtomicBool::new(false));
        let irq = raised.clone();
        let (output, commands) = std::sync::mpsc::channel();
        let mut s = State::new(ram.clone(), Box::new(move |level| irq.store(level, Ordering::SeqCst)), output);
        s.write(GCTL, 4, 1);
        assert_eq!(s.read(STATESTS, 2), 1);

        // Ask the root node who made the codec, through the rings.
        let (corb, rirb) = (BASE + 0x1000, BASE + 0x2000);
        ram.write(corb + 4, &0x000f_0000u32.to_le_bytes());
        s.write(CORBLBASE, 4, corb);
        s.write(RIRBLBASE, 4, rirb);
        s.write(INTCTL, 4, 1 << 31 | 1 << 30 | 1);
        s.write(RIRBCTL, 1, 3);
        s.write(CORBCTL, 1, 2);
        s.write(CORBWP, 2, 1);
        assert_eq!(s.read(RIRBWP, 2), 1);
        let mut response = [0; 4];
        ram.read(rirb + 8, &mut response);
        assert_eq!(u32::from_le_bytes(response), 0x10ec_0269);
        assert!(raised.load(Ordering::SeqCst));
        s.write(RIRBSTS, 1, 5);
        assert!(!raised.load(Ordering::SeqCst));

        // Two buffers of 8 bytes, the second of which asks for an interrupt.
        let (list, first, second, positions) = (BASE + 0x3000, BASE + 0x4000, BASE + 0x5000, BASE + 0x6000);
        for (i, (address, flags)) in [(first, 0u32), (second, 1)].into_iter().enumerate() {
            let at = list + i as u64 * 16;
            ram.write(at, &address.to_le_bytes());
            ram.write(at + 8, &8u32.to_le_bytes());
            ram.write(at + 12, &flags.to_le_bytes());
        }
        ram.write(first, &[1, 0, 2, 0, 3, 0, 4, 0]);
        ram.write(second, &[5, 0, 6, 0, 7, 0, 8, 0]);
        s.write(SDBDPL, 4, list);
        s.write(SDCBL, 4, 16);
        s.write(SDLVI, 2, 1);
        s.write(SDFMT, 2, 0x0011);
        s.write(DPLBASE, 4, positions | 1);
        s.write(SDCTL, 1, (RUN | BUFFER_DONE_ENABLE) as u64);
        assert!(matches!(commands.try_recv(), Ok(Command::Play(Format { rate: 48000, channels: 2 }))));

        let mut out = [0; 12];
        s.pull(&mut out);
        assert_eq!(out, [1, 0, 2, 0, 3, 0, 4, 0, 5, 0, 6, 0]);
        assert_eq!(s.read(SDLPIB, 4), 12);
        assert!(!raised.load(Ordering::SeqCst));
        // Past the end of the second buffer, and around to the first.
        s.pull(&mut out);
        assert_eq!(out, [7, 0, 8, 0, 1, 0, 2, 0, 3, 0, 4, 0]);
        assert_eq!(s.read(SDLPIB, 4), 8);
        assert!(raised.load(Ordering::SeqCst));
        let mut position = [0; 4];
        ram.read(positions, &mut position);
        assert_eq!(u32::from_le_bytes(position), 8);
        s.write(SDSTS, 1, BUFFER_DONE as u64);
        assert!(!raised.load(Ordering::SeqCst));

        s.write(SDCTL, 1, 0);
        assert!(matches!(commands.try_recv(), Ok(Command::Stop)));
        s.pull(&mut out);
        assert_eq!(out, [0; 12]);
    }

    #[test]
    fn survives_anything_the_guest_does() {
        use crate::fuzz::Rng;
        for seed in 0..300 {
            let mut rng = Rng::new(seed);
            let (output, _commands) = std::sync::mpsc::channel();
            let mut s = State::new(rng.ram(), Box::new(|_| {}), output);
            s.write(GCTL, 4, 1);
            for _ in 0..300 {
                match rng.below(4) {
                    0 => s.pull(&mut vec![0; rng.below(8192) as usize]),
                    1 => {
                        s.read(rng.below(0x100) as usize, 1 << rng.below(3));
                    }
                    _ => {
                        let at = rng.below(REGISTERS as u64 + 8) as usize;
                        let v = rng.value();
                        // Keep the controller out of reset, mostly.
                        let v = if at == GCTL && rng.below(8) != 0 { v | 1 } else { v };
                        s.write(at, 1 << rng.below(4), v);
                    }
                }
            }
        }
    }
}
