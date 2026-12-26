//! Random x87 cases: every instruction, on stacks, control words and memory that are mostly at an
//! edge. Exceptions are all masked: Rosetta 2 does not carry unmasked ones out, so those are
//! tested by hand in tests/x87.rs.

use super::{memory_size, Case, Unit};

pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len() as u64) as usize]
    }
}

/// A significand with what rounding turns on: ties, all ones, few bits.
fn significand(r: &mut Random) -> u64 {
    match r.below(8) {
        0 => 0,
        1 => u64::MAX >> r.below(64),
        2 => u64::MAX << r.below(64),
        3 => 1 << r.below(64),
        // A tie, or nearly, where 24 or 53 bits end.
        4 | 5 => {
            let at = r.pick(&[39, 10]);
            let high = r.next() >> (at + 1) << (at + 1);
            let low = match r.below(3) {
                0 => 1 << at,
                1 => (1 << at) - 1,
                _ => (1 << at) + 1,
            };
            high | low
        }
        _ => r.next(),
    }
}

/// An exponent field.
fn exponent(r: &mut Random) -> u16 {
    let near = |r: &mut Random, at: u16| at + r.below(140) as u16 - 70;
    match r.below(16) {
        0 => 0,
        1 => 0x7fff,
        2 => 1 + r.below(70) as u16,
        3 => 0x7ffe - r.below(70) as u16,
        // Where 64-bit and 32-bit floats begin and end.
        4 => near(r, 16383 + 1023),
        5 => near(r, 16383 - 1022),
        6 => near(r, 16383 + 127),
        7 => near(r, 16383 - 126),
        // Where integers of 16, 32 and 64 bits end.
        8 => near(r, 16383 + 63),
        9 => 16383 + r.pick(&[14, 15, 16, 30, 31, 32, 61, 62, 63, 64]),
        10 => r.below(0x8000) as u16,
        _ => near(r, 16383),
    }
}

pub fn extended(r: &mut Random) -> [u8; 10] {
    let e = exponent(r);
    let mut s = significand(r);
    // The integer bit as a number has it, except for a few unsupported and pseudo-denormal ones.
    let integer = (e != 0) != (r.below(24) == 0);
    s = s & !(1 << 63) | u64::from(integer) << 63;
    if e == 0 && r.below(4) == 0 {
        s = 0;
    }
    // Infinities, and NaNs of both kinds.
    if e == 0x7fff && r.below(3) == 0 {
        s = 1 << 63;
    }
    let mut out = [0; 10];
    out[..8].copy_from_slice(&s.to_le_bytes());
    out[8..].copy_from_slice(&(e | u16::from(r.below(2) == 0) << 15).to_le_bytes());
    out
}

/// A 32 or 64-bit float's bits.
fn narrow(r: &mut Random, fraction: u32, exponent: u32) -> u64 {
    let top = (1u64 << exponent) - 1;
    let e = match r.below(6) {
        0 => 0,
        1 => top,
        2 => r.below(top),
        _ => (top >> 1) + r.below(70) - 35,
    };
    let part = match r.below(4) {
        0 => 0,
        1 => 1 << r.below(fraction.into()),
        _ => significand(r) >> (64 - fraction),
    };
    r.below(2) << (fraction + exponent) | e << fraction | part
}

fn integer(r: &mut Random) -> u64 {
    let bits = r.pick(&[16u32, 32, 64]);
    match r.below(5) {
        0 => r.below(3),
        1 => u64::MAX - r.below(3),
        2 => 1 << (bits - 1),
        3 => (1 << (bits - 1)) - 1 + r.below(3),
        _ => r.next() >> r.below(64),
    }
}

fn decimal(r: &mut Random) -> [u8; 10] {
    let digits = 1 + r.below(9);
    let mut out = [0; 10];
    for b in &mut out[..digits as usize] {
        *b = (r.below(10) << 4 | r.below(10)) as u8;
    }
    out[9] = (r.below(2) << 7) as u8;
    out
}

fn control(r: &mut Random) -> u16 {
    let precision = r.pick(&[0, 2, 3, 3]);
    0x7f | precision << 8 | (r.below(4) as u16) << 10
}

fn unit(r: &mut Random) -> Unit {
    let full = if r.below(8) == 0 { r.below(9) } else { 2 + r.below(5) };
    let top = r.below(8) as u16;
    let status = top << 11 | (r.next() as u16 & 0x4700);
    let empty = (full..8).fold(0u8, |m, i| m | 1 << ((u64::from(top) + i) & 7));
    let mut st = [[0; 10]; 8];
    for v in st.iter_mut().take(full as usize) {
        *v = extended(r);
    }
    // Pairs that are equal or close: exact zeros, cancellation, the remainder's ties.
    if full >= 2 && r.below(6) == 0 {
        st[1] = st[0];
        st[1][9] ^= (r.below(2) << 7) as u8;
        st[1][0] ^= (r.below(3) / 2) as u8;
        st[1][8] = st[1][8].wrapping_add((r.below(5) / 3) as u8);
    }
    Unit { control: control(r), status, empty, st }
}

