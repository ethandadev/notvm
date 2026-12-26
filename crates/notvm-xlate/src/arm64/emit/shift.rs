//! Shifts and rotates. A count in CL may be zero, which leaves every flag as it was, so those
//! flags are made in registers and chosen at the end.

use notvm_x86::{Insn, Op, Operand};

use super::{size, Emit};
use crate::arm64::asm::*;
use crate::arm64::regs::*;
use crate::ir::{Flags, Place};
use crate::x86::{shift_writes, static_count};

/// Where the shifts leave the result, CF and OF.
const R: Reg = T3;
const C: Reg = NEXT;
const O: Reg = T4;
/// The value and the count.
const V: Reg = T1;
const N: Reg = T2;

impl Emit {
    /// The count in N.
    fn count(&mut self, insn: &Insn, operand: usize) -> Result {
        match static_count(insn, operand) {
            Some(n) => self.asm.mov_imm(Size::X, N, n.into()),
            None => {
                let bits = if insn.opsize == 8 { 6 } else { 5 };
                self.asm.field(Field::Ubfx, Size::X, N, GUEST[1], 0, bits)
            }
        }
    }

    fn bit_of(&mut self, d: Reg, from: Reg, bit: u32) -> Result {
        self.asm.field(Field::Ubfx, Size::X, d, from, bit, 1)
    }

    /// `d ^= other`.
    fn flip(&mut self, d: Reg, other: Reg) -> Result {
        self.asm.logic(Logic::Eor, Size::X, d, d, other, Shift::Lsl, 0)
    }

    fn or(&mut self, d: Reg, other: Reg) -> Result {
        self.asm.logic(Logic::Orr, Size::X, d, d, other, Shift::Lsl, 0)
    }

    pub(super) fn shift(&mut self, insn: &Insn) -> Result {
        let (op, bytes) = (insn.op, insn.opsize);
        let bits = 8 * u32::from(bytes);
        let to = insn.operands[0];
        let known = static_count(insn, 1);
        let v = self.value(to, bytes, V)?;
        if known == Some(0) {
            // Still written: a 32-bit register loses its upper half.
            return self.write(to, bytes, v);
        }
        let changed = shift_writes(op);
        // The common case, a shift or a turn by a number that nobody asks about.
        if let (Some(n), Operand::Reg { n: r, .. }, true) = (known, to, bytes >= 4) {
            if self.after & changed == Flags::NONE && !matches!(op, Op::Rcl | Op::Rcr) {
                let (s, d) = (size(bytes), GUEST[usize::from(r)]);
                match op {
                    Op::Shl => self.asm.shift_imm(ShiftImm::Lsl, s, d, v, n)?,
                    Op::Shr => self.asm.shift_imm(ShiftImm::Lsr, s, d, v, n)?,
                    Op::Sar => self.asm.shift_imm(ShiftImm::Asr, s, d, v, n)?,
                    Op::Rol => self.asm.extr(s, d, v, v, bits - n)?,
                    _ => self.asm.extr(s, d, v, v, n)?,
                }
                self.set_place(self.effect.writes, Place::Saved);
                return Ok(());
            }
        }
        let want = self.after & changed;
        if op == Op::Sar {
            self.sign_extend(V, v, bytes)?;
        } else {
            self.zero_extend(V, v, bytes)?;
        }
        match op {
            Op::Shl | Op::Shr | Op::Sar => self.plain_shift(insn, known)?,
            Op::Rol | Op::Ror => {
                // A byte or word repeated to fill 32 bits turns as it would on its own.
                if bytes == 1 {
                    self.asm.field(Field::Bfi, Size::W, V, V, 8, 8)?;
                }
                if bytes <= 2 {
                    self.asm.field(Field::Bfi, Size::W, V, V, 16, 16)?;
                }
                let s = size(bytes);
                match known {
                    Some(n) => {
                        let by = n % bits;
                        let turn = if op == Op::Rol { (s.bits() - by) % s.bits() } else { by % s.bits() };
                        self.asm.extr(s, R, V, V, turn)?;
                    }
                    None => {
                        self.count(insn, 1)?;
                        let amount = if op == Op::Rol {
                            self.asm.add_sub(AddSub::Sub, Size::X, O, ZR, N, Shift::Lsl, 0)?;
                            O
                        } else {
                            N
                        };
                        self.asm.dp2(Dp2::Rorv, s, R, V, amount);
                    }
                }
                if op == Op::Rol {
                    self.bit_of(C, R, 0)?;
                    self.bit_of(O, R, bits - 1)?;
                } else {
                    self.bit_of(C, R, bits - 1)?;
                    self.bit_of(O, R, bits - 2)?;
                }
                self.flip(O, C)?;
            }
            _ => self.rotate_through_carry(insn)?,
        }
        self.write(to, bytes, R)?;
        self.shift_flags(known.is_some(), changed, want, bytes)
    }

