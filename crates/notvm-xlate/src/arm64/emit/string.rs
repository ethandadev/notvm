//! MOVS, CMPS, STOS, LODS and SCAS without a repeat prefix. Each round of a repeated one is an
//! instruction of its own in the count of time, so those stay with the interpreter, which does
//! a page of them at once.

use notvm_x86::{Insn, MemRef, Op, Operand};

use super::{size, Emit, Error};
use crate::arm64::asm::*;
use crate::arm64::regs::*;
use crate::ir::{Flags, Place};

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
                self.compared(T1, T2, bytes)?;
                self.advance(insn, &[RSI, RDI])
            }
            Op::Scas => {
                self.load(T2, &destination, bytes)?;
                self.compared(accumulator, T2, bytes)?;
                self.advance(insn, &[RDI])
            }
            _ => Err(Error::Form),
        }
    }

    /// Move the index registers on by the operand's size, or back with DF set. NZCV stays.
    fn advance(&mut self, insn: &Insn, registers: &[u8]) -> Result {
        let bytes = u32::from(insn.opsize);
        // bytes - DF * 2 * bytes.
        self.asm.field(Field::Ubfx, Size::X, T3, SAVED, notvm_x86::flags::DF.trailing_zeros(), 1)?;
        self.asm.mov_imm(Size::X, T4, bytes.into())?;
        self.asm.add_sub(AddSub::Sub, Size::X, T3, T4, T3, Shift::Lsl, bytes.trailing_zeros() + 1)?;
        for &n in registers {
            let r = GUEST[usize::from(n)];
            self.asm.add_sub(AddSub::Add, size(insn.adsize), r, r, T3, Shift::Lsl, 0)?;
        }
        Ok(())
    }

    /// The flags of `a - b`, as CMP leaves them.
    fn compared(&mut self, a: Reg, b: Reg, bytes: u8) -> Result {
        let writes = self.effect.writes;
        if self.wanted() == Flags::NONE {
            self.set_place(writes, Place::Saved);
            return Ok(());
        }
        self.free_nzcv_for_writes()?;
        let s = size(bytes);
        self.asm.logic(Logic::Eor, s, OPERANDS, a, b, Shift::Lsl, 0)?;
        if bytes >= 4 {
            self.asm.add_sub(AddSub::Subs, s, RESULT, a, b, Shift::Lsl, 0)?;
        } else {
            // Both at the top of 32 bits, so that N, C and V are theirs.
            let shift = 32 - 8 * u32::from(bytes);
            self.asm.shift_imm(ShiftImm::Lsl, Size::W, T3, a, shift)?;
            self.asm.add_sub(AddSub::Subs, Size::W, T3, T3, b, Shift::Lsl, shift)?;
            self.asm.shift_imm(ShiftImm::Lsr, Size::W, RESULT, T3, shift)?;
        }
        self.set_place(writes & (Flags::SF | Flags::ZF | Flags::OF), Place::Nzcv);
        self.set_place(writes & Flags::CF, Place::NzcvInverted);
        self.set_place(writes & (Flags::PF | Flags::AF), Place::Lazy);
        Ok(())
    }
}
