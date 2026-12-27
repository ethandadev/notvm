//! Multiplication, the bit instructions, the scans and the count of ones.

use notvm_x86::{Insn, Op, Operand};

use super::flags::saved_bit;
use super::{size, width, Emit};
use crate::arm64::asm::*;
use crate::arm64::regs::*;
use crate::ir::{Flags, Kind, Place, Recipe, Source};

impl Emit {
    /// Whether the upper half of a product matters, into T4: that in T3 is not the sign extension (`signed`),
    /// or zero extension, of its low `bytes`; `high` holds the upper half of a 64-bit one. NZCV is lost.
    pub(super) fn product_over(&mut self, signed: bool, bytes: u8, high: Reg) -> Result {
        match (bytes, signed) {
            (8, false) => self.asm.subs_imm(Size::X, ZR, high, 0)?,
            (8, true) => self.asm.add_sub(AddSub::Subs, Size::X, ZR, high, T3, Shift::Asr, 63)?,
            (_, false) => {
                self.asm.shift_imm(ShiftImm::Lsr, Size::X, T4, T3, 8 * u32::from(bytes))?;
                self.asm.subs_imm(Size::X, ZR, T4, 0)?;
            }
            (_, true) => {
                // A byte or word product was made in a W register.
                let s = if bytes == 4 { Size::X } else { Size::W };
                self.asm.field(Field::Sbfx, s, T4, T3, 0, 8 * u32::from(bytes))?;
                self.asm.add_sub(AddSub::Subs, s, ZR, T3, T4, Shift::Lsl, 0)?;
            }
        }
        self.asm.cset(Size::W, T4, Cond::Ne)
    }

    /// CF and OF of the product of `a` and `b`, before anything is written.
    fn product_flags(&mut self, signed: bool, bytes: u8, a: Reg, b: Reg) -> Result {
        let writes = self.effect.writes;
        if self.wanted() == Flags::NONE {
            self.set_place(writes, Place::Saved);
            return Ok(());
        }
        let kind = if signed { Kind::MulSigned } else { Kind::MulUnsigned };
        let (x, y) = (self.source(a)?, self.source(b)?);
        self.set_place(writes, Place::From(Recipe { kind, bytes, x, y }));
        Ok(())
    }

    /// Both factors extended to 64 bits, the product's low half in T3, the upper of a 64-bit one
    /// in T1.
    pub(super) fn product(&mut self, a: Reg, b: Reg, bytes: u8, signed: bool) -> Result {
        if bytes == 8 {
            if signed {
                self.asm.smulh(T1, a, b);
            } else {
                self.asm.umulh(T1, a, b);
            }
            self.asm.madd(Size::X, T3, a, b, ZR);
            return Ok(());
        }
        if bytes == 4 {
            let how = if signed { Long::Smaddl } else { Long::Umaddl };
            self.asm.long(how, T3, a, b, ZR);
            return Ok(());
        }
        if signed {
            self.sign_extend(ADDR, a, bytes)?;
            self.sign_extend(ADDR2, b, bytes)?;
        } else {
            self.zero_extend(ADDR, a, bytes)?;
            self.zero_extend(ADDR2, b, bytes)?;
        }
        self.asm.madd(Size::W, T3, ADDR, ADDR2, ZR);
        Ok(())
    }

    /// MUL and the one-operand IMUL, into AX or rDX:rAX.
    pub(super) fn multiply(&mut self, insn: &Insn, signed: bool) -> Result {
        let bytes = insn.opsize;
        let (rax, rdx) = (GUEST[0], GUEST[2]);
        let b = self.value(insn.operands[0], bytes, NEXT)?;
        self.product(rax, b, bytes, signed)?;
        self.product_flags(signed, bytes, rax, b)?;
        match bytes {
            1 => self.asm.field(Field::Bfi, Size::X, rax, T3, 0, 16)?,
            2 => {
                self.asm.field(Field::Bfi, Size::X, rax, T3, 0, 16)?;
                self.asm.shift_imm(ShiftImm::Lsr, Size::W, T4, T3, 16)?;
                self.asm.field(Field::Bfi, Size::X, rdx, T4, 0, 16)?;
            }
            4 => {
                self.asm.mov(Size::W, rax, T3);
                self.asm.shift_imm(ShiftImm::Lsr, Size::X, rdx, T3, 32)?;
            }
            _ => {
                self.asm.mov(Size::X, rax, T3);
                self.asm.mov(Size::X, rdx, T1);
            }
        }
        Ok(())
    }

    /// The two and three-operand IMUL.
    pub(super) fn multiply_into(&mut self, insn: &Insn) -> Result {
        let bytes = insn.opsize;
        let [to, second, third] = insn.operands;
        let (x, y) = if third == Operand::None { (to, second) } else { (second, third) };
        let a = self.value(x, bytes, NEXT)?;
        let b = self.value(y, bytes, T2)?;
        self.product(a, b, bytes, true)?;
        self.product_flags(true, bytes, a, b)?;
        self.write_register(to, bytes, T3)
    }

