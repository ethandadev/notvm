//! Arithmetic and logic, with their flags; XADD and CMPXCHG.

use notvm_x86::{Insn, MemRef, Op, Operand};

use super::flags::NZCV_FLAGS;
use super::{mask, size, width, Emit};
use crate::arm64::asm::*;
use crate::arm64::regs::*;
use crate::ir::{Flags, Kind, Place, Recipe, Source};

/// The second operand.
#[derive(Clone, Copy)]
pub(super) enum Rhs {
    Reg(Reg),
    Imm(u64),
}

/// What [`Emit::flagged`] is to do with the result.
#[derive(Clone, Copy)]
enum To {
    /// Nothing: it is of no interest, or already where it goes.
    Nowhere,
    /// Put it in some register, for the caller to write.
    Any,
    /// The low end of this guest's register is to have it. The caller writes a byte or a word.
    Guest(u8),
}

fn is_logic(op: Op) -> bool {
    matches!(op, Op::And | Op::Test | Op::Or | Op::Xor)
}

fn logic_of(op: Op) -> Logic {
    match op {
        Op::Or => Logic::Orr,
        Op::Xor => Logic::Eor,
        _ => Logic::And,
    }
}

impl Emit {
    fn rhs(&mut self, operand: Operand, bytes: u8, tmp: Reg) -> core::result::Result<Rhs, Error> {
        Ok(match operand {
            Operand::Imm(v) => Rhs::Imm(v & mask(bytes)),
            _ => Rhs::Reg(self.value(operand, bytes, tmp)?),
        })
    }

    /// The right side in a register.
    fn in_register(&mut self, b: Rhs, bytes: u8, tmp: Reg) -> core::result::Result<Reg, Error> {
        match b {
            Rhs::Reg(r) => Ok(r),
            Rhs::Imm(v) => {
                self.asm.mov_imm(size(bytes), tmp, v)?;
                Ok(tmp)
            }
        }
    }

    /// `d = a op b` in the low `bytes` of `d`, with no flag made. ADC and SBB take CF.
    fn plain(&mut self, op: Op, bytes: u8, d: Reg, a: Option<Reg>, b: Rhs) -> Result {
        let s = size(bytes);
        match (op, a, b) {
            (Op::Add, Some(a), Rhs::Imm(v)) if v <= 0xfff => self.asm.add_imm(s, d, a, v as u32),
            (Op::Sub, Some(a), Rhs::Imm(v)) if v <= 0xfff => self.asm.sub_imm(s, d, a, v as u32),
            (Op::And | Op::Or | Op::Xor, Some(a), Rhs::Imm(v)) if bitmask(s, v).is_some() => match op {
                Op::And => self.asm.and_imm(s, d, a, v),
                Op::Or => self.asm.orr_imm(s, d, a, v),
                _ => self.asm.eor_imm(s, d, a, v),
            },
            _ => {
                let b = self.in_register(b, bytes, T4)?;
                match op {
                    Op::Add | Op::Sub | Op::Cmp => {
                        let how = if op == Op::Add { AddSub::Add } else { AddSub::Sub };
                        match a {
                            Some(a) => self.asm.add_sub(how, s, d, a, b, Shift::Lsl, 0),
                            None => self.asm.add_sub(how, s, d, ZR, b, Shift::Lsl, 0),
                        }
                    }
                    Op::Adc | Op::Sbb => {
                        let sbb = op == Op::Sbb;
                        self.carry_to_c(sbb)?;
                        let a = a.ok_or(Error::Form)?;
                        self.asm.carry(if sbb { Carry::Sbc } else { Carry::Adc }, s, d, a, b);
                        Ok(())
                    }
                    _ => self.asm.logic(logic_of(op), s, d, a.ok_or(Error::Form)?, b, Shift::Lsl, 0),
                }
            }
        }
    }

