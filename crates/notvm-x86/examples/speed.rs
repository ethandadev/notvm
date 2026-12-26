//! How fast the engines are, in millions of instructions a second.
//!
//! `cargo run --release -p notvm-x86 --example speed`. Each loop is run several times and the best is
//! given, so that other work on the computer counts for less.

use std::time::Instant;

use notvm_x86::{Blocks, Cpu, Engine, Exit, Mmu, Physical, Ports, Signals, Stepper};

const RAM: usize = 16 << 20;
const CODE: u64 = 0x1000;
const STACK: u64 = 0x9_0000;
/// Where the page tables lie, above everything the loops touch.
const TABLES: u64 = 0xe0_0000;
const RUNS: usize = 5;

struct Ram {
    bytes: Vec<u8>,
    watched: Vec<bool>,
    written: Vec<u64>,
}

impl Physical for Ram {
    fn read(&mut self, at: u64, size: u8) -> u64 {
        let mut v = [0; 8];
        let at = at as usize;
        v[..usize::from(size)].copy_from_slice(&self.bytes[at..at + usize::from(size)]);
        u64::from_le_bytes(v)
    }

    fn write(&mut self, at: u64, size: u8, value: u64) {
        let at = at as usize;
        self.bytes[at..at + usize::from(size)].copy_from_slice(&value.to_le_bytes()[..usize::from(size)]);
        if self.watched[at >> 12] {
            self.watched[at >> 12] = false;
            self.written.push(at as u64 & !0xfff);
        }
    }

    fn ram(&self, at: u64) -> Option<&[u8; 4096]> {
        self.bytes.as_chunks().0.get((at >> 12) as usize)
    }

    fn watch(&mut self, at: u64) -> bool {
        self.watched.get_mut((at >> 12) as usize).map(|w| *w = true).is_some()
    }

    fn written(&mut self) -> Option<u64> {
        self.written.pop()
    }
}

struct NoPorts;

impl Ports for NoPorts {
    fn input(&mut self, _: u16, _: u8) -> u32 {
        !0
    }
    fn output(&mut self, _: u16, _: u8, _: u32) {}
}

/// add rax, rcx; xor rdx, rax; shl rdx, 1; inc rcx; lea rsi, [rax+rdx*2]; test sil, 1; jz over;
/// inc rdi; over: jmp back
const INTEGER: &[u8] =
    b"\x48\x01\xc8\x48\x31\xc2\x48\xd1\xe2\x48\xff\xc1\x48\x8d\x34\x50\x40\xf6\xc6\x01\x74\x03\x48\xff\xc7\xeb\xe5";

/// A load and a store to another page each time round, over 4 MiB from RBX: as many pages as the TLB holds.
const MEMORY: &[u8] = b"\x48\x8b\x04\x33\x48\x83\xc0\x01\x48\x89\x04\x33\x48\x81\xc6\x08\x10\0\0\
\x48\x81\xe6\xff\xff\x3f\0\xeb\xe4";

/// The same over 8 MiB: 2048 pages, more than the TLB holds.
const MEMORY_WIDE: &[u8] = b"\x48\x8b\x04\x33\x48\x83\xc0\x01\x48\x89\x04\x33\x48\x81\xc6\x08\x10\0\0\
\x48\x81\xe6\xff\xff\x7f\0\xeb\xe4";

/// Two calls of a function that pushes, adds and pops.
const CALLS: &[u8] = b"\xe8\x07\0\0\0\xe8\x02\0\0\0\xeb\xf4\x53\x48\x89\xc3\x48\x83\xc3\x01\x5b\xc3";

/// REP MOVSB of 64 KiB and REP STOSQ of the same.
const STRINGS: &[u8] = b"\xfc\xbe\0\0\x20\0\xbf\0\0\x30\0\xb9\0\0\x01\0\xf3\xa4\xbf\0\0\x30\0\
\xb9\0\x20\0\0\xf3\x48\xab\xeb\xdf";

