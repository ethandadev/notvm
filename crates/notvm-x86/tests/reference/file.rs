//! The two forms of a case: the fixed record tests/x86/record.c reads and writes, and the short one
//! that is kept, which holds only the registers that are not zero and then only what changed.

use super::{Case, Outcome, RECORD, WINDOW};

const START: usize = 48;
const OUT: usize = START + 128 + 8 + WINDOW;

pub fn write_full(out: &mut Vec<u8>, c: &Case) {
    let at = out.len();
    out.resize(at + RECORD, 0);
    let r = &mut out[at..];
    r[0] = c.code.len() as u8;
    r[1..1 + c.code.len()].copy_from_slice(&c.code);
    for (n, v) in c.gpr.iter().enumerate() {
        r[START + 8 * n..][..8].copy_from_slice(&v.to_le_bytes());
    }
    r[START + 128..][..8].copy_from_slice(&(c.flags | 0x202).to_le_bytes());
    r[START + 136..][..WINDOW].copy_from_slice(&c.mem);
}

pub fn read_full(r: &[u8]) -> (Case, Outcome) {
    let word = |at: usize| u64::from_le_bytes(r[at..at + 8].try_into().unwrap());
    let mem = |at: usize| r[at..at + WINDOW].try_into().unwrap();
    let case = Case {
        code: r[1..1 + usize::from(r[0])].to_vec(),
        gpr: std::array::from_fn(|n| word(START + 8 * n)),
        flags: word(START + 128) & 0xcd5,
        mem: mem(START + 136),
    };
    let outcome = Outcome {
        gpr: std::array::from_fn(|n| word(OUT + 8 * n)),
        flags: word(OUT + 128),
        mem: mem(OUT + 136),
    };
    (case, outcome)
}

/// A mask of which registers follow, then those.
fn registers(out: &mut Vec<u8>, now: &[u64; 16], before: &[u64; 16]) {
    let changed: u16 = (0..16).filter(|&n| now[n] != before[n]).map(|n| 1 << n).sum();
    out.extend(changed.to_le_bytes());
    for n in (0..16).filter(|n| changed & 1 << n != 0) {
        out.extend(now[n].to_le_bytes());
    }
}

/// Whether memory follows, then it.
fn memory(out: &mut Vec<u8>, now: &[u8; WINDOW], before: &[u8; WINDOW]) {
    out.push(u8::from(now != before));
    if now != before {
        out.extend(now);
    }
}

pub fn write(all: &[(Case, Outcome)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (c, o) in all {
        out.push(c.code.len() as u8);
        out.extend(&c.code);
        out.extend((c.flags as u16).to_le_bytes());
        registers(&mut out, &c.gpr, &[0; 16]);
        memory(&mut out, &c.mem, &[0; WINDOW]);
        out.extend((o.flags as u16 & 0xcd5).to_le_bytes());
        registers(&mut out, &o.gpr, &c.gpr);
        memory(&mut out, &o.mem, &c.mem);
    }
    out
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let (head, rest) = self.0.split_at(N);
        self.0 = rest;
        head.try_into().unwrap()
    }

    fn registers(&mut self, mut before: [u64; 16]) -> [u64; 16] {
        let changed = u16::from_le_bytes(self.take());
        for (n, r) in before.iter_mut().enumerate() {
            if changed & 1 << n != 0 {
                *r = u64::from_le_bytes(self.take());
            }
        }
        before
    }

    fn memory(&mut self, before: [u8; WINDOW]) -> [u8; WINDOW] {
        if self.take::<1>() == [0] {
            before
        } else {
            self.take()
        }
    }
}

pub fn read(data: &[u8]) -> Vec<(Case, Outcome)> {
    let mut r = Reader(data);
    let mut all = Vec::new();
    while !r.0.is_empty() {
        let [length] = r.take();
        let (code, rest) = r.0.split_at(length.into());
        r.0 = rest;
        let flags = u16::from_le_bytes(r.take()).into();
        let gpr = r.registers([0; 16]);
        let mem = r.memory([0; WINDOW]);
        let case = Case { code: code.to_vec(), gpr, flags, mem };
        let flags = u16::from_le_bytes(r.take()).into();
        let gpr = r.registers(case.gpr);
        let mem = r.memory(case.mem);
        all.push((case, Outcome { gpr, flags, mem }));
    }
    all
}
