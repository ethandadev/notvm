//! The fences, and SSE with XMM0 to XMM15 in v0 to v15. v16 holds a memory operand, and v17 on
//! are for values in hand. A register of the guest's is written only when nothing can fault any
//! more, so it is as before at every fault.

use notvm_x86::decode::sse::{Shape, V};
use notvm_x86::{Insn, MemRef, Operand};

use super::flags::saved_bit;
use super::{Emit, Error};
use crate::arm64::asm::*;
use crate::arm64::regs::*;
use crate::ir::{Flags, Place};
use crate::x86::sse::must_be_aligned;
use crate::Order;

/// The source that is in memory.
const SOURCE: VReg = V16;

fn xmm(operand: Operand) -> core::result::Result<VReg, Error> {
    match operand {
        Operand::Xmm(n) => VReg::new(n).ok_or(Error::Form),
        _ => Err(Error::Form),
    }
}

/// The lane of `bytes`.
fn lane_of(bytes: u8) -> Lane {
    match bytes {
        1 => Lane::B,
        2 => Lane::H,
        4 => Lane::S,
        _ => Lane::D,
    }
}

/// The whole register cut into the elements `op` works on.
fn elements(op: V) -> Arr {
    use V::*;
    match op {
        Paddb | Psubb | Paddsb | Psubsb | Paddusb | Psubusb | Pcmpeqb | Pcmpgtb | Pavgb | Pminub | Pmaxub | Pminsb
        | Pmaxsb | Psignb | Pabsb | Punpcklbw | Punpckhbw => Arr::B16,
        Paddd | Psubd | Pcmpeqd | Pcmpgtd | Pminsd | Pmaxsd | Pminud | Pmaxud | Pmulld | Psignd | Pabsd | Psrld
        | Psrad | Pslld | Punpckldq | Punpckhdq | Phaddd | Phsubd => Arr::S4,
        Paddq | Psubq | Pcmpeqq | Pcmpgtq | Psrlq | Psllq | Punpcklqdq | Punpckhqdq => Arr::D2,
        _ => Arr::H8,
    }
}

/// How `op` puts two registers together, element by element.
fn lanewise(op: V) -> Option<VecOp> {
    use V::*;
    Some(match op {
        Paddb | Paddw | Paddd | Paddq => VecOp::Add,
        Psubb | Psubw | Psubd | Psubq => VecOp::Sub,
        Paddsb | Paddsw => VecOp::Sqadd,
        Psubsb | Psubsw => VecOp::Sqsub,
        Paddusb | Paddusw => VecOp::Uqadd,
        Psubusb | Psubusw => VecOp::Uqsub,
        Pcmpeqb | Pcmpeqw | Pcmpeqd | Pcmpeqq => VecOp::Cmeq,
        Pcmpgtb | Pcmpgtw | Pcmpgtd | Pcmpgtq => VecOp::Cmgt,
        Pavgb | Pavgw => VecOp::Urhadd,
        Pminub | Pminuw | Pminud => VecOp::Umin,
        Pmaxub | Pmaxuw | Pmaxud => VecOp::Umax,
        Pminsb | Pminsw | Pminsd => VecOp::Smin,
        Pmaxsb | Pmaxsw | Pmaxsd => VecOp::Smax,
        Pmullw | Pmulld => VecOp::Mul,
        Phaddw | Phaddd => VecOp::Addp,
        _ => return None,
    })
}

impl Emit {
    /// MFENCE, and what orders a locked instruction against everything else.
    pub(super) fn full_barrier(&mut self) {
        self.asm.dmb(Barrier::Ish);
    }

    pub(super) fn simd(&mut self, insn: &Insn) -> Result {
        let v = insn.vector.ok_or(Error::Form)?;
        match v.op {
            V::Mfence => self.full_barrier(),
            V::Lfence => self.asm.dmb(Barrier::Ishld),
            V::Sfence => self.asm.dmb(Barrier::Ishst),
            V::Prefetchnta | V::Prefetcht0 | V::Prefetcht1 | V::Prefetcht2 => {}
            op => {
                self.check_alignment(insn, op)?;
                if !self.vector_move(insn, op, v.shape)? && !self.vector_shift(insn, op)? {
                    self.packed(insn, op, v.shape)?;
                }
            }
        }
        Ok(())
    }