/// mov ecx, 100000; again: add rax, rcx; mov [0x20000], rax; dec ecx; jnz again; jmp back
const STORE: &[u8] = b"\xb9\xa0\x86\x01\0\x48\x01\xc8\x48\x89\x04\x25\0\0\x02\0\xff\xc9\x75\xf1\xeb\xea";

/// again: mov [0x1f00], eax, 60 times; jmp again. Every store is into the page the code is in.
const OWN_PAGE: [u8; 425] = {
    let mut code = [0; 425];
    let mut i = 0;
    while i < 60 * 7 {
        code[i] = [0x89, 0x04, 0x25, 0x00, 0x1f, 0, 0][i % 7];
        i += 1;
    }
    // jmp -425
    (code[420], code[421], code[422], code[423], code[424]) = (0xe9, 0x57, 0xfe, 0xff, 0xff);
    code
};

/// Identity paging of all of RAM in 4 KiB pages.
fn page(ram: &mut Ram, cpu: &mut Cpu) {
    let mut put = |at: u64, value: u64| ram.write(at, 8, value);
    put(TABLES, (TABLES + 0x1000) | 7);
    put(TABLES + 0x1000, (TABLES + 0x2000) | 7);
    for table in 0..(RAM as u64 >> 21) {
        let at = TABLES + 0x3000 + table * 0x1000;
        put(TABLES + 0x2000 + table * 8, at | 7);
        for i in 0..512 {
            put(at + i * 8, table << 21 | i << 12 | 7);
        }
    }
    cpu.cr3 = TABLES;
    cpu.cr0 |= 1 << 31;
    cpu.cr4 |= 1 << 5;
}

/// The best of a few runs.
fn measure(engine: fn() -> Box<dyn Engine<Ram>>, code: &[u8], paging: bool, budget: u64) -> f64 {
    let mut best = 0.0f64;
    for _ in 0..RUNS {
        let mut ram = Ram { bytes: vec![0; RAM], watched: vec![false; RAM >> 12], written: Vec::new() };
        ram.bytes[CODE as usize..CODE as usize + code.len()].copy_from_slice(code);
        let mut cpu = Cpu::long64();
        cpu.rip = CODE;
        cpu.gpr[3] = 0x40_0000;
        cpu.gpr[4] = STACK;
        if paging {
            page(&mut ram, &mut cpu);
        }
        let (mut mem, signals, mut engine) = (Mmu::new(ram), Signals::default(), engine());
        let start = Instant::now();
        let exit = engine.run(&mut cpu, &mut mem, &mut NoPorts, &signals, budget);
        let seconds = start.elapsed().as_secs_f64();
        assert_eq!((exit, signals.time()), (Exit::Budget, budget), "rip {:x}", cpu.rip);
        best = best.max(budget as f64 / seconds / 1e6);
    }
    best
}

fn main() {
    let loops: [(&str, &[u8]); 7] = [
        ("integer", INTEGER),
        ("memory", MEMORY),
        ("memory 8M", MEMORY_WIDE),
        ("calls", CALLS),
        ("strings", STRINGS),
        ("store", STORE),
        ("own page", &OWN_PAGE),
    ];
    let only: Vec<String> = std::env::args().skip(1).collect();
    println!("{:<9} {:<6} {:>9} {:>9} {:>6}", "loop", "paging", "Stepper", "Blocks", "times");
    for (name, code) in loops {
        if !only.is_empty() && !only.iter().any(|o| o == name) {
            continue;
        }
        for paging in [false, true] {
            let step = measure(|| Box::new(Stepper), code, paging, 3_000_000);
            let blocks = measure(|| Box::new(Blocks::new()), code, paging, 30_000_000);
            let on = if paging { "on" } else { "off" };
            println!("{name:<9} {on:<6} {step:>9.1} {blocks:>9.1} {:>6.1}", blocks / step);
        }
    }
}
