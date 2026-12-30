//! Intel High Definition Audio: a controller with one playback stream and a codec with one speaker, which Linux and
//! Windows drive with the drivers they come with. The guest's samples are taken from its memory when the Mac's
//! sound output asks for more, so the guest plays at the speed of the real hardware.
mod codec;
mod coreaudio;

use crate::pci::{BusMaster, PciConfig, PciFunction, Turn};
use codec::Codec;
use notvm_core::mem::GuestRam;
pub use notvm_core::sound::{muted, set_muted};
use notvm_core::state::{damaged, Reader, Writer};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
/// Where the stream descriptors begin, and how long each is. Input streams come before output streams.
const SD: usize = 0x80;
const SD_SIZE: usize = 0x20;
// The registers of a descriptor.
const SDCTL: usize = 0x00;
const SDSTS: usize = 0x03;
const SDLPIB: usize = 0x04;
const SDCBL: usize = 0x08;
const SDLVI: usize = 0x0c;
const SDFIFOS: usize = 0x10;
const SDFMT: usize = 0x12;
const SDBDPL: usize = 0x18;
const REGISTERS: usize = SD + 2 * SD_SIZE;

const RUN: u8 = 1 << 1;
const BUFFER_DONE_ENABLE: u8 = 1 << 2;
const BUFFER_DONE: u8 = 1 << 2;

/// How the samples of the running stream are laid out: 16 bits each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Format {
    pub rate: u32,
    pub channels: u32,
}

/// What the thread that owns the sound output is told.
pub enum Command {
    Start(Format),
    Stop,
}

pub struct State {
    ram: Arc<GuestRam>,
    line: Box<dyn Fn(bool) + Send>,
    level: bool,
    regs: [u8; REGISTERS],
    codec: Codec,
    started: Instant,
    playback: Stream,
    /// The microphone's stream, on a machine that has one.
    capture: Option<Stream>,
    /// The machine is being saved: the samples stay where they are.
    frozen: bool,
    /// Bus Master has been cleared (see [`BusMaster`]): the guest's memory is neither read nor written.
    halted: bool,
    /// A beep the VMM itself plays, before the guest has any sound of its own (see [`Beeper`]).
    beep: Option<(Vec<u8>, usize)>,
}

/// The sound of every beep: 48000 samples a second of 16 bits, two channels.
const BEEP_FORMAT: Format = Format { rate: 48000, channels: 2 };

