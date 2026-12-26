//! The two forms of a case: the fixed record tests/x86/x87record.c reads and writes, and the short
//! one that is kept, which holds only the full registers and then only what changed.

use super::{Case, Outcome, Unit};

pub const RECORD: usize = 480;
const UNIT_IN: usize = 16;
const MEM_IN: usize = UNIT_IN + 112;
const UNIT_OUT: usize = MEM_IN + 112;
const MEM_OUT: usize = UNIT_OUT + 112;
const FLAGS_OUT: usize = MEM_OUT + 112;

/// FSAVE's 32-bit protected form: the control, status and tag words, then ST0 to ST7.
fn write_unit(out: &mut [u8], u: &Unit) {
    let tags = (0..8).filter(|n| u.empty & 1 << n != 0).fold(0u16, |t, n| t | 3 << (2 * n));
    for (at, word) in [(0, u.control), (4, u.status), (8, tags)] {
        out[at..at + 2].copy_from_slice(&word.to_le_bytes());
    }
    for (i, v) in u.st.iter().enumerate() {
        out[28 + 10 * i..][..10].copy_from_slice(v);
    }
}

fn read_unit(r: &[u8]) -> Unit {
    let word = |at: usize| u16::from_le_bytes([r[at], r[at + 1]]);
    let tags = word(8);
    Unit {
        control: word(0),
        status: word(4),
        empty: (0..8).filter(|n| tags >> (2 * n) & 3 == 3).fold(0, |m, n| m | 1 << n),
        st: std::array::from_fn(|i| r[28 + 10 * i..][..10].try_into().unwrap()),
    }
}

pub fn write_full(out: &mut Vec<u8>, c: &Case) {
    let at = out.len();
    out.resize(at + RECORD, 0);
    let r = &mut out[at..];
    r[0] = c.code.len() as u8;
    r[1..1 + c.code.len()].copy_from_slice(&c.code);
    r[8..16].copy_from_slice(&u64::from(c.flags | 0x202).to_le_bytes());
    write_unit(&mut r[UNIT_IN..], &c.unit);
    r[MEM_IN..][..c.mem.len()].copy_from_slice(&c.mem);
}

pub fn read_full(r: &[u8]) -> (Case, Outcome) {
    let word = |at: usize| u16::from_le_bytes([r[at], r[at + 1]]);
    let code = r[1..1 + usize::from(r[0])].to_vec();
    // As many bytes of memory as the instruction reaches.
    let size = super::memory_size(&code);
    let case = Case { code, flags: word(8) & 0x8d5, unit: read_unit(&r[UNIT_IN..]), mem: r[MEM_IN..][..size].to_vec() };
    let outcome = Outcome {
        unit: read_unit(&r[UNIT_OUT..]),
        mem: r[MEM_OUT..][..size].to_vec(),
        flags: word(FLAGS_OUT) & 0x8d5,
        ax: word(FLAGS_OUT + 8),
    };
    (case, outcome)
}

/// Which registers follow, by a mask, then those.
fn registers(out: &mut Vec<u8>, now: &Unit, before: Option<&Unit>) {
    let keep = |i: usize| {
        let full = now.empty & 1 << ((usize::from(now.status >> 11 & 7) + i) & 7) == 0;
        full && before.is_none_or(|b| b.st[i] != now.st[i])
    };
    let mask: u8 = (0..8).filter(|&i| keep(i)).fold(0, |m, i| m | 1 << i);
    out.push(mask);
    for i in (0..8).filter(|i| mask & 1 << i != 0) {
        out.extend(now.st[i]);
    }
}

pub fn write(all: &[(Case, Outcome)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (c, o) in all {
        out.push(c.code.len() as u8);
        out.extend(&c.code);
        out.extend(c.flags.to_le_bytes());
        for unit in [&c.unit, &o.unit] {
            out.extend(unit.control.to_le_bytes());
            out.extend(unit.status.to_le_bytes());
            out.push(unit.empty);
        }
        registers(&mut out, &c.unit, None);
        registers(&mut out, &o.unit, Some(&c.unit));
        out.extend(&c.mem);
        out.push(u8::from(c.mem != o.mem));
        if c.mem != o.mem {
            out.extend(&o.mem);
        }
        out.extend(o.flags.to_le_bytes());
        out.extend(o.ax.to_le_bytes());
    }
    out
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> &'a [u8] {
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        head
    }

    fn byte(&mut self) -> u8 {
        self.bytes(1)[0]
    }

    fn word(&mut self) -> u16 {
        u16::from_le_bytes(self.bytes(2).try_into().unwrap())
    }

    fn unit(&mut self) -> Unit {
        Unit { control: self.word(), status: self.word(), empty: self.byte(), st: [[0; 10]; 8] }
    }

    fn registers(&mut self, st: &mut [[u8; 10]; 8]) {
        let mask = self.byte();
        for (i, v) in st.iter_mut().enumerate() {
            if mask & 1 << i != 0 {
                v.copy_from_slice(self.bytes(10));
            }
        }
    }
}

pub fn read(data: &[u8]) -> Vec<(Case, Outcome)> {
    let mut r = Reader(data);
    let mut all = Vec::new();
    while !r.0.is_empty() {
        let length = r.byte();
        let code = r.bytes(length.into()).to_vec();
        let flags = r.word();
        let (mut before, mut after) = (r.unit(), r.unit());
        r.registers(&mut before.st);
        after.st = before.st;
        r.registers(&mut after.st);
        let mem = r.bytes(super::memory_size(&code)).to_vec();
        let changed = r.byte() != 0;
        let mem_after = if changed { r.bytes(mem.len()).to_vec() } else { mem.clone() };
        let outcome = Outcome { unit: after, mem: mem_after, flags: r.word(), ax: r.word() };
        all.push((Case { code, flags, unit: before, mem }, outcome));
    }
    all
}
