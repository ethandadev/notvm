//! Bytes to instructions, in 16, 32 and 64-bit code.
//!
//! The integer instructions are decoded with their operands. x87, SIMD, VEX and most system
//! instructions are read for their length only.

mod modrm;
mod one;
mod two;

use crate::insn::{Insn, MemRef, Op, Operand};
use crate::state::{Mode, CS, DS, ES, FS, GS, SS};

/// The bytes given end before the instruction does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Short;

const MAX_LEN: usize = 15;

pub(crate) enum Stop {
    Short,
    TooLong,
}

/// The reader of one instruction.
pub(crate) struct Decoder<'a> {
    bytes: &'a [u8],
    at: usize,
    pub mode: Mode,
    /// The REX prefix, or 0.
    pub rex: u8,
    pub osize_prefix: bool,
    pub out: Insn,
}

/// Decode the instruction at the start of `bytes`.
pub fn decode(bytes: &[u8], mode: Mode) -> Result<Insn, Short> {
    let out = Insn {
        op: Op::Invalid,
        operands: [Operand::None; 3],
        opsize: 0,
        adsize: 0,
        cc: 0,
        lock: false,
        rep: None,
        seg: None,
        len: 0,
    };
    let mut d = Decoder { bytes, at: 0, mode, rex: 0, osize_prefix: false, out };
    match d.instruction() {
        Ok(()) => {
            d.out.len = d.at as u8;
            if d.out.lock && !lockable(&d.out) {
                d.out.op = Op::Invalid;
            }
            Ok(d.out)
        }
        Err(Stop::Short) => Err(Short),
        Err(Stop::TooLong) => Ok(Insn { op: Op::TooLong, len: MAX_LEN as u8, ..d.out }),
    }
}

/// LOCK is only for a read, change and write of memory.
fn lockable(i: &Insn) -> bool {
    use Op::*;
    let memory = |o| matches!(o, Operand::Mem { .. });
    match i.op {
        Add | Or | Adc | Sbb | And | Sub | Xor | Not | Neg | Inc | Dec | Bts | Btr | Btc | Xadd | Cmpxchg
        | Cmpxchg8b => memory(i.operands[0]),
        Xchg => memory(i.operands[0]) || memory(i.operands[1]),
        _ => false,
    }
}

impl Decoder<'_> {
    pub fn byte(&mut self) -> Result<u8, Stop> {
        if self.at >= MAX_LEN {
            return Err(Stop::TooLong);
        }
        let b = *self.bytes.get(self.at).ok_or(Stop::Short)?;
        self.at += 1;
        Ok(b)
    }

    pub fn peek(&self) -> Result<u8, Stop> {
        if self.at >= MAX_LEN {
            return Err(Stop::TooLong);
        }
        self.bytes.get(self.at).copied().ok_or(Stop::Short)
    }

    /// `n` bytes, little-endian, not extended.
    pub fn number(&mut self, n: u8) -> Result<u64, Stop> {
        let mut value = 0;
        for i in 0..n {
            value |= u64::from(self.byte()?) << (8 * i);
        }
        Ok(value)
    }

    /// `n` bytes, sign-extended.
    pub fn signed(&mut self, n: u8) -> Result<i64, Stop> {
        let shift = 64 - 8 * u32::from(n);
        Ok((self.number(n)? << shift) as i64 >> shift)
    }

    fn instruction(&mut self) -> Result<(), Stop> {
        let long = self.mode == Mode::Long64;
        let mut asize_prefix = false;
        let opcode = loop {
            let b = self.byte()?;
            match b {
                0x26 => self.out.seg = Some(ES as u8),
                0x2e => self.out.seg = Some(CS as u8),
                0x36 => self.out.seg = Some(SS as u8),
                0x3e => self.out.seg = Some(DS as u8),
                0x64 => self.out.seg = Some(FS as u8),
                0x65 => self.out.seg = Some(GS as u8),
                0x66 => self.osize_prefix = true,
                0x67 => asize_prefix = true,
                0xf0 => self.out.lock = true,
                0xf2 | 0xf3 => self.out.rep = Some(b),
                0x40..=0x4f if long => {
                    self.rex = b;
                    continue;
                }
                _ => break b,
            }
            // A REX prefix only counts right before the opcode.
            self.rex = 0;
        };

        let wide = matches!(self.mode, Mode::Prot32 | Mode::Long64);
        self.out.opsize = if self.rex & 8 != 0 {
            8
        } else if wide != self.osize_prefix {
            4
        } else {
            2
        };
        self.out.adsize = match (self.mode, asize_prefix) {
            (Mode::Long64, false) => 8,
            (Mode::Long64, true) => 4,
            _ if wide != asize_prefix => 4,
            _ => 2,
        };

        match opcode {
            0x0f => {
                let second = self.byte()?;
                two::decode(self, second)
            }
            _ => one::decode(self, opcode),
        }
    }

    /// A memory operand with its default segment replaced by the override. In 64-bit code only FS
    /// and GS overrides do anything.
    pub fn segment(&self, default: usize) -> u8 {
        match self.out.seg {
            Some(s) if self.mode != Mode::Long64 || usize::from(s) >= FS => s,
            _ => default as u8,
        }
    }

    pub fn absolute(&self, offset: u64, size: u8) -> Operand {
        let at = MemRef {
            seg: self.segment(DS),
            base: None,
            index: None,
            scale: 1,
            disp: offset as i64,
            rip: false,
        };
        Operand::Mem { at, size }
    }

    pub fn set(&mut self, op: Op, a: Operand, b: Operand) {
        self.out.op = op;
        self.out.operands = [a, b, Operand::None];
    }
}
