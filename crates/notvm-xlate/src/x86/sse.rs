//! SSE as far as it is translated: the moves, packed integers, shuffles and the logic of the
//! floating-point forms. No floating-point arithmetic, and nothing on the MMX registers.

use notvm_x86::decode::sse::{Vector, V};
use notvm_x86::{Insn, Operand};

use crate::ir::{Effect, Flags};
use crate::Options;

/// Whether a 16-byte memory operand of `op` must be aligned, or the processor raises #GP.
pub fn must_be_aligned(op: V) -> bool {
    !matches!(op, V::Movu | V::Movdqu | V::Lddqu)
}

fn translated(op: V) -> bool {
    use V::*;
    matches!(
        op,
        Movu | Mova
            | Movnt
            | Movdqa
            | Movdqu
            | Movntdq
            | Movntdqa
            | Lddqu
            | Movd
            | Movq
            | Movs
            | Movl
            | Movh
            | Movhlps
            | Movlhps
            | Movsldup
            | Movshdup
            | Movddup
            | Movmsk
            | Pmovmskb
            | And
            | Andn
            | Or
            | Xor
            | Shuf
            | Unpckl
            | Unpckh
            | Pand
            | Pandn
            | Por
            | Pxor
            | Paddb
            | Paddw
            | Paddd
            | Paddq
            | Psubb
            | Psubw
            | Psubd
            | Psubq
            | Paddsb
            | Paddsw
            | Psubsb
            | Psubsw
            | Paddusb
            | Paddusw
            | Psubusb
            | Psubusw
            | Pcmpeqb
            | Pcmpeqw
            | Pcmpeqd
            | Pcmpeqq
            | Pcmpgtb
            | Pcmpgtw
            | Pcmpgtd
            | Pcmpgtq
            | Pavgb
            | Pavgw
            | Pminub
            | Pminuw
            | Pminud
            | Pmaxub
            | Pmaxuw
            | Pmaxud
            | Pminsb
            | Pminsw
            | Pminsd
            | Pmaxsb
            | Pmaxsw
            | Pmaxsd
            | Pmullw
            | Pmulld
            | Pmulhw
            | Pmulhuw
            | Pmulhrsw
            | Pmuludq
            | Pmuldq
            | Pmaddwd
            | Pmaddubsw
            | Psadbw
            | Psignb
            | Psignw
            | Psignd
            | Pabsb
            | Pabsw
            | Pabsd
            | Psrlw
            | Psrld
            | Psrlq
            | Psraw
            | Psrad
            | Psllw
            | Pslld
            | Psllq
            | Psrldq
            | Pslldq
            | Packsswb
            | Packuswb
            | Packssdw
            | Packusdw
            | Punpcklbw
            | Punpcklwd
            | Punpckldq
            | Punpcklqdq
            | Punpckhbw
            | Punpckhwd
            | Punpckhdq
            | Punpckhqdq
            | Phaddw
            | Phaddd
            | Phaddsw
            | Phsubw
            | Phsubd
            | Phsubsw
            | Pshufb
            | Palignr
            | Pblendw
            | Pshufd
            | Pshufhw
            | Pshuflw
            | Pmovsxbw
            | Pmovsxbd
            | Pmovsxbq
            | Pmovsxwd
            | Pmovsxwq
            | Pmovsxdq
            | Pmovzxbw
            | Pmovzxbd
            | Pmovzxbq
            | Pmovzxwd
            | Pmovzxwq
            | Pmovzxdq
            | Ptest
            | Pinsrb
            | Pinsrw
            | Pinsrd
            | Pinsrq
            | Pextrb
            | Pextrw
            | Pextrd
            | Pextrq
            | Extractps
    )
}

/// The effect of an `Op::Simd`; `None` for what is left to the interpreter.
pub fn effect(insn: &Insn, vector: Vector, options: &Options) -> Option<Effect> {
    use V::*;
    if matches!(vector.op, Lfence | Mfence | Sfence | Prefetchnta | Prefetcht0 | Prefetcht1 | Prefetcht2) {
        return Some(Effect::default());
    }
    if !options.sse || !translated(vector.op) || insn.operands.iter().any(|o| matches!(o, Operand::Mmx(_))) {
        return None;
    }
    // A memory operand may also be misaligned, and then the instruction is refused.
    let faults = insn.operands.iter().any(|o| matches!(o, Operand::Mem { .. }));
    let writes = if vector.op == Ptest { Flags::ALL } else { Flags::NONE };
    Some(Effect { reads: Flags::NONE, writes, faults, ends: false })
}