    /// SHL, SHR and SAR of V, zero or sign-extended, into R, C and O.
    fn plain_shift(&mut self, insn: &Insn, known: Option<u32>) -> Result {
        let (op, bytes) = (insn.op, insn.opsize);
        let bits = 8 * u32::from(bytes);
        if known.is_none() {
            self.count(insn, 1)?;
        }
        match (op, known) {
            (Op::Shl, Some(n)) => {
                self.asm.shift_imm(ShiftImm::Lsl, Size::X, R, V, n)?;
                if n <= bits {
                    self.bit_of(C, V, bits - n)?;
                } else {
                    self.asm.mov_imm(Size::X, C, 0)?;
                }
            }
            (Op::Shl, None) => {
                self.asm.dp2(Dp2::Lslv, Size::X, R, V, N);
                if bytes == 8 {
                    // Bit 64 - count.
                    self.asm.add_sub(AddSub::Sub, Size::X, C, ZR, N, Shift::Lsl, 0)?;
                    self.asm.dp2(Dp2::Lsrv, Size::X, C, V, C);
                    self.bit_of(C, C, 0)?;
                } else {
                    self.bit_of(C, R, bits)?;
                }
            }
            (_, Some(n)) => {
                let how = if op == Op::Shr { ShiftImm::Lsr } else { ShiftImm::Asr };
                self.asm.shift_imm(how, Size::X, R, V, n)?;
                self.bit_of(C, V, n - 1)?;
            }
            (_, None) => {
                let how = if op == Op::Shr { Dp2::Lsrv } else { Dp2::Asrv };
                self.asm.dp2(how, Size::X, R, V, N);
                self.asm.sub_imm(Size::X, C, N, 1)?;
                self.asm.dp2(Dp2::Lsrv, Size::X, C, V, C);
                self.bit_of(C, C, 0)?;
            }
        }
        match op {
            Op::Shl => {
                self.bit_of(O, R, bits - 1)?;
                self.flip(O, C)
            }
            Op::Shr => self.bit_of(O, V, bits - 1),
            _ => self.asm.mov_imm(Size::X, O, 0),
        }
    }

