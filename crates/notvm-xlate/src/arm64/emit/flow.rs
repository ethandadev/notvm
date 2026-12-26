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
        let out = self.asm.label();
        self.asm.cbnz(Size::X, T1, out)?;
        self.refusal = Some(Refusal { out, flags: self.places, rip: self.rip });
        Ok(())
    }

    /// Where [`refuse_far`](Self::refuse_far) goes: the flags written out as they were.
    pub(super) fn refusal_tail(&mut self) -> Result {
        let Some(Refusal { out, flags, rip }) = self.refusal.take() else { return Ok(()) };
        self.asm.bind(out)?;
        self.places = flags;
        self.save(Flags::ALL)?;
        self.asm.mov_imm(Size::X, NEXT, rip)?;
        self.asm.mov_imm(Size::X, T1, 1)?;
        self.leave_with(T1)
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
        let top = notvm_x86::MemRef { seg: 2, base: Some(4), index: None, scale: 1, disp: 0, rip: false };
        self.load(NEXT, &top, 8)?;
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
