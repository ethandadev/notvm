//! Packed integers, in MMX and XMM registers alike.

use super::{build, element, replace, signed, Step};
use crate::decode::sse::{Vector, V};
use crate::flags::{self, CF, STATUS, ZF};
use crate::interp::Stop;

fn saturate_signed(v: i64, bits: u32) -> u64 {
    v.clamp(-(1 << (bits - 1)), (1 << (bits - 1)) - 1) as u64
}

fn saturate_unsigned(v: i64, bits: u32) -> u64 {
    v.clamp(0, (1 << bits) - 1) as u64
}

/// The element size of an operation that treats each element by itself, in bits.
fn lane(op: V) -> u32 {
    use V::*;
    match op {
        Paddb | Psubb | Paddsb | Psubsb | Paddusb | Psubusb | Pcmpeqb | Pcmpgtb | Pavgb | Pminub | Pmaxub | Pminsb
        | Pmaxsb | Psignb | Pabsb => 8,
        Paddd | Psubd | Pcmpeqd | Pcmpgtd | Pminsd | Pmaxsd | Pminud | Pmaxud | Pmulld | Psignd | Pabsd | Psrld
        | Psrad | Pslld => 32,
        Paddq | Psubq | Pcmpeqq | Pcmpgtq | Psrlq | Psllq => 64,
        _ => 16,
    }
}

/// One element of an operation on elements in matching places.
fn pair(op: V, x: u128, y: u128, i: u32, bits: u32) -> u64 {
    use V::*;
    let (a, b) = (element(x, i, bits), element(y, i, bits));
    let (s, t) = (signed(x, i, bits), signed(y, i, bits));
    let all = |yes: bool| if yes { u64::MAX } else { 0 };
    match op {
        Paddb | Paddw | Paddd | Paddq => a.wrapping_add(b),
        Psubb | Psubw | Psubd | Psubq => a.wrapping_sub(b),
        Paddsb | Paddsw => saturate_signed(s + t, bits),
        Psubsb | Psubsw => saturate_signed(s - t, bits),
        Paddusb | Paddusw => saturate_unsigned((a + b) as i64, bits),
        Psubusb | Psubusw => saturate_unsigned(a as i64 - b as i64, bits),
        Pcmpeqb | Pcmpeqw | Pcmpeqd | Pcmpeqq => all(a == b),
        Pcmpgtb | Pcmpgtw | Pcmpgtd | Pcmpgtq => all(s > t),
        Pavgb | Pavgw => (a + b + 1) >> 1,
        Pminub | Pminuw | Pminud => a.min(b),
        Pmaxub | Pmaxuw | Pmaxud => a.max(b),
        Pminsb | Pminsw | Pminsd => s.min(t) as u64,
        Pmaxsb | Pmaxsw | Pmaxsd => s.max(t) as u64,
        Pmullw | Pmulld => a.wrapping_mul(b),
        Pmulhw => ((s * t) >> 16) as u64,
        Pmulhuw => (a * b) >> 16,
        // The product's bits 14 and up, rounded.
        Pmulhrsw => ((((s * t) >> 14) + 1) >> 1) as u64,
        Psignb | Psignw | Psignd => match t.signum() {
            -1 => a.wrapping_neg(),
            0 => 0,
            _ => a,
        },
        _ => t.unsigned_abs(),
    }
}

