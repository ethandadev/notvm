//! FRNDINT, FPREM and FPREM1, FSCALE and FXTRACT: what takes a number apart.

use super::convert::magnitude;
use super::{nan, nans, round, Arg, Class, Env, Rounding, F80, PRECISION, ZERO_DIVIDE};

/// Round to an integer in the control word's direction, keeping the sign of a zero.
pub fn round_integer(a: Arg, env: &mut Env) -> F80 {
    if let Some(r) = nan(a.value, env) {
        return r;
    }
    let negative = a.value.negative();
    match a.value.class() {
        Class::Finite { exponent, significand } => {
            env.operand(a);
            // From 2^63 up every number is an integer.
            let Some((whole, exact, up)) = magnitude(negative, exponent, significand, env.rounding) else {
                return a.value;
            };
            if !exact {
                env.raise(PRECISION);
            }
            env.up = up;
            F80::from_magnitude(negative, whole)
        }
        _ => a.value,
    }
}

/// What FPREM and FPREM1 leave.
#[derive(Clone, Copy, Debug)]
pub struct Remainder {
    pub value: F80,
    /// The low bits of the quotient, when the reduction is complete.
    pub quotient: u64,
    /// C2: run it again.
    pub incomplete: bool,
}

/// `a` less a multiple of `b`, exactly. FPREM cuts the quotient towards zero and FPREM1 takes the
/// nearest. When the exponents are 64 or more apart only part is done, 32 to 63 bits of it, as
/// Intel's processors do (the manual leaves the number to them).
pub fn remainder(a: Arg, b: Arg, nearest: bool, env: &mut Env) -> Remainder {
    let done = |value| Remainder { value, quotient: 0, incomplete: false };
    if let Some(r) = nans(a.value, b.value, env) {
        return done(r);
    }
    let (x, y) = (a.value.class(), b.value.class());
    if x == Class::Infinity || y == Class::Zero {
        return done(env.invalid());
    }
    env.operand(a);
    env.operand(b);
    let negative = a.value.negative();
    let (Class::Finite { exponent: ea, significand: ma }, Class::Finite { exponent: eb, significand: mb }) = (x, y)
    else {
        // Zero by anything, and anything by infinity, is left as it was; a denormal comes out
        // through the same rounding as every result.
        return done(match x {
            Class::Finite { exponent, significand } => {
                round(negative, exponent, u128::from(significand) << 64, false, 64, env)
            }
            _ => a.value,
        });
    };
    let apart = ea - eb;
    let incomplete = apart >= 64;
    // How many quotient bits below the leading one, and the scale of what is left.
    let (steps, mut scale) = if incomplete {
        let n = 32 + apart % 32;
        (n, ea - n)
    } else {
        (apart, eb)
    };
    let divisor = u128::from(mb);
    let mut left = u128::from(ma);
    let mut quotient = 0u64;
    let mut turned = false;
    if steps >= 0 {
        quotient = (left / divisor) as u64;
        left %= divisor;
        for _ in 0..steps {
            left <<= 1;
            quotient <<= 1;
            if left >= divisor {
                left -= divisor;
                quotient |= 1;
            }
        }
    } else {
        // |a| is below |b|: in units of a's own last bit.
        scale = ea;
    }
    if nearest && !incomplete && steps >= -1 {
        // The divisor in the units of `left`.
        let whole = if steps < 0 { divisor << 1 } else { divisor };
        if left * 2 > whole || (left * 2 == whole && quotient & 1 != 0) {
            left = whole - left;
            quotient = quotient.wrapping_add(1);
            turned = true;
        }
    }
    let value =
        if left == 0 { F80::zero(negative) } else { round(negative != turned, scale + 64, left, false, 64, env) };
    Remainder { value, quotient: if incomplete { 0 } else { quotient }, incomplete }
}

/// `a * 2^trunc(b)`.
pub fn scale(a: Arg, b: Arg, env: &mut Env) -> F80 {
    if let Some(r) = nans(a.value, b.value, env) {
        return r;
    }
    let (x, y) = (a.value.class(), b.value.class());
    let negative = a.value.negative();
    if y == Class::Infinity {
        let down = b.value.negative();
        if (x == Class::Zero && !down) || (x == Class::Infinity && down) {
            return env.invalid();
        }
        env.operand(a);
        return if down { F80::zero(negative) } else { F80::infinity(negative) };
    }
    env.operand(a);
    env.operand(b);
    let Class::Finite { exponent, significand } = x else {
        return a.value;
    };
    let by = match y {
        Class::Finite { exponent, significand } => {
            // Past 2^17 every result has overflowed or gone to zero.
            let whole = magnitude(false, exponent, significand, Rounding::Zero).map_or(u64::MAX, |m| m.0);
            let whole = whole.min(1 << 17) as i32;
            if b.value.negative() {
                -whole
            } else {
                whole
            }
        }
        _ => 0,
    };
    round(negative, exponent + by, u128::from(significand) << 64, false, 64, env)
}

/// FXTRACT: the exponent as a number, and the significand between 1 and 2.
pub fn extract(a: Arg, env: &mut Env) -> (F80, F80) {
    if let Some(r) = nan(a.value, env) {
        return (r, r);
    }
    match a.value.class() {
        Class::Zero => {
            env.raise(ZERO_DIVIDE);
            (F80::infinity(true), a.value)
        }
        Class::Finite { exponent, significand } => {
            env.operand(a);
            let sign = a.value.sign_exponent & 0x8000;
            (F80::from_integer(exponent.into()), F80::new(sign | 0x3fff, significand))
        }
        _ => (F80::infinity(false), a.value),
    }
}