    /// The same, remembering how the instruction's flags can be worked out, and making those in NZCV that a
    /// later instruction takes from there, and `now`. `a` is `None` for zero. Returns the register with the
    /// result, unless that goes nowhere, and how far up it is: a byte or word sum whose flags are made is made
    /// at the top of a W register, so that NZCV come out right. A 32 or 64-bit result for a guest's register is
    /// made in it.
    fn flagged(
        &mut self,
        op: Op,
        bytes: u8,
        a: Option<Reg>,
        b: Rhs,
        to: To,
        now: Flags,
    ) -> core::result::Result<(Reg, u32), Error> {
        let writes = self.effect.writes;
        let direct = match to {
            To::Guest(n) if bytes >= 4 => Some(GUEST[usize::from(n)]),
            _ => None,
        };
        let out = direct.unwrap_or(T3);
        if self.wanted() | now == Flags::NONE {
            if !matches!(to, To::Nowhere) {
                self.plain(op, bytes, out, a, b)?;
            }
            self.set_place(writes, Place::Saved);
            return Ok((out, 0));
        }
        if matches!(op, Op::Adc | Op::Sbb) {
            return self.flagged_with_carry(op, bytes, a.ok_or(Error::Form)?, b, out);
        }
        let soon = self.wanted_soon() | now;
        if is_logic(op) {
            if let (Op::And | Op::Test, To::Nowhere, Some(a)) = (op, to, a) {
                let x = self.source(a)?;
                let y = self.rhs_source(b, bytes)?;
                if soon != Flags::NONE {
                    self.free_nzcv_for_writes()?;
                    if bytes >= 4 {
                        self.tested(bytes, ZR, a, b)?;
                    } else {
                        self.plain(Op::And, bytes, T3, Some(a), b)?;
                        self.test_result(T3, bytes)?;
                    }
                }
                self.set_place(writes, Place::From(Recipe { kind: Kind::And, bytes, x, y }));
                if soon != Flags::NONE {
                    self.cache(writes & NZCV_FLAGS, false);
                }
                return Ok((T3, 0));
            }
            if let (Op::And, Some(d), Some(a), true) = (op, direct, a, soon != Flags::NONE) {
                self.free_nzcv_for_writes()?;
                self.tested(bytes, d, a, b)?;
                let To::Guest(n) = to else { return Err(Error::Form) };
                let recipe = Recipe { kind: Kind::And, bytes, x: Source::Guest(n), y: Source::Number(-1) };
                self.set_place(writes, Place::From(recipe));
                self.cache(writes & NZCV_FLAGS, false);
                return Ok((d, 0));
            }
            self.plain(op, bytes, out, a, b)?;
            if let (To::Guest(n), true) = (to, bytes < 4) {
                // The register has it only when the caller has written it.
                self.logic_flags_of(out, Source::Guest(n), bytes)?;
            } else {
                self.logic_flags(out, bytes)?;
            }
            return Ok((out, 0));
        }

        let inverted = op != Op::Add;
        // What will be left to work the flags out from. This comes before a register is overwritten.
        let recipe = match (to, a) {
            (To::Guest(n), None) => Recipe { kind: Kind::Negated, bytes, x: Source::Guest(n), y: Source::Number(0) },
            (To::Guest(n), Some(_)) => {
                let kind = if inverted { Kind::Subtracted } else { Kind::Added };
                Recipe { kind, bytes, x: Source::Guest(n), y: self.rhs_source(b, bytes)? }
            }
            (_, a) => {
                let kind = if inverted { Kind::Sub } else { Kind::Add };
                let x = match a {
                    Some(a) => self.source(a)?,
                    None => Source::Number(0),
                };
                Recipe { kind, bytes, x, y: self.rhs_source(b, bytes)? }
            }
        };
        if soon == Flags::NONE {
            if !matches!(to, To::Nowhere) {
                self.plain(op, bytes, out, a, b)?;
            }
            self.set_place(writes, Place::From(recipe));
            return Ok((out, 0));
        }
        self.free_nzcv_for_writes()?;
        let how = if inverted { AddSub::Subs } else { AddSub::Adds };
        let shift = if bytes < 4 { 32 - 8 * u32::from(bytes) } else { 0 };
        let s = size(bytes);
        match (a, b) {
            (Some(a), Rhs::Imm(v)) if bytes >= 4 && v <= 0xfff => match (inverted, to) {
                (true, To::Nowhere) => self.asm.subs_imm(s, ZR, a, v as u32)?,
                (true, _) => self.asm.subs_imm(s, out, a, v as u32)?,
                (false, _) => self.asm.adds_imm(s, out, a, v as u32)?,
            },
            (Some(a), _) => {
                let b = self.in_register(b, bytes, T4)?;
                if shift == 0 {
                    self.asm.add_sub(how, s, out, a, b, Shift::Lsl, 0)?;
                } else {
                    self.asm.shift_imm(ShiftImm::Lsl, Size::W, T3, a, shift)?;
                    self.asm.add_sub(how, Size::W, T3, T3, b, Shift::Lsl, shift)?;
                }
            }
            (None, _) => {
                let b = self.in_register(b, bytes, T4)?;
                self.asm.add_sub(how, s, out, ZR, b, Shift::Lsl, shift)?;
            }
        }
        self.set_place(writes, Place::From(recipe));
        self.cache(writes & NZCV_FLAGS, inverted);
        Ok((out, shift))
    }

