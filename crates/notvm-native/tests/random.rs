//! `Native` against `Stepper` on random 64-bit programs that change their own code and page tables,
//! fault, talk to chips and are interrupted: after every few instructions everything must be the same.
//!
//! The generator is that of notvm-x86/tests/blocks.rs, for 64-bit code only and with more of what the
//! translator takes. A failure prints its seed; `NATIVE_SEED=n cargo test --release -p notvm-native --test
//! random` runs that one alone.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use std::sync::{Arc, Mutex};

use notvm_native::{Counts, Native};
use notvm_x86::engine::interruptible;
use notvm_x86::flags::{IF, RF};
use notvm_x86::state::{CS, DS, ES, SS};
use notvm_x86::sys::{attr, Table};
use notvm_x86::{deliver, Cpu, Engine, Event, Exit, Mmu, Physical, Ports, Signals, Stepper};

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
/// Where paging shows the same memory once more: a multiple of what the TLB holds.
const ALIAS: u64 = 0x40_0000;
/// The bit of CR4 that lets the guest use SSE.
const OSFXSR: u64 = 1 << 9;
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

    fn host(&mut self, at: u64, write: bool) -> Option<*mut u8> {
        let page = (at >> 12) as usize;
        let free = page < self.watched.len() && at >> 12 != CHIP >> 12 && !(write && self.watched[page]);
        free.then(|| self.bytes.as_mut_ptr().wrapping_add(page << 12))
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

/// Makes instructions.
struct Writer {
    random: Random,
    paging: bool,
}

impl Writer {
    /// A register that is not the base, the stack's or its frame's.
    fn register(&mut self) -> u8 {
        self.random.pick(&[0, 1, 2, 6, 7])
    }

    /// Four bytes of an immediate or displacement.
    fn word(&self, out: &mut Vec<u8>, value: u64) {
        out.extend_from_slice(&value.to_le_bytes()[..4]);
    }

    /// The ModRM of `[rbx + displacement]`.
    fn at_base(&mut self, out: &mut Vec<u8>, reg: u8) {
        out.extend_from_slice(&[0x40 | reg << 3 | 3, self.random.next() as u8]);
    }

    /// The bytes of an address for a ModRM with no base: what follows the opcode.
    fn absolute(&self, out: &mut Vec<u8>, reg: u8, address: u64) {
        out.extend_from_slice(&[reg << 3 | 4, 0x25]);
        self.word(out, address);
    }

    fn somewhere(&mut self) -> u64 {
        let at = match self.random.below(4) {
            0 => CODE + self.random.below(CODE_END - CODE),
            1 => CODE_END - 8 + self.random.below(16),
            _ => DATA + self.random.below(0x3000),
        };
        // Now and then by the other name, whose pages share their TLB entries with these.
        at + if self.random.one_in(5) { ALIAS } else { 0 }
    }

    /// What a compiler makes less often: divisions, single strings, wide compare-exchanges, ENTER and SSE.
    fn rarer(&mut self, o: &mut Vec<u8>) {
        let (a, b) = (self.register(), self.register());
        let wide = self.random.one_in(2);
        let rex = |o: &mut Vec<u8>| {
            if wide {
                o.push(0x48);
            }
        };
        // At the base: aligned to 16 bytes mostly.
        let near = if self.random.one_in(4) { self.random.next() as u8 } else { self.random.next() as u8 & 0xf0 };
        let (from, to) = (self.random.below(8) as u8, self.random.below(8) as u8);
        match self.random.below(12) {
            // or ecx, 1 and xor edx, edx first, mostly, so that not every division faults.
            0 | 1 => {
                if !self.random.one_in(8) {
                    o.extend_from_slice(&[0x83, 0xc9, 1, 0x31, 0xd2]);
                }
                rex(o);
                let how = self.random.pick(&[0xf0, 0xf8]);
                match self.random.one_in(4) {
                    true => o.extend_from_slice(&[0xf7, 0x43 | how & 0x38, near]),
                    false => o.extend_from_slice(&[0xf7, how | 1]),
                }
            }
            2 | 3 => {
                rex(o);
                o.push(self.random.pick(&[0xa4, 0xa5, 0xa6, 0xa7, 0xaa, 0xab, 0xac, 0xad, 0xae, 0xaf]));
            }
            4 | 5 => {
                if self.random.one_in(2) {
                    o.push(0xf0);
                }
                rex(o);
                o.extend_from_slice(&[0x0f, 0xc7, 0x4b, near]);
            }
            6 => o.extend_from_slice(match self.random.below(3) {
                0 => &[0xc8, 0x10, 0, 0, 0xc9],
                1 => &[0xd7],
                _ => &[0x9c, 0x58],
            }),
            // MOVDQU, MOVDQA, MOVAPS and MOVQ, from and to memory.
            7 => {
                let op = self.random.pick(&[[0xf3, 0x6f], [0x66, 0x6f], [0xf3, 0x7e], [0x66, 0xef], [0x66, 0xfe]]);
                o.extend_from_slice(&[op[0], 0x0f, op[1], 0x43 | to << 3, near]);
            }
            8 => {
                let op = self.random.pick(&[[0xf3, 0x7f], [0x66, 0x7f], [0x66, 0xd6], [0x66, 0xe7]]);
                o.extend_from_slice(&[op[0], 0x0f, op[1], 0x43 | from << 3, near]);
            }
            // MOVD and MOVQ between the two kinds of register.
            9 => {
                o.push(0x66);
                rex(o);
                o.extend_from_slice(&[0x0f, self.random.pick(&[0x6e, 0x7e]), 0xc0 | to << 3 | a]);
            }
            10 => o.extend_from_slice(&[0x66, 0x0f, 0xd7, 0xc0 | b << 3 | from]),
            _ => {
                let op = self.random.pick(&[0xef, 0xfe, 0xd4, 0xeb, 0xdb, 0x74, 0x60, 0xfa, 0x6f, 0x67]);
                o.extend_from_slice(&[0x66, 0x0f, op, 0xc0 | to << 3 | from]);
            }
        }
    }

    /// A few instructions on registers only, so that there are blocks of some length to translate.
    fn arithmetic(&mut self, o: &mut Vec<u8>) {
        for _ in 0..=self.random.below(8) {
            let (a, b) = (self.register(), self.register());
            let modrm = 0xc0 | a << 3 | b;
            if self.random.one_in(2) {
                o.push(0x48);
            }
            match self.random.below(20) {
                16..=19 => self.rarer(o),
                0 => o.extend_from_slice(&[self.random.pick(&[0x01, 0x09, 0x11, 0x19, 0x21, 0x29, 0x31, 0x39]), modrm]),
                1 => o.extend_from_slice(&[self.random.pick(&[0x85, 0x87, 0x89]), modrm]),
                2 => o.extend_from_slice(&[0xff, self.random.pick(&[0xc0, 0xc8]) | b]),
                3 => o.extend_from_slice(&[0xf7, self.random.pick(&[0xd0, 0xd8]) | b]),
                // A shift or rotate, by one, a constant or CL.
                4 => {
                    let by = self.random.pick(&[0xd1, 0xc1, 0xd3]);
                    o.extend_from_slice(&[by, 0xc0 | (self.random.below(8) as u8) << 3 | b]);
                    if by == 0xc1 {
                        o.push(self.random.next() as u8);
                    }
                }
                5 => o.extend_from_slice(&[0x0f, 0x40 + self.random.below(16) as u8, modrm]),
                6 => o.extend_from_slice(&[0x0f, 0x90 + self.random.below(16) as u8, 0xc0 | b]),
                7 => o.extend_from_slice(&[0x0f, self.random.pick(&[0xaf, 0xb6, 0xbe, 0xbc, 0xbd, 0xc1]), modrm]),
                // LEA, one with RIP.
                8 => match self.random.one_in(2) {
                    true => {
                        o.extend_from_slice(&[0x8d, a << 3 | 5]);
                        let by = self.random.below(64);
                        self.word(o, by);
                    }
                    false => o.extend_from_slice(&[0x8d, 0x44 | a << 3, self.random.next() as u8, 8]),
                },
                9 => {
                    let op = self.random.pick(&[0xf8, 0xf9, 0xf5, 0x9f, 0x9e, 0x90, 0x99, 0x98]);
                    o.push(op);
                }
                // Loads, stores and both at the data, or now and then wherever a register says.
                10..=13 => {
                    o.push(self.random.pick(&[0x89, 0x8b, 0x8b, 0x01, 0x29, 0x31, 0x03, 0x87]));
                    self.at_base(o, a);
                }
                14 => o.push(self.random.pick(&[0x50, 0x58]) + b),
                _ => o.extend_from_slice(&[0x83, 0xc0 | (self.random.below(8) as u8) << 3 | b, 3]),
            }
        }
    }

    /// An instruction, or a few that belong together.
    fn instruction(&mut self, here: u64) -> Vec<u8> {
        let mut o = Vec::new();
        let wide = self.random.one_in(2);
        match self.random.below(46) {
            36..=44 => self.arithmetic(&mut o),
            // FS or GS, and a LOCK.
            45 => {
                o.push(self.random.pick(&[0x64, 0x65, 0xf0]));
                o.push(self.random.pick(&[0x01, 0x31, 0x87]));
                let r = self.register();
                self.at_base(&mut o, r);
            }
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
                // Relative to the next instruction.
                let ahead = self.random.pick(&[0, 0, 0, 1, 2, 5, 40]);
                o.extend_from_slice(&[0xc6, 5]);
                self.word(&mut o, ahead);
                o.push(byte);
            }
            12 => o.extend_from_slice(&[self.random.pick(&[0x88, 0x89]), 6]),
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
                self.word(&mut o, to.wrapping_sub(here + 5));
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
            28 => {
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
fn start(seed: u64) -> (Vec<u8>, Cpu, u64) {
    let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let paging = !random.one_in(4);
    let mut ram = vec![0u8; SIZE];
    let put =
        |ram: &mut Vec<u8>, at: u64, bytes: &[u8]| ram[at as usize..at as usize + bytes.len()].copy_from_slice(bytes);

    let mut writer = Writer { random: random.clone(), paging };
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
        writer.word(&mut back, CODE.wrapping_sub(here + 5));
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
            o.extend_from_slice(&(STACK as u32).to_le_bytes());
            o.push(0xe9);
            o.extend_from_slice(&(target.wrapping_sub(handler + 11) as u32).to_le_bytes());
            put(&mut ram, handler, &o);
        }
        let handler = if vector == u64::from(VECTOR) { HANDLERS + 0x900 } else { handler };
        let gate = handler & 0xffff | 8 << 16 | 0x8e00 << 32 | (handler >> 16) << 48;
        put(&mut ram, 16 * vector, &gate.to_le_bytes());
    }
    // The interrupt's handler counts and returns.
    put(&mut ram, HANDLERS + 0x900, &[0xfe, 0x04, 0x25, 0x00, 0x40, 0, 0, 0x48, 0xcf]);
    put(&mut ram, GDT + 8, &0x0020_9a00_0000_0000u64.to_le_bytes());
    put(&mut ram, GDT + 16, &0x00cf_9200_0000_ffffu64.to_le_bytes());

    let mut cpu = Cpu::long64();
    cpu.seg[CS].selector = 8;
    cpu.seg[CS].attr = attr::P | attr::S | 0xb;
    for n in [SS, DS, ES] {
        cpu.seg[n].selector = 0x10;
        cpu.seg[n].attr = attr::P | attr::S | 3;
    }
    cpu.seg[4].base = random.below(0x200);
    cpu.seg[5].base = random.below(0x200);
    cpu.sys.gdtr = Table { base: GDT, limit: 23 };
    cpu.sys.idtr = Table { base: 0, limit: 0xfff };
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
    // OSFXSR: without it every SSE instruction raises #UD.
    if !random.one_in(8) {
        cpu.cr4 |= OSFXSR;
    }
    if paging {
        let entry = |ram: &mut Vec<u8>, at: u64, value: u64| put(ram, at, &value.to_le_bytes());
        entry(&mut ram, TABLES, (TABLES + 0x1000) | 7);
        entry(&mut ram, TABLES + 0x1000, (TABLES + 0x2000) | 7);
        entry(&mut ram, TABLES + 0x2000, PAGE_TABLE | 7);
        entry(&mut ram, TABLES + 0x2000 + 8 * (ALIAS >> 21), PAGE_TABLE | 7);
        for i in 0..SIZE as u64 >> 12 {
            entry(&mut ram, PAGE_TABLE + 8 * i, i << 12 | 7);
        }
        cpu.cr3 = TABLES;
        cpu.cr0 |= 1 << 31;
        cpu.cr4 |= 1 << 5;
    }
    let untold = if random.one_in(8) { random.pick(&[1, 2]) } else { u64::MAX };
    (ram, cpu, untold)
}

fn side(seed: u64, engine: Box<dyn Engine<Ram>>) -> Side {
    let (bytes, cpu, untold) = start(seed);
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
    let at = || format!("NATIVE_SEED={seed}, chunk {step}, at rip {:x}", a.cpu.rip);
    assert_eq!(a.cpu, b.cpu, "{}", at());
    assert_eq!(a.signals.time(), b.signals.time(), "time, {}", at());
    assert_eq!(a.signals.bits(), b.signals.bits(), "signals, {}", at());
    assert_eq!(a.chips.log, b.chips.log, "ports, {}", at());
    assert_eq!(a.mem.physical.log, b.mem.physical.log, "chip, {}", at());
    if let Some(i) = (0..SIZE).find(|&i| a.mem.physical.bytes[i] != b.mem.physical.bytes[i]) {
        panic!("memory differs at {i:x}, {}", at());
    }
}

/// A `Native` whose counts can be read after a side has taken it.
struct Counted(Native, Arc<Mutex<Counts>>);

impl Engine<Ram> for Counted {
    fn run(
        &mut self,
        cpu: &mut Cpu,
        mem: &mut Mmu<Ram>,
        ports: &mut dyn Ports,
        signals: &Signals,
        budget: u64,
    ) -> Exit {
        let exit = self.0.run(cpu, mem, ports, signals, budget);
        *self.1.lock().unwrap() = self.0.counts();
        exit
    }
}

/// Run one case; says how many instructions it got through, and what `Native` did.
fn case(seed: u64) -> (u64, Counts) {
    let counts = Arc::new(Mutex::new(Counts::default()));
    // Mostly with every block translated at once; sometimes as it is used, or with room for few blocks.
    let native = match seed % 4 {
        0 => Native::new(),
        1 => Native::new().hot_after(1).room(2048),
        _ => Native::new().hot_after(1),
    };
    let mut wanted = side(seed, Box::new(Stepper));
    let mut got = side(seed, Box::new(Counted(native, counts.clone())));
    let mut random = Random(seed.wrapping_mul(0xbf58_476d_1ce4_e5b9) | 1);
    for step in 0..200 {
        let budget = match random.below(8) {
            0 => random.below(4),
            1 => random.below(3000),
            _ => random.below(120),
        };
        let exit = wanted.run(budget);
        let other = got.run(budget);
        assert_eq!(exit, other, "NATIVE_SEED={seed}, chunk {step}, at rip {:x}", wanted.cpu.rip);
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
        let interrupts = random.one_in(4);
        // As IRET leaves it.
        let resume = random.one_in(8);
        let restart = random.one_in(30).then(|| CODE + random.below(0x2000));
        let sse = random.one_in(60);
        for side in [&mut wanted, &mut got] {
            if sse {
                side.cpu.cr4 ^= OSFXSR;
            }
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
    let counts = *counts.lock().unwrap();
    (wanted.signals.time(), counts)
}

#[test]
fn native_does_what_stepper_does() {
    if let Ok(seed) = std::env::var("NATIVE_SEED") {
        println!("{:?}", case(seed.parse().expect("a number")));
        return;
    }
    let cases = std::env::var("NATIVE_CASES").map_or(CASES, |n| n.parse().expect("a number"));
    let (mut ran, mut all) = (0, Counts::default());
    for seed in 0..cases {
        let (time, c) = case(seed);
        ran += time;
        all.translated += c.translated;
        all.interpreted += c.interpreted;
        all.blocks += c.blocks;
        all.dropped += c.dropped;
        all.entered += c.entered;
        all.misses += c.misses;
        all.filled += c.filled;
        all.unanswered += c.unanswered;
        all.refused += c.refused;
        all.turns += c.turns;
        all.untranslated += c.untranslated;
        all.links += c.links;
        all.flushes += c.flushes;
    }
    println!("{ran} instructions; {all:?}");
    // The programs must get somewhere, translated, for this to say anything.
    assert!(ran > cases * 2000, "only {ran} instructions in {cases} cases");
    assert!(all.translated > ran / 10 && all.dropped > cases, "{all:?}");
    assert!(all.refused > cases / 10, "{all:?}");
    assert!(all.filled > cases && all.unanswered > cases && all.links > cases, "{all:?}");
}

/// Fewer without optimisation, where each takes longer.
const CASES: u64 = if cfg!(debug_assertions) { 50 } else { 500 };

/// Links that lead forward do not look at the signals, so what goes round must look where it goes back.
#[test]
fn a_signal_ends_a_loop_of_linked_blocks() {
    let counts = Arc::new(Mutex::new(Counts::default()));
    let mut side = side(1, Box::new(Counted(Native::new().hot_after(1), counts.clone())));
    side.mem.physical.untold = u64::MAX;
    // xor edx, edx; jz +4; four bytes that are jumped over; add rax, 1; jmp to the start
    let code = [0x31, 0xd2, 0x74, 4, 0x90, 0x90, 0x90, 0xf4, 0x48, 0x83, 0xc0, 1, 0xeb, 0xf2];
    side.mem.physical.bytes[CODE as usize..][..code.len()].copy_from_slice(&code);
    let signals = side.signals.clone();
    let raise = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        signals.raise(Signals::LOOK);
    });
    // Some seconds of it, if nobody looks before the budget is gone.
    let exit = side.run(20_000_000_000);
    raise.join().unwrap();
    let time = side.signals.time();
    assert!(matches!(exit, Exit::Signal) && time < 10_000_000_000, "{exit:?} after {time} instructions");
    let counts = *counts.lock().unwrap();
    assert!(counts.links >= 2 && counts.translated > 1000, "{counts:?}");
}
