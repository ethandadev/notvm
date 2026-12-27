//! `Blocks` against `Stepper` on random programs that change their own code and page tables, fault,
//! talk to chips and are interrupted: after every few instructions everything must be the same.
//!
//! A failure prints its seed; `BLOCKS_SEED=n cargo test -p notvm-x86 --test blocks` runs that one
//! alone.

use std::sync::Arc;

use notvm_x86::engine::interruptible;
use notvm_x86::flags::{IF, RF};
use notvm_x86::state::{CS, DS, ES, SS};
use notvm_x86::sys::{attr, Table};
use notvm_x86::{deliver, Blocks, Cpu, Engine, Event, Exit, Mmu, Physical, Ports, Signals, Stepper};

const SIZE: usize = 0x3_1000;
/// Two pages of code, so that instructions run over the end of the first.
const CODE: u64 = 0x1000;
const CODE_END: u64 = 0x3000;
/// Another page that paging can put where the second page of code is.
const OTHER: u64 = 0x3000;
const DATA: u64 = 0x4000;
const HANDLERS: u64 = 0x8000;
const GDT: u64 = 0x8800;
const STACK: u64 = 0x9f00;
const TABLES: u64 = 0x2_0000;
const PAGE_TABLE: u64 = TABLES + 0x3000;
/// A chip: reading tells the time, writing may ask for the processor.
const CHIP: u64 = 0x3_0000;
/// The vector of the interrupt the test gives.
const VECTOR: u8 = 0x20;

/// xorshift64.
#[derive(Clone)]
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len() as u64) as usize]
    }
}

struct Ram {
    bytes: Vec<u8>,
    watched: Vec<bool>,
    written: Vec<u64>,
    /// A page this memory cannot tell about.
    untold: u64,
    signals: Arc<Signals>,
    /// What reached the chip, and when.
    log: Vec<(u64, u64, u64)>,
}

impl Physical for Ram {
    fn read(&mut self, at: u64, size: u8) -> u64 {
        if (CHIP..CHIP + 0x1000).contains(&at) {
            self.log.push((at, u64::from(size), self.signals.time()));
            return self.signals.time() & (!0 >> (64 - 8 * u32::from(size)));
        }
        let at = at as usize;
        if at > SIZE - usize::from(size) {
            return !0 >> (64 - 8 * u32::from(size));
        }
        (0..usize::from(size)).fold(0, |v, i| v | u64::from(self.bytes[at + i]) << (8 * i))
    }

    fn write(&mut self, at: u64, size: u8, value: u64) {
        if (CHIP..CHIP + 0x1000).contains(&at) {
            self.log.push((at, value, self.signals.time()));
            match value & 7 {
                0 => self.signals.raise(Signals::LOOK),
                1 => self.signals.raise(Signals::INTERRUPT),
                _ => {}
            }
            return;
        }
        let at = at as usize;
        if at > SIZE - usize::from(size) {
            return;
        }
        for i in 0..usize::from(size) {
            self.bytes[at + i] = (value >> (8 * i)) as u8;
        }
        if self.watched[at >> 12] {
            self.watched[at >> 12] = false;
            self.written.push(at as u64 & !0xfff);
        }
    }

    fn ram(&self, at: u64) -> Option<&[u8; 4096]> {
        if at >> 12 == CHIP >> 12 {
            return None;
        }
        self.bytes.as_chunks().0.get((at >> 12) as usize)
    }

    fn watch(&mut self, at: u64) -> bool {
        if at >> 12 == self.untold || at >> 12 == CHIP >> 12 {
            return false;
        }
        self.watched.get_mut((at >> 12) as usize).map(|w| *w = true).is_some()
    }

    fn written(&mut self) -> Option<u64> {
        self.written.pop()
    }
}

struct Chips {
    signals: Arc<Signals>,
    log: Vec<(u16, u32, u64)>,
}

impl Ports for Chips {
    fn input(&mut self, port: u16, size: u8) -> u32 {
        self.log.push((port, u32::from(size), self.signals.time()));
        self.signals.time() as u32
    }

    fn output(&mut self, port: u16, _size: u8, value: u32) {
        self.log.push((port, value, self.signals.time()));
        match value & 7 {
            0 => self.signals.raise(Signals::LOOK),
            1 => self.signals.raise(Signals::INTERRUPT),
            _ => {}
        }
    }
}