    /// Refuse a 16-byte operand off its boundary, where the processor raises #GP.
    fn check_alignment(&mut self, insn: &Insn, op: V) -> Result {
        for operand in insn.operands {
            if let Operand::Mem { at, size: 16 } = operand {
                if must_be_aligned(op) {
                    self.linear(&at, self.adsize, None)?;
                    self.asm.and_imm(Size::X, T1, ADDR, 15)?;
                    self.refuse_unless_zero(T1)?;
                }
            }
        }
        Ok(())
    }

    /// Zero `d` but for the element of `bytes` from a general register.
    fn zeroed_with(&mut self, d: VReg, from: Reg, bytes: u8) -> Result {
        self.asm.movi(true, d, 0)?;
        self.asm.ins_from(lane_of(bytes), d, 0, from)
    }

    /// Memory into the low end of `d`, the rest cleared. There is no ordered load of a vector, so
    /// with [`Order::Acquire`] it goes through general registers.
    fn vector_load(&mut self, d: VReg, at: &MemRef, bytes: u8) -> Result {
        match (self.order, bytes) {
            (Order::Tso, 4 | 8 | 16) => self.load_vector(d, at, bytes),
            (Order::Acquire, 16) => {
                self.linear(at, self.adsize, None)?;
                self.load_at(T1, Addr::off(ADDR, 0), 8)?;
                // The 8 goes on the linear address: a 32-bit one is not cut again after it.
                self.linear(at, self.adsize, None)?;
                self.asm.add_imm(Size::X, ADDR, ADDR, 8)?;
                self.load_at(T2, Addr::off(ADDR, 0), 8)?;
                self.zeroed_with(d, T1, 8)?;
                self.asm.ins_from(Lane::D, d, 1, T2)
            }
            _ => {
                self.load(T1, at, bytes)?;
                self.zeroed_with(d, T1, bytes)
            }
        }
    }

    /// The low `bytes` of `from` to memory. With [`Order::Acquire`] 16 bytes would be two stores,
    /// which can stop half way: not translated.
    fn vector_store(&mut self, from: VReg, at: &MemRef, bytes: u8) -> Result {
        match (self.order, bytes) {
            (Order::Tso, 4 | 8 | 16) => self.store_vector(from, at, bytes),
            (_, 16) => Err(Error::Form),
            _ => {
                self.asm.umov(lane_of(bytes), T1, from, 0)?;
                self.store(T1, at, bytes)
            }
        }
    }

    /// An XMM or memory source, as a register that may be read.
    fn vector_source(&mut self, operand: Operand) -> core::result::Result<VReg, Error> {
        match operand {
            Operand::Mem { at, size } => {
                self.vector_load(SOURCE, &at, size)?;
                Ok(SOURCE)
            }
            operand => xmm(operand),
        }
    }