    /// `d = a & b` of 4 or 8 bytes, with NZCV.
    fn tested(&mut self, bytes: u8, d: impl RegZr, a: Reg, b: Rhs) -> Result {
        let s = size(bytes);
        match b {
            Rhs::Imm(v) if bitmask(s, v).is_some() => self.asm.ands_imm(s, d, a, v),
            _ => {
                let b = self.in_register(b, bytes, T4)?;
                self.asm.logic(Logic::Ands, s, d, a, b, Shift::Lsl, 0)
            }
        }
    }

    fn rhs_source(&mut self, b: Rhs, bytes: u8) -> core::result::Result<Source, Error> {
        match b {
            Rhs::Reg(r) => self.source(r),
            Rhs::Imm(v) => self.number(v, bytes, T4),
        }
    }

    /// ADC and SBB, whose carry in is in no register afterwards: SF, ZF, CF and OF are made in NZCV, and PF and
    /// AF can be told from the result and the operands XORed.
    fn flagged_with_carry(
        &mut self,
        op: Op,
        bytes: u8,
        a: Reg,
        b: Rhs,
        out: Reg,
    ) -> core::result::Result<(Reg, u32), Error> {
        let s = size(bytes);
        let sbb = op == Op::Sbb;
        let shift = if bytes < 4 { 32 - 8 * u32::from(bytes) } else { 0 };
        if bytes >= 4 {
            self.carry_to_c(sbb)?;
        } else {
            // Narrow ones take CF as a value, before anything moves it.
            self.carry_value(NEXT)?;
        }
        self.free_nzcv_for_writes()?;
        // Both are free: the instruction leaves no flag as it was.
        match b {
            Rhs::Reg(b) => self.asm.logic(Logic::Eor, s, SECOND, a, b, Shift::Lsl, 0)?,
            Rhs::Imm(v) => {
                self.asm.mov_imm(s, SECOND, v)?;
                self.asm.logic(Logic::Eor, s, SECOND, SECOND, a, Shift::Lsl, 0)?;
            }
        }
        let (out, shifted) = if bytes >= 4 {
            let b = self.in_register(b, bytes, T4)?;
            self.asm.carry(if sbb { Carry::Sbcs } else { Carry::Adcs }, s, out, a, b);
            self.asm.mov(s, FIRST, out);
            (out, 0)
        } else {
            // Both sides at the top, the carry just below in each: the two add up to a one that
            // carries in, and leave nothing below the result. SBB is ADC of the inverse.
            if sbb {
                self.asm.eor_imm(Size::W, NEXT, NEXT, 1)?;
            }
            self.asm.shift_imm(ShiftImm::Lsl, Size::W, NEXT, NEXT, shift - 1)?;
            // `b` may be in T4 already, but not in T3.
            let b = self.in_register(b, bytes, T3)?;
            let b = if sbb {
                self.asm.logic(Logic::Orn, Size::W, T3, ZR, b, Shift::Lsl, 0)?;
                T3
            } else {
                b
            };
            self.asm.logic(Logic::Orr, Size::W, T3, NEXT, b, Shift::Lsl, shift)?;
            self.asm.logic(Logic::Orr, Size::W, T4, NEXT, a, Shift::Lsl, shift)?;
            self.asm.add_sub(AddSub::Adds, Size::W, T3, T4, T3, Shift::Lsl, 0)?;
            self.asm.shift_imm(ShiftImm::Lsr, Size::W, FIRST, T3, shift)?;
            (T3, shift)
        };
        let writes = self.effect.writes;
        self.set_place(writes & NZCV_FLAGS, Place::Nzcv);
        if sbb {
            self.set_place(writes & Flags::CF, Place::NzcvInverted);
        }
        let recipe = Recipe { kind: Kind::Carried, bytes, x: Source::First, y: Source::Second };
        self.set_place(writes & (Flags::PF | Flags::AF), Place::From(recipe));
        Ok((out, shifted))
    }