impl Step<'_> {
    /// Whether `v` was one of these.
    pub(super) fn integers(&mut self, v: Vector) -> Result<bool, Stop> {
        use V::*;
        let width = self.width();
        match v.op {
            Paddb | Paddw | Paddd | Paddq | Psubb | Psubw | Psubd | Psubq | Paddsb | Paddsw | Psubsb | Psubsw
            | Paddusb | Paddusw | Psubusb | Psubusw | Pcmpeqb | Pcmpeqw | Pcmpeqd | Pcmpeqq | Pcmpgtb | Pcmpgtw
            | Pcmpgtd | Pcmpgtq | Pavgb | Pavgw | Pminub | Pminuw | Pminud | Pmaxub | Pmaxuw | Pmaxud | Pminsb
            | Pminsw | Pminsd | Pmaxsb | Pmaxsw | Pmaxsd | Pmullw | Pmulld | Pmulhw | Pmulhuw | Pmulhrsw | Psignb
            | Psignw | Psignd | Pabsb | Pabsw | Pabsd => {
                let (a, b) = (self.read_vector(0)?, self.read_vector(1)?);
                let bits = lane(v.op);
                let value = build(8 * width / bits, bits, |i| pair(v.op, a, b, i, bits));
                self.write_vector(0, value)?;
            }
            Pand | Pandn | Por | Pxor => {
                let (a, b) = (self.read_vector(0)?, self.read_vector(1)?);
                let value = match v.op {
                    Pand => a & b,
                    Pandn => !a & b,
                    Por => a | b,
                    _ => a ^ b,
                };
                self.write_vector(0, value)?;
            }
            Psrlw | Psrld | Psrlq | Psraw | Psrad | Psllw | Pslld | Psllq => {
                // The count is all of the low 64 bits of a register, or the immediate.
                let (a, b) = (self.read_vector(0)?, self.read_vector(1)?);
                let count = b as u64;
                let bits = lane(v.op);
                let value = build(8 * width / bits, bits, |i| match v.op {
                    Psraw | Psrad => (signed(a, i, bits) >> count.min(u64::from(bits - 1))) as u64,
                    _ if count >= u64::from(bits) => 0,
                    Psllw | Pslld | Psllq => element(a, i, bits) << count,
                    _ => element(a, i, bits) >> count,
                });
                self.write_vector(0, value)?;
            }
            Psrldq | Pslldq => {
                let a = self.read_vector(0)?;
                let by = 8 * u32::from(self.immediate().min(16));
                let value = if v.op == Psrldq { a.checked_shr(by) } else { a.checked_shl(by) };
                self.write_vector(0, value.unwrap_or(0))?;
            }
            _ => return self.rearranging(v),
        }
        Ok(true)
    }

    /// The operations whose elements come from other places.
    fn rearranging(&mut self, v: Vector) -> Result<bool, Stop> {
        use V::*;
        let width = self.width();
        let value = match v.op {
            Pmuludq | Pmuldq | Pmaddwd | Pmaddubsw | Psadbw | Packsswb | Packuswb | Packssdw | Packusdw | Punpcklbw
            | Punpcklwd | Punpckldq | Punpcklqdq | Punpckhbw | Punpckhwd | Punpckhdq | Punpckhqdq | Phaddw | Phaddd
            | Phaddsw | Phsubw | Phsubd | Phsubsw | Pshufb | Palignr | Mpsadbw | Pblendw | Pblendvb => {
                let (a, b) = (self.read_vector(0)?, self.read_vector(1)?);
                self.of_two(v.op, a, b, width)
            }
            Pshufw | Pshufd | Pshufhw | Pshuflw => {
                let b = self.read_vector(1)?;
                let order = u32::from(self.immediate());
                let chosen = |i: u32| order >> (2 * i) & 3;
                match v.op {
                    Pshufd => build(4, 32, |i| element(b, chosen(i), 32)),
                    Pshufw => build(4, 16, |i| element(b, chosen(i), 16)),
                    Pshuflw => build(8, 16, |i| element(b, if i < 4 { chosen(i) } else { i }, 16)),
                    _ => build(8, 16, |i| element(b, if i < 4 { i } else { 4 + chosen(i - 4) }, 16)),
                }
            }
            Pmovsxbw | Pmovsxbd | Pmovsxbq | Pmovsxwd | Pmovsxwq | Pmovsxdq => {
                let b = self.read_vector(1)?;
                let (from, to) = extension(v.op);
                build(128 / to, to, |i| signed(b, i, from) as u64)
            }
            Pmovzxbw | Pmovzxbd | Pmovzxbq | Pmovzxwd | Pmovzxwq | Pmovzxdq => {
                let b = self.read_vector(1)?;
                let (from, to) = extension(v.op);
                build(128 / to, to, |i| element(b, i, from))
            }
            Phminposuw => {
                let b = self.read_vector(1)?;
                // The first of the smallest, and where it is.
                let (i, least) = (0..8).map(|i| (i, element(b, i, 16))).min_by_key(|&(_, x)| x).unwrap_or_default();
                u128::from(least) | u128::from(i) << 16
            }
            Ptest => {
                let (a, b) = (self.read_vector(0)?, self.read_vector(1)?);
                let set = if a & b == 0 { ZF } else { 0 } | if !a & b == 0 { CF } else { 0 };
                flags::put(&mut self.cpu.flags, STATUS, set);
                return Ok(true);
            }
            Pinsrb | Pinsrw | Pinsrd | Pinsrq => {
                let (a, b) = (self.read_vector(0)?, self.read_vector(1)?);
                let bits = match v.op {
                    Pinsrb => 8,
                    Pinsrw => 16,
                    Pinsrd => 32,
                    _ => 64,
                };
                let i = u32::from(self.immediate()) % (8 * width / bits);
                replace(a, i, bits, element(b, 0, bits))
            }
            Pextrb | Pextrw | Pextrd | Pextrq => {
                let b = self.read_vector(1)?;
                let bits = match v.op {
                    Pextrb => 8,
                    Pextrw => 16,
                    Pextrd => 32,
                    _ => 64,
                };
                // PEXTRW to a register has its MMX or XMM source in the same place.
                let source = if matches!(self.insn.operands[1], crate::insn::Operand::Mmx(_)) { 8 } else { 16 };
                element(b, u32::from(self.immediate()) % (8 * source / bits), bits).into()
            }
            _ => return Ok(false),
        };
        self.write_vector(0, value)?;
        Ok(true)
    }

    fn of_two(&self, op: V, a: u128, b: u128, width: u32) -> u128 {
        use V::*;
        let size = 8 * width;
        let imm = u32::from(self.immediate());
        match op {
            Pmuludq => build(width / 8, 64, |i| element(a, 2 * i, 32) * element(b, 2 * i, 32)),
            Pmuldq => build(2, 64, |i| (signed(a, 2 * i, 32) * signed(b, 2 * i, 32)) as u64),
            Pmaddwd => build(size / 32, 32, |i| {
                let product = |j| signed(a, j, 16) * signed(b, j, 16);
                (product(2 * i) + product(2 * i + 1)) as u64
            }),
            // The first operand's bytes are unsigned, the second's signed.
            Pmaddubsw => build(size / 16, 16, |i| {
                let product = |j| element(a, j, 8) as i64 * signed(b, j, 8);
                saturate_signed(product(2 * i) + product(2 * i + 1), 16)
            }),
            Psadbw => {
                build(width / 8, 64, |i| (8 * i..8 * i + 8).map(|j| element(a, j, 8).abs_diff(element(b, j, 8))).sum())
            }
            Packsswb | Packuswb | Packssdw | Packusdw => {
                let from = if matches!(op, Packssdw | Packusdw) { 32 } else { 16 };
                let count = size / from;
                build(2 * count, from / 2, |i| {
                    let v = if i < count { signed(a, i, from) } else { signed(b, i - count, from) };
                    if matches!(op, Packuswb | Packusdw) {
                        saturate_unsigned(v, from / 2)
                    } else {
                        saturate_signed(v, from / 2)
                    }
                })
            }
            Punpcklbw | Punpcklwd | Punpckldq | Punpcklqdq | Punpckhbw | Punpckhwd | Punpckhdq | Punpckhqdq => {
                let bits = match op {
                    Punpcklbw | Punpckhbw => 8,
                    Punpcklwd | Punpckhwd => 16,
                    Punpckldq | Punpckhdq => 32,
                    _ => 64,
                };
                let count = size / bits;
                let high = matches!(op, Punpckhbw | Punpckhwd | Punpckhdq | Punpckhqdq);
                let from = if high { count / 2 } else { 0 };
                build(count, bits, |i| element(if i % 2 == 0 { a } else { b }, from + i / 2, bits))
            }
            // Neighbours: of the first operand in the low half, of the second in the high.
            Phaddw | Phaddd | Phaddsw | Phsubw | Phsubd | Phsubsw => {
                let bits = if matches!(op, Phaddd | Phsubd) { 32 } else { 16 };
                let count = size / bits;
                build(count, bits, |i| {
                    let from = if i < count / 2 { a } else { b };
                    let j = i % (count / 2) * 2;
                    let (x, y) = (signed(from, j, bits), signed(from, j + 1, bits));
                    match op {
                        Phaddw | Phaddd => x.wrapping_add(y) as u64,
                        Phaddsw => saturate_signed(x + y, bits),
                        Phsubsw => saturate_signed(x - y, bits),
                        _ => x.wrapping_sub(y) as u64,
                    }
                })
            }
            Pshufb => build(width, 8, |i| {
                let from = element(b, i, 8) as u32;
                if from & 0x80 != 0 {
                    0
                } else {
                    element(a, from % width, 8)
                }
            }),
            // The first operand above the second, shifted down by the immediate's bytes.
            Palignr => build(width, 8, |i| match i + imm {
                j if j < width => element(b, j, 8),
                j if j < 2 * width => element(a, j - width, 8),
                _ => 0,
            }),
            // Eight sums of four absolute differences, against one group of the second operand.
            Mpsadbw => build(8, 16, |i| {
                let (from_a, from_b) = ((imm >> 2 & 1) * 4, (imm & 3) * 4);
                (0..4).map(|k| element(a, from_a + i + k, 8).abs_diff(element(b, from_b + k, 8))).sum()
            }),
            Pblendw => build(8, 16, |i| element(if imm >> i & 1 != 0 { b } else { a }, i, 16)),
            _ => {
                let mask = self.cpu.xmm[0];
                build(16, 8, |i| element(if element(mask, i, 8) & 0x80 != 0 { b } else { a }, i, 8))
            }
        }
    }
}

/// From how many bits to how many PMOVSX and PMOVZX widen.
fn extension(op: V) -> (u32, u32) {
    use V::*;
    match op {
        Pmovsxbw | Pmovzxbw => (8, 16),
        Pmovsxbd | Pmovzxbd => (8, 32),
        Pmovsxbq | Pmovzxbq => (8, 64),
        Pmovsxwd | Pmovzxwd => (16, 32),
        Pmovsxwq | Pmovzxwq => (16, 64),
        _ => (32, 64),
    }
}
