//! MOVS, CMPS, STOS, LODS and SCAS without a repeat prefix. Each round of a repeated one is an
//! instruction of its own in the count of time, so those stay with the interpreter, which does
//! a page of them at once.

use core::mem::offset_of;

use notvm_x86::{Insn, MemRef, Op, Operand};

use super::alu::Rhs;
use super::{context, size, Emit, Error};
use crate::arm64::asm::*;
use crate::arm64::regs::*;
use crate::ir::Context;

const ES: u8 = 0;
const DS: u8 = 3;
const RSI: u8 = 6;
const RDI: u8 = 7;

fn indexed(seg: u8, register: u8) -> MemRef {
    MemRef { seg, base: Some(register), index: None, scale: 1, disp: 0, rip: false }
}

impl Emit {
    pub(super) fn string(&mut self, insn: &Insn) -> Result {
        let bytes = insn.opsize;
        // At DS:rSI unless a prefix names another segment; the destination always at ES:rDI.
        let source = indexed(insn.seg.unwrap_or(DS), RSI);
        let destination = indexed(ES, RDI);
        let accumulator = GUEST[0];
        match insn.op {
            Op::Movs => {
                self.load(T1, &source, bytes)?;
                self.store(T1, &destination, bytes)?;
                self.advance(insn, &[RSI, RDI])
            }
            Op::Stos => {
                self.store(accumulator, &destination, bytes)?;
                self.advance(insn, &[RDI])
            }
            Op::Lods => {
                self.load(T1, &source, bytes)?;
                self.write_register(Operand::Reg { n: 0, size: bytes }, bytes, T1)?;
                self.advance(insn, &[RSI])
            }
            Op::Cmps => {
                self.load(T1, &source, bytes)?;
                self.load(T2, &destination, bytes)?;
                self.flags_after(Op::Cmp, bytes, Some(T1), Rhs::Reg(T2))?;
                self.advance(insn, &[RSI, RDI])
            }
            Op::Scas => {
                self.load(T2, &destination, bytes)?;
                self.flags_after(Op::Cmp, bytes, Some(accumulator), Rhs::Reg(T2))?;
                self.advance(insn, &[RDI])
            }
            _ => Err(Error::Form),
        }
    }

    /// Move the index registers on by the operand's size, or back with DF set. NZCV stays.
    fn advance(&mut self, insn: &Insn, registers: &[u8]) -> Result {
        let bytes = u32::from(insn.opsize);
        // bytes - DF * 2 * bytes.
        self.asm.ldr(Width::X, T3, context(offset_of!(Context, flags)))?;
        self.asm.field(Field::Ubfx, Size::X, T3, T3, notvm_x86::flags::DF.trailing_zeros(), 1)?;
        self.asm.mov_imm(Size::X, T4, bytes.into())?;
        self.asm.add_sub(AddSub::Sub, Size::X, T3, T4, T3, Shift::Lsl, bytes.trailing_zeros() + 1)?;
        for &n in registers {
            let r = GUEST[usize::from(n)];
            self.asm.add_sub(AddSub::Add, size(insn.adsize), r, r, T3, Shift::Lsl, 0)?;
        }
        Ok(())
    }
}
