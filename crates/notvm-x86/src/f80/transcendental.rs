//! The constants, sines, arctangent, exponential and logarithms. Each is summed as a series with
//! 128 bits and rounded once, in the control word's direction, to 64: precision control does not
//! reach these instructions. Intel's processors are less exact, within one unit of this.

use super::wide::Wide;
use super::{nan, nans, round, Arg, Class, Env, F80, ZERO_DIVIDE};

/// pi to 66 bits, times 2^64: what Intel's processors reduce by (manual, "Pi").
const PI_66: u128 = 0x3_243f_6a88_85a3_08d3;

const PI: Wide = Wide { negative: false, exponent: 1, significand: 0xc90f_daa2_2168_c234_c4c6_628b_80dc_1cd1 };
const LOG2_E: Wide = Wide { negative: false, exponent: 0, significand: 0xb8aa_3b29_5c17_f0bb_be87_fed0_691d_3e88 };
const LN_2: Wide = Wide { negative: false, exponent: -1, significand: 0xb172_17f7_d1cf_79ab_c9e3_b398_03f2_f6af };
/// tan(pi/8) and the square root of 2, as far as choosing a range needs.
const TAN_PI_8: (i32, u64) = (-2, 0xd413_cccf_e779_9211);
const ROOT_2: u64 = 0xb504_f333_f9de_6484;

fn wide(exponent: i32, significand: u64) -> Wide {
    Wide::new(false, exponent + 64, significand.into())
}

fn signed(mut v: Wide, negative: bool) -> Wide {
    v.negative ^= negative;
    v
}

/// Round a result that stands for an irrational number, so it is never exact.
fn inexact(v: Wide, env: &mut Env) -> F80 {
    round(v.negative, v.exponent, v.significand, true, 64, env)
}

fn exact(v: Wide, env: &mut Env) -> F80 {
    round(v.negative, v.exponent, v.significand, false, 64, env)
}

/// The constants FLD1 and its neighbours push.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Constant {
    One,
    Log2Ten,
    Log2E,
    Pi,
    Log10Two,
    LnTwo,
    Zero,
}

/// A constant, rounded as the control word says. No exception is raised.
pub fn constant(which: Constant, env: &Env) -> F80 {
    let v = match which {
        Constant::One => return F80::ONE,
        Constant::Zero => return F80::ZERO,
        Constant::Pi => PI,
        Constant::Log2E => LOG2_E,
        Constant::LnTwo => LN_2,
        Constant::Log2Ten => {
            Wide { negative: false, exponent: 1, significand: 0xd49a_784b_cd1b_8afe_492b_f6ff_4daf_db4c }
        }
        Constant::Log10Two => {
            Wide { negative: false, exponent: -2, significand: 0x9a20_9a84_fbcf_f798_8f89_59ac_0b7c_9178 }
        }
    };
    let mut scratch = *env;
    inexact(v, &mut scratch)
}

/// Sum `first + first*r/d(1) + first*r*r/(d(1)*d(2)) + ...`.
fn series(first: Wide, ratio: Wide, divisor: impl Fn(i64) -> i64) -> Wide {
    let (mut sum, mut term) = (first, first);
    for k in 1..200 {
        term = term.mul(ratio).div(Wide::integer(divisor(k)));
        // The last term is added too: the sine of a tiny number is below it, which rounding down
        // has to know.
        let last = sum.swallows(term);
        sum = sum.add(term);
        if last {
            break;
        }
    }
    sum
}

fn sine(r: Wide) -> Wide {
    series(r, r.mul(r).negated(), |k| 2 * k * (2 * k + 1))
}

fn cosine(r: Wide) -> Wide {
    series(Wide::integer(1), r.mul(r).negated(), |k| (2 * k - 1) * 2 * k)
}

/// `z + z^3/3 + z^5/5 + ...`, or with the signs alternating: atanh and atan.
fn odd_series(z: Wide, alternate: bool) -> Wide {
    let mut square = z.mul(z);
    square.negative = alternate;
    let (mut sum, mut power) = (z, z);
    for k in 1..200 {
        power = power.mul(square);
        let term = power.div(Wide::integer(2 * k + 1));
        let last = sum.swallows(term);
        sum = sum.add(term);
        if last {
            break;
        }
    }
    sum
}

/// Which of FSIN, FCOS, FSINCOS and FPTAN.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trig {
    Sin,
    Cos,
    SinCos,
    Tan,
}

