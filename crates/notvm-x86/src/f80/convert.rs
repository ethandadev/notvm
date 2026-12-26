//! To and from the other formats FLD and FST know: 32-bit and 64-bit floating point, integers and
//! packed decimal.

use super::{round_to, Arg, Class, Env, Format, Rounded, Rounding, F80, INTEGER, INVALID, PRECISION, QUIET};

/// The largest number eighteen decimal digits hold.
const BCD_MAX: u64 = 999_999_999_999_999_999;

/// Extend a narrower number as it is: a signaling NaN stays one, for the operation to find.
fn from_narrow(bits: u64, fraction: u32, exponent: u32) -> Arg {
    let negative = bits >> (fraction + exponent) & 1 != 0;
    let top = (1u64 << exponent) - 1;
    let biased = bits >> fraction & top;
    let part = bits & ((1 << fraction) - 1);
    let bias = (top >> 1) as i32;
    let sign = u16::from(negative) << 15;
    let align = part << (63 - fraction);
    let mut denormal = false;
    let value = if biased == top {
        F80::new(sign | 0x7fff, INTEGER | align)
    } else if biased != 0 {
        F80::new(sign | (biased as i32 - bias + 16383) as u16, INTEGER | align)
    } else if part == 0 {
        F80::zero(negative)
    } else {
        denormal = true;
        let shift = align.leading_zeros();
        let exponent = 1 - bias - shift as i32;
        F80::new(sign | (exponent + 16383) as u16, align << shift)
    };
    Arg { value, denormal }
}

pub fn from_single(bits: u32) -> Arg {
    from_narrow(bits.into(), 23, 8)
}

pub fn from_double(bits: u64) -> Arg {
    from_narrow(bits, 52, 11)
}

/// Round to a narrower format. A NaN keeps the top of its payload and is quieted.
fn to_narrow(v: F80, format: Format, exponent_bits: u32, env: &mut Env) -> u64 {
    let fraction = format.precision - 1;
    let top = (1u64 << exponent_bits) - 1;
    let sign = u64::from(v.negative()) << (fraction + exponent_bits);
    let payload = |s: u64| s >> (63 - fraction) & ((1 << fraction) - 1);
    let infinite = sign | top << fraction;
    match v.class() {
        Class::Zero => sign,
        Class::Infinity => infinite,
        Class::Nan { signaling } => {
            if signaling {
                env.raise(INVALID);
            }
            infinite | payload(v.significand | QUIET)
        }
        Class::Unsupported => {
            env.invalid();
            1 << (fraction + exponent_bits) | top << fraction | 1 << (fraction - 1)
        }
        Class::Finite { exponent, significand } => {
            match round_to(format, v.negative(), exponent, u128::from(significand) << 64, false, env) {
                Rounded::Infinity => infinite,
                Rounded::Finite { exponent, significand } => {
                    let biased = if significand & INTEGER == 0 { 0 } else { (exponent + (top >> 1) as i32) as u64 };
                    sign | biased << fraction | payload(significand)
                }
            }
        }
    }
}

pub fn to_single(v: F80, env: &mut Env) -> u32 {
    to_narrow(v, Format::SINGLE, 8, env) as u32
}

pub fn to_double(v: F80, env: &mut Env) -> u64 {
    to_narrow(v, Format::DOUBLE, 11, env)
}

/// The integer nearest a finite number in the direction asked: its magnitude, whether it is exact
/// and whether it was rounded away from zero. `None` when it does not fit in 64 bits.
pub(super) fn magnitude(
    negative: bool,
    exponent: i32,
    significand: u64,
    rounding: Rounding,
) -> Option<(u64, bool, bool)> {
    if exponent > 63 {
        return None;
    }
    // Fixed point with 64 bits of fraction; anything far below a half is only "not zero".
    let shift = 63 - exponent;
    let wide = u128::from(significand) << 64;
    let (value, sticky) =
        if shift < 128 { (wide >> shift, shift > 0 && wide << (128 - shift) != 0) } else { (0, true) };
    let (mut whole, part) = ((value >> 64) as u64, value as u64);
    let exact = part == 0 && !sticky;
    let up = rounding.raises(negative, whole & 1 != 0, part.into(), 1 << 63, sticky);
    if up {
        whole = whole.checked_add(1)?;
    }
    Some((whole, exact, up))
}

/// The magnitude an integer store takes, at most `limit`; `None` raises invalid.
fn store(v: F80, limit: u64, rounding: Rounding, env: &mut Env) -> Option<u64> {
    let fits = match v.class() {
        Class::Zero => Some((0, true, false)),
        Class::Finite { exponent, significand } => magnitude(v.negative(), exponent, significand, rounding),
        _ => None,
    };
    match fits {
        Some((whole, exact, up)) if whole <= limit => {
            if !exact {
                env.raise(PRECISION);
            }
            env.up = up;
            Some(whole)
        }
        _ => {
            env.raise(INVALID);
            None
        }
    }
}

/// To a signed integer of `bits` bits. What does not fit gives the most negative one.
pub fn to_integer(v: F80, bits: u32, rounding: Rounding, env: &mut Env) -> u64 {
    let smallest = 1u64 << (bits - 1);
    let limit = if v.negative() { smallest } else { smallest - 1 };
    match store(v, limit, rounding, env) {
        Some(m) if v.negative() => m.wrapping_neg(),
        Some(m) => m,
        None => smallest,
    }
}

/// Eighteen packed digits and a sign byte.
pub fn to_bcd(v: F80, env: &mut Env) -> [u8; 10] {
    let rounding = env.rounding;
    let Some(mut m) = store(v, BCD_MAX, rounding, env) else {
        return [0, 0, 0, 0, 0, 0, 0, 0xc0, 0xff, 0xff];
    };
    let mut out = [0; 10];
    for byte in &mut out[..9] {
        let pair = (m % 100) as u8;
        *byte = (pair / 10) << 4 | (pair % 10);
        m /= 100;
    }
    out[9] = u8::from(v.negative()) << 7;
    out
}

/// From packed decimal. Digits above 9 are undefined; they count for their value here.
pub fn from_bcd(bytes: [u8; 10]) -> F80 {
    let mut m = 0u64;
    for &b in bytes[..9].iter().rev() {
        m = m.wrapping_mul(100).wrapping_add(u64::from(b >> 4) * 10 + u64::from(b & 15));
    }
    F80::from_magnitude(bytes[9] & 0x80 != 0, m)
}