    /// Write what [`Emit::flagged`] made.
    fn write_result(&mut self, to: Operand, bytes: u8, out: Reg, shifted: u32) -> Result {
        if shifted == 0 {
            return self.write(to, bytes, out);
        }
        match to {
            Operand::Reg { n, .. } => {
                self.asm.field(Field::Bfxil, Size::X, GUEST[usize::from(n)], out, shifted, 8 * u32::from(bytes))
            }
            _ => {
                self.asm.shift_imm(ShiftImm::Lsr, Size::W, out, out, shifted)?;
                self.write(to, bytes, out)
            }
        }
    }

    /// `op` with `writes`: compute, store the result, and only then see to the flags, so that a fault
    /// at the store finds them as they were.
    fn arithmetic(&mut self, op: Op, to: Operand, a: Option<Reg>, b: Rhs, bytes: u8, writes: bool) -> Result {
        if !writes {
            self.flagged(op, bytes, a, b, To::Nowhere, Flags::NONE)?;
            return Ok(());
        }
        if let Operand::Mem { at, .. } = to {
            self.plain(op, bytes, T3, a, b)?;
            self.store(T3, &at, bytes)?;
            if is_logic(op) {
                return self.logic_flags(T3, bytes);
            }
            self.flagged(op, bytes, a, b, To::Nowhere, Flags::NONE)?;
            return Ok(());
        }
        let place = match to {
            Operand::Reg { n, .. } => To::Guest(n),
            _ => To::Any,
        };
        let (out, shifted) = self.flagged(op, bytes, a, b, place, Flags::NONE)?;
        if matches!(place, To::Guest(_)) && bytes >= 4 {
            return Ok(());
        }
        self.write_result(to, bytes, out, shifted)
    }

    pub(super) fn binary(&mut self, insn: &Insn) -> Result {
        let (op, bytes) = (insn.op, insn.opsize);
        let [to, from, _] = insn.operands;
        let writes = !matches!(op, Op::Cmp | Op::Test);
        let op = match op {
            Op::Cmp if bytes >= 4 => Op::Sub,
            _ => op,
        };
        if let (true, Operand::Mem { at, .. }) = (insn.lock, to) {
            return self.locked(op, &at, from, bytes);
        }
        let a = self.value(to, bytes, T1)?;
        let b = self.rhs(from, bytes, T2)?;
        self.arithmetic(op, to, Some(a), b, bytes, writes)
    }

    pub(super) fn unary(&mut self, insn: &Insn) -> Result {
        let (op, bytes) = (insn.op, insn.opsize);
        let to = insn.operands[0];
        if let (true, Operand::Mem { at, .. }) = (insn.lock, to) {
            return self.locked_unary(op, &at, bytes);
        }
        let a = self.value(to, bytes, T1)?;
        match op {
            Op::Inc => self.arithmetic(Op::Add, to, Some(a), Rhs::Imm(1), bytes, true),
            Op::Dec => self.arithmetic(Op::Sub, to, Some(a), Rhs::Imm(1), bytes, true),
            Op::Neg => self.arithmetic(Op::Sub, to, None, Rhs::Reg(a), bytes, true),
            _ => {
                let out = match to {
                    Operand::Reg { n, .. } if bytes >= 4 => GUEST[usize::from(n)],
                    _ => T3,
                };
                self.asm.logic(Logic::Orn, size(bytes), out, ZR, a, Shift::Lsl, 0)?;
                if out == T3 {
                    self.write(to, bytes, out)?;
                }
                Ok(())
            }
        }
    }