/// One machine, one engine.
struct Side {
    cpu: Cpu,
    mem: Mmu<Ram>,
    chips: Chips,
    signals: Arc<Signals>,
    engine: Box<dyn Engine<Ram>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bits {
    B16,
    B32,
    B64,
}

/// Makes instructions.
struct Writer {
    random: Random,
    bits: Bits,
    paging: bool,
}

impl Writer {
    /// A register that is not the base, the stack's or its frame's.
    fn register(&mut self) -> u8 {
        self.random.pick(&[0, 1, 2, 6, 7])
    }

    /// An immediate or displacement of the operand size, at most four bytes.
    fn word(&self, out: &mut Vec<u8>, value: u64) {
        let n = if self.bits == Bits::B16 { 2 } else { 4 };
        out.extend_from_slice(&value.to_le_bytes()[..n]);
    }

    /// The ModRM of `[rbx + displacement]`.
    fn at_base(&mut self, out: &mut Vec<u8>, reg: u8) {
        let rm = if self.bits == Bits::B16 { 7 } else { 3 };
        out.extend_from_slice(&[0x40 | reg << 3 | rm, self.random.next() as u8]);
    }

    /// The bytes of an address for a ModRM with no base: what follows the opcode.
    fn absolute(&self, out: &mut Vec<u8>, reg: u8, address: u64) {
        match self.bits {
            Bits::B16 => {
                out.push(reg << 3 | 6);
                out.extend_from_slice(&(address as u16).to_le_bytes());
            }
            Bits::B32 => {
                out.push(reg << 3 | 5);
                out.extend_from_slice(&(address as u32).to_le_bytes());
            }
            Bits::B64 => {
                out.extend_from_slice(&[reg << 3 | 4, 0x25]);
                out.extend_from_slice(&(address as u32).to_le_bytes());
            }
        }
    }

    fn somewhere(&mut self) -> u64 {
        match self.random.below(4) {
            0 => CODE + self.random.below(CODE_END - CODE),
            1 => CODE_END - 8 + self.random.below(16),
            _ => DATA + self.random.below(0x3000),
        }
    }