/// The first and, for FSINCOS, second result (sine, then cosine). `None` when the operand is
/// 2^63 or more: nothing happens then but C2.
pub fn trigonometry(a: Arg, which: Trig, env: &mut Env) -> Option<(F80, F80)> {
    if let Some(r) = nan(a.value, env) {
        return Some((r, r));
    }
    let negative = a.value.negative();
    let (exponent, significand) = match a.value.class() {
        Class::Zero => {
            let one = F80::ONE;
            return Some(match which {
                Trig::Cos => (one, one),
                Trig::Sin | Trig::Tan => (a.value, a.value),
                Trig::SinCos => (a.value, one),
            });
        }
        Class::Finite { exponent, significand } => (exponent, significand),
        _ => {
            let r = env.invalid();
            return Some((r, r));
        }
    };
    if exponent >= 63 {
        return None;
    }
    env.operand(a);
    // |a| = n * pi/2 + r, with r no more than pi/4 and exact: both in units of 2^-65.
    let (mut n, mut r) = (0, wide(exponent, significand));
    if exponent >= -1 {
        let units = u128::from(significand) << (exponent + 2);
        n = units / PI_66;
        let mut left = units % PI_66;
        let past = left * 2 > PI_66;
        if past {
            n += 1;
            left = PI_66 - left;
        }
        r = Wide::new(past, 127 - 65, left);
    }
    let (s, c) = (sine(r), cosine(r));
    let (mut sin, mut cos) = match n & 3 {
        0 => (s, c),
        1 => (c, s.negated()),
        2 => (s.negated(), c.negated()),
        _ => (c.negated(), s),
    };
    sin = signed(sin, negative);
    cos.negative &= !cos.is_zero();
    Some(match which {
        Trig::Sin => {
            let v = inexact(sin, env);
            (v, v)
        }
        Trig::Cos => {
            let v = inexact(cos, env);
            (v, v)
        }
        Trig::Tan => {
            let v = inexact(sin.div(cos), env);
            (v, v)
        }
        Trig::SinCos => {
            let second = inexact(cos, env);
            // C1 goes by the sine.
            (inexact(sin, env), second)
        }
    })
}

/// FPATAN: the angle of the point (x, y).
pub fn arctangent(y: Arg, x: Arg, env: &mut Env) -> F80 {
    if let Some(r) = nans(y.value, x.value, env) {
        return r;
    }
    env.operand(y);
    env.operand(x);
    let (negative, left) = (y.value.negative(), x.value.negative());
    let half = Wide { exponent: 0, ..PI };
    let quarter = Wide { exponent: -1, ..PI };
    let angle = match (y.value.class(), x.value.class()) {
        (Class::Infinity, Class::Infinity) if left => PI.sub(quarter),
        (Class::Infinity, Class::Infinity) => quarter,
        (Class::Infinity, _) | (Class::Finite { .. }, Class::Zero) => half,
        (Class::Zero, _) | (_, Class::Infinity) => {
            if left {
                PI
            } else {
                return F80::zero(negative);
            }
        }
        (Class::Finite { exponent: ey, significand: my }, Class::Finite { exponent: ex, significand: mx }) => {
            let steep = (ey, my) > (ex, mx);
            let (mut small, mut large) = (wide(ey, my), wide(ex, mx));
            if steep {
                core::mem::swap(&mut small, &mut large);
            }
            let z = small.div(large);
            let mut a = if (z.exponent, (z.significand >> 64) as u64) > TAN_PI_8 {
                // atan z = pi/4 + atan((z - 1) / (z + 1)).
                let one = Wide::integer(1);
                quarter.add(odd_series(z.sub(one).div(z.add(one)), true))
            } else {
                odd_series(z, true)
            };
            if steep {
                a = half.sub(a);
            }
            if left {
                a = PI.sub(a);
            }
            // A ratio too small for the series to change is still not the angle itself.
            a
        }
        _ => return env.invalid(),
    };
    inexact(signed(angle, negative), env)
}

/// F2XM1: 2^x - 1, defined for x from -1 to 1. Outside that the operand is left as it was.
pub fn exp2_minus_1(a: Arg, env: &mut Env) -> F80 {
    if let Some(r) = nan(a.value, env) {
        return r;
    }
    let negative = a.value.negative();
    match a.value.class() {
        Class::Zero => a.value,
        Class::Infinity if negative => F80::ONE.negated(),
        Class::Infinity => a.value,
        Class::Finite { exponent, significand } => {
            env.operand(a);
            if exponent == 0 && significand == 1 << 63 {
                // 2^1 - 1 and 2^-1 - 1 are exact.
                return F80::new(if negative { 0xbffe } else { 0x3fff }, 1 << 63);
            }
            if exponent >= 0 {
                return a.value;
            }
            let t = signed(wide(exponent, significand), negative).mul(LN_2);
            inexact(series(t, t, |k| k + 1), env)
        }
        Class::Nan { .. } | Class::Unsupported => env.invalid(),
    }
}