    /// BT, BTS, BTR and BTC.
    pub(super) fn bit_test(&mut self, insn: &Insn) -> Result {
        let (op, bytes) = (insn.op, insn.opsize);
        let bits = 8 * u32::from(bytes);
        let [mut to, number, _] = insn.operands;
        // The bit in T2.
        let number = match number {
            Operand::Imm(n) => {
                self.asm.mov_imm(Size::X, T2, n % u64::from(bits))?;
                None
            }
            _ => {
                let n = self.value(number, bytes, T4)?;
                self.asm.field(Field::Ubfx, Size::X, T2, n, 0, bits.trailing_zeros())?;
                Some(n)
            }
        };
        self.asm.mov_imm(Size::X, T3, 1)?;
        self.asm.dp2(Dp2::Lslv, Size::X, T3, T3, T2);
        if let Operand::Mem { at, .. } = to {
            // A register's number reaches beyond the operand: whole operands are added to the
            // address, within the address size.
            let beyond = match number {
                Some(n) => {
                    let low = bits.trailing_zeros();
                    self.asm.field(Field::Sbfx, Size::X, T4, n, low, bits - low)?;
                    Some((T4, u32::from(bytes).trailing_zeros()))
                }
                None => None,
            };
            self.linear(&at, self.adsize, beyond)?;
            to = Operand::Mem { at, size: bytes };
        }
        let memory = matches!(to, Operand::Mem { .. });
        let v = if memory {
            if insn.lock {
                let (how, operand) = match op {
                    Op::Bts => (Atomic::Ldset, T3),
                    Op::Btr => (Atomic::Ldclr, T3),
                    _ => (Atomic::Ldeor, T3),
                };
                let address = self.atomic_address(bytes)?;
                self.atomic_may_fault(bytes);
                self.asm.atomic(how, width(bytes), crate::arm64::asm::Order::Al, operand, T1, address);
                self.full_barrier();
            } else {
                self.load_at(T1, Addr::off(ADDR, 0), bytes)?;
            }
            T1
        } else {
            self.value(to, bytes, T1)?
        };
        // CF, before the destination changes.
        self.asm.dp2(Dp2::Lsrv, Size::X, NEXT, v, T2);
        if op != Op::Bt && !(memory && insn.lock) {
            let how = match op {
                Op::Bts => Logic::Orr,
                Op::Btr => Logic::Bic,
                _ => Logic::Eor,
            };
            self.asm.logic(how, Size::X, T3, v, T3, Shift::Lsl, 0)?;
            if memory {
                self.store_at(T3, Addr::off(ADDR, 0), bytes)?;
            } else {
                self.write_register(to, bytes, T3)?;
            }
        }
        if self.wanted().has(Flags::CF) {
            self.open()?;
            self.asm.field(Field::Bfi, Size::X, SAVED, NEXT, saved_bit(Flags::CF), 1)?;
        }
        self.set_place(Flags::CF, Place::Saved);
        Ok(())
    }

    /// BSF and BSR: a source of zero sets ZF and leaves the destination alone.
    pub(super) fn bit_scan(&mut self, insn: &Insn, from_top: bool) -> Result {
        let bytes = insn.opsize;
        let s = size(bytes);
        let [to, from, _] = insn.operands;
        let v = self.value(from, bytes, T1)?;
        self.zero_extend(T1, v, bytes)?;
        if from_top {
            self.asm.dp1(Dp1::Clz, s, T3, T1)?;
            self.asm.mov_imm(Size::X, T4, u64::from(s.bits() - 1))?;
            self.asm.add_sub(AddSub::Sub, Size::X, T3, T4, T3, Shift::Lsl, 0)?;
        } else {
            self.asm.dp1(Dp1::Rbit, s, T3, T1)?;
            self.asm.dp1(Dp1::Clz, s, T3, T3)?;
        }
        self.free_nzcv_for_writes()?;
        self.asm.subs_imm(Size::X, ZR, T1, 0)?;
        if self.wanted() == Flags::NONE {
            self.set_place(Flags::ZF, Place::Saved);
        } else {
            let x = self.source(v)?;
            self.set_place(Flags::ZF, Place::From(Recipe { kind: Kind::Zero, bytes, x, y: Source::Number(0) }));
            self.cache(Flags::ZF, false);
        }
        let Operand::Reg { n, .. } = to else { return Err(Error::Form) };
        let d = GUEST[usize::from(n)];
        if bytes == 2 {
            self.asm.mov(Size::X, T4, d);
            self.asm.field(Field::Bfi, Size::X, T4, T3, 0, 16)?;
            self.asm.select(Select::Csel, Size::X, d, T4, d, Cond::Ne);
        } else {
            self.asm.select(Select::Csel, Size::X, d, T3, d, Cond::Ne);
        }
        Ok(())
    }

    pub(super) fn population(&mut self, insn: &Insn) -> Result {
        let bytes = insn.opsize;
        let [to, from, _] = insn.operands;
        let v = self.value(from, bytes, T1)?;
        self.zero_extend(T1, v, bytes)?;
        self.asm.fmov_from(Size::X, Precision::D, V16, T1)?;
        self.asm.vec_unary(VecUnary::Cnt, Arr::B8, V16, V16)?;
        self.asm.across(VecAcross::Addv, Arr::B8, V16, V16)?;
        self.asm.fmov_to(Size::W, Precision::S, T3, V16)?;
        self.write_register(to, bytes, T3)?;
        // ZF for a source of zero, and the rest clear.
        self.set_place(Flags::ALL, Place::Zero);
        if self.wanted().has(Flags::ZF) {
            self.asm.subs_imm(Size::X, ZR, T1, 0)?;
            self.set_place(Flags::ZF, Place::Nzcv);
        }
        Ok(())
    }
}
