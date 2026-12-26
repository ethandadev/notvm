//! The two forms of a case: the fixed record tests/x86/record_sse.c reads and writes, and the short
//! one that is kept, which holds only what is not zero and then only what changed.

use super::{Case, State, RECORD, STATE, WINDOW};

/// The ten things of a state, as 16 bytes each but memory, and how many bytes each is.
fn parts(s: &State) -> [(u128, usize); 9] {
    let mut p = [(0, 16); 9];
    for (to, v) in p.iter_mut().zip(s.xmm) {
        *to = (v, 16);
    }
    for (to, v) in p[4..].iter_mut().zip(s.mm.into_iter().chain(s.gpr)) {
        *to = (v.into(), 8);
    }
    p
}

fn set_part(s: &mut State, n: usize, v: u128) {
    match n {
        0..=3 => s.xmm[n] = v,
        4 | 5 => s.mm[n - 4] = v as u64,
        _ => s.gpr[n - 6] = v as u64,
    }
}

fn empty() -> State {
    State { xmm: [0; 4], mm: [0; 2], gpr: [0; 3], mxcsr: 0, flags: 0, mem: [0; WINDOW] }
}

fn full(out: &mut Vec<u8>, s: &State) {
    for (v, size) in parts(s) {
        out.extend(&v.to_le_bytes()[..size]);
    }
    out.extend(s.mxcsr.to_le_bytes());
    out.extend((s.flags | 0x202).to_le_bytes());
    out.extend(s.mem);
}

pub fn write_full(out: &mut Vec<u8>, c: &Case) {
    let at = out.len();
    out.push(c.code.len() as u8);
    out.extend(&c.code);
    out.resize(at + 16, 0);
    full(out, &c.state);
    out.resize(at + RECORD, 0);
}

fn read_state(r: &[u8]) -> State {
    let mut s = empty();
    let mut r = Reader(r);
    for n in 0..9 {
        let size = if n < 4 { 16 } else { 8 };
        let v = r.number(size);
        set_part(&mut s, n, v);
    }
    s.mxcsr = r.number(4) as u32;
    s.flags = r.number(4) as u32 & 0x8d5;
    s.mem.copy_from_slice(&r.0[..WINDOW]);
    s
}

pub fn read_full(r: &[u8]) -> (Case, State) {
    let code = r[1..1 + usize::from(r[0])].to_vec();
    (Case { code, state: read_state(&r[16..]) }, read_state(&r[16 + STATE..]))
}

/// What of `now` differs from `before`: a mask, the registers, then memory.
fn differences(out: &mut Vec<u8>, now: &State, before: &State) {
    let mut mask = 0u16;
    for (n, (a, b)) in parts(now).iter().zip(parts(before)).enumerate() {
        mask |= u16::from(a.0 != b.0) << n;
    }
    mask |= u16::from(now.mem != before.mem) << 9;
    out.extend(mask.to_le_bytes());
    out.extend((now.mxcsr as u16).to_le_bytes());
    out.extend((now.flags as u16).to_le_bytes());
    for (n, (v, size)) in parts(now).into_iter().enumerate() {
        if mask & 1 << n != 0 {
            out.extend(&v.to_le_bytes()[..size]);
        }
    }
    if mask & 1 << 9 != 0 {
        out.extend(now.mem);
    }
}

pub fn write(all: &[(Case, State)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (c, after) in all {
        out.push(c.code.len() as u8);
        out.extend(&c.code);
        differences(&mut out, &c.state, &empty());
        differences(&mut out, after, &c.state);
    }
    out
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> &[u8] {
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        head
    }

    fn number(&mut self, n: usize) -> u128 {
        let mut b = [0; 16];
        b[..n].copy_from_slice(self.take(n));
        u128::from_le_bytes(b)
    }

    fn state(&mut self, mut s: State) -> State {
        let mask = self.number(2) as u16;
        s.mxcsr = self.number(2) as u32;
        s.flags = self.number(2) as u32;
        for n in 0..9 {
            if mask & 1 << n != 0 {
                let v = self.number(if n < 4 { 16 } else { 8 });
                set_part(&mut s, n, v);
            }
        }
        if mask & 1 << 9 != 0 {
            s.mem.copy_from_slice(self.take(WINDOW));
        }
        s
    }
}

pub fn read(data: &[u8]) -> Vec<(Case, State)> {
    let mut r = Reader(data);
    let mut all = Vec::new();
    while !r.0.is_empty() {
        let length = r.number(1) as usize;
        let code = r.take(length).to_vec();
        let state = r.state(empty());
        let after = r.state(state.clone());
        all.push((Case { code, state }, after));
    }
    all
}
