//! Moves, arithmetic, logic, shifts, multiply, divide and bit instructions.

use super::{Done, Step, Stop};
use crate::flags::{self, extend, mask, Shift, AF, CF, DF, IF, OF, PF, SF, STATUS, ZF};
use crate::insn::{Op, Operand};
use crate::state::{Access, Fault, Mode, RAX, RBX, RCX, RDX};

impl Step<'_> {
    /// Moving data and flags.
    pub(super) fn data(&mut self) -> Option<Done> {
        use Op::*;
        Some(match self.insn.op {
            Mov | Movnti => self.mov(),
            Movzx => self.get(1).and_then(|v| self.set(0, v)),
            Movsx | Movsxd => self.sign_extend(),
            Lea => match self.insn.operands[1] {
                Operand::Mem { at, .. } => self.set(0, self.offset(&at)),
                _ => Err(Fault::Ud.into()),
            },
            Xchg => self.exchange(),
            Cmovcc => self.conditional_move(),
            Setcc => self.set(0, flags::condition(self.insn.cc, self.cpu.flags).into()),
            Bswap => self.byte_swap(),
            Xlat => self.translate_byte(),
            Cbw => {
                let half = self.insn.opsize / 2;
                let v = extend(self.reg(RAX, half), half) as u64;
                self.set_reg(RAX, self.insn.opsize, v);
                Ok(())
            }
            Cwd => {
                let size = self.insn.opsize;
                let negative = extend(self.reg(RAX, size), size) < 0;
                self.set_reg(RDX, size, if negative { u64::MAX } else { 0 });
                Ok(())
            }
            Lahf => {
                let v = self.cpu.flags & (SF | ZF | AF | PF | CF) | 2;
                self.cpu.gpr[RAX] = self.cpu.gpr[RAX] & !0xff00 | v << 8;
                Ok(())
            }
            Sahf => {
                flags::put(&mut self.cpu.flags, SF | ZF | AF | PF | CF, self.cpu.gpr[RAX] >> 8);
                Ok(())
            }
            Clc | Stc => {
                self.set_flag(CF, self.insn.op == Stc);
                Ok(())
            }
            Cmc => {
                self.cpu.flags ^= CF;
                Ok(())
            }
            Cld | Std => {
                self.set_flag(DF, self.insn.op == Std);
                Ok(())
            }
            Cli | Sti => self.interrupt_flag(self.insn.op == Sti),
            Nop | Pause => Ok(()),
            _ => return None,
        })
    }

    /// Loading a segment register needs descriptors except in real mode.
    fn mov(&mut self) -> Done {
        match self.insn.operands[0] {
            Operand::Seg(n) if self.mode == Mode::Real16 => {
                let selector = self.get(1)? as u16;
                let seg = &mut self.cpu.seg[usize::from(n)];
                seg.selector = selector;
                seg.base = u64::from(selector) << 4;
                Ok(())
            }
            Operand::Seg(_) => Err(Stop::Unsupported(Op::Mov)),
            _ => {
                let v = self.get(1)?;
                self.set(0, v)
            }
        }
    }

    fn sign_extend(&mut self) -> Done {
        let from = match self.insn.operands[1] {
            Operand::Reg { size, .. } | Operand::Mem { size, .. } => size,
            _ => 1,
        };
        let v = self.get(1)?;
        self.set(0, extend(v, from) as u64)
    }

    fn exchange(&mut self) -> Done {
        let a = self.get_to_change(0)?;
        let b = self.get_to_change(1)?;
        // Memory first, so that a fault leaves the register alone.
        let memory_is_second = matches!(self.insn.operands[1], Operand::Mem { .. });
        if memory_is_second {
            self.set(1, a)?;
            self.set(0, b)
        } else {
            self.set(0, b)?;
            self.set(1, a)
        }
    }

    /// The source is read and a 32-bit destination is written even when the condition fails.
    fn conditional_move(&mut self) -> Done {
        let source = self.get(1)?;
        let keep = self.get(0)?;
        let v = if flags::condition(self.insn.cc, self.cpu.flags) { source } else { keep };
        self.set(0, v)
    }

    fn byte_swap(&mut self) -> Done {
        let v = self.get(0)?;
        let v = match self.insn.opsize {
            8 => v.swap_bytes(),
            4 => u64::from((v as u32).swap_bytes()),
            // Undefined with 16 bits; Intel's processors write zero.
            _ => 0,
        };
        self.set(0, v)
    }

    fn translate_byte(&mut self) -> Done {
        let offset = self.cpu.gpr[RBX].wrapping_add(self.reg(RAX, 1)) & mask(self.insn.adsize);
        let seg = self.insn.seg.filter(|&s| self.mode != Mode::Long64 || s >= 4).unwrap_or(3);
        let v = self.load(self.linear(seg, offset), 1, Access::Read)?;
        self.set_reg(RAX, 1, v);
        Ok(())
    }

    fn interrupt_flag(&mut self, on: bool) -> Done {
        let privilege = self.cpu.seg[crate::state::CS].selector & 3;
        let allowed = self.mode == Mode::Real16 || u64::from(privilege) <= (self.cpu.flags & flags::IOPL) >> 12;
        if !allowed {
            return Err(Fault::Gp(0).into());
        }
        self.set_flag(IF, on);
        Ok(())
    }

    /// Arithmetic and logic.
    pub(super) fn integer(&mut self) -> Option<Done> {
        use Op::*;
        Some(match self.insn.op {
            Add | Or | Adc | Sbb | And | Sub | Xor | Cmp | Test => self.binary(),
            Inc | Dec | Neg | Not => self.unary(),
            Rol => self.shift(Shift::Rol),
            Ror => self.shift(Shift::Ror),
            Rcl => self.shift(Shift::Rcl),
            Rcr => self.shift(Shift::Rcr),
            Shl => self.shift(Shift::Shl),
            Shr => self.shift(Shift::Shr),
            Sar => self.shift(Shift::Sar),
            Shld | Shrd => self.double_shift(),
            Mul => self.multiply(false),
            Imul if self.insn.operands[1] == Operand::None => self.multiply(true),
            Imul => self.multiply_into(),
            Div => self.divide(false),
            Idiv => self.divide(true),
            Bt | Bts | Btr | Btc => self.bit_test(),
            // Without BMI1 or LZCNT, which CPUID will not offer, F3 is ignored on these two.
            Bsf | Tzcnt => self.bit_scan(false),
            Bsr | Lzcnt => self.bit_scan(true),
            Popcnt => self.population(),
            Xadd => self.exchange_add(),
            Cmpxchg => self.compare_exchange(),
            Cmpxchg8b => self.compare_exchange_pair(),
            _ => return None,
        })
    }

    fn binary(&mut self) -> Done {
        use Op::*;
        let (op, size) = (self.insn.op, self.insn.opsize);
        let writes = !matches!(op, Cmp | Test);
        let a = if writes { self.get_to_change(0)? } else { self.get(0)? };
        let b = self.get(1)?;
        let carry = self.flag(CF);
        let (r, f) = match op {
            Add => flags::add(a, b, false, size),
            Adc => flags::add(a, b, carry, size),
            Sub | Cmp => flags::sub(a, b, false, size),
            Sbb => flags::sub(a, b, carry, size),
            Or => (a | b, flags::logic(a | b, size)),
            Xor => (a ^ b, flags::logic(a ^ b, size)),
            _ => (a & b, flags::logic(a & b, size)),
        };
        if writes {
            self.set(0, r)?;
        }
        flags::put(&mut self.cpu.flags, STATUS, f);
        Ok(())
    }

    fn unary(&mut self) -> Done {
        let (op, size) = (self.insn.op, self.insn.opsize);
        let a = self.get_to_change(0)?;
        let (r, f, changed) = match op {
            // INC and DEC keep CF.
            Op::Inc => {
                let (r, f) = flags::add(a, 1, false, size);
                (r, f, STATUS & !CF)
            }
            Op::Dec => {
                let (r, f) = flags::sub(a, 1, false, size);
                (r, f, STATUS & !CF)
            }
            Op::Neg => {
                let (r, f) = flags::sub(0, a, false, size);
                (r, f, STATUS)
            }
            _ => (!a, 0, 0),
        };
        self.set(0, r)?;
        flags::put(&mut self.cpu.flags, changed, f);
        Ok(())
    }

    fn shift(&mut self, kind: Shift) -> Done {
        let count = match self.insn.operands[1] {
            Operand::Imm(n) => n,
            _ => self.reg(RCX, 1),
        };
        let v = self.get_to_change(0)?;
        let s = flags::shift(kind, v, count, self.flag(CF), self.insn.opsize);
        // Written even for a count of zero, which clears the top of a 32-bit register.
        self.set(0, s.value)?;
        flags::put(&mut self.cpu.flags, s.changed, s.flags);
        Ok(())
    }

    fn double_shift(&mut self) -> Done {
        let count = match self.insn.operands[2] {
            Operand::Imm(n) => n,
            _ => self.reg(RCX, 1),
        };
        let v = self.get_to_change(0)?;
        let fill = self.get(1)?;
        let s = flags::double_shift(self.insn.op == Op::Shld, v, fill, count, self.insn.opsize);
        self.set(0, s.value)?;
        flags::put(&mut self.cpu.flags, s.changed, s.flags);
        Ok(())
    }

    /// CF and OF say whether the upper half of a product matters; the rest are undefined.
    fn product_flags(&mut self, long: bool) {
        self.set_flag(CF, long);
        self.set_flag(OF, long);
    }

    /// MUL and the one-operand IMUL: the accumulator times the operand, into AX or rDX:rAX.
    fn multiply(&mut self, signed: bool) -> Done {
        let size = self.insn.opsize;
        let a = self.reg(RAX, size);
        let b = self.get(0)?;
        let product = if signed {
            (i128::from(extend(a, size)) * i128::from(extend(b, size))) as u128
        } else {
            u128::from(a) * u128::from(b)
        };
        let low = product as u64 & mask(size);
        let high = (product >> (8 * u32::from(size))) as u64 & mask(size);
        if size == 1 {
            self.set_reg(RAX, 2, high << 8 | low);
        } else {
            self.set_reg(RAX, size, low);
            self.set_reg(RDX, size, high);
        }
        let fits = if signed { product as i128 == i128::from(extend(low, size)) } else { high == 0 };
        self.product_flags(!fits);
        Ok(())
    }

    /// The two and three-operand IMUL.
    fn multiply_into(&mut self) -> Done {
        let size = self.insn.opsize;
        let three = self.insn.operands[2] != Operand::None;
        let a = self.get(if three { 1 } else { 0 })?;
        let b = self.get(if three { 2 } else { 1 })?;
        let product = i128::from(extend(a, size)) * i128::from(extend(b, size));
        let low = product as u64 & mask(size);
        self.set(0, low)?;
        self.product_flags(product != i128::from(extend(low, size)));
        Ok(())
    }

    /// AX or rDX:rAX by the operand; #DE for zero or a quotient that does not fit.
    fn divide(&mut self, signed: bool) -> Done {
        let size = self.insn.opsize;
        let bits = 8 * u32::from(size);
        let divisor = self.get(0)?;
        let dividend = if size == 1 {
            u128::from(self.reg(RAX, 2))
        } else {
            u128::from(self.reg(RDX, size)) << bits | u128::from(self.reg(RAX, size))
        };
        if divisor == 0 {
            return Err(Fault::De.into());
        }
        let (quotient, remainder) = if signed {
            let spare = 128 - 2 * bits;
            let dividend = (dividend << spare) as i128 >> spare;
            let divisor = i128::from(extend(divisor, size));
            let q = dividend.checked_div(divisor).ok_or(Fault::De)?;
            if q != i128::from(extend(q as u64, size)) {
                return Err(Fault::De.into());
            }
            (q as u64, (dividend % divisor) as u64)
        } else {
            let q = dividend / u128::from(divisor);
            if q > u128::from(mask(size)) {
                return Err(Fault::De.into());
            }
            (q as u64, (dividend % u128::from(divisor)) as u64)
        };
        if size == 1 {
            self.set_reg(RAX, 2, (remainder & 0xff) << 8 | quotient & 0xff);
        } else {
            self.set_reg(RAX, size, quotient);
            self.set_reg(RDX, size, remainder);
        }
        Ok(())
    }

    /// BT and friends. With a register for the bit's number and memory for the string, the number
    /// is signed and reaches beyond the operand.
    fn bit_test(&mut self) -> Done {
        let (op, size) = (self.insn.op, self.insn.opsize);
        let bits = 8 * i64::from(size);
        let number = self.get(1)?;
        let why = if op == Op::Bt { Access::Read } else { Access::ReadForWrite };
        let mut target = self.insn.operands[0];
        if let (Operand::Mem { mut at, size }, Operand::Reg { .. }) = (target, self.insn.operands[1]) {
            let words = extend(number, size).div_euclid(bits);
            // The displacement is added within the address size.
            at.disp = at.disp.wrapping_add(words.wrapping_mul(size.into()));
            target = Operand::Mem { at, size };
        }
        let v = self.get_for(target, why)?;
        let bit = 1u64 << (number % bits as u64);
        let r = match op {
            Op::Bt => None,
            Op::Bts => Some(v | bit),
            Op::Btr => Some(v & !bit),
            _ => Some(v ^ bit),
        };
        if let Some(r) = r {
            self.put(target, r)?;
        }
        self.set_flag(CF, v & bit != 0);
        Ok(())
    }

    /// A source of zero sets ZF and leaves the destination alone, as both makers' processors do.
    fn bit_scan(&mut self, from_top: bool) -> Done {
        let v = self.get(1)?;
        self.set_flag(ZF, v == 0);
        if v != 0 {
            let n = if from_top { 63 - v.leading_zeros() } else { v.trailing_zeros() };
            self.set(0, n.into())?;
        }
        Ok(())
    }

    fn population(&mut self) -> Done {
        let v = self.get(1)?;
        self.set(0, v.count_ones().into())?;
        flags::put(&mut self.cpu.flags, STATUS, if v == 0 { ZF } else { 0 });
        Ok(())
    }

    fn exchange_add(&mut self) -> Done {
        let size = self.insn.opsize;
        let a = self.get_to_change(0)?;
        let b = self.get(1)?;
        let (sum, f) = flags::add(a, b, false, size);
        if matches!(self.insn.operands[0], Operand::Mem { .. }) {
            self.set(0, sum)?;
            self.set(1, a)?;
        } else {
            // With one register twice, the sum wins.
            self.set(1, a)?;
            self.set(0, sum)?;
        }
        flags::put(&mut self.cpu.flags, STATUS, f);
        Ok(())
    }

    /// Flags as of the accumulator less the destination. Memory is written either way.
    fn compare_exchange(&mut self) -> Done {
        let size = self.insn.opsize;
        let old = self.get_to_change(0)?;
        let new = self.get(1)?;
        let expected = self.reg(RAX, size);
        let (_, f) = flags::sub(expected, old, false, size);
        if expected == old {
            self.set(0, new)?;
        } else {
            if matches!(self.insn.operands[0], Operand::Mem { .. }) {
                self.set(0, old)?;
            }
            self.set_reg(RAX, size, old);
        }
        flags::put(&mut self.cpu.flags, STATUS, f);
        Ok(())
    }

    /// CMPXCHG8B, and CMPXCHG16B with REX.W: only ZF changes.
    fn compare_exchange_pair(&mut self) -> Done {
        let Operand::Mem { at, .. } = self.insn.operands[0] else { return Err(Fault::Ud.into()) };
        let half: u8 = if self.insn.opsize == 8 { 8 } else { 4 };
        let low = self.linear(at.seg, self.offset(&at));
        if half == 8 && !low.is_multiple_of(16) {
            return Err(Fault::Gp(0).into());
        }
        let high = self.linear(at.seg, self.offset(&at).wrapping_add(half.into()) & mask(self.insn.adsize));
        let old = (self.load(low, half, Access::ReadForWrite)?, self.load(high, half, Access::ReadForWrite)?);
        let equal = old == (self.reg(RAX, half), self.reg(RDX, half));
        let new = if equal { (self.reg(RBX, half), self.reg(RCX, half)) } else { old };
        // Both halves were checked for writing above.
        self.store(low, half, new.0)?;
        self.store(high, half, new.1)?;
        if !equal {
            self.set_reg(RAX, half, old.0);
            self.set_reg(RDX, half, old.1);
        }
        self.set_flag(ZF, equal);
        Ok(())
    }
}