    /// A locked instruction wants its address in a register; LSE does the rest.
    pub(super) fn atomic_at(&mut self, op: Atomic, at: &MemRef, operand: Reg, old: Reg, bytes: u8) -> Result {
        self.linear(at, self.adsize, None)?;
        let address = self.atomic_address(bytes)?;
        self.atomic_may_fault(bytes);
        self.asm.atomic(op, width(bytes), crate::arm64::asm::Order::Al, operand, old, address);
        self.full_barrier();
        Ok(())
    }

    fn locked(&mut self, op: Op, at: &MemRef, from: Operand, bytes: u8) -> Result {
        let b = self.rhs(from, bytes, T2)?;
        let s = size(bytes);
        let value = self.in_register(b, bytes, T2)?;
        let (atomic, operand) = match op {
            Op::Add => (Atomic::Ldadd, value),
            Op::Sub => {
                self.asm.add_sub(AddSub::Sub, s, T4, ZR, value, Shift::Lsl, 0)?;
                (Atomic::Ldadd, T4)
            }
            Op::And => {
                self.asm.logic(Logic::Orn, s, T4, ZR, value, Shift::Lsl, 0)?;
                (Atomic::Ldclr, T4)
            }
            Op::Or => (Atomic::Ldset, value),
            Op::Xor => (Atomic::Ldeor, value),
            Op::Adc | Op::Sbb => {
                self.carry_value(T4)?;
                self.asm.add_sub(AddSub::Add, s, T4, T4, value, Shift::Lsl, 0)?;
                if op == Op::Sbb {
                    self.asm.add_sub(AddSub::Sub, s, T4, ZR, T4, Shift::Lsl, 0)?;
                }
                (Atomic::Ldadd, T4)
            }
            _ => return Err(Error::Form),
        };
        self.atomic_at(atomic, at, operand, T1, bytes)?;
        self.flags_after(op, bytes, Some(T1), b)
    }

    /// The flags of an operation whose result is of no interest, or in memory already.
    pub(super) fn flags_after(&mut self, op: Op, bytes: u8, a: Option<Reg>, b: Rhs) -> Result {
        self.flagged(op, bytes, a, b, To::Nowhere, Flags::NONE)?;
        Ok(())
    }

    fn locked_unary(&mut self, op: Op, at: &MemRef, bytes: u8) -> Result {
        let s = size(bytes);
        match op {
            Op::Inc | Op::Dec | Op::Not => {
                self.asm.mov_imm(s, T4, if op == Op::Inc { 1 } else { mask(bytes) })?;
                let atomic = if op == Op::Not { Atomic::Ldeor } else { Atomic::Ldadd };
                self.atomic_at(atomic, at, T4, T1, bytes)?;
                if op == Op::Not {
                    return Ok(());
                }
                self.flags_after(if op == Op::Inc { Op::Add } else { Op::Sub }, bytes, Some(T1), Rhs::Imm(1))
            }
            // NEG has no instruction of its own: compare and swap until nobody came between.
            _ => {
                self.linear(at, self.adsize, None)?;
                let address = self.atomic_address(bytes)?;
                let again = self.asm.label();
                self.asm.bind(again)?;
                self.atomic_may_fault(bytes);
                self.asm.ldr(width(bytes), T1, Addr::off(address, 0))?;
                self.asm.add_sub(AddSub::Sub, s, T3, ZR, T1, Shift::Lsl, 0)?;
                self.asm.mov(Size::X, T2, T1);
                self.atomic_may_fault(bytes);
                self.asm.cas(width(bytes), crate::arm64::asm::Order::Al, T2, T3, address);
                self.asm.logic(Logic::Eor, s, T2, T2, T1, Shift::Lsl, 0)?;
                self.asm.cbnz(s, T2, again)?;
                self.full_barrier();
                self.flags_after(Op::Sub, bytes, None, Rhs::Reg(T1))
            }
        }
    }