/// The samples of a beep pattern: a list of (frequency in hertz, length in milliseconds), a frequency of 0 being a
/// pause. A square wave, as the speaker of a PC made it, not loud.
pub fn beep_samples(pattern: &[(u32, u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    for &(hz, ms) in pattern {
        let frames = (BEEP_FORMAT.rate as u64 * ms as u64 / 1000) as usize;
        for i in 0..frames {
            let high = hz != 0 && (i as u64 * hz as u64 * 2 / BEEP_FORMAT.rate as u64).is_multiple_of(2);
            let value: i16 = if hz == 0 {
                0
            } else if high {
                5000
            } else {
                -5000
            };
            for _ in 0..BEEP_FORMAT.channels {
                out.extend(value.to_le_bytes());
            }
        }
    }
    out
}

/// A way to make the card beep from the VMM, as a PC does when it has nothing to start from.
#[derive(Clone)]
pub struct Beeper(Arc<Mutex<State>>);

impl Beeper {
    /// Play the pattern (see [`beep_samples`]) through the Mac's output, unless the guest is playing something. It
    /// returns at once.
    pub fn play(&self, pattern: &[(u32, u32)]) {
        let samples = beep_samples(pattern);
        let length = Duration::from_millis(pattern.iter().map(|&(_, ms)| ms as u64).sum());
        let thread = {
            let mut state = self.0.lock().unwrap();
            if state.playback.running || samples.is_empty() {
                return;
            }
            state.beep = Some((samples, 0));
            state.playback.thread.clone()
        };
        let _ = thread.send(Command::Start(BEEP_FORMAT));
        let state = self.0.clone();
        std::thread::spawn(move || {
            // A little over, for what is on its way out.
            std::thread::sleep(length + Duration::from_millis(300));
            let mut state = state.lock().unwrap();
            state.beep = None;
            if !state.playback.running {
                let _ = state.playback.thread.send(Command::Stop);
            }
        });
    }
}

/// One direction of sound: the stream's place among the descriptors, and where in its buffer list it is.
struct Stream {
    number: usize,
    entry: u32,
    offset: u32,
    running: bool,
    /// The thread that moves its samples.
    thread: Sender<Command>,
}

impl Stream {
    fn new(number: usize, thread: Sender<Command>) -> Stream {
        Stream { number, entry: 0, offset: 0, running: false, thread }
    }

    fn at(&self) -> usize {
        SD + self.number * SD_SIZE
    }
}

impl State {
    fn new(
        ram: Arc<GuestRam>,
        line: Box<dyn Fn(bool) + Send>,
        output: Sender<Command>,
        input: Option<Sender<Command>>,
    ) -> State {
        let capture = input.map(|thread| Stream::new(0, thread));
        let mut state = State {
            ram,
            line,
            level: false,
            regs: [0; REGISTERS],
            codec: Codec::default(),
            started: Instant::now(),
            playback: Stream::new(capture.is_some() as usize, output),
            capture,
            frozen: false,
            halted: false,
            beep: None,
        };
        state.reset();
        state
    }

    /// What the registers hold after a controller reset.
    fn reset(&mut self) {
        self.regs = [0; REGISTERS];
        // One output stream, an input stream for the microphone, 64-bit addresses; version 1.0.
        self.set16(0x00, 0x1001 | (self.capture.is_some() as u16) << 8);
        self.regs[0x03] = 1;
        self.set16(0x04, 0x3c);
        self.set16(0x06, 0x1d);
        // The stream's FIFO. Windows does not start a stream that has none.
        for stream in 0..=self.playback.number {
            self.set16(SD + stream * SD_SIZE + SDFIFOS, 0x100);
        }
        // 256 entries, the only size.
        self.regs[CORBSIZE] = 0x42;
        self.regs[RIRBSIZE] = 0x42;
        self.codec = Codec::new(self.capture.is_some());
        for stream in [Some(&mut self.playback), self.capture.as_mut()].into_iter().flatten() {
            (stream.entry, stream.offset) = (0, 0);
        }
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

    fn format(&self, sd: usize) -> Format {
        let f = self.get16(sd + SDFMT) as u32;
        let base = if f & 1 << 14 != 0 { 44100 } else { 48000 };
        let (multiply, divide) = (((f >> 11) & 7) + 1, ((f >> 8) & 7) + 1);
        Format { rate: base * multiply / divide, channels: (f & 15) + 1 }
    }

    /// Start or stop the threads of the streams whose run bit has changed.
    fn follow_run(&mut self) {
        let run = |regs: &[u8], stream: &Stream| regs[stream.at() + SDCTL] & RUN != 0;
        let format =
            [self.format(self.playback.at()), self.capture.as_ref().map_or(Format::default(), |c| self.format(c.at()))];
        let streams = [Some(&mut self.playback), self.capture.as_mut()];
        for (stream, format) in streams.into_iter().zip(format) {
            let Some(stream) = stream else { continue };
            let running = run(&self.regs, stream);
            if running != stream.running {
                stream.running = running;
                // The thread only ends with the device.
                let _ = stream.thread.send(if running { Command::Start(format) } else { Command::Stop });
            }
        }
    }

    fn update_irq(&mut self) {
        // A stream's interrupt is the bit of its number.
        let mut streams = 0;
        for number in 0..=self.playback.number {
            let sd = SD + number * SD_SIZE;
            let done = self.regs[sd + SDSTS] & BUFFER_DONE != 0 && self.regs[sd + SDCTL] & BUFFER_DONE_ENABLE != 0;
            streams |= (done as u32) << number;
        }
        let controller = self.regs[RIRBSTS] & 1 != 0 && self.regs[RIRBCTL] & 1 != 0;
        let enabled = self.get32(INTCTL);
        let mut status = streams | (controller as u32) << 30;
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
        if self.regs[CORBCTL] & RUN == 0 || self.halted {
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

    /// Take up the commands again, which were left where they were. The streams go on by themselves.
    fn go_on(&mut self) {
        self.halted = false;
        self.run_commands();
        self.update_irq();
    }

    /// Take the next `out.len()` bytes of what is played, silence if nothing is.
    pub fn pull(&mut self, out: &mut [u8]) {
        out.fill(0);
        if let Some((samples, at)) = &mut self.beep {
            let n = out.len().min(samples.len() - *at);
            out[..n].copy_from_slice(&samples[*at..*at + n]);
            *at += n;
            if *at >= samples.len() {
                self.beep = None;
            }
            return;
        }
        let sd = self.playback.at();
        let (mut entry, mut offset) = (self.playback.entry, self.playback.offset);
        if !self.playback.running || self.frozen || self.halted {
            return;
        }
        self.walk(sd, &mut entry, &mut offset, out.len(), |ram, from, at, n| ram.read(from, &mut out[at..at + n]));
        (self.playback.entry, self.playback.offset) = (entry, offset);
        self.store_position(self.playback.number, sd);
        self.codec.apply_volume(out);
        self.update_irq();
    }

    /// Put `samples` from the microphone where the guest is recording to; dropped if it is not.
    pub fn push(&mut self, samples: &mut [u8]) {
        let Some(capture) = &self.capture else { return };
        let (number, sd, running) = (capture.number, capture.at(), capture.running);
        let (mut entry, mut offset) = (capture.entry, capture.offset);
        if !running || self.frozen || self.halted {
            return;
        }
        self.codec.apply_capture_volume(samples);
        self.walk(sd, &mut entry, &mut offset, samples.len(), |ram, to, at, n| ram.write(to, &samples[at..at + n]));
        if let Some(capture) = &mut self.capture {
            (capture.entry, capture.offset) = (entry, offset);
        }
        self.store_position(number, sd);
        self.update_irq();
    }

    /// Move `wanted` bytes along the buffer list of the stream at `sd`, handing each piece that is in guest RAM to
    /// `copy` with where it is in the guest, where it is in the samples, and its length.
    fn walk(
        &mut self,
        sd: usize,
        entry: &mut u32,
        offset: &mut u32,
        wanted: usize,
        mut copy: impl FnMut(&GuestRam, u64, usize, usize),
    ) {
        let list = self.base(sd + SDBDPL) & !127;
        let (length, last) = (self.get32(sd + SDCBL), self.get16(sd + SDLVI) as u32 & 255);
        let mut done = 0;
        // Bounded, so that a list of empty buffers cannot hold us.
        for _ in 0..1024 {
            let at = list.wrapping_add(*entry as u64 * 16);
            if done == wanted || !self.ram.contains(at, 16) {
                break;
            }
            let mut d = [0; 16];
            self.ram.read(at, &mut d);
            let address = u64::from_le_bytes(d[..8].try_into().unwrap());
            let size = u32::from_le_bytes(d[8..12].try_into().unwrap());
            let n = (size.saturating_sub(*offset) as usize).min(wanted - done);
            let place = address.wrapping_add(*offset as u64);
            if n > 0 && self.ram.contains(place, n) {
                copy(&self.ram, place, done, n);
            }
            done += n;
            *offset += n as u32;
            let position = self.get32(sd + SDLPIB).wrapping_add(n as u32);
            self.set32(sd + SDLPIB, if length == 0 { 0 } else { position % length });
            if *offset >= size {
                if d[12] & 1 != 0 {
                    self.regs[sd + SDSTS] |= BUFFER_DONE;
                }
                *entry = if *entry >= last { 0 } else { *entry + 1 };
                *offset = 0;
            }
        }
    }

    /// Where stream `number` is, for a guest that reads that from memory rather than from the register.
    fn store_position(&mut self, number: usize, sd: usize) {
        let positions = self.base(DPLBASE);
        let at = (positions & !127).wrapping_add(number as u64 * 8);
        if positions & 1 != 0 && self.ram.contains(at, 4) {
            self.ram.write(at, &self.get32(sd + SDLPIB).to_le_bytes());
        }
    }

    fn save(&self, w: &mut Writer) {
        w.bytes(&self.regs);
        w.bool(self.level);
        // The wall clock the guest reads, which carries on from where it was.
        w.u64(self.started.elapsed().as_nanos() as u64);
        self.codec.save(w);
        for stream in [Some(&self.playback), self.capture.as_ref()].into_iter().flatten() {
            w.u32(stream.entry);
            w.u32(stream.offset);
        }
    }

    fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        self.regs = r.bytes()?.try_into().map_err(|_| damaged())?;
        self.level = r.bool()?;
        let ran = std::time::Duration::from_nanos(r.u64()?);
        self.started = Instant::now().checked_sub(ran).unwrap_or_else(Instant::now);
        self.codec.restore(r)?;
        for stream in [Some(&mut self.playback), self.capture.as_mut()].into_iter().flatten() {
            (stream.entry, stream.offset) = (r.u32()?, r.u32()?);
        }
        // Start the Mac's sound again for whatever was playing.
        self.follow_run();
        Ok(())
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
        // The register within a stream descriptor this is, if it is one.
        let stream = at.checked_sub(SD).map(|within| (within / SD_SIZE, within % SD_SIZE));
        if let Some((number, register)) = stream {
            if number > self.playback.number {
                return;
            }
            let sd = at - register;
            match register {
                // Write one to clear.
                SDSTS => self.regs[at] &= !value,
                // Read-only.
                _ if (SDLPIB..SDLPIB + 4).contains(&register) || (SDFIFOS..SDFIFOS + 2).contains(&register) => {}
                // A stream reset forgets where the stream was.
                SDCTL if value & 1 != 0 => {
                    self.regs[at] = value;
                    self.regs[sd + SDSTS] = 0;
                    self.set32(sd + SDLPIB, 0);
                    for stream in [Some(&mut self.playback), self.capture.as_mut()].into_iter().flatten() {
                        if stream.number == number {
                            (stream.entry, stream.offset) = (0, 0);
                        }
                    }
                }
                _ => self.regs[at] = value,
            }
            return;
        }
        match at {
            GCTL if value & 1 == 0 => self.reset(),
            // Write one to clear.
            STATESTS | RIRBSTS => self.regs[at] &= !value,
            // Read-only.
            0x00..=0x07 | CORBSIZE | RIRBSIZE => {}
            _ if (INTSTS..INTSTS + 4).contains(&at) => {}
            // Setting the top bit sets the write pointer back to the start.
            _ if at == RIRBWP + 1 && value & 0x80 != 0 => self.set16(RIRBWP, 0),
            RIRBWP => {}
            _ => self.regs[at] = value,
        }
    }
}

pub struct Hda {
    cfg: PciConfig,
    state: Arc<Mutex<State>>,
    bus: BusMaster,
}

impl Hda {
    /// A sound card that plays through the Mac's default output and, with `microphone`, records from its default
    /// input. `line` drives its interrupt.
    pub fn new(ram: Arc<GuestRam>, line: Box<dyn Fn(bool) + Send>, microphone: bool) -> Hda {
        let (output, commands) = std::sync::mpsc::channel();
        let (input, recording) = std::sync::mpsc::channel();
        let state = Arc::new(Mutex::new(State::new(ram, line, output, microphone.then_some(input))));
        notvm_core::sound::card_present();
        coreaudio::spawn(state.clone(), commands);
        if microphone {
            coreaudio::spawn_capture(state.clone(), recording);
        }
        Hda::around(state)
    }

    /// The function of a card that is there already, with its threads or (in the tests) without.
    fn around(state: Arc<Mutex<State>>) -> Hda {
        let mut cfg = PciConfig::new(0x8086, 0x293e, 0x040300, 0x17aa, 0x2315, 1);
        cfg.add_bar64(0, 0x4000);
        Hda { cfg, state, bus: BusMaster::default() }
    }

    /// What makes the card beep, which stays usable after the card is handed to the machine.
    pub fn beeper(&self) -> Beeper {
        Beeper(self.state.clone())
    }
}

impl PciFunction for Hda {
    fn config(&mut self) -> &mut PciConfig {
        &mut self.cfg
    }

    fn freeze(&mut self) {
        self.state.lock().unwrap().frozen = true;
    }

    fn thaw(&mut self) {
        self.state.lock().unwrap().frozen = false;
    }

    fn save(&mut self, w: &mut Writer) -> Result<(), String> {
        self.state.lock().unwrap().save(w);
        self.bus.save(w);
        Ok(())
    }

    fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        let mut state = self.state.lock().unwrap();
        state.restore(r)?;
        state.halted = self.bus.restore(r, &self.cfg)?;
        Ok(())
    }

    fn config_written(&mut self) {
        // The lock waits for what is going into or out of memory.
        match self.bus.written(&self.cfg) {
            Turn::Halt => self.state.lock().unwrap().halted = true,
            Turn::GoOn => self.state.lock().unwrap().go_on(),
            Turn::Same => {}
        }
    }

    fn bar_read(&mut self, _bar: usize, offset: u64, size: usize) -> u64 {
        self.state.lock().unwrap().read(offset as usize, size)
    }

    fn bar_write(&mut self, _bar: usize, offset: u64, size: usize, value: u64) {
        let offset = offset as usize;
        let mut state = self.state.lock().unwrap();
        // The doorbells: a command put in the ring, and a stream told to run.
        let stream = offset >= SD && (offset - SD).is_multiple_of(SD_SIZE) && value & RUN as u64 != 0;
        if (offset == CORBWP || stream) && self.bus.rung() {
            state.halted = false;
        }
        state.write(offset, size, value);
        if offset == GCTL && value & 1 == 0 {
            state.halted = self.bus.reset(&self.cfg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn what_is_saved_is_pinned() {
        use crate::pci::saved::{halted, pinned};
        let ram = Arc::new(GuestRam::new(BASE, 1 << 16));
        let (output, _commands) = std::sync::mpsc::channel();
        let (input, _recording) = std::sync::mpsc::channel();
        let mut state = State::new(ram, Box::new(|_| {}), output, Some(input));
        state.regs.iter_mut().enumerate().for_each(|(i, v)| *v = i as u8);
        state.level = true;
        (state.playback.entry, state.playback.offset) = (1, 2);
        let capture = state.capture.as_mut().unwrap();
        (capture.entry, capture.offset) = (3, 4);
        let mut card = Hda::around(Arc::new(Mutex::new(state)));
        let mut save = |pin| {
            let mut w = Writer::default();
            card.save(&mut w).unwrap();
            // How long the card has been running, in nanoseconds.
            let at = 8 + REGISTERS + 1;
            w.0[at..at + 8].fill(0);
            pinned("the sound card", &w.0, pin);
            card.bus = halted();
        };
        save((253, 0x5c75_a9b2_663f_9824));
        save((254, 0x5b87_7f23_be0f_86df));
    }

    const BASE: u64 = 0x4000_0000;

    #[test]
    fn a_beep_is_a_tone_and_a_pause_and_is_played_once() {
        let samples = beep_samples(&[(1000, 100), (0, 50), (500, 10)]);
        // 48 samples per millisecond, 4 bytes each.
        assert_eq!(samples.len(), (100 + 50 + 10) * 48 * 4);
        let tone = &samples[..100 * 48 * 4];
        let pause = &samples[100 * 48 * 4..150 * 48 * 4];
        assert!(tone.iter().any(|&b| b != 0) && pause.iter().all(|&b| b == 0));
        // One thousand hertz is a thousand turns a second: 48 samples a turn, so the sign changes every 24.
        let first: Vec<i16> =
            tone.as_chunks::<4>().0.iter().take(48).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        assert!(first[..24].iter().all(|&v| v == 5000) && first[24..].iter().all(|&v| v == -5000));

        let ram = Arc::new(GuestRam::new(BASE, 1 << 16));
        let (output, commands) = std::sync::mpsc::channel();
        let state = Arc::new(Mutex::new(State::new(ram, Box::new(|_| {}), output, None)));
        let beeper = Beeper(state.clone());
        beeper.play(&[(1000, 10)]);
        assert!(matches!(commands.try_recv(), Ok(Command::Start(Format { rate: 48000, channels: 2 }))));
        let mut out = vec![0; 10 * 48 * 4 + 400];
        state.lock().unwrap().pull(&mut out);
        assert!(out[..10 * 48 * 4].iter().any(|&b| b != 0));
        assert!(out[10 * 48 * 4..].iter().all(|&b| b == 0), "the beep ends, and silence follows");
        assert!(state.lock().unwrap().beep.is_none());
        // Once it has run its time the sound is stopped.
        assert!(matches!(commands.recv_timeout(Duration::from_secs(2)), Ok(Command::Stop)));
        // A guest that is playing is not talked over.
        {
            let mut state = state.lock().unwrap();
            state.playback.running = true;
        }
        beeper.play(&[(1000, 10)]);
        assert!(state.lock().unwrap().beep.is_none());
    }

    #[test]
    fn a_saved_card_starts_its_sound_again() {
        let ram = Arc::new(GuestRam::new(BASE, 1 << 16));
        let (output, _commands) = std::sync::mpsc::channel();
        let mut before = State::new(ram.clone(), Box::new(|_| {}), output, None);
        before.write(GCTL, 4, 1);
        before.write(SD + SDFMT, 2, 0x0011);
        before.write(SD + SDCTL, 1, RUN as u64);
        let mut w = Writer::default();
        before.save(&mut w);

        let (output, commands) = std::sync::mpsc::channel();
        let mut after = State::new(ram, Box::new(|_| {}), output, None);
        after.restore(&mut Reader::new(&w.0)).unwrap();
        assert!(matches!(commands.try_recv(), Ok(Command::Start(Format { rate: 48000, channels: 2 }))));
        assert_eq!(after.regs, before.regs);
    }

    #[test]
    fn answers_verbs_and_plays_a_buffer_list() {
        let ram = Arc::new(GuestRam::new(BASE, 1 << 20));
        let raised = Arc::new(AtomicBool::new(false));
        let irq = raised.clone();
        let (output, commands) = std::sync::mpsc::channel();
        let mut s = State::new(ram.clone(), Box::new(move |level| irq.store(level, Ordering::SeqCst)), output, None);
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
        s.write(SD + SDBDPL, 4, list);
        s.write(SD + SDCBL, 4, 16);
        s.write(SD + SDLVI, 2, 1);
        s.write(SD + SDFMT, 2, 0x0011);
        s.write(DPLBASE, 4, positions | 1);
        s.write(SD + SDCTL, 1, (RUN | BUFFER_DONE_ENABLE) as u64);
        assert!(matches!(commands.try_recv(), Ok(Command::Start(Format { rate: 48000, channels: 2 }))));

        let mut out = [0; 12];
        s.pull(&mut out);
        assert_eq!(out, [1, 0, 2, 0, 3, 0, 4, 0, 5, 0, 6, 0]);
        assert_eq!(s.read(SD + SDLPIB, 4), 12);
        assert!(!raised.load(Ordering::SeqCst));
        // Past the end of the second buffer, and around to the first.
        s.pull(&mut out);
        assert_eq!(out, [7, 0, 8, 0, 1, 0, 2, 0, 3, 0, 4, 0]);
        assert_eq!(s.read(SD + SDLPIB, 4), 8);
        assert!(raised.load(Ordering::SeqCst));
        let mut position = [0; 4];
        ram.read(positions, &mut position);
        assert_eq!(u32::from_le_bytes(position), 8);
        s.write(SD + SDSTS, 1, BUFFER_DONE as u64);
        assert!(!raised.load(Ordering::SeqCst));

        s.write(SD + SDCTL, 1, 0);
        assert!(matches!(commands.try_recv(), Ok(Command::Stop)));
        s.pull(&mut out);
        assert_eq!(out, [0; 12]);
    }

    #[test]
    fn records_into_the_guest() {
        let ram = Arc::new(GuestRam::new(BASE, 1 << 20));
        let raised = Arc::new(AtomicBool::new(false));
        let irq = raised.clone();
        let (output, _playback) = std::sync::mpsc::channel();
        let (input, commands) = std::sync::mpsc::channel();
        let line = Box::new(move |level| irq.store(level, Ordering::SeqCst));
        let mut s = State::new(ram.clone(), line, output, Some(input));
        s.write(GCTL, 4, 1);
        // One input stream before the one output stream, and the codec has the two more widgets.
        assert_eq!(s.read(0, 2), 0x1101);
        assert_eq!(s.codec.verb(0x001f_0004), 2 << 16 | 4);
        assert_eq!(s.codec.verb(0x005f_1c00), 0x90a6_0130);

        let (list, buffer, positions) = (BASE + 0x3000, BASE + 0x4000, BASE + 0x6000);
        ram.write(list, &buffer.to_le_bytes());
        ram.write(list + 8, &8u32.to_le_bytes());
        ram.write(list + 12, &1u32.to_le_bytes());
        s.write(INTCTL, 4, 1 << 31 | 1);
        s.write(SD + SDBDPL, 4, list);
        s.write(SD + SDCBL, 4, 8);
        s.write(SD + SDFMT, 2, 0x0011);
        s.write(DPLBASE, 4, positions | 1);
        s.write(SD + SDCTL, 1, (RUN | BUFFER_DONE_ENABLE) as u64);
        assert!(matches!(commands.try_recv(), Ok(Command::Start(Format { rate: 48000, channels: 2 }))));
        s.push(&mut [9, 0, 8, 0, 7, 0, 6, 0]);
        let mut got = [0; 8];
        ram.read(buffer, &mut got);
        assert_eq!(got, [9, 0, 8, 0, 7, 0, 6, 0]);
        assert!(raised.load(Ordering::SeqCst));
        s.write(SD + SDSTS, 1, BUFFER_DONE as u64);
        assert!(!raised.load(Ordering::SeqCst));
    }

    #[test]
    fn survives_anything_the_guest_does() {
        use crate::fuzz::Rng;
        for seed in 0..300 {
            let mut rng = Rng::new(seed);
            let (output, _commands) = std::sync::mpsc::channel();
            let (input, _recording) = std::sync::mpsc::channel();
            let microphone = (seed % 2 == 0).then_some(input);
            let mut s = State::new(rng.ram(), Box::new(|_| {}), output, microphone);
            s.write(GCTL, 4, 1);
            for _ in 0..300 {
                match rng.below(4) {
                    0 if rng.below(2) == 0 => s.push(&mut vec![0; rng.below(8192) as usize]),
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

    /// Verbs of every kind for the codec, and buffer lists of every shape for both streams, in places that work.
    #[test]
    fn survives_any_verb_or_buffer_list() {
        use crate::fuzz::{Rng, BASE, SIZE};
        let (corb, rirb, list, positions) = (BASE, BASE + 0x1000, BASE + 0x3000, BASE + 0x4000);
        for seed in 0..200 {
            let mut rng = Rng::new(seed);
            let ram = rng.ram();
            let (output, _commands) = std::sync::mpsc::channel();
            let (input, _recording) = std::sync::mpsc::channel();
            let mut s = State::new(ram.clone(), Box::new(|_| {}), output, Some(input));
            s.write(GCTL, 4, 1);
            s.write(CORBLBASE, 8, corb);
            s.write(RIRBLBASE, 8, rirb);
            s.write(DPLBASE, 8, positions | rng.below(2));
            s.write(CORBCTL, 1, RUN as u64);
            s.write(RIRBCTL, 1, 3);
            s.write(INTCTL, 4, 0xc000_0003);
            let mut wp = 0u8;
            for _ in 0..200 {
                match rng.below(4) {
                    0 => {
                        // Verbs: for codec 0 mostly, to the nodes there are, with any payload.
                        for _ in 0..rng.below(16) {
                            wp = wp.wrapping_add(1);
                            let node = if rng.below(4) == 0 { rng.below(128) } else { rng.below(7) };
                            let codec = if rng.below(8) == 0 { rng.below(16) } else { 0 };
                            let verb = (codec << 28 | node << 20 | (rng.next() & 0xf_ffff)) as u32;
                            ram.write(corb + wp as u64 * 4, &verb.to_le_bytes());
                        }
                        s.write(CORBWP, 2, wp as u64);
                    }
                    1 => {
                        // A buffer list, its entries mostly in memory, of any length, some marked to interrupt.
                        let sd = SD + rng.below(2) as usize * SD_SIZE;
                        for i in 0..256 {
                            let at = if rng.below(8) == 0 {
                                rng.value()
                            } else {
                                BASE + 0x8000 + rng.below(SIZE as u64 - 0x9000)
                            };
                            let size = if rng.below(4) == 0 { rng.next() as u32 } else { rng.below(4096) as u32 };
                            let mut entry = [0u8; 16];
                            entry[..8].copy_from_slice(&at.to_le_bytes());
                            entry[8..12].copy_from_slice(&size.to_le_bytes());
                            entry[12] = rng.below(2) as u8;
                            ram.write(list + i * 16, &entry);
                        }
                        s.write(sd + SDBDPL, 8, if rng.below(8) == 0 { rng.value() } else { list });
                        s.write(sd + SDCBL, 4, rng.value());
                        s.write(sd + SDLVI, 2, rng.below(256));
                        s.write(sd + SDFMT, 2, rng.next());
                        s.write(sd + SDCTL, 1, rng.below(8) | RUN as u64);
                    }
                    2 if rng.below(2) == 0 => s.push(&mut vec![0; rng.below(8192) as usize]),
                    2 => s.pull(&mut vec![0; rng.below(8192) as usize]),
                    _ => {
                        s.read(rng.below(REGISTERS as u64) as usize, 1 << rng.below(3));
                        s.write(SD + rng.below(2) as usize * SD_SIZE + SDSTS, 1, rng.below(256));
                    }
                }
            }
        }
    }

    /// With Bus Master cleared the card reads no commands and no samples, records nothing, and writes no answer or
    /// position.
    #[test]
    fn stops_when_the_guest_clears_bus_master() {
        use crate::pci::driver::{bus_master, measure_bars};
        let ram = Arc::new(GuestRam::new(BASE, 1 << 20));
        let (corb, rirb, list, data) = (BASE + 0x1000, BASE + 0x2000, BASE + 0x3000, BASE + 0x4000);
        let (mic_list, mic_data, positions) = (BASE + 0x5000, BASE + 0x6000, BASE + 0x7000);
        let (output, _output) = std::sync::mpsc::channel();
        let (input, _input) = std::sync::mpsc::channel();
        let make = || {
            let state = State::new(ram.clone(), Box::new(|_| {}), output.clone(), Some(input.clone()));
            Hda::around(Arc::new(Mutex::new(state)))
        };
        let memory = || {
            let mut all = vec![0; 1 << 20];
            ram.read(BASE, &mut all);
            all
        };
        let write = |card: &mut Hda, at: usize, size: usize, v: u64| card.bar_write(0, at as u64, size, v);
        let answered = |card: &mut Hda| card.bar_read(0, RIRBWP as u64, 2);
        // A buffer of 64 bytes for each direction.
        for (list, data) in [(list, data), (mic_list, mic_data)] {
            ram.write(list, &data.to_le_bytes());
            ram.write(list + 8, &64u32.to_le_bytes());
        }
        ram.write(data, &[1; 64]);
        let set_up = |card: &mut Hda| {
            write(card, GCTL, 4, 1);
            write(card, CORBLBASE, 4, corb);
            write(card, RIRBLBASE, 4, rirb);
            write(card, CORBCTL, 1, 2);
            write(card, DPLBASE, 4, positions | 1);
            for (sd, list) in [(SD, mic_list), (SD + SD_SIZE, list)] {
                write(card, sd + SDBDPL, 4, list);
                write(card, sd + SDCBL, 4, 64);
                write(card, sd + SDFMT, 2, 0x0011);
                write(card, sd + SDCTL, 1, RUN as u64);
            }
        };
        let verb = |card: &mut Hda, n: u64| {
            ram.write(corb + 4 * n, &0x000f_0000u32.to_le_bytes());
            write(card, CORBWP, 2, n);
        };
        // What the Mac's threads ask for: 8 bytes played and 8 recorded.
        let sound = |card: &Hda| {
            let mut out = [9; 8];
            let mut state = card.state.lock().unwrap();
            state.pull(&mut out);
            state.push(&mut [2; 8]);
            out
        };

        let mut card = make();
        bus_master(&mut card, true);
        set_up(&mut card);
        verb(&mut card, 1);
        assert_eq!(answered(&mut card), 1);
        assert_ne!(sound(&card), [0; 8]);

        bus_master(&mut card, false);
        let then = memory();
        verb(&mut card, 2);
        ram.write(corb + 8, &[0; 4]);
        assert_eq!(sound(&card), [0; 8], "samples were read with Bus Master cleared");
        assert!(memory() == then, "memory was written with Bus Master cleared");
        assert_eq!(answered(&mut card), 1);
        ram.write(corb + 8, &0x000f_0000u32.to_le_bytes());
        bus_master(&mut card, true);
        assert_eq!(answered(&mut card), 2, "what waited was not answered once the bit was set again");
        assert_ne!(sound(&card), [0; 8]);

        // It is so in a machine that is suspended then, and in the one that wakes.
        bus_master(&mut card, false);
        verb(&mut card, 3);
        card.freeze();
        let mut w = Writer::default();
        card.save(&mut w).unwrap();
        let mut card = make();
        bus_master(&mut card, false);
        let mut r = Reader::new(&w.0);
        card.restore(&mut r).unwrap();
        r.finish().unwrap();
        card.thaw();
        let then = memory();
        assert_eq!(sound(&card), [0; 8]);
        assert!(memory() == then);
        bus_master(&mut card, true);
        assert_eq!(answered(&mut card), 3);

        // Another system (kexec) sets the bit before it resets the card: the rings of the one before are left alone,
        // until the reset or a doorbell.
        bus_master(&mut card, false);
        verb(&mut card, 4);
        measure_bars(&mut card);
        let then = memory();
        bus_master(&mut card, true);
        assert_eq!(sound(&card), [0; 8]);
        assert!(memory() == then, "the rings of the system before were taken up again");
        write(&mut card, CORBWP, 2, 4);
        assert_eq!(answered(&mut card), 4);

        // Reset with the bit off, it waits for the bit all the same.
        bus_master(&mut card, false);
        write(&mut card, GCTL, 4, 0);
        set_up(&mut card);
        verb(&mut card, 1);
        assert_eq!(answered(&mut card), 0, "a command was run with Bus Master cleared, after a reset");
        bus_master(&mut card, true);
        assert_eq!(answered(&mut card), 1);
    }
}