    /// An instruction, or a few that belong together, to lie at `here`.
    fn instruction(&mut self, here: u64) -> Vec<u8> {
        let mut o = Vec::new();
        let wide = self.bits == Bits::B64 && self.random.one_in(2);
        match self.random.below(36) {
            0..=4 => {
                let op = self.random.pick(&[0x01, 0x09, 0x11, 0x19, 0x21, 0x29, 0x31, 0x39, 0x89, 0x87]);
                let (a, b) = (self.register(), self.register());
                if wide {
                    o.push(0x48);
                }
                o.extend_from_slice(&[op, 0xc0 | a << 3 | b]);
            }
            5 => {
                o.push(0xb8 + self.register());
                let v = if self.random.one_in(2) { self.random.below(8) } else { self.somewhere() };
                self.word(&mut o, v);
            }
            6 => o.extend_from_slice(&[0xff, self.random.pick(&[0xc0, 0xc8]) | self.register()]),
            7..=9 => {
                if wide {
                    o.push(0x48);
                }
                o.push(self.random.pick(&[0x89, 0x8b, 0x01, 0x29, 0x88, 0x8a]));
                let r = self.register();
                self.at_base(&mut o, r);
            }
            // Over what comes next.
            10 | 11 => {
                let byte = self.random.pick(&[0x90, 0x90, 0x40, 0x48, 0xf4, 0xc3, 0xf3, 0x0f, 0xff, 0x41]);
                let byte = if self.random.one_in(4) { self.random.next() as u8 } else { byte };
                let ahead = self.random.pick(&[0, 0, 0, 1, 2, 5, 40]);
                let length = match self.bits {
                    Bits::B16 => 5,
                    _ => 7,
                };
                o.push(0xc6);
                let address = if self.bits == Bits::B64 { ahead } else { here + length + ahead };
                match self.bits {
                    // Relative to the next instruction.
                    Bits::B64 => {
                        o.push(5);
                        o.extend_from_slice(&(address as u32).to_le_bytes());
                    }
                    _ => self.absolute(&mut o, 0, address),
                }
                o.push(byte);
            }
            12 => {
                let si = if self.bits == Bits::B16 { 4 } else { 6 };
                o.extend_from_slice(&[self.random.pick(&[0x88, 0x89]), si]);
            }
            13 | 14 => {
                o.extend_from_slice(&[0x70 + self.random.below(16) as u8, (self.random.below(48) as i8 - 24) as u8])
            }
            15 => o.extend_from_slice(&[0xe2, (self.random.below(32) as i8 - 20) as u8]),
            16 => {
                o.push(0xe8);
                let ahead = self.random.below(64);
                self.word(&mut o, ahead);
            }
            17 => o.push(0xc3),
            18 => {
                o.push(self.random.pick(&[0x50, 0x58]) + self.register());
            }
            19..=22 => {
                if self.random.one_in(5) {
                    o.push(0xfd);
                } else if self.random.one_in(2) {
                    o.push(0xfc);
                }
                let count = if self.random.one_in(10) { self.random.below(9000) } else { self.random.below(40) };
                o.push(0xb9);
                self.word(&mut o, count);
                for register in [6, 7] {
                    if self.random.one_in(2) {
                        let to = self.somewhere();
                        o.push(0xb8 + register);
                        self.word(&mut o, to);
                    }
                }
                if self.random.one_in(12) {
                    o.push(0x67);
                }
                o.push(self.random.pick(&[0xf3, 0xf3, 0xf3, 0xf2]));
                if wide {
                    o.push(0x48);
                }
                o.push(self.random.pick(&[0xa4, 0xa5, 0xaa, 0xab, 0xa4, 0xaa, 0xac, 0xae, 0xa6]));
                if self.random.one_in(3) {
                    o.push(0xfc);
                }
            }
            23 => {
                let to = CODE + self.random.below(CODE_END - CODE);
                o.push(0xe9);
                let length = if self.bits == Bits::B16 { 3 } else { 5 };
                self.word(&mut o, to.wrapping_sub(here + length));
            }
            // Change the page tables under the program.
            24 | 25 if self.paging => {
                let (page, value) = self.random.pick(&[
                    (2, OTHER | 7),
                    (2, (CODE + 0x1000) | 7),
                    (2, (CODE + 0x1000) | 7),
                    (2, 0),
                    (1, CODE | 7),
                    (1, OTHER | 7),
                    (4, DATA | 5),
                    (4, (DATA + 0x1000) | 7),
                    (5, 0),
                    (5, (DATA + 0x1000) | 7),
                ]);
                let entry = PAGE_TABLE + 8 * page;
                o.push(0xc7);
                self.absolute(&mut o, 0, entry);
                o.extend_from_slice(&(value as u32).to_le_bytes());
                match self.random.below(3) {
                    0 => {
                        o.extend_from_slice(&[0x0f, 0x01]);
                        self.absolute(&mut o, 7, page << 12);
                    }
                    1 => o.extend_from_slice(&[0x0f, 0x20, 0xd8, 0x0f, 0x22, 0xd8]),
                    _ => {}
                }
            }
            26 => match self.random.below(4) {
                0 => o.extend_from_slice(&[0x0f, 0x0b]),
                1 => o.extend_from_slice(&[0xf7, 0xf1]),
                2 => o.extend_from_slice(&[0xcd, 0x80]),
                _ => o.push(0xcc),
            },
            27 => match self.random.below(3) {
                0 => o.extend_from_slice(&[0xe6, 0x10]),
                1 => o.extend_from_slice(&[0xe4, 0x11]),
                _ => o.extend_from_slice(&[0x0f, 0x31]),
            },
            28 if self.bits != Bits::B16 => {
                o.push(self.random.pick(&[0x89, 0x8b]));
                let r = self.register();
                let at = CHIP + 4 * self.random.below(8);
                self.absolute(&mut o, r, at);
            }
            29 => o.push(self.random.pick(&[0xfb, 0xfb, 0xfa, 0x9c, 0x9d, 0x90, 0xf4])),
            // STI holds an interrupt off for one instruction, here one iteration of many.
            32 => {
                o.push(0xb9);
                let count = 2 + self.random.below(40);
                self.word(&mut o, count);
                o.extend_from_slice(&[0xfa, 0xfb, 0xf3, self.random.pick(&[0xa4, 0xaa])]);
            }
            30 => {
                for _ in 0..=self.random.below(5) {
                    o.push(self.random.next() as u8);
                }
            }
            // Into the data, where an unmapped page may be.
            31 => {
                o.push(self.random.pick(&[0x89, 0x8b, 0x87]));
                let r = self.register();
                let at = self.somewhere();
                self.absolute(&mut o, r, at);
            }
            _ => {
                if wide {
                    o.push(0x48);
                }
                o.extend_from_slice(&[0x83, 0xc0 | (self.random.below(8) as u8) << 3 | self.register()]);
                o.push(self.random.next() as u8);
            }
        }
        o
    }
}

/// The memory and processor a case starts from.
fn start(seed: u64) -> (Vec<u8>, Cpu, Bits, bool, u64) {
    let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let bits = random.pick(&[Bits::B16, Bits::B32, Bits::B64, Bits::B64]);
    let paging = bits == Bits::B64 && random.one_in(2);
    let mut ram = vec![0u8; SIZE];
    let put =
        |ram: &mut Vec<u8>, at: u64, bytes: &[u8]| ram[at as usize..at as usize + bytes.len()].copy_from_slice(bytes);

    let mut writer = Writer { random: random.clone(), bits, paging };
    for (from, to) in [(CODE, CODE_END), (OTHER, OTHER + 0x1000)] {
        let mut at = from;
        while at < to - 80 {
            // The other page is run where the second page of code is.
            let here = if from == OTHER { at - 0x1000 } else { at };
            let bytes = writer.instruction(here);
            put(&mut ram, at, &bytes);
            at += bytes.len() as u64;
        }
        // And round again.
        let here = if from == OTHER { at - 0x1000 } else { at };
        let mut back = vec![0xe9];
        writer.word(&mut back, CODE.wrapping_sub(here + if bits == Bits::B16 { 3 } else { 5 }));
        put(&mut ram, at, &back);
    }
    random = writer.random;
    for at in DATA..DATA + 0x3000 {
        ram[at as usize] = random.next() as u8;
    }

    // Each exception starts over, from a place of its own.
    for vector in 0..=0x80u64 {
        let handler = HANDLERS + 16 * vector;
        if vector < 0x20 || vector == 0x80 {
            let mut o = vec![0xfc, 0xbc];
            let target = CODE + vector * 13 % 0x400;
            match bits {
                Bits::B16 => {
                    o.extend_from_slice(&(STACK as u16).to_le_bytes());
                    o.push(0xe9);
                    o.extend_from_slice(&(target.wrapping_sub(handler + 7) as u16).to_le_bytes());
                }
                _ => {
                    o.extend_from_slice(&(STACK as u32).to_le_bytes());
                    o.push(0xe9);
                    o.extend_from_slice(&(target.wrapping_sub(handler + 11) as u32).to_le_bytes());
                }
            }
            put(&mut ram, handler, &o);
        }
        let handler = if vector == u64::from(VECTOR) { HANDLERS + 0x900 } else { handler };
        match bits {
            Bits::B16 => put(&mut ram, 4 * vector, &(handler as u32).to_le_bytes()),
            Bits::B32 => {
                let gate = handler & 0xffff | 8 << 16 | 0x8e00 << 32 | (handler >> 16) << 48;
                put(&mut ram, 8 * vector, &gate.to_le_bytes());
            }
            Bits::B64 => {
                let gate = handler & 0xffff | 8 << 16 | 0x8e00 << 32 | (handler >> 16) << 48;
                put(&mut ram, 16 * vector, &gate.to_le_bytes());
            }
        }
    }
    // The interrupt's handler counts and returns.
    let count: &[u8] = match bits {
        Bits::B16 => &[0xfe, 0x06, 0x00, 0x40, 0xcf],
        Bits::B32 => &[0xfe, 0x05, 0x00, 0x40, 0, 0, 0xcf],
        Bits::B64 => &[0xfe, 0x04, 0x25, 0x00, 0x40, 0, 0, 0x48, 0xcf],
    };
    put(&mut ram, HANDLERS + 0x900, count);
    let code: u64 = if bits == Bits::B64 { 0x0020_9a00_0000_0000 } else { 0x00cf_9a00_0000_ffff };
    put(&mut ram, GDT + 8, &code.to_le_bytes());
    put(&mut ram, GDT + 16, &0x00cf_9200_0000_ffffu64.to_le_bytes());

    let mut cpu = match bits {
        Bits::B16 => Cpu::real16(),
        Bits::B32 => Cpu::prot32(),
        Bits::B64 => Cpu::long64(),
    };
    if bits != Bits::B16 {
        cpu.seg[CS].selector = 8;
        cpu.seg[CS].attr = attr::P | attr::S | 0xb;
        for n in [SS, DS, ES] {
            cpu.seg[n].selector = 0x10;
            cpu.seg[n].attr = attr::P | attr::S | 3;
        }
        cpu.sys.gdtr = Table { base: GDT, limit: 23 };
    }
    cpu.sys.idtr = Table { base: 0, limit: if bits == Bits::B16 { 0x3ff } else { 0xfff } };
    for n in [0, 1, 2] {
        cpu.gpr[n] = random.next();
    }
    cpu.gpr[1] &= 0xff;
    cpu.gpr[3] = DATA + 0x800;
    cpu.gpr[4] = STACK;
    cpu.gpr[5] = STACK;
    cpu.gpr[6] = DATA + random.below(0x3000);
    cpu.gpr[7] = if random.one_in(3) { CODE + random.below(0x2000) } else { DATA + random.below(0x3000) };
    cpu.rip = CODE;
    if paging {
        let entry = |ram: &mut Vec<u8>, at: u64, value: u64| put(ram, at, &value.to_le_bytes());
        entry(&mut ram, TABLES, (TABLES + 0x1000) | 7);
        entry(&mut ram, TABLES + 0x1000, (TABLES + 0x2000) | 7);
        entry(&mut ram, TABLES + 0x2000, PAGE_TABLE | 7);
        for i in 0..SIZE as u64 >> 12 {
            entry(&mut ram, PAGE_TABLE + 8 * i, i << 12 | 7);
        }
        cpu.cr3 = TABLES;
        cpu.cr0 |= 1 << 31;
        cpu.cr4 |= 1 << 5;
    }
    let untold = if random.one_in(8) { random.pick(&[1, 2]) } else { u64::MAX };
    (ram, cpu, bits, paging, untold)
}

fn side(seed: u64, engine: Box<dyn Engine<Ram>>) -> Side {
    let (bytes, cpu, _, _, untold) = start(seed);
    let signals = Arc::new(Signals::default());
    let pages = bytes.len() >> 12;
    let ram = Ram {
        bytes,
        watched: vec![false; pages],
        written: Vec::new(),
        untold,
        signals: signals.clone(),
        log: Vec::new(),
    };
    let chips = Chips { signals: signals.clone(), log: Vec::new() };
    Side { cpu, mem: Mmu::new(ram), chips, signals, engine }
}

impl Side {
    fn run(&mut self, budget: u64) -> Exit {
        self.engine.run(&mut self.cpu, &mut self.mem, &mut self.chips, &self.signals, budget)
    }
}

#[track_caller]
fn same(a: &Side, b: &Side, seed: u64, step: usize) {
    let at = || format!("BLOCKS_SEED={seed}, chunk {step}, at rip {:x}", a.cpu.rip);
    assert_eq!(a.cpu, b.cpu, "{}", at());
    assert_eq!(a.signals.time(), b.signals.time(), "time, {}", at());
    assert_eq!(a.signals.bits(), b.signals.bits(), "signals, {}", at());
    assert_eq!(a.chips.log, b.chips.log, "ports, {}", at());
    assert_eq!(a.mem.physical.log, b.mem.physical.log, "chip, {}", at());
    if let Some(i) = (0..SIZE).find(|&i| a.mem.physical.bytes[i] != b.mem.physical.bytes[i]) {
        panic!("memory differs at {i:x}, {}", at());
    }
}

/// Run one case; says how many instructions it got through.
fn case(seed: u64) -> u64 {
    let mut wanted = side(seed, Box::new(Stepper));
    let mut got = side(seed, Box::new(Blocks::new()));
    let (_, _, bits, _, _) = start(seed);
    let mut random = Random(seed.wrapping_mul(0xbf58_476d_1ce4_e5b9) | 1);
    for step in 0..120 {
        let budget = match random.below(8) {
            0 => random.below(4),
            1 => random.below(3000),
            _ => random.below(120),
        };
        let exit = wanted.run(budget);
        let other = got.run(budget);
        assert_eq!(exit, other, "BLOCKS_SEED={seed}, chunk {step}, at rip {:x}", wanted.cpu.rip);
        same(&wanted, &got, seed, step);
        if matches!(exit, Exit::Shutdown | Exit::Unsupported(_)) {
            break;
        }
        // What the machine does between runs, to both.
        let take = wanted.signals.bits() & Signals::INTERRUPT != 0 && interruptible(&wanted.cpu);
        // A chip writes to memory, often just where the processor is.
        let near = wanted.cpu.rip & 0x3fff;
        let poke = random.one_in(4).then(|| {
            let at = if random.one_in(2) { CODE + random.below(0x2000) } else { near + random.below(3) };
            let any = random.next() & 0xff;
            (at, random.pick(&[0x90, 0x40, any]))
        });
        let raise = random.one_in(5).then(|| random.pick(&[Signals::INTERRUPT, Signals::INTERRUPT, Signals::LOOK]));
        let clear = random.one_in(3);
        let limit = (bits != Bits::B64 && random.one_in(12)).then(|| {
            let most = if bits == Bits::B16 { 0xffff } else { u32::MAX };
            if random.one_in(2) {
                most
            } else {
                CODE as u32 + random.below(0x2000) as u32
            }
        });
        let interrupts = random.one_in(4);
        // As IRET leaves it.
        let resume = random.one_in(8);
        let restart = random.one_in(30).then(|| CODE + random.below(0x2000));
        for side in [&mut wanted, &mut got] {
            side.signals.clear(Signals::LOOK);
            if take {
                side.signals.clear(Signals::INTERRUPT);
                let _ = deliver(&mut side.cpu, &mut side.mem, Event::Interrupt(VECTOR));
            }
            if let Some((at, value)) = poke {
                side.mem.physical.write(at, 1, value);
            }
            if clear {
                side.signals.clear(Signals::INTERRUPT);
            }
            if let Some(bits) = raise {
                side.signals.raise(bits);
            }
            if let Some(limit) = limit {
                side.cpu.seg[CS].limit = limit;
            }
            if interrupts {
                side.cpu.flags |= IF;
            }
            if resume {
                side.cpu.flags |= RF;
            }
            if let Some(rip) = restart {
                side.cpu.rip = rip;
                side.cpu.gpr[4] = STACK;
            }
        }
    }
    wanted.signals.time()
}

#[test]
fn blocks_do_what_stepper_does() {
    if let Ok(seed) = std::env::var("BLOCKS_SEED") {
        case(seed.parse().expect("a number"));
        return;
    }
    let mut ran = 0;
    for seed in 0..CASES {
        ran += case(seed);
    }
    // The programs must get somewhere for this to say anything.
    assert!(ran > CASES * 1000, "only {ran} instructions in {CASES} cases");
}

/// Fewer without optimisation, where each takes longer.
const CASES: u64 = if cfg!(debug_assertions) { 200 } else { 1500 };

/// Run a 64-bit program on both engines in chunks of the given sizes, doing `between` to both
/// processors and memories before each, and compare after each.
fn pair(code: &[(u64, &[u8])], chunks: &[u64], between: impl Fn(usize, &mut Cpu, &mut Mmu<Ram>)) -> Side {
    let make = |engine: Box<dyn Engine<Ram>>| {
        let signals = Arc::new(Signals::default());
        let mut bytes = vec![0; SIZE];
        for &(at, part) in code {
            bytes[at as usize..at as usize + part.len()].copy_from_slice(part);
        }
        let ram = Ram {
            bytes,
            watched: vec![false; SIZE >> 12],
            written: Vec::new(),
            untold: u64::MAX,
            signals: signals.clone(),
            log: Vec::new(),
        };
        let mut cpu = Cpu::long64();
        cpu.rip = CODE;
        cpu.gpr[4] = STACK;
        let chips = Chips { signals: signals.clone(), log: Vec::new() };
        Side { cpu, mem: Mmu::new(ram), chips, signals, engine }
    };
    let mut wanted = make(Box::new(Stepper));
    let mut got = make(Box::new(Blocks::new()));
    for (step, &budget) in chunks.iter().enumerate() {
        for side in [&mut wanted, &mut got] {
            between(step, &mut side.cpu, &mut side.mem);
        }
        assert_eq!(wanted.run(budget), got.run(budget), "chunk {step}");
        same(&wanted, &got, 0, step);
    }
    got
}

/// inc rax; inc rax; jmp back
const COUNT: &[u8] = b"\x48\xff\xc0\x48\xff\xc0\xeb\xf8";

#[test]
fn a_write_between_two_runs_is_seen() {
    // The third time round the second INC is DEC, written while nothing runs.
    let got = pair(&[(CODE, COUNT)], &[30, 30], |step, _, mem| {
        if step == 1 {
            mem.physical.write(CODE + 5, 1, 0xc8);
        }
    });
    assert_eq!(got.cpu.gpr[0], 20);
}

#[test]
fn an_instruction_over_two_pages_runs_and_faults_on_the_second() {
    // mov eax, 0x11223344 with its last three bytes on the next page, and HLT.
    let code: [(u64, &[u8]); 2] = [(CODE, b"\xe9\xf9\x0f\0\0"), (0x1ffe, b"\xb8\x44\x33\x22\x11\xf4")];
    let got = pair(&code, &[1, 1, 1, 1], |_, _, _| {});
    assert_eq!(got.cpu.gpr[0], 0x1122_3344);
}

#[test]
fn repeated_strings_stop_at_the_budget_and_overlap_as_single_steps_do() {
    // mov ecx, 10000; mov esi, 0x4000; mov edi, 0x4003; rep movsb; std; mov ecx, 700; rep stosd; hlt
    let code: &[u8] = b"\xb9\x10\x27\0\0\xbe\0\x40\0\0\xbf\x03\x40\0\0\xf3\xa4\xfd\xb9\xbc\x02\0\0\xf3\xab\xf4";
    pair(&[(CODE, code), (DATA, b"abc")], &[1, 1, 1, 1, 5, 4000, 1, 4095, 5000, 20000], |_, _, _| {});
}

/// One instruction of those 64-bit code is mostly made of, in every width, with any registers.
fn common(random: &mut Random) -> Vec<u8> {
    let mut o = Vec::new();
    // Operand size, address size, FS, GS, LOCK.
    for prefix in [0x66, 0x67, 0x64, 0x65, 0xf0] {
        if random.one_in(if prefix == 0xf0 { 30 } else { 8 }) {
            o.push(prefix);
        }
    }
    if random.one_in(2) {
        o.push(0x40 | random.below(16) as u8);
    }
    // What follows the opcode: nothing, a ModRM, or a ModRM and an immediate.
    let (mut modrm, mut immediate, mut digit) = (true, 0, None);
    match random.below(16) {
        0 => o.push(random.pick(&[0x00, 0x08, 0x10, 0x18, 0x20, 0x28, 0x30, 0x38]) + random.below(4) as u8),
        1 => {
            o.push(random.pick(&[0x04, 0x0c, 0x14, 0x1c, 0x24, 0x2c, 0x34, 0x3c]) + random.below(2) as u8);
            (modrm, immediate) = (false, 4);
        }
        2 => {
            let op = random.pick(&[0x80, 0x81, 0x83]);
            o.push(op);
            immediate = if op == 0x81 { 4 } else { 1 };
        }
        3 => o.push(random.pick(&[0x88, 0x89, 0x8a, 0x8b, 0x84, 0x85, 0x8d, 0x63])),
        4 => {
            o.push(random.pick(&[0xc6, 0xc7]));
            (immediate, digit) = (4, Some(0));
        }
        5 => {
            o.push(0xb0 + random.below(16) as u8);
            (modrm, immediate) = (false, 8);
        }
        6 => o.extend_from_slice(&[0x0f, random.pick(&[0xb6, 0xb7, 0xbe, 0xbf, 0x1f])]),
        7 => {
            o.push(random.pick(&[0xfe, 0xff]));
            digit = Some(random.below(2) as u8);
        }
        8 => {
            let op = random.pick(&[0xc0, 0xc1, 0xd2, 0xd3, 0xd0, 0xd1]);
            o.push(op);
            immediate = if op < 0xc2 { 1 } else { 0 };
            digit = Some(random.pick(&[4, 5, 7]));
        }
        9 => {
            o.push(0x50 + random.below(16) as u8);
            modrm = false;
        }
        10 => {
            let op = random.pick(&[0x68, 0x6a]);
            o.push(op);
            (modrm, immediate) = (false, if op == 0x68 { 4 } else { 1 });
        }
        11 => {
            let op = random.pick(&[0xe8, 0xe9, 0xeb, 0x70, 0x75, 0x7c, 0x7f]);
            o.push(op);
            (modrm, immediate) = (false, if (0xe8..0xeb).contains(&op) { 4 } else { 1 });
        }
        12 => {
            o.push(random.pick(&[0xc3, 0x90]));
            modrm = false;
        }
        13 => {
            o.push(0xf7);
            (immediate, digit) = (4, Some(0));
        }
        14 => o.extend_from_slice(&[0x0f, 0x80 + random.below(16) as u8, 0x10, 0, 0, 0]),
        _ => o.push(random.pick(&[0x39, 0x3b, 0x01, 0x29])),
    }
    if o.contains(&0x0f) && o.last() == Some(&0) {
        return o;
    }
    if modrm {
        let byte = random.next() as u8;
        let byte = digit.map_or(byte, |d| byte & 0xc7 | d << 3);
        o.push(byte);
        let (mode, rm) = (byte >> 6, byte & 7);
        let mut base = rm;
        if mode != 3 && rm == 4 {
            let sib = random.next() as u8;
            o.push(sib);
            base = sib & 7;
        }
        let displacement = match mode {
            1 => 1,
            2 => 4,
            0 if base == 5 => 4,
            _ => 0,
        };
        let value = random.below(0x200) as u32;
        o.extend_from_slice(&value.to_le_bytes()[..displacement]);
    }
    // More bytes than the instruction takes do no harm.
    for _ in 0..immediate {
        o.push(random.next() as u8);
    }
    o
}

#[test]
fn the_short_ways_do_what_execute_does() {
    let signals = [Arc::new(Signals::default()), Arc::new(Signals::default())];
    let engines: [Box<dyn Engine<Ram>>; 2] = [Box::new(Stepper), Box::new(Blocks::new())];
    let mut sides: Vec<Side> = signals
        .into_iter()
        .zip(engines)
        .map(|(signals, engine)| {
            let ram = Ram {
                bytes: vec![0; SIZE],
                watched: vec![false; SIZE >> 12],
                written: Vec::new(),
                untold: u64::MAX,
                signals: signals.clone(),
                log: Vec::new(),
            };
            let chips = Chips { signals: signals.clone(), log: Vec::new() };
            Side { cpu: Cpu::long64(), mem: Mmu::new(ram), chips, signals, engine }
        })
        .collect();
    let mut random = Random(0x5eed);
    for case in 0..CASES * 100 {
        let code = common(&mut random);
        let mut cpu = Cpu::long64();
        cpu.rip = CODE;
        for register in &mut cpu.gpr {
            *register = match random.below(8) {
                0 => random.next(),
                // The edges of what is canonical.
                1 => 0x0000_8000_0000_0000 - random.below(12),
                2 => 0xffff_8000_0000_0000 - random.below(12),
                3 => random.below(70),
                _ => DATA + random.below(0x2000),
            };
        }
        cpu.gpr[4] = if random.one_in(10) { cpu.gpr[0] } else { STACK - 8 * random.below(8) };
        cpu.seg[4].base = random.below(0x1000);
        cpu.seg[5].base = if random.one_in(8) { 0x0000_7fff_ffff_f000 } else { random.below(0x1000) };
        cpu.flags |= random.next() & (notvm_x86::flags::STATUS | RF);
        for side in &mut sides {
            side.cpu = cpu.clone();
            for (i, &byte) in code.iter().enumerate() {
                side.mem.physical.write(CODE + i as u64, 1, byte.into());
            }
        }
        let [wanted, got] = &mut sides[..] else { unreachable!() };
        let exit = wanted.run(1);
        let at = || format!("case {case}: {code:02x?} from {cpu:x?}");
        assert_eq!(exit, got.run(1), "{}", at());
        assert_eq!(wanted.cpu, got.cpu, "{}", at());
        assert!(wanted.mem.physical.bytes == got.mem.physical.bytes, "memory, {}", at());
    }
}
