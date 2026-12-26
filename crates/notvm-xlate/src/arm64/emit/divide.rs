//! DIV and IDIV. What raises #DE leaves through [`Emit::refuse_unless_zero`], and so does a 64-bit
//! division whose dividend does not fit in 64 bits. No flag changes.

use notvm_x86::{Insn, Op, Operand};

use super::Emit;
use crate::arm64::asm::*;
use crate::arm64::regs::*;

impl Emit {
    pub(super) fn divide(&mut self, insn: &Insn) -> Result {
        let (signed, bytes) = (insn.op == Op::Idiv, insn.opsize);
        let bits = 8 * u32::from(bytes);
        let (rax, rdx) = (GUEST[0], GUEST[2]);
        // The divisor in T2, extended to 64 bits, and the dividend in T1.
        let (dividend, divisor) = (T1, T2);
        let v = self.value(insn.operands[0], bytes, T1)?;
        if signed {
            self.sign_extend(divisor, v, bytes)?;
        } else {
            self.zero_extend(divisor, v, bytes)?;
        }
        match bytes {
            1 => {
                let how = if signed { Field::Sbfx } else { Field::Ubfx };
                self.asm.field(how, Size::X, dividend, rax, 0, 16)?;
            }
            2 => {
                self.asm.field(Field::Ubfx, Size::X, dividend, rax, 0, 16)?;
                self.asm.field(Field::Bfi, Size::X, dividend, rdx, 16, 16)?;
                if signed {
                    self.asm.field(Field::Sbfx, Size::X, dividend, dividend, 0, 32)?;
                }
            }
            4 => {
                self.asm.mov(Size::W, dividend, rax);
                self.asm.field(Field::Bfi, Size::X, dividend, rdx, 32, 32)?;
            }
            _ => {
                // RDX must only extend RAX.
                if signed {
                    self.asm.logic(Logic::Eor, Size::X, T3, rdx, rax, Shift::Asr, 63)?;
                    self.refuse_unless_zero(T3)?;
                } else {
                    self.refuse_unless_zero(rdx)?;
                }
                self.asm.mov(Size::X, dividend, rax);
            }
        }
        // A divisor of zero: only zero has 64 leading zeros.
        self.asm.dp1(Dp1::Clz, Size::X, T3, divisor)?;
        self.asm.shift_imm(ShiftImm::Lsr, Size::X, T3, T3, 6)?;
        self.refuse_unless_zero(T3)?;
        if signed && bytes == 8 {
            // The least number by -1, whose quotient is one too many.
            self.asm.eor_imm(Size::X, T4, rax, 1 << 63)?;
            self.asm.logic(Logic::Orn, Size::X, T4, T4, divisor, Shift::Lsl, 0)?;
            self.asm.dp1(Dp1::Clz, Size::X, T4, T4)?;
            self.asm.shift_imm(ShiftImm::Lsr, Size::X, T4, T4, 6)?;
            self.refuse_unless_zero(T4)?;
        }
        let (quotient, remainder) = (T3, T4);
        self.asm.dp2(if signed { Dp2::Sdiv } else { Dp2::Udiv }, Size::X, quotient, dividend, divisor);
        if bytes < 8 {
            if signed {
                self.asm.field(Field::Sbfx, Size::X, T4, quotient, 0, bits)?;
                self.asm.logic(Logic::Eor, Size::X, T4, T4, quotient, Shift::Lsl, 0)?;
            } else {
                self.asm.shift_imm(ShiftImm::Lsr, Size::X, T4, quotient, bits)?;
            }
            self.refuse_unless_zero(T4)?;
        }
        self.asm.msub(Size::X, remainder, quotient, divisor, dividend);
        if bytes == 1 {
            self.asm.field(Field::Bfi, Size::X, quotient, remainder, 8, 8)?;
            return self.write_register(Operand::Reg { n: 0, size: 2 }, 2, quotient);
        }
        self.write_register(Operand::Reg { n: 0, size: bytes }, bytes, quotient)?;
        self.write_register(Operand::Reg { n: 2, size: bytes }, bytes, remainder)
    }
}
