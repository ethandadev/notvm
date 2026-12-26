//! ModRM, SIB and the registers an encoding names.

use super::{Decoder, Stop};
use crate::insn::{MemRef, Operand};
use crate::state::{Mode, DS, SS};

/// The two operands of a ModRM byte.
pub(crate) struct ModRm {
    /// The reg field with REX.R.
    pub reg: u8,
    /// The reg field alone, as groups read it.
    pub group: u8,
    /// The r/m field: a register with REX.B, or memory.
    pub rm: Rm,
}

#[derive(Clone, Copy)]
pub(crate) enum Rm {
    Reg(u8),
    Mem(MemRef),
}

impl Rm {
    pub fn is_memory(self) -> bool {
        matches!(self, Rm::Mem(_))
    }
}

impl Decoder<'_> {
    /// Register `n` as an operand of `size` bytes. Without REX, 4 to 7 as bytes are AH to BH.
    pub fn register(&self, n: u8, size: u8) -> Operand {
        if size == 1 && self.rex == 0 && (4..8).contains(&n) {
            Operand::High(n - 4)
        } else {
            Operand::Reg { n, size }
        }
    }

    pub fn rm(&self, m: &ModRm, size: u8) -> Operand {
        match m.rm {
            Rm::Reg(n) => self.register(n, size),
            Rm::Mem(at) => Operand::Mem { at, size },
        }
    }

    pub fn modrm(&mut self) -> Result<ModRm, Stop> {
        let b = self.byte()?;
        let (md, group, low) = (b >> 6, (b >> 3) & 7, b & 7);
        let reg = group | (self.rex & 4) << 1;
        let rm = if md == 3 {
            Rm::Reg(low | (self.rex & 1) << 3)
        } else if self.out.adsize == 2 {
            Rm::Mem(self.address16(md, low)?)
        } else {
            Rm::Mem(self.address(md, low)?)
        };
        Ok(ModRm { reg, group, rm })
    }

    fn address16(&mut self, md: u8, low: u8) -> Result<MemRef, Stop> {
        // BX, BP, SI and DI are registers 3, 5, 6 and 7.
        let (mut base, index) = match low {
            0 => (Some(3), Some(6)),
            1 => (Some(3), Some(7)),
            2 => (Some(5), Some(6)),
            3 => (Some(5), Some(7)),
            4 => (None, Some(6)),
            5 => (None, Some(7)),
            6 => (Some(5), None),
            _ => (Some(3), None),
        };
        let mut disp = match md {
            1 => self.signed(1)?,
            2 => self.signed(2)?,
            _ => 0,
        };
        if md == 0 && low == 6 {
            base = None;
            disp = self.number(2)? as i64;
        }
        let seg = self.segment(if base == Some(5) { SS } else { DS });
        Ok(MemRef { seg, base, index, scale: 1, disp, rip: false })
    }

    fn address(&mut self, md: u8, low: u8) -> Result<MemRef, Stop> {
        let (mut base, mut index, mut scale, mut rip) = (None, None, 1, false);
        let extended = (self.rex & 1) << 3;
        let mut no_base = false;
        if low == 4 {
            let sib = self.byte()?;
            let i = (sib >> 3) & 7 | (self.rex & 2) << 2;
            if i != 4 {
                index = Some(i);
                scale = 1 << (sib >> 6);
            }
            if sib & 7 == 5 && md == 0 {
                no_base = true;
            } else {
                base = Some(sib & 7 | extended);
            }
        } else if low == 5 && md == 0 {
            no_base = true;
            rip = self.mode == Mode::Long64;
        } else {
            base = Some(low | extended);
        }
        let disp = match md {
            1 => self.signed(1)?,
            2 => self.signed(4)?,
            _ if no_base => self.signed(4)?,
            _ => 0,
        };
        // RSP and RBP as a base mean the stack segment.
        let seg = self.segment(if matches!(base, Some(4 | 5)) { SS } else { DS });
        Ok(MemRef { seg, base, index, scale, disp, rip })
    }
}