    /// Whether `op` was a move.
    fn vector_move(&mut self, insn: &Insn, op: V, shape: Shape) -> core::result::Result<bool, Error> {
        use V::*;
        let [to, from, _] = insn.operands;
        // How much of a register these move.
        let part = match (op, shape) {
            (Movd, _) | (Movs, Shape::Ss) => 4,
            (Movq | Movs, _) => 8,
            _ => 16,
        };
        match op {
            Movu | Mova | Movnt | Movdqa | Movdqu | Movntdq | Movntdqa | Lddqu | Movd | Movq | Movs => match to {
                Operand::Mem { at, size } => self.vector_store(xmm(from)?, &at, size)?,
                Operand::Reg { n, .. } => self.asm.umov(lane_of(part), GUEST[usize::from(n)], xmm(from)?, 0)?,
                _ => {
                    let d = xmm(to)?;
                    match from {
                        Operand::Reg { n, .. } => self.zeroed_with(d, GUEST[usize::from(n)], part)?,
                        // Loaded aside first, so that a fault leaves the register as it was.
                        Operand::Mem { .. } => {
                            let s = self.vector_source(from)?;
                            self.asm.vec_mov(Arr::B16, d, s)?;
                        }
                        // Between registers MOVSS and MOVSD keep the rest.
                        _ if op == Movs => self.asm.ins(lane_of(part), d, 0, xmm(from)?, 0)?,
                        _ if part == 16 => self.asm.vec_mov(Arr::B16, d, xmm(from)?)?,
                        _ => self.asm.vec_mov(Arr::B8, d, xmm(from)?)?,
                    }
                }
            },
            Movl | Movh => {
                let lane = u32::from(op == Movh);
                match to {
                    Operand::Mem { at, size } => {
                        let mut s = xmm(from)?;
                        if op == Movh {
                            self.asm.dup_scalar(Lane::D, V17, s, 1)?;
                            s = V17;
                        }
                        self.vector_store(s, &at, size)?;
                    }
                    _ => {
                        let s = self.vector_source(from)?;
                        self.asm.ins(Lane::D, xmm(to)?, lane, s, 0)?;
                    }
                }
            }
            Movhlps => self.asm.ins(Lane::D, xmm(to)?, 0, xmm(from)?, 1)?,
            Movlhps => self.asm.ins(Lane::D, xmm(to)?, 1, xmm(from)?, 0)?,
            Movsldup | Movshdup => {
                let s = self.vector_source(from)?;
                let how = if op == Movsldup { VecPermute::Trn1 } else { VecPermute::Trn2 };
                self.asm.permute(how, Arr::S4, xmm(to)?, s, s)?;
            }
            Movddup => {
                let s = self.vector_source(from)?;
                self.asm.dup(Arr::D2, xmm(to)?, s, 0)?;
            }
            Movmsk | Pmovmskb => {
                let Operand::Reg { n, .. } = to else { return Err(Error::Form) };
                self.sign_bits(GUEST[usize::from(n)], xmm(from)?, op, shape)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// PMOVMSKB, MOVMSKPS and MOVMSKPD: the top bit of each element, side by side in `d`.
    fn sign_bits(&mut self, d: Reg, s: VReg, op: V, shape: Shape) -> Result {
        match (op, shape) {
            (V::Pmovmskb, _) => {
                // Each step puts neighbours' bits next to each other, up to eight in the low
                // byte of each half.
                self.asm.vec_shift(VecShift::Ushr, Arr::B16, V17, s, 7)?;
                self.asm.vec_shift(VecShift::Usra, Arr::H8, V17, V17, 7)?;
                self.asm.vec_shift(VecShift::Usra, Arr::S4, V17, V17, 14)?;
                self.asm.vec_shift(VecShift::Usra, Arr::D2, V17, V17, 28)?;
                self.asm.umov(Lane::B, T1, V17, 0)?;
                self.asm.umov(Lane::B, T2, V17, 8)?;
                self.asm.logic(Logic::Orr, Size::W, d, T1, T2, Shift::Lsl, 8)
            }
            (_, Shape::Ps) => {
                self.asm.vec_shift(VecShift::Ushr, Arr::S4, V17, s, 31)?;
                self.asm.vec_shift(VecShift::Usra, Arr::D2, V17, V17, 31)?;
                self.asm.umov(Lane::D, T1, V17, 0)?;
                self.asm.umov(Lane::D, T2, V17, 1)?;
                self.asm.and_imm(Size::X, T1, T1, 3)?;
                self.asm.field(Field::Bfi, Size::X, T1, T2, 2, 2)?;
                self.asm.mov(Size::W, d, T1);
                Ok(())
            }
            _ => {
                self.asm.vec_shift(VecShift::Ushr, Arr::D2, V17, s, 63)?;
                self.asm.umov(Lane::D, T1, V17, 0)?;
                self.asm.umov(Lane::D, T2, V17, 1)?;
                self.asm.logic(Logic::Orr, Size::W, d, T1, T2, Shift::Lsl, 1)
            }
        }
    }

    /// Whether `op` was a shift.
    fn vector_shift(&mut self, insn: &Insn, op: V) -> core::result::Result<bool, Error> {
        use V::*;
        if !matches!(op, Psrlw | Psrld | Psrlq | Psraw | Psrad | Psllw | Pslld | Psllq | Psrldq | Pslldq) {
            return Ok(false);
        }
        let [to, count, _] = insn.operands;
        let d = xmm(to)?;
        if matches!(op, Psrldq | Pslldq) {
            let Operand::Imm(n) = count else { return Err(Error::Form) };
            let n = (n as u8).min(16) as u32;
            match n {
                0 => {}
                16 => self.asm.movi(true, d, 0)?,
                _ => {
                    self.asm.movi(true, V17, 0)?;
                    if op == Psrldq {
                        self.asm.ext(Arr::B16, d, d, V17, n)?;
                    } else {
                        self.asm.ext(Arr::B16, d, V17, d, 16 - n)?;
                    }
                }
            }
            return Ok(true);
        }
        let arr = elements(op);
        let bits = match arr.lane() {
            Lane::H => 16,
            Lane::S => 32,
            _ => 64,
        };
        let arithmetic = matches!(op, Psraw | Psrad);
        let left = matches!(op, Psllw | Pslld | Psllq);
        // An arithmetic shift by more leaves what one by all but the sign does.
        let limit = if arithmetic { bits - 1 } else { bits };
        match count {
            Operand::Imm(n) => {
                let n = u32::from(n as u8);
                if n == 0 {
                } else if n >= bits && !arithmetic {
                    self.asm.movi(true, d, 0)?;
                } else {
                    let how = match (left, arithmetic) {
                        (true, _) => VecShift::Shl,
                        (_, true) => VecShift::Sshr,
                        _ => VecShift::Ushr,
                    };
                    self.asm.vec_shift(how, arr, d, d, n.min(limit))?;
                }
            }
            count => {
                // All of the low 64 bits count.
                let s = self.vector_source(count)?;
                self.asm.umov(Lane::D, T1, s, 0)?;
                self.free_nzcv(self.after)?;
                self.asm.subs_imm(Size::X, ZR, T1, limit)?;
                self.asm.mov_imm(Size::X, T2, limit.into())?;
                self.asm.select(Select::Csel, Size::X, T1, T1, T2, Cond::Lo);
                if !left {
                    self.asm.add_sub(AddSub::Sub, Size::X, T1, ZR, T1, Shift::Lsl, 0)?;
                }
                self.asm.dup_from(arr, V17, T1)?;
                let how = if arithmetic { VecOp::Sshl } else { VecOp::Ushl };
                self.asm.vec(how, arr, d, d, V17)?;
            }
        }
        Ok(true)
    }

    /// PTEST: ZF for no bit in both, CF for none in the source that is not in the destination.
    fn test_vectors(&mut self, a: VReg, b: VReg) -> Result {
        self.asm.vec_logic(VecLogic::And, Arr::B16, V17, a, b)?;
        self.asm.vec_logic(VecLogic::Bic, Arr::B16, V18, b, a)?;
        for (v, r) in [(V17, T1), (V18, T2)] {
            self.asm.across(VecAcross::Umaxv, Arr::B16, v, v)?;
            self.asm.umov(Lane::B, r, v, 0)?;
        }
        self.free_nzcv_for_writes()?;
        let writes = self.effect.writes;
        self.set_place(writes, Place::Saved);
        self.open()?;
        for flag in [Flags::PF, Flags::AF, Flags::SF, Flags::OF] {
            self.asm.field(Field::Bfi, Size::X, SAVED, ZR, saved_bit(flag), 1)?;
        }
        for (r, flag) in [(T1, Flags::ZF), (T2, Flags::CF)] {
            self.asm.subs_imm(Size::W, ZR, r, 0)?;
            self.asm.cset(Size::W, T3, Cond::Eq)?;
            self.asm.field(Field::Bfi, Size::X, SAVED, T3, saved_bit(flag), 1)?;
        }
        Ok(())
    }

    /// Everything else: one or two registers or memory into an XMM register, or one element out.
    fn packed(&mut self, insn: &Insn, op: V, shape: Shape) -> Result {
        use V::*;
        let [to, from, third] = insn.operands;
        let immediate = match third {
            Operand::Imm(n) => n as u32 & 0xff,
            _ => 0,
        };
        match op {
            Pextrb | Pextrw | Pextrd | Pextrq | Extractps => {
                let bytes = match op {
                    Pextrb => 1,
                    Pextrw => 2,
                    Pextrq => 8,
                    _ => 4,
                };
                let (s, index) = (xmm(from)?, immediate % (16 / u32::from(bytes)));
                return match to {
                    Operand::Reg { n, .. } => self.asm.umov(lane_of(bytes), GUEST[usize::from(n)], s, index),
                    Operand::Mem { at, .. } => {
                        self.asm.umov(lane_of(bytes), T1, s, index)?;
                        self.store(T1, &at, bytes)
                    }
                    _ => Err(Error::Form),
                };
            }
            Pinsrb | Pinsrw | Pinsrd | Pinsrq => {
                let bytes = match op {
                    Pinsrb => 1,
                    Pinsrw => 2,
                    Pinsrd => 4,
                    _ => 8,
                };
                let r = match from {
                    Operand::Reg { n, .. } => GUEST[usize::from(n)],
                    Operand::Mem { at, .. } => {
                        self.load(T1, &at, bytes)?;
                        T1
                    }
                    _ => return Err(Error::Form),
                };
                return self.asm.ins_from(lane_of(bytes), xmm(to)?, immediate % (16 / u32::from(bytes)), r);
            }
            _ => {}
        }
        let d = xmm(to)?;
        let s = self.vector_source(from)?;
        let arr = elements(op);
        match op {
            Pand | And => self.asm.vec_logic(VecLogic::And, Arr::B16, d, d, s),
            Por | Or => self.asm.vec_logic(VecLogic::Orr, Arr::B16, d, d, s),
            Pxor | Xor => self.asm.vec_logic(VecLogic::Eor, Arr::B16, d, d, s),
            Pandn | Andn => self.asm.vec_logic(VecLogic::Bic, Arr::B16, d, s, d),
            Ptest => self.test_vectors(d, s),
            Pabsb | Pabsw | Pabsd => self.asm.vec_unary(VecUnary::Abs, arr, d, s),
            Psignb | Psignw | Psignd => {
                // -1, 0 or 1 by the source's sign, to multiply with.
                self.asm.vec_unary(VecUnary::Cmltz, arr, V17, s)?;
                self.asm.vec_unary(VecUnary::Cmgtz, arr, V18, s)?;
                self.asm.vec(VecOp::Sub, arr, V17, V17, V18)?;
                self.asm.vec(VecOp::Mul, arr, d, d, V17)
            }
            Pmulhw | Pmulhuw | Pmulhrsw => {
                let how = if op == Pmulhuw { VecWiden::Umull } else { VecWiden::Smull };
                self.asm.vec_widen(how, Arr::H4, V17, d, s)?;
                self.asm.vec_widen(how, Arr::H8, V18, d, s)?;
                if op == Pmulhrsw {
                    self.asm.shift_narrow(ShiftNarrow::Rshrn, Arr::H4, V19, V17, 15)?;
                    self.asm.shift_narrow(ShiftNarrow::Rshrn, Arr::H8, V19, V18, 15)?;
                    self.asm.vec_mov(Arr::B16, d, V19)
                } else {
                    self.asm.permute(VecPermute::Uzp2, Arr::H8, d, V17, V18)
                }
            }
            Pmuludq | Pmuldq => {
                let how = if op == Pmuldq { VecWiden::Smull } else { VecWiden::Umull };
                self.asm.vec_narrow(VecNarrow::Xtn, Arr::S2, V17, d)?;
                self.asm.vec_narrow(VecNarrow::Xtn, Arr::S2, V18, s)?;
                self.asm.vec_widen(how, Arr::S2, d, V17, V18)
            }
            Pmaddwd => {
                self.asm.vec_widen(VecWiden::Smull, Arr::H4, V17, d, s)?;
                self.asm.vec_widen(VecWiden::Smull, Arr::H8, V18, d, s)?;
                self.asm.vec(VecOp::Addp, Arr::S4, d, V17, V18)
            }
            Pmaddubsw => {
                // The destination's bytes are unsigned, the source's signed.
                for (half, a, b) in [(Arr::B8, V17, V18), (Arr::B16, V19, V20)] {
                    self.asm.shift_long(ShiftLong::Ushll, half, a, d, 0)?;
                    self.asm.shift_long(ShiftLong::Sshll, half, b, s, 0)?;
                    self.asm.vec(VecOp::Mul, Arr::H8, a, a, b)?;
                }
                self.asm.permute(VecPermute::Uzp1, Arr::H8, V18, V17, V19)?;
                self.asm.permute(VecPermute::Uzp2, Arr::H8, V20, V17, V19)?;
                self.asm.vec(VecOp::Sqadd, Arr::H8, d, V18, V20)
            }
            Psadbw => {
                self.asm.vec(VecOp::Uabd, Arr::B16, V17, d, s)?;
                self.asm.vec_unary(VecUnary::Uaddlp, Arr::B16, V17, V17)?;
                self.asm.vec_unary(VecUnary::Uaddlp, Arr::H8, V17, V17)?;
                self.asm.vec_unary(VecUnary::Uaddlp, Arr::S4, d, V17)
            }
            Packsswb | Packuswb | Packssdw | Packusdw => {
                let how = if matches!(op, Packsswb | Packssdw) { VecNarrow::Sqxtn } else { VecNarrow::Sqxtun };
                let (low, high) =
                    if matches!(op, Packsswb | Packuswb) { (Arr::B8, Arr::B16) } else { (Arr::H4, Arr::H8) };
                self.asm.vec_narrow(how, low, V17, d)?;
                self.asm.vec_narrow(how, high, V17, s)?;
                self.asm.vec_mov(Arr::B16, d, V17)
            }
            Punpcklbw | Punpcklwd | Punpckldq | Punpcklqdq => self.asm.permute(VecPermute::Zip1, arr, d, d, s),
            Punpckhbw | Punpckhwd | Punpckhdq | Punpckhqdq => self.asm.permute(VecPermute::Zip2, arr, d, d, s),
            Unpckl | Unpckh => {
                let how = if op == Unpckl { VecPermute::Zip1 } else { VecPermute::Zip2 };
                let arr = if shape == Shape::Pd { Arr::D2 } else { Arr::S4 };
                self.asm.permute(how, arr, d, d, s)
            }
            Phsubw | Phsubd | Phaddsw | Phsubsw => {
                let how = match op {
                    Phaddsw => VecOp::Sqadd,
                    Phsubsw => VecOp::Sqsub,
                    _ => VecOp::Sub,
                };
                self.asm.permute(VecPermute::Uzp1, arr, V17, d, s)?;
                self.asm.permute(VecPermute::Uzp2, arr, V18, d, s)?;
                self.asm.vec(how, arr, d, V17, V18)
            }
            Pshufb => {
                // TBL gives zero past 15, as the top bit asks.
                self.asm.movi(true, V17, 0x8f8f_8f8f_8f8f_8f8f)?;
                self.asm.vec_logic(VecLogic::And, Arr::B16, V17, V17, s)?;
                self.asm.tbl(false, Arr::B16, d, d, 1, V17)
            }
            Palignr => {
                if immediate >= 32 {
                    return self.asm.movi(true, d, 0);
                }
                self.asm.movi(true, V17, 0)?;
                match immediate.checked_sub(16) {
                    None => self.asm.ext(Arr::B16, d, s, d, immediate),
                    Some(past) => self.asm.ext(Arr::B16, d, d, V17, past),
                }
            }
            Pblendw => {
                for i in (0..8).filter(|i| immediate >> i & 1 != 0) {
                    self.asm.ins(Lane::H, d, i, s, i)?;
                }
                Ok(())
            }
            Pshufd => {
                for i in 0..4 {
                    self.asm.ins(Lane::S, V17, i, s, immediate >> (2 * i) & 3)?;
                }
                self.asm.vec_mov(Arr::B16, d, V17)
            }
            Pshuflw | Pshufhw => {
                let base = if op == Pshufhw { 4 } else { 0 };
                self.asm.vec_mov(Arr::B16, V17, s)?;
                for i in 0..4 {
                    self.asm.ins(Lane::H, V17, base + i, s, base + (immediate >> (2 * i) & 3))?;
                }
                self.asm.vec_mov(Arr::B16, d, V17)
            }
            // Two elements of the destination below two of the source, or one and one.
            Shuf if shape == Shape::Pd => {
                self.asm.ins(Lane::D, V17, 0, d, immediate & 1)?;
                self.asm.ins(Lane::D, V17, 1, s, immediate >> 1 & 1)?;
                self.asm.vec_mov(Arr::B16, d, V17)
            }
            Shuf => {
                for i in 0..4 {
                    let from = if i < 2 { d } else { s };
                    self.asm.ins(Lane::S, V17, i, from, immediate >> (2 * i) & 3)?;
                }
                self.asm.vec_mov(Arr::B16, d, V17)
            }
            Pmovsxbw | Pmovsxbd | Pmovsxbq | Pmovsxwd | Pmovsxwq | Pmovsxdq | Pmovzxbw | Pmovzxbd | Pmovzxbq
            | Pmovzxwd | Pmovzxwq | Pmovzxdq => {
                let (from_bits, to_bits) = match op {
                    Pmovsxbw | Pmovzxbw => (8, 16),
                    Pmovsxbd | Pmovzxbd => (8, 32),
                    Pmovsxbq | Pmovzxbq => (8, 64),
                    Pmovsxwd | Pmovzxwd => (16, 32),
                    Pmovsxwq | Pmovzxwq => (16, 64),
                    _ => (32, 64),
                };
                let signed = matches!(op, Pmovsxbw | Pmovsxbd | Pmovsxbq | Pmovsxwd | Pmovsxwq | Pmovsxdq);
                let how = if signed { ShiftLong::Sshll } else { ShiftLong::Ushll };
                let (mut at, mut bits) = (s, from_bits);
                while bits < to_bits {
                    let half = match bits {
                        8 => Arr::B8,
                        16 => Arr::H4,
                        _ => Arr::S2,
                    };
                    self.asm.shift_long(how, half, d, at, 0)?;
                    (at, bits) = (d, bits * 2);
                }
                Ok(())
            }
            _ => self.asm.vec(lanewise(op).ok_or(Error::Form)?, arr, d, d, s),
        }
    }
}
