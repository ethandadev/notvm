//! The x86 front end: which instructions are translated and what each does to the flags.

use notvm_x86::decode::sse::V;
use notvm_x86::{Insn, Op, Operand};

use crate::ir::{Effect, Flags};
use crate::Options;

/// The flags condition `cc`, the low four bits of a Jcc's opcode, looks at.
pub fn condition_reads(cc: u8) -> Flags {
    match cc >> 1 {
        0 => Flags::OF,
        1 => Flags::CF,
        2 => Flags::ZF,
        3 => Flags::CF | Flags::ZF,
        4 => Flags::SF,
        5 => Flags::PF,
        6 => Flags::SF | Flags::OF,
        _ => Flags::ZF | Flags::SF | Flags::OF,
    }
}

/// A shift or rotate count that is known, masked as the processor masks it.
pub fn static_count(insn: &Insn, operand: usize) -> Option<u32> {
    match insn.operands[operand] {
        Operand::Imm(n) => Some(n as u32 & if insn.opsize == 8 { 63 } else { 31 }),
        _ => None,
    }
}

/// What a shift or rotate of this kind writes when its count is not zero.
pub fn shift_writes(op: Op) -> Flags {
    match op {
        Op::Rol | Op::Ror | Op::Rcl | Op::Rcr => Flags::CF | Flags::OF,
        _ => Flags::ALL,
    }
}

fn plain_operand(o: Operand) -> bool {
    matches!(
        o,
        Operand::None
            | Operand::Reg { .. }
            | Operand::High(_)
            | Operand::Mem { .. }
            | Operand::Imm(_)
            | Operand::Rel(_)
    )
}

/// Whether the instruction reads its first operand from memory to write it back.
pub fn modifies_memory(insn: &Insn) -> bool {
    use Op::*;
    let changes = matches!(
        insn.op,
        Add | Or
            | Adc
            | Sbb
            | And
            | Sub
            | Xor
            | Not
            | Neg
            | Inc
            | Dec
            | Shl
            | Shr
            | Sar
            | Rol
            | Ror
            | Rcl
            | Rcr
            | Shld
            | Shrd
            | Bts
            | Btr
            | Btc
            | Xchg
            | Xadd
            | Cmpxchg
    );
    changes && matches!(insn.operands[0], Operand::Mem { .. })
}

/// `None` for what is left to the interpreter.
pub fn effect(insn: &Insn, _options: &Options) -> Option<Effect> {
    use Op::*;
    let memory = insn.operands.iter().any(|o| matches!(o, Operand::Mem { .. }));
    let all = Flags::ALL;
    let none = Flags::NONE;
    let (reads, writes) = match insn.op {
        Nop | Pause | Hint => return Some(Effect::default()),
        Simd => {
            return matches!(insn.vector?.op, V::Lfence | V::Mfence | V::Sfence).then(Effect::default);
        }
        _ if !insn.operands.iter().all(|&o| plain_operand(o)) => return None,
        Mov | Movnti | Movzx | Movsx | Movsxd | Lea | Xchg | Bswap | Not | Cbw | Cwd | Push | Pop | Leave => {
            (none, none)
        }
        Add | Or | And | Sub | Xor | Cmp | Test | Neg | Popcnt | Xadd | Cmpxchg => (none, all),
        Adc | Sbb => (Flags::CF, all),
        Inc | Dec => (none, all - Flags::CF),
        Shl | Shr | Sar | Rol | Ror | Rcl | Rcr | Shld | Shrd => {
            let changed = shift_writes(insn.op);
            let carry = if matches!(insn.op, Rcl | Rcr) { Flags::CF } else { none };
            let count = if matches!(insn.op, Shld | Shrd) { 2 } else { 1 };
            match static_count(insn, count) {
                Some(0) => (none, none),
                Some(_) => (carry, changed),
                // A count of zero keeps what was there: the old flags are read.
                None => (carry | changed, none),
            }
        }
        Mul | Imul => (none, Flags::CF | Flags::OF),
        Bt | Bts | Btr | Btc | Clc | Stc => (none, Flags::CF),
        Cmc => (Flags::CF, Flags::CF),
        Bsf | Bsr | Tzcnt | Lzcnt => (none, Flags::ZF),
        Cmovcc | Setcc => (condition_reads(insn.cc), none),
        Lahf => (all - Flags::OF, none),
        Sahf => (none, all - Flags::OF),
        Cld | Std => (none, none),
        Jcc | Jmp | Call | Ret => {
            let reads = if insn.op == Jcc { condition_reads(insn.cc) } else { none };
            // Near branches only, and 64 bits wide.
            if insn.opsize == 2 {
                return None;
            }
            // A target from a register or memory may not be canonical.
            let far = !matches!(insn.operands[0], Operand::Rel(_));
            let faults = memory || far || matches!(insn.op, Call | Ret);
            return Some(Effect { reads, writes: none, faults, ends: true });
        }
        _ => return None,
    };
    let faults = memory && insn.op != Lea || matches!(insn.op, Push | Pop | Leave);
    Some(Effect { reads, writes, faults, ends: false })
}
