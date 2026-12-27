//! Which method writes which instruction.

use notvm_x86::{Insn, Op, Operand};

use super::Emit;
use crate::arm64::asm::*;

impl Emit {
    /// The code of one instruction that [`effect`](crate::x86::effect) knows.
    pub(super) fn instruction(&mut self, insn: &Insn) -> Result {
        use Op::*;
        self.adsize = insn.adsize;
        self.modifies = crate::x86::modifies_memory(insn);
        self.make_way(insn)?;
        match insn.op {
            Nop | Pause | Hint => Ok(()),
            Simd => self.simd(insn),
            Mov | Movnti => self.mov(insn),
            Movzx => self.extend(insn, false),
            Movsx | Movsxd => self.extend(insn, true),
            Lea => self.lea(insn),
            Xchg => self.exchange(insn),
            Bswap => self.byte_swap(insn),
            Cmovcc => self.conditional_move(insn),
            Setcc => self.set_on(insn),
            Cbw => self.widen_accumulator(insn),
            Cwd => self.sign_into_rdx(insn),
            Lahf => self.lahf(),
            Sahf => self.sahf(),
            Clc | Stc | Cmc => self.carry_flag(insn),
            Cld | Std => self.direction_flag(insn),
            Push => self.push(insn),
            Pop => self.pop(insn),
            Leave => self.leave(insn),
            Add | Or | Adc | Sbb | And | Sub | Xor | Cmp | Test => self.binary(insn),
            Inc | Dec | Neg | Not => self.unary(insn),
            Xadd => self.exchange_add(insn),
            Cmpxchg => self.compare_exchange(insn),
            Shl | Shr | Sar | Rol | Ror | Rcl | Rcr => self.shift(insn),
            Shld | Shrd => self.double_shift(insn),
            Div | Idiv => self.divide(insn),
            Movs | Cmps | Stos | Lods | Scas => self.string(insn),
            Pushf => self.push_flags(insn),
            Xlat => self.translate_byte(insn),
            Enter => self.enter(insn),
            Cmpxchg8b => self.compare_exchange_pair(insn),
            Loop | Loope | Loopne | Jcxz => self.count_down(insn),
            Mul => self.multiply(insn, false),
            Imul if insn.operands[1] == Operand::None => self.multiply(insn, true),
            Imul => self.multiply_into(insn),
            Bt | Bts | Btr | Btc => self.bit_test(insn),
            Bsf | Tzcnt => self.bit_scan(insn, false),
            Bsr | Lzcnt => self.bit_scan(insn, true),
            Popcnt => self.population(insn),
            Jcc => self.jcc(insn),
            Jmp => self.jmp(insn),
            Call => self.call(insn),
            Ret => self.ret(insn),
            _ => Err(Error::Form),
        }
    }
}