/// log2 of a finite positive number that is not a power of two.
fn log2(exponent: i32, significand: u64) -> Wide {
    let mut whole = exponent;
    let mut m = wide(0, significand);
    if significand > ROOT_2 {
        m.exponent -= 1;
        whole += 1;
    }
    let one = Wide::integer(1);
    let mut ln = odd_series(m.sub(one).div(m.add(one)), false);
    ln.exponent += 1;
    Wide::integer(whole.into()).add(ln.mul(LOG2_E))
}

/// `y * l` for a logarithm `l` of `x`, with the cases at the edges of both.
fn times_log(y: Arg, log: Log, env: &mut Env) -> F80 {
    let negative = y.value.negative() != log.negative();
    match (y.value.class(), log) {
        (Class::Zero, Log::Infinite { .. }) | (Class::Infinity, Log::Zero { .. }) => env.invalid(),
        (Class::Infinity, _) => F80::infinity(negative),
        (_, Log::Infinite { .. }) => F80::infinity(negative),
        (Class::Zero, _) | (_, Log::Zero { .. }) => F80::zero(negative),
        (Class::Finite { exponent, significand }, Log::Integer(n)) => {
            let product = u128::from(significand) * u128::from(n.unsigned_abs());
            exact(Wide::new(negative, exponent + 64, product), env)
        }
        (Class::Finite { exponent, significand }, Log::Value(l)) => {
            let y = signed(wide(exponent, significand), y.value.negative());
            inexact(y.mul(l), env)
        }
        _ => env.invalid(),
    }
}

/// A logarithm, as much of it as is exact.
#[derive(Clone, Copy)]
enum Log {
    Infinite { negative: bool },
    Zero { negative: bool },
    Integer(i32),
    Value(Wide),
}

impl Log {
    fn negative(self) -> bool {
        match self {
            Log::Infinite { negative } | Log::Zero { negative } => negative,
            Log::Integer(n) => n < 0,
            Log::Value(v) => v.negative,
        }
    }
}

/// FYL2X: y * log2(x).
pub fn y_log2_x(y: Arg, x: Arg, env: &mut Env) -> F80 {
    if let Some(r) = nans(y.value, x.value, env) {
        return r;
    }
    let log = match x.value.class() {
        Class::Zero => Log::Infinite { negative: true },
        _ if x.value.negative() => return env.invalid(),
        Class::Infinity => Log::Infinite { negative: false },
        Class::Finite { exponent, significand } if significand == 1 << 63 => match exponent {
            0 => Log::Zero { negative: false },
            n => Log::Integer(n),
        },
        Class::Finite { exponent, significand } => Log::Value(log2(exponent, significand)),
        _ => return env.invalid(),
    };
    // A zero under the logarithm divides by zero when y is a number other than zero.
    if x.value.class() == Class::Zero && matches!(y.value.class(), Class::Finite { .. }) {
        env.raise(ZERO_DIVIDE);
    } else if !matches!((y.value.class(), x.value.class()), (Class::Zero, Class::Zero | Class::Infinity)) {
        env.operand(y);
        env.operand(x);
    }
    times_log(y, log, env)
}

/// FYL2XP1: y * log2(x + 1), defined for |x| below 1 - sqrt(2)/2 and computed here for every x
/// above -1.
pub fn y_log2_x_plus_1(y: Arg, x: Arg, env: &mut Env) -> F80 {
    if let Some(r) = nans(y.value, x.value, env) {
        return r;
    }
    let negative = x.value.negative();
    let log = match x.value.class() {
        Class::Zero => Log::Zero { negative },
        Class::Infinity if !negative => Log::Infinite { negative },
        Class::Finite { exponent, significand } => {
            let v = signed(wide(exponent, significand), negative);
            let one = Wide::integer(1);
            if exponent < -1 {
                // ln(1 + x) = 2 atanh(x / (2 + x)), which keeps every bit of a small x.
                let mut ln = odd_series(v.div(v.add(Wide::integer(2))), false);
                ln.exponent += 1;
                Log::Value(ln.mul(LOG2_E))
            } else {
                let sum = v.add(one);
                if sum.negative || sum.is_zero() {
                    return env.invalid();
                }
                Log::Value(log2(sum.exponent, (sum.significand >> 64) as u64))
            }
        }
        _ => return env.invalid(),
    };
    env.operand(y);
    env.operand(x);
    times_log(y, log, env)
}
