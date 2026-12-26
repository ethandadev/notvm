//! Floating-point arithmetic, comparisons, shuffles and conversions.

use core::cmp::Ordering;

use super::float::{Env, Format, Round, F32, F64, MASKS};
use super::{build, element, replace, signed, Step};
use crate::decode::sse::{Shape, Vector, V};
use crate::flags::{self, CF, PF, STATUS, ZF};
use crate::interp::{Done, Stop};
use crate::state::Fault;

/// The elements of a shape: their format, their bits and how many are worked on.
fn shape(s: Shape) -> (Format, u32, u32) {
    match s {
        Shape::Ps | Shape::None => (F32, 32, 4),
        Shape::Pd => (F64, 64, 2),
        Shape::Ss => (F32, 32, 1),
        Shape::Sd => (F64, 64, 1),
    }
}

impl Step<'_> {
    fn env(&self) -> Env {
        Env::new(self.cpu.mxcsr)
    }

    /// Put what was signalled into MXCSR, and fault if any of it is unmasked: then nothing else of
    /// the instruction happens.
    fn signal(&mut self, env: &Env) -> Done {
        let unmasked = !(env.mxcsr >> MASKS) & 0x3f;
        // Invalid, denormal and divide are found before computing; if one of them is taken, what
        // computing would have found is not reported.
        let early = env.flags & 7;
        let report = if early & unmasked != 0 { early } else { env.flags };
        self.cpu.mxcsr |= report;
        if report & unmasked != 0 {
            // An operating system that does not take #XM gets #UD.
            let taken = self.cpu.cr4 & super::OSXMMEXCPT != 0;
            return Err(if taken { Fault::Xm } else { Fault::Ud }.into());
        }
        Ok(())
    }

    /// Signal, then write the first operand.
    fn result(&mut self, env: &Env, value: u128) -> Done {
        self.signal(env)?;
        self.write_vector(0, value)
    }

    /// Whether `v` was one of these.
    pub(super) fn floating(&mut self, v: Vector) -> Result<bool, Stop> {
        use V::*;
        match v.op {
            Add | Sub | Mul | Div | Min | Max | Sqrt => self.arithmetic(v)?,
            Rsqrt | Rcp => {
                let (_, _, count) = shape(v.shape);
                let (a, b) = (self.read_vector(0)?, self.read_vector(1)?);
                let value =
                    (0..count).fold(a, |r, i| replace(r, i, 32, Env::approximate(element(b, i, 32), v.op == Rsqrt)));
                self.write_vector(0, value)?;
            }
            And | Andn | Or | Xor => {
                let (a, b) = (self.read_vector(0)?, self.read_vector(1)?);
                let value = match v.op {
                    And => a & b,
                    Andn => !a & b,
                    Or => a | b,
                    _ => a ^ b,
                };
                self.write_vector(0, value)?;
            }
            Cmp => self.compare(v)?,
            Ucomi | Comi => self.compare_flags(v)?,
            Unpckl | Unpckh => {
                let (_, bits, count) = shape(v.shape);
                let (a, b) = (self.read_vector(0)?, self.read_vector(1)?);
                let from = if v.op == Unpckh { count / 2 } else { 0 };
                let value = build(count, bits, |i| element(if i % 2 == 0 { a } else { b }, from + i / 2, bits));
                self.write_vector(0, value)?;
            }
            Shuf => {
                let (_, bits, count) = shape(v.shape);
                let (a, b) = (self.read_vector(0)?, self.read_vector(1)?);
                let choice = u32::from(self.immediate());
                let wide = count.trailing_zeros();
                // The lower half comes from the first operand, the upper from the second.
                let value = build(count, bits, |i| {
                    element(if i < count / 2 { a } else { b }, choice >> (i * wide) & (count - 1), bits)
                });
                self.write_vector(0, value)?;
            }
            Hadd | Hsub | Addsub => self.across(v)?,
            Round => self.round(v)?,
            Blend | Blendv => {
                let (_, bits, count) = shape(v.shape);
                let (a, b) = (self.read_vector(0)?, self.read_vector(1)?);
                let chosen = if v.op == Blend {
                    let imm = self.immediate();
                    build(count, 1, |i| u64::from(imm >> i & 1))
                } else {
                    let mask = self.cpu.xmm[0];
                    build(count, 1, |i| element(mask, i, bits) >> (bits - 1))
                };
                let value = build(count, bits, |i| element(if chosen >> i & 1 != 0 { b } else { a }, i, bits));
                self.write_vector(0, value)?;
            }
            Dp => self.dot_product(v)?,
            Insertps => {
                let (a, b) = (self.read_vector(0)?, self.read_vector(1)?);
                let imm = u32::from(self.immediate());
                // From memory the element is the one that was read.
                let from = if matches!(self.insn.operands[1], crate::insn::Operand::Mem { .. }) { 0 } else { imm >> 6 };
                let put = replace(a, imm >> 4 & 3, 32, element(b, from, 32));
                self.write_vector(0, build(4, 32, |i| if imm >> i & 1 != 0 { 0 } else { element(put, i, 32) }))?;
            }
            Extractps => {
                let b = self.read_vector(1)?;
                let value = element(b, u32::from(self.immediate()) & 3, 32);
                self.write_vector(0, value.into())?;
            }
            _ => return self.conversion(v),
        }
        Ok(true)
    }

    fn arithmetic(&mut self, v: Vector) -> Done {
        let (f, bits, count) = shape(v.shape);
        let (a, b) = (self.read_vector(0)?, self.read_vector(1)?);
        let mut env = self.env();
        let mut value = a;
        for i in 0..count {
            let (x, y) = (element(a, i, bits), element(b, i, bits));
            let r = match v.op {
                V::Add => env.add(f, x, y),
                V::Sub => env.sub(f, x, y),
                V::Mul => env.mul(f, x, y),
                V::Div => env.div(f, x, y),
                V::Min => env.min_max(f, x, y, false),
                V::Max => env.min_max(f, x, y, true),
                _ => env.sqrt(f, y),
            };
            value = replace(value, i, bits, r);
        }
        self.result(&env, value)
    }

    fn compare(&mut self, v: Vector) -> Done {
        let (f, bits, count) = shape(v.shape);
        let (a, b) = (self.read_vector(0)?, self.read_vector(1)?);
        // Only the low three bits of the predicate count without AVX.
        let predicate = self.immediate() & 7;
        let loud = matches!(predicate & 3, 1 | 2);
        let mut env = self.env();
        let mut value = a;
        for i in 0..count {
            let order = env.compare(f, element(a, i, bits), element(b, i, bits), loud);
            let holds = match predicate & 3 {
                0 => order == Some(Ordering::Equal),
                1 => order == Some(Ordering::Less),
                2 => matches!(order, Some(Ordering::Less | Ordering::Equal)),
                _ => order.is_none(),
            };
            // 4 to 7 are the opposites of 0 to 3.
            let holds = holds != (predicate & 4 != 0);
            value = replace(value, i, bits, if holds { u64::MAX } else { 0 });
        }
        self.result(&env, value)
    }

    fn compare_flags(&mut self, v: Vector) -> Done {
        let (f, bits, _) = shape(v.shape);
        let (a, b) = (self.read_vector(0)?, self.read_vector(1)?);
        let mut env = self.env();
        let order = env.compare(f, element(a, 0, bits), element(b, 0, bits), v.op == V::Comi);
        self.signal(&env)?;
        let set = match order {
            None => ZF | PF | CF,
            Some(Ordering::Less) => CF,
            Some(Ordering::Equal) => ZF,
            Some(Ordering::Greater) => 0,
        };
        flags::put(&mut self.cpu.flags, STATUS, set);
        Ok(())
    }

    /// HADDPS and HSUBPS work on neighbours; ADDSUBPS subtracts in the even places and adds in the
    /// odd ones.
    fn across(&mut self, v: Vector) -> Done {
        let (f, bits, count) = shape(v.shape);
        let (a, b) = (self.read_vector(0)?, self.read_vector(1)?);
        let mut env = self.env();
        let value = build(count, bits, |i| {
            if v.op == V::Addsub {
                let (x, y) = (element(a, i, bits), element(b, i, bits));
                return if i % 2 == 0 { env.sub(f, x, y) } else { env.add(f, x, y) };
            }
            let from = if i < count / 2 { a } else { b };
            let pair = i % (count / 2) * 2;
            let (x, y) = (element(from, pair, bits), element(from, pair + 1, bits));
            if v.op == V::Hadd {
                env.add(f, x, y)
            } else {
                env.sub(f, x, y)
            }
        });
        self.result(&env, value)
    }

    fn round(&mut self, v: Vector) -> Done {
        let (f, bits, count) = shape(v.shape);
        let (a, b) = (self.read_vector(0)?, self.read_vector(1)?);
        let imm = self.immediate();
        let mut env = self.env();
        let round = if imm & 4 != 0 { env.rounding() } else { Round::from_bits(imm.into()) };
        let mut value = a;
        for i in 0..count {
            value = replace(value, i, bits, env.integral(f, element(b, i, bits), round, imm & 8 == 0));
        }
        self.result(&env, value)
    }

    /// DPPS and DPPD: multiply where the high half of the immediate says, add in pairs, and put the
    /// sum where the low half says.
    fn dot_product(&mut self, v: Vector) -> Done {
        let (f, bits, count) = shape(v.shape);
        let (a, b) = (self.read_vector(0)?, self.read_vector(1)?);
        let imm = u32::from(self.immediate());
        let mut env = self.env();
        let mut products = [0; 4];
        for i in 0..count {
            if imm >> (4 + i) & 1 != 0 {
                products[i as usize] = env.mul(f, element(a, i, bits), element(b, i, bits));
            }
        }
        // What the multiplications signal is taken before anything is added.
        if env.flags & !(env.mxcsr >> MASKS) != 0 {
            return self.signal(&env);
        }
        let mut sum = env.add(f, products[0], products[1]);
        if count == 4 {
            let second = env.add(f, products[2], products[3]);
            sum = env.add(f, sum, second);
        }
        let value = build(count, bits, |i| if imm >> i & 1 != 0 { sum } else { 0 });
        self.result(&env, value)
    }

    fn conversion(&mut self, v: Vector) -> Result<bool, Stop> {
        use V::*;
        if !matches!(
            v.op,
            Cvtpi2ps
                | Cvtpi2pd
                | Cvtsi2ss
                | Cvtsi2sd
                | Cvttps2pi
                | Cvttpd2pi
                | Cvttss2si
                | Cvttsd2si
                | Cvtps2pi
                | Cvtpd2pi
                | Cvtss2si
                | Cvtsd2si
                | Cvtps2pd
                | Cvtpd2ps
                | Cvtss2sd
                | Cvtsd2ss
                | Cvtdq2ps
                | Cvtps2dq
                | Cvttps2dq
                | Cvttpd2dq
                | Cvtdq2pd
                | Cvtpd2dq
        ) {
            return Ok(false);
        }
        let source = self.read_vector(1)?;
        let mut env = self.env();
        let round = match v.op {
            Cvttps2pi | Cvttpd2pi | Cvttss2si | Cvttsd2si | Cvttps2dq | Cvttpd2dq => super::float::Round::Zero,
            _ => env.rounding(),
        };
        let value = match v.op {
            Cvtpi2ps => {
                let target = self.read_vector(0)?;
                let low = build(2, 32, |i| env.float_of(F32, signed(source, i, 32)));
                replace(target, 0, 64, low as u64)
            }
            Cvtpi2pd | Cvtdq2pd => build(2, 64, |i| env.float_of(F64, signed(source, i, 32))),
            Cvtsi2ss | Cvtsi2sd => {
                let target = self.read_vector(0)?;
                let size = match self.insn.operands[1] {
                    crate::insn::Operand::Mem { size, .. } | crate::insn::Operand::Reg { size, .. } => size,
                    _ => 4,
                };
                let n = signed(source, 0, 8 * u32::from(size));
                let (f, bits) = if v.op == Cvtsi2ss { (F32, 32) } else { (F64, 64) };
                replace(target, 0, bits, env.float_of(f, n))
            }
            Cvtss2si | Cvttss2si | Cvtsd2si | Cvttsd2si => {
                let (f, bits) = if matches!(v.op, Cvtss2si | Cvttss2si) { (F32, 32) } else { (F64, 64) };
                let to = match self.insn.operands[0] {
                    crate::insn::Operand::Reg { size, .. } => 8 * u32::from(size),
                    _ => 32,
                };
                env.round_to_int(f, element(source, 0, bits), to, round).into()
            }
            Cvtps2pi | Cvttps2pi => build(2, 32, |i| env.round_to_int(F32, element(source, i, 32), 32, round)),
            Cvtps2dq | Cvttps2dq => build(4, 32, |i| env.round_to_int(F32, element(source, i, 32), 32, round)),
            // The two results of the doubles leave the upper half zero.
            Cvtpd2pi | Cvttpd2pi | Cvtpd2dq | Cvttpd2dq => {
                build(2, 32, |i| env.round_to_int(F64, element(source, i, 64), 32, round))
            }
            Cvtdq2ps => build(4, 32, |i| env.float_of(F32, signed(source, i, 32))),
            Cvtps2pd => build(2, 64, |i| env.convert(F32, F64, element(source, i, 32))),
            Cvtpd2ps => build(2, 32, |i| env.convert(F64, F32, element(source, i, 64))),
            Cvtss2sd => {
                let target = self.read_vector(0)?;
                replace(target, 0, 64, env.convert(F32, F64, element(source, 0, 32)))
            }
            _ => {
                let target = self.read_vector(0)?;
                replace(target, 0, 32, env.convert(F64, F32, element(source, 0, 64)))
            }
        };
        self.result(&env, value)?;
        Ok(true)
    }
}
