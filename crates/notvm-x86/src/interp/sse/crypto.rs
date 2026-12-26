//! AES rounds, carry-less multiplication and CRC-32C.

use super::{build, element, Step};
use crate::decode::sse::{Vector, V};
use crate::interp::Stop;

/// Multiplication in AES's field, modulo x^8 + x^4 + x^3 + x + 1.
const fn times(mut a: u8, mut b: u8) -> u8 {
    let mut r = 0;
    while b != 0 {
        if b & 1 != 0 {
            r ^= a;
        }
        a = a << 1 ^ if a & 0x80 != 0 { 0x1b } else { 0 };
        b >>= 1;
    }
    r
}

/// The S-box as AES defines it: the inverse in the field, then an affine change.
const SBOX: [u8; 256] = {
    let mut table = [0; 256];
    let mut n = 0;
    while n < 256 {
        // The inverse is the 254th power.
        let mut inverse = 1;
        let mut i = 0;
        while i < 254 {
            inverse = times(inverse, n as u8);
            i += 1;
        }
        table[n] = inverse
            ^ inverse.rotate_left(1)
            ^ inverse.rotate_left(2)
            ^ inverse.rotate_left(3)
            ^ inverse.rotate_left(4)
            ^ 0x63;
        n += 1;
    }
    table
};

const INVERSE_SBOX: [u8; 256] = {
    let mut table = [0; 256];
    let mut n = 0;
    while n < 256 {
        table[SBOX[n] as usize] = n as u8;
        n += 1;
    }
    table
};

/// The state is four columns of four bytes. ShiftRows turns row r left by r columns.
fn shift_rows(s: [u8; 16], inverse: bool) -> [u8; 16] {
    core::array::from_fn(|i| {
        let (row, column) = (i % 4, i / 4);
        let by = if inverse { 4 - row } else { row };
        s[row + 4 * ((column + by) % 4)]
    })
}

/// Each column multiplied by the matrix whose first row is given.
fn mix_columns(s: [u8; 16], row: [u8; 4]) -> [u8; 16] {
    core::array::from_fn(|i| {
        let column = &s[i / 4 * 4..][..4];
        (0..4).fold(0, |sum, k| sum ^ times(column[k], row[(k + 4 - i % 4) % 4]))
    })
}

const MIX: [u8; 4] = [2, 3, 1, 1];
const UNMIX: [u8; 4] = [14, 11, 13, 9];

fn substitute_word(w: u32) -> u32 {
    u32::from_le_bytes(w.to_le_bytes().map(|b| SBOX[usize::from(b)]))
}

impl Step<'_> {
    /// PCMPxSTRx, AES, PCLMULQDQ and CRC32: whether `v` was one.
    pub(super) fn strings_and_ciphers(&mut self, v: Vector) -> Result<bool, Stop> {
        use V::*;
        let value = match v.op {
            Pcmpestrm | Pcmpestri | Pcmpistrm | Pcmpistri => {
                self.compare_strings(v.op)?;
                return Ok(true);
            }
            Aesimc => u128::from_le_bytes(mix_columns(self.read_vector(1)?.to_le_bytes(), UNMIX)),
            Aesenc | Aesenclast | Aesdec | Aesdeclast => {
                let (state, key) = (self.read_vector(0)?.to_le_bytes(), self.read_vector(1)?);
                let inverse = matches!(v.op, Aesdec | Aesdeclast);
                let sbox = if inverse { &INVERSE_SBOX } else { &SBOX };
                let mut s = shift_rows(state, inverse).map(|b| sbox[usize::from(b)]);
                if matches!(v.op, Aesenc | Aesdec) {
                    s = mix_columns(s, if inverse { UNMIX } else { MIX });
                }
                u128::from_le_bytes(s) ^ key
            }
            Aeskeygenassist => {
                let b = self.read_vector(1)?;
                let round = u32::from(self.immediate());
                build(4, 32, |i| {
                    // Words 1 and 3, substituted; in the odd places also turned and mixed in.
                    let word = substitute_word(element(b, i | 1, 32) as u32);
                    u64::from(if i % 2 == 0 { word } else { word.rotate_right(8) ^ round })
                })
            }
            Pclmulqdq => {
                let (a, b) = (self.read_vector(0)?, self.read_vector(1)?);
                let which = u32::from(self.immediate());
                let (a, b) = (element(a, which & 1, 64), element(b, which >> 4 & 1, 64));
                (0..64).filter(|i| b >> i & 1 != 0).fold(0, |r, i| r ^ u128::from(a) << i)
            }
            Crc32 => {
                let size = match self.insn.operands[1] {
                    crate::insn::Operand::Reg { size, .. } | crate::insn::Operand::Mem { size, .. } => size,
                    _ => 1,
                };
                let source = self.get(1)?;
                let mut crc = self.get(0)? as u32;
                for byte in &source.to_le_bytes()[..usize::from(size)] {
                    crc ^= u32::from(*byte);
                    for _ in 0..8 {
                        // The polynomial of CRC-32C, bits reversed.
                        crc = crc >> 1 ^ if crc & 1 != 0 { 0x82f6_3b78 } else { 0 };
                    }
                }
                crc.into()
            }
            _ => return Ok(false),
        };
        self.write_vector(0, value)?;
        Ok(true)
    }
}