    /// RCL and RCR: a turn of CF and the value together.
    fn rotate_through_carry(&mut self, insn: &Insn) -> Result {
        let bytes = insn.opsize;
        let bits = 8 * u32::from(bytes);
        let left = insn.op == Op::Rcl;
        self.count(insn, 1)?;
        // How far that turns: the count over, for a byte or a word.
        let by = O;
        if bytes < 4 {
            self.asm.mov_imm(Size::X, C, (bits + 1).into())?;
            self.asm.dp2(Dp2::Udiv, Size::X, by, N, C);
            self.asm.msub(Size::X, by, by, C, N);
        } else {
            self.asm.mov(Size::X, by, N);
        }
        self.carry_value(C)?;
        let (rest, part) = (ADDR, ADDR2);
        // rest = bits - by.
        self.asm.mov_imm(Size::X, part, bits.into())?;
        self.asm.add_sub(AddSub::Sub, Size::X, rest, part, by, Shift::Lsl, 0)?;
        if left {
            self.asm.dp2(Dp2::Lslv, Size::X, R, V, by);
            self.asm.dp2(Dp2::Lsrv, Size::X, part, V, rest);
            self.bit_of(rest, part, 0)?;
            self.asm.shift_imm(ShiftImm::Lsr, Size::X, part, part, 1)?;
            self.or(R, part)?;
            self.asm.sub_imm(Size::X, part, by, 1)?;
            self.asm.dp2(Dp2::Lslv, Size::X, part, C, part);
            self.or(R, part)?;
        } else {
            self.asm.dp2(Dp2::Lslv, Size::X, part, V, rest);
            self.asm.shift_imm(ShiftImm::Lsl, Size::X, part, part, 1)?;
            self.asm.dp2(Dp2::Lsrv, Size::X, R, V, by);
            self.or(R, part)?;
            self.asm.dp2(Dp2::Lslv, Size::X, part, C, rest);
            self.or(R, part)?;
            self.asm.sub_imm(Size::X, part, by, 1)?;
            self.asm.dp2(Dp2::Lsrv, Size::X, part, V, part);
            self.bit_of(rest, part, 0)?;
        }
        // `rest` is now the CF that comes out. A turn of nothing keeps both as they were.
        self.free_nzcv(self.after | self.effect.reads)?;
        self.asm.subs_imm(Size::X, ZR, by, 0)?;
        self.asm.select(Select::Csel, Size::X, R, V, R, Cond::Eq);
        self.asm.select(Select::Csel, Size::X, C, C, rest, Cond::Eq);
        self.bit_of(O, R, bits - 1)?;
        if left {
            self.flip(O, C)
        } else {
            self.bit_of(part, R, bits - 2)?;
            self.flip(O, part)
        }
    }

    /// Put the flags of a shift where they go: CF from C, OF from O, the rest from R. With a count
    /// that is not known, N holds it, and at zero nothing changes.
    fn shift_flags(&mut self, known: bool, changed: Flags, want: Flags, bytes: u8) -> Result {
        let bits = 8 * u32::from(bytes);
        let whole = changed.has(Flags::ZF);
        if known {
            let writes = self.effect.writes;
            self.free_nzcv_for_writes()?;
            self.set_place(writes, Place::Saved);
            if want.has(Flags::CF) {
                self.asm.field(Field::Bfi, Size::X, SAVED, C, 0, 1)?;
            }
            if want.has(Flags::OF) {
                self.asm.field(Field::Bfi, Size::X, SAVED, O, 11, 1)?;
            }
            if whole {
                if want.has(Flags::PF) {
                    self.asm.mov(Size::W, RESULT, R);
                    self.set_place(Flags::PF, Place::Lazy);
                }
                self.set_place(Flags::AF, Place::Zero);
                if want.has(Flags::SF | Flags::ZF) {
                    self.test_result(R, bytes)?;
                    self.set_place(Flags::SF | Flags::ZF, Place::Nzcv);
                }
            }
            return Ok(());
        }
        if want == Flags::NONE {
            return Ok(());
        }
        // The old flags into their bits, and NZCV free.
        self.free_nzcv(self.after)?;
        self.save(want)?;
        let new = V;
        self.asm.mov(Size::X, new, SAVED);
        self.asm.field(Field::Bfi, Size::X, new, C, 0, 1)?;
        self.asm.field(Field::Bfi, Size::X, new, O, 11, 1)?;
        if whole {
            self.parity(ADDR, R)?;
            self.asm.field(Field::Bfi, Size::X, new, ADDR, 2, 1)?;
            self.asm.field(Field::Bfi, Size::X, new, ZR, 4, 1)?;
            self.test_result(R, bytes)?;
            self.asm.cset(Size::W, ADDR, Cond::Eq)?;
            self.asm.field(Field::Bfi, Size::X, new, ADDR, 6, 1)?;
            self.bit_of(ADDR, R, bits - 1)?;
            self.asm.field(Field::Bfi, Size::X, new, ADDR, 7, 1)?;
        }
        self.asm.subs_imm(Size::X, ZR, N, 0)?;
        self.asm.select(Select::Csel, Size::X, SAVED, new, SAVED, Cond::Ne);
        Ok(())
    }