/// Memory operands are at [RBX].
fn memory(r: &mut Random, opcode: u8, group: u8) -> Vec<u8> {
    let code = [opcode, group << 3 | 3];
    let size = memory_size(&code);
    let mut out = match (opcode, group) {
        (0xd8, _) | (0xd9, 0) => narrow(r, 23, 8).to_le_bytes().to_vec(),
        (0xdc, _) | (0xdd, 0) => narrow(r, 52, 11).to_le_bytes().to_vec(),
        (0xda | 0xde, _) | (0xdb | 0xdf, 0..=3) | (0xdf, 5 | 7) => integer(r).to_le_bytes().to_vec(),
        (0xdb, _) => extended(r).to_vec(),
        (0xdf, 4) => decimal(r).to_vec(),
        (0xd9, 4) | (0xdd, 4) => {
            // An environment: the words, and for FRSTOR eight registers.
            let mut image = vec![0; 108];
            let u = unit(r);
            let tags = (0..8).filter(|n| u.empty & 1 << n != 0).fold(0u16, |t, n| t | 3 << (2 * n));
            for (at, word) in [(0, u.control), (4, u.status), (8, tags)] {
                image[at..at + 2].copy_from_slice(&word.to_le_bytes());
            }
            for i in 0..8 {
                image[28 + 10 * i..][..10].copy_from_slice(&extended(r));
            }
            image
        }
        (0xd9, 5) => control(r).to_le_bytes().to_vec(),
        // Stores: what was there shows what they leave alone.
        _ => (0..size).map(|_| r.next() as u8).collect(),
    };
    out.resize(size, 0);
    out
}

/// The register instructions: the first and last ModRM byte of each run. The undocumented aliases
/// (D9 D8, DC D0, DD C8, DE D0, DF C0 to DF) are not here: Rosetta 2 refuses them.
const REGISTER: &[(u8, u8, u8)] = &[
    (0xd8, 0xc0, 0xff),
    (0xd9, 0xc0, 0xcf),
    (0xd9, 0xd0, 0xd0),
    (0xd9, 0xe0, 0xe1),
    (0xd9, 0xe4, 0xe5),
    (0xd9, 0xe8, 0xee),
    (0xd9, 0xf0, 0xff),
    (0xd9, 0xf0, 0xff),
    (0xd9, 0xf0, 0xff),
    (0xda, 0xc0, 0xdf),
    (0xda, 0xe9, 0xe9),
    (0xdb, 0xc0, 0xdf),
    (0xdb, 0xe2, 0xe3),
    (0xdb, 0xe8, 0xf7),
    (0xdc, 0xc0, 0xcf),
    (0xdc, 0xe0, 0xff),
    (0xdd, 0xc0, 0xc7),
    (0xdd, 0xd0, 0xef),
    (0xde, 0xc0, 0xcf),
    (0xde, 0xd9, 0xd9),
    (0xde, 0xe0, 0xff),
    (0xdf, 0xe0, 0xe0),
    (0xdf, 0xe8, 0xf7),
];

/// The memory instructions: the opcode and the groups it has.
const MEMORY: &[(u8, &[u8])] = &[
    (0xd8, &[0, 1, 2, 3, 4, 5, 6, 7]),
    (0xd9, &[0, 0, 2, 3, 3, 4, 5, 6, 7]),
    (0xda, &[0, 1, 2, 3, 4, 5, 6, 7]),
    (0xdb, &[0, 1, 2, 3, 5, 7, 7]),
    (0xdc, &[0, 1, 2, 3, 4, 5, 6, 7]),
    (0xdd, &[0, 0, 1, 2, 3, 3, 4, 6, 7]),
    (0xde, &[0, 1, 2, 3, 4, 5, 6, 7]),
    (0xdf, &[0, 1, 2, 3, 4, 5, 6, 7]),
];

pub fn generate(seed: u64, count: usize) -> Vec<Case> {
    let r = &mut Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    (0..count)
        .map(|_| {
            let (code, mem) = if r.below(2) == 0 {
                let (opcode, groups) = r.pick(MEMORY);
                let group = r.pick(groups);
                (vec![opcode, group << 3 | 3], memory(r, opcode, group))
            } else {
                let (opcode, first, last) = r.pick(REGISTER);
                (vec![opcode, first + r.below(u64::from(last - first) + 1) as u8], Vec::new())
            };
            let mut unit = unit(r);
            // Operands the transcendentals are defined for, more often than by chance.
            if code[0] == 0xd9 && code[1] >= 0xf0 && r.below(2) == 0 {
                for v in unit.st.iter_mut().take(2) {
                    let e = if r.below(4) == 0 { 16383 - r.below(70) as u16 } else { 16383 - r.below(4) as u16 };
                    let s = r.next() | 1 << 63;
                    v[..8].copy_from_slice(&s.to_le_bytes());
                    v[8..].copy_from_slice(&((e - 1) | (u16::from(r.below(2) == 0) << 15)).to_le_bytes());
                }
            }
            Case { code, flags: r.next() as u16 & 0x8d5, unit, mem }
        })
        .collect()
}