    pub(super) fn exchange_add(&mut self, insn: &Insn) -> Result {
        let bytes = insn.opsize;
        let [to, from, _] = insn.operands;
        let b = self.value(from, bytes, T2)?;
        if let Operand::Mem { at, .. } = to {
            if insn.lock {
                self.atomic_at(Atomic::Ldadd, &at, b, T1, bytes)?;
            } else {
                self.load(T1, &at, bytes)?;
                self.plain(Op::Add, bytes, T3, Some(T1), Rhs::Reg(b))?;
                self.store(T3, &at, bytes)?;
            }
            self.flags_after(Op::Add, bytes, Some(T1), Rhs::Reg(b))?;
            return self.write_register(from, bytes, T1);
        }
        // The old destination, held apart from both registers that are about to be written.
        let a = self.value(to, bytes, T1)?;
        self.asm.mov(Size::X, T1, a);
        let (sum, shifted) = self.flagged(Op::Add, bytes, Some(T1), Rhs::Reg(b), To::Any, Flags::NONE)?;
        self.write_register(from, bytes, T1)?;
        // With one register twice, the sum wins.
        self.write_result(to, bytes, sum, shifted)
    }

    /// RAX takes what was found, `old`, if NZCV says it was something else.
    fn accumulator_takes(&mut self, old: Reg, bytes: u8) -> Result {
        match bytes {
            8 => self.asm.mov(Size::X, T4, old),
            4 => self.asm.mov(Size::W, T4, old),
            _ => {
                self.asm.mov(Size::X, T4, GUEST[0]);
                self.asm.field(Field::Bfi, Size::X, T4, old, 0, 8 * u32::from(bytes))?;
            }
        }
        self.asm.select(Select::Csel, Size::X, GUEST[0], GUEST[0], T4, Cond::Eq);
        Ok(())
    }

    pub(super) fn compare_exchange(&mut self, insn: &Insn) -> Result {
        let bytes = insn.opsize;
        let s = size(bytes);
        let [to, from, _] = insn.operands;
        let accumulator = GUEST[0];
        let new = self.value(from, bytes, T2)?;
        // ZF decides what is written, so the comparison is made whoever looks at the flags.
        let compare = |e: &mut Emit| e.flagged(Op::Cmp, bytes, Some(accumulator), Rhs::Reg(T1), To::Nowhere, Flags::ZF);
        match to {
            Operand::Mem { at, .. } if insn.lock => {
                self.linear(&at, self.adsize, None)?;
                let address = self.atomic_address(bytes)?;
                self.asm.mov(Size::X, T1, accumulator);
                // A compare that fails stores nothing, so CASAL's release half orders nothing: an
                // earlier plain STR could pass its load. LOCK CMPXCHG is a full barrier on x86
                // whether it succeeds or not. (STLR, the other order's store, is ordered by itself.)
                if self.order == crate::Order::Tso {
                    self.full_barrier();
                }
                self.atomic_may_fault(bytes);
                self.asm.cas(width(bytes), crate::arm64::asm::Order::Al, T1, new, address);
                self.full_barrier();
                compare(self)?;
                self.accumulator_takes(T1, bytes)
            }
            Operand::Mem { at, .. } => {
                self.load(T1, &at, bytes)?;
                // Memory is written either way. The choice is made without NZCV, which a fault
                // at the store must find as it was.
                self.asm.logic(Logic::Eor, s, T4, accumulator, T1, Shift::Lsl, 0)?;
                self.zero_extend(T4, T4, bytes)?;
                self.asm.mov(Size::X, NEXT, T1);
                let other = self.asm.label();
                self.asm.cbnz(s, T4, other)?;
                self.asm.mov(Size::X, NEXT, new);
                self.asm.bind(other)?;
                self.store(NEXT, &at, bytes)?;
                compare(self)?;
                self.accumulator_takes(T1, bytes)
            }
            _ => {
                let old = self.value(to, bytes, T1)?;
                self.asm.mov(Size::X, T1, old);
                compare(self)?;
                self.asm.select(Select::Csel, Size::X, NEXT, new, T1, Cond::Eq);
                self.write_register(to, bytes, NEXT)?;
                self.accumulator_takes(T1, bytes)
            }
        }
    }
}
