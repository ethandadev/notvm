//! Moving data about, unchanged.

use super::{build, element, replace, Step};
use crate::decode::sse::{Shape, Vector, V};
use crate::insn::Operand;
use crate::interp::Stop;
use crate::state::{Access, DS, RDI};

impl Step<'_> {
    /// Whether `v` was a move.
    pub(super) fn moves(&mut self, v: Vector) -> Result<bool, Stop> {
        use V::*;
        let from_register = !matches!(self.insn.operands[1], Operand::Mem { .. });
        match v.op {
            Movu | Mova | Movnt | Movdqa | Movdqu | Movntdq | Movntdqa | Movntq | Lddqu => {
                let value = self.read_vector(1)?;
                self.write_vector(0, value)?;
            }
            // MOVD and MOVQ fill the register they write with zeros above.
            Movd | Movq | Movq2dq | Movdq2q => {
                let bits = if v.op == Movd { 32 } else { 64 };
                let value = element(self.read_vector(1)?, 0, bits);
                self.write_vector(0, value.into())?;
            }
            Movs => {
                let bits = if v.shape == Shape::Ss { 32 } else { 64 };
                let source = self.read_vector(1)?;
                let value = match self.insn.operands {
                    // Between registers the rest of the target stays; from memory it is cleared.
                    [Operand::Xmm(n), Operand::Xmm(_), _] => {
                        replace(self.cpu.xmm[usize::from(n)], 0, bits, element(source, 0, bits))
                    }
                    _ => element(source, 0, bits).into(),
                };
                self.write_vector(0, value)?;
            }
            Movl | Movh | Movhlps | Movlhps => {
                let source = self.read_vector(1)?;
                match self.insn.operands[0] {
                    Operand::Xmm(n) => {
                        let target = self.cpu.xmm[usize::from(n)];
                        // From memory the eight bytes are low; MOVHLPS takes a register's high ones.
                        let taken = element(source, u32::from(v.op == Movhlps), 64);
                        let to = u32::from(matches!(v.op, Movh | Movlhps));
                        self.write_vector(0, replace(target, to, 64, taken))?;
                    }
                    _ => self.write_vector(0, element(source, u32::from(v.op == Movh), 64).into())?,
                }
            }
            Movsldup | Movshdup => {
                let source = self.read_vector(1)?;
                let odd = u32::from(v.op == Movshdup);
                self.write_vector(0, build(4, 32, |i| element(source, i & !1 | odd, 32)))?;
            }
            Movddup => {
                let source = self.read_vector(1)?;
                self.write_vector(0, build(2, 64, |_| element(source, 0, 64)))?;
            }
            Movmsk | Pmovmskb => {
                let (bits, count) = match (v.op, v.shape) {
                    (Movmsk, Shape::Ps) => (32, 4),
                    (Movmsk, _) => (64, 2),
                    _ => (8, self.width()),
                };
                let source = self.read_vector(1)?;
                self.write_vector(0, build(count, 1, |i| element(source, i, bits) >> (bits - 1)))?;
            }
            Maskmovq | Maskmovdqu if from_register => self.masked_store()?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The bytes of the first operand whose byte in the second has its top bit, to DS:rDI.
    fn masked_store(&mut self) -> Result<(), Stop> {
        let (value, mask) = (self.read_vector(0)?, self.read_vector(1)?);
        let seg = self.insn.seg.unwrap_or(DS as u8);
        let offset = self.reg(RDI, self.insn.adsize);
        let at = self.linear(seg, offset);
        let chosen = |i| element(mask, i, 8) & 0x80 != 0;
        let width = self.width();
        for i in (0..width).filter(|&i| chosen(i)) {
            self.address(seg, offset.wrapping_add(i.into()), 1)?;
            self.load(self.past(at, i.into()), 1, Access::ReadForWrite)?;
        }
        for i in (0..width).filter(|&i| chosen(i)) {
            self.store(self.past(at, i.into()), 1, element(value, i, 8))?;
        }
        Ok(())
    }
}