    /// N and Z of the low `bytes` of `r`.
    pub(super) fn test_result(&mut self, r: Reg, bytes: u8) -> Result {
        if bytes >= 4 {
            self.asm.logic(Logic::Ands, size(bytes), ZR, r, r, Shift::Lsl, 0)
        } else {
            self.asm.add_sub(AddSub::Adds, Size::W, ZR, ZR, r, Shift::Lsl, 32 - 8 * u32::from(bytes))
        }
    }

    pub(super) fn double_shift(&mut self, insn: &Insn) -> Result {
        let bytes = insn.opsize;
        let bits = 8 * u32::from(bytes);
        let left = insn.op == Op::Shld;
        let [to, from, _] = insn.operands;
        let known = static_count(insn, 2);
        let v = self.value(to, bytes, V)?;
        if known == Some(0) {
            return self.write(to, bytes, v);
        }
        let want = self.after & Flags::ALL;
        self.zero_extend(V, v, bytes)?;
        let fill = self.value(from, bytes, ADDR2)?;
        self.count(insn, 2)?;
        if bytes == 8 {
            // The other register is turned by one first, so that a count of zero takes none of it.
            if left {
                self.asm.shift_imm(ShiftImm::Lsr, Size::X, ADDR2, fill, 1)?;
                self.asm.eor_imm(Size::X, ADDR, N, 63)?;
                self.asm.dp2(Dp2::Lsrv, Size::X, ADDR2, ADDR2, ADDR);
                self.asm.dp2(Dp2::Lslv, Size::X, R, V, N);
                self.asm.add_sub(AddSub::Sub, Size::X, C, ZR, N, Shift::Lsl, 0)?;
                self.asm.dp2(Dp2::Lsrv, Size::X, C, V, C);
            } else {
                self.asm.shift_imm(ShiftImm::Lsl, Size::X, ADDR2, fill, 1)?;
                self.asm.eor_imm(Size::X, ADDR, N, 63)?;
                self.asm.dp2(Dp2::Lslv, Size::X, ADDR2, ADDR2, ADDR);
                self.asm.dp2(Dp2::Lsrv, Size::X, R, V, N);
                self.asm.sub_imm(Size::X, C, N, 1)?;
                self.asm.dp2(Dp2::Lsrv, Size::X, C, V, C);
            }
            self.or(R, ADDR2)?;
        } else {
            // The pieces end to end in one register: value, fill and for words the value again.
            let all = ADDR;
            self.zero_extend(ADDR2, fill, bytes)?;
            if bytes == 2 {
                self.asm.shift_imm(ShiftImm::Lsl, Size::X, all, V, 32)?;
                self.asm.logic(Logic::Orr, Size::X, all, all, ADDR2, Shift::Lsl, 16)?;
                self.or(all, V)?;
            } else {
                let (high, low) = if left { (V, ADDR2) } else { (ADDR2, V) };
                self.asm.logic(Logic::Orr, Size::X, all, low, high, Shift::Lsl, 32)?;
            }
            if left {
                let top: u64 = if bytes == 2 { 48 } else { 64 };
                self.asm.mov_imm(Size::X, O, 32)?;
                self.asm.add_sub(AddSub::Sub, Size::X, O, O, N, Shift::Lsl, 0)?;
                self.asm.dp2(Dp2::Lsrv, Size::X, R, all, O);
                self.asm.mov_imm(Size::X, O, top)?;
                self.asm.add_sub(AddSub::Sub, Size::X, O, O, N, Shift::Lsl, 0)?;
                self.asm.dp2(Dp2::Lsrv, Size::X, C, all, O);
            } else {
                self.asm.dp2(Dp2::Lsrv, Size::X, R, all, N);
                self.asm.sub_imm(Size::X, O, N, 1)?;
                self.asm.dp2(Dp2::Lsrv, Size::X, C, all, O);
            }
        }
        self.bit_of(C, C, 0)?;
        self.asm.logic(Logic::Eor, Size::X, O, R, V, Shift::Lsl, 0)?;
        self.bit_of(O, O, bits - 1)?;
        self.write(to, bytes, R)?;
        self.shift_flags(known.is_some(), Flags::ALL, want, bytes)
    }
}
