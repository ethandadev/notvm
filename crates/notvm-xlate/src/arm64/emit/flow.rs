//! The instruction that ends a block leaves the next RIP in x26.

use notvm_x86::{Insn, Operand};

use super::{Emit, Refusal};
use crate::arm64::asm::*;
use crate::arm64::regs::*;
use crate::ir::Flags;

impl Emit {
    /// Where a near jump or call goes, into `d`.
    fn target(&mut self, insn: &Insn, d: Reg) -> Result {
        match insn.operands[0] {
            Operand::Rel(by) => {
                let to = self.next.wrapping_add(by as u64);
                // Left to the interpreter, which faults if it goes there.
                if !canonical(to) {
                    return Err(Error::Form);
                }
                self.asm.mov_imm(Size::X, d, to)
            }
            operand => {
                let v = self.value(operand, 8, d)?;
                if v != d {
                    self.asm.mov(Size::X, d, v);
                }
                Ok(())
            }
        }
    }

    /// Leave before the instruction in hand if `to`, its target, is not canonical. NZCV stays.
    fn refuse_far(&mut self, to: Reg) -> Result {
        self.asm.field(Field::Sbfx, Size::X, T1, to, 0, 48)?;
        self.asm.logic(Logic::Eor, Size::X, T1, T1, to, Shift::Lsl, 0)?;
        self.refuse_unless_zero(T1)
    }

    /// Leave before the instruction in hand if `value` is not zero, for the interpreter to do it. Nothing
    /// of the guest's may have been changed by the instruction yet, and its flags must still be where they
    /// were before it. NZCV stays.
    pub(super) fn refuse_unless_zero(&mut self, value: Reg) -> Result {
        let out = self.asm.label();
        self.asm.cbnz(Size::X, value, out)?;
        self.refusals.push(Refusal { out, flags: self.places, insn: self.index, rip: self.rip });
        Ok(())
    }

    /// Where the refusals go: the flags written out as they were.
    pub(super) fn refusal_tails(&mut self) -> Result {
        for Refusal { out, flags, insn, rip } in core::mem::take(&mut self.refusals) {
            self.asm.bind(out)?;
            self.places = flags;
            self.save(Flags::ALL)?;
            self.asm.mov_imm(Size::X, NEXT, rip)?;
            self.asm.mov_imm(Size::X, T1, insn as u64 + 1)?;
            self.leave_with(T1)?;
        }
        Ok(())
    }

    pub(super) fn jcc(&mut self, insn: &Insn) -> Result {
        let cond = self.condition(insn.cc)?;
        self.target(insn, T1)?;
        self.asm.mov_imm(Size::X, T2, self.next)?;
        self.asm.select(Select::Csel, Size::X, NEXT, T1, T2, cond);
        Ok(())
    }

    pub(super) fn jmp(&mut self, insn: &Insn) -> Result {
        self.target(insn, NEXT)?;
        if !matches!(insn.operands[0], Operand::Rel(_)) {
            self.refuse_far(NEXT)?;
        }
        Ok(())
    }

    pub(super) fn call(&mut self, insn: &Insn) -> Result {
        // The target first: it may be read through the stack pointer, or be it.
        self.target(insn, NEXT)?;
        if !matches!(insn.operands[0], Operand::Rel(_)) {
            self.refuse_far(NEXT)?;
        }
        self.asm.mov_imm(Size::X, T1, self.next)?;
        self.push_register(T1, 8)
    }

    pub(super) fn ret(&mut self, insn: &Insn) -> Result {
        let rsp = GUEST[4];
        let extra = match insn.operands[0] {
            Operand::Imm(n) => (n & 0xffff) as u32,
            _ => 0,
        };
        self.load_top(NEXT, 8)?;
        self.refuse_far(NEXT)?;
        if 8 + extra <= 0xfff {
            self.asm.add_imm(Size::X, rsp, rsp, 8 + extra)
        } else {
            self.asm.mov_imm(Size::X, T1, u64::from(8 + extra))?;
            self.asm.add_sub(AddSub::Add, Size::X, rsp, rsp, T1, Shift::Lsl, 0)
        }
    }
}

/// Whether bits 63 to 47 are all the same, as 48-bit linear addresses ask.
fn canonical(at: u64) -> bool {
    (at as i64) << 16 >> 16 == at as i64
}
