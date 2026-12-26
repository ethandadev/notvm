//! x87's 80-bit floating point, in integers, with its exceptions.
//!
//! A result is computed exactly (or with a sticky bit for what was cut off) and rounded once, by
//! [`round`]. What an operation raised is in [`Env::flags`]; the caller decides from the masks
//! whether the result is stored: an unmasked invalid, denormal or divide-by-zero stops the
//! instruction, while after an overflow or underflow a register still gets the result, with its
//! exponent moved by 24576.

/// The exception bits, where the status and control words have them.
pub const INVALID: u16 = 1 << 0;
pub const DENORMAL: u16 = 1 << 1;
pub const ZERO_DIVIDE: u16 = 1 << 2;
pub const OVERFLOW: u16 = 1 << 3;
pub const UNDERFLOW: u16 = 1 << 4;
pub const PRECISION: u16 = 1 << 5;
pub const EXCEPTIONS: u16 = 0x3f;
/// Those found before anything is computed.
pub const BEFORE: u16 = INVALID | DENORMAL | ZERO_DIVIDE;

const BIAS: i32 = 16383;
const EXPONENT: u16 = 0x7fff;
const INTEGER: u64 = 1 << 63;
const QUIET: u64 = 1 << 62;
/// How far an unmasked overflow or underflow moves the exponent.
const WRAP: i32 = 24576;

/// The bits of an extended number: the sign and 15-bit exponent, and the 64-bit significand with
/// its integer bit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct F80 {
    pub sign_exponent: u16,
    pub significand: u64,
}

/// What the bits are. A finite number is `significand * 2^(exponent - 63)`, normalised.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Zero,
    Finite {
        exponent: i32,
        significand: u64,
    },
    Infinity,
    Nan {
        signaling: bool,
    },
    /// Unnormals, pseudo-NaNs and pseudo-infinities: invalid to every operation since the 387.
    Unsupported,
}

impl F80 {
    pub const ZERO: F80 = F80::new(0, 0);
    pub const ONE: F80 = F80::new(0x3fff, INTEGER);
    /// What an invalid operation gives: the "real indefinite".
    pub const INDEFINITE: F80 = F80::new(0xffff, INTEGER | QUIET);

    pub const fn new(sign_exponent: u16, significand: u64) -> F80 {
        F80 { sign_exponent, significand }
    }

    pub fn from_bytes(b: [u8; 10]) -> F80 {
        let mut low = [0; 8];
        low.copy_from_slice(&b[..8]);
        F80::new(u16::from_le_bytes([b[8], b[9]]), u64::from_le_bytes(low))
    }

    pub fn to_bytes(self) -> [u8; 10] {
        let mut b = [0; 10];
        b[..8].copy_from_slice(&self.significand.to_le_bytes());
        b[8..].copy_from_slice(&self.sign_exponent.to_le_bytes());
        b
    }

    pub fn negative(self) -> bool {
        self.sign_exponent & 0x8000 != 0
    }

    pub fn negated(self) -> F80 {
        F80::new(self.sign_exponent ^ 0x8000, self.significand)
    }

    pub fn absolute(self) -> F80 {
        F80::new(self.sign_exponent & EXPONENT, self.significand)
    }

    pub fn zero(negative: bool) -> F80 {
        F80::new(u16::from(negative) << 15, 0)
    }

    pub fn infinity(negative: bool) -> F80 {
        F80::new(u16::from(negative) << 15 | EXPONENT, INTEGER)
    }

    pub fn class(self) -> Class {
        let exponent = self.sign_exponent & EXPONENT;
        let significand = self.significand;
        match exponent {
            0 if significand == 0 => Class::Zero,
            // Denormals, and pseudo-denormals (integer bit set), which mean the same scale.
            0 => {
                let shift = significand.leading_zeros();
                Class::Finite { exponent: 1 - BIAS - shift as i32, significand: significand << shift }
            }
            _ if significand & INTEGER == 0 => Class::Unsupported,
            EXPONENT if significand == INTEGER => Class::Infinity,
            EXPONENT => Class::Nan { signaling: significand & QUIET == 0 },
            _ => Class::Finite { exponent: i32::from(exponent) - BIAS, significand },
        }
    }

    /// A denormal or pseudo-denormal, which raises the denormal exception as an operand.
    pub fn is_denormal(self) -> bool {
        self.sign_exponent & EXPONENT == 0 && self.significand != 0
    }

    /// An integer, exactly.
    pub fn from_integer(v: i64) -> F80 {
        F80::from_magnitude(v < 0, v.unsigned_abs())
    }

    pub(crate) fn from_magnitude(negative: bool, v: u64) -> F80 {
        if v == 0 {
            return F80::zero(negative);
        }
        let shift = v.leading_zeros();
        let exponent = (BIAS + 63) as u16 - shift as u16;
        F80::new(u16::from(negative) << 15 | exponent, v << shift)
    }
}

/// An operand: the value, and whether it was a denormal where it came from (a 32-bit or 64-bit one
/// is normal once extended, and still counts).
#[derive(Clone, Copy, Debug)]
pub struct Arg {
    pub value: F80,
    pub denormal: bool,
}

impl From<F80> for Arg {
    fn from(value: F80) -> Arg {
        Arg { value, denormal: value.is_denormal() }
    }
}

/// The rounding control field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rounding {
    Nearest,
    Down,
    Up,
    Zero,
}

impl Rounding {
    pub fn from_control(control: u16) -> Rounding {
        match control >> 10 & 3 {
            0 => Rounding::Nearest,
            1 => Rounding::Down,
            2 => Rounding::Up,
            _ => Rounding::Zero,
        }
    }

    /// Whether a magnitude is to be raised by one, given what is cut off against half a unit.
    fn raises(self, negative: bool, odd: bool, cut: u128, half: u128, sticky: bool) -> bool {
        let inexact = cut != 0 || sticky;
        match self {
            Rounding::Nearest => cut > half || (cut == half && (sticky || odd)),
            Rounding::Down => negative && inexact,
            Rounding::Up => !negative && inexact,
            Rounding::Zero => false,
        }
    }
}

/// What an operation works under, and what it raised.
#[derive(Clone, Copy, Debug)]
pub struct Env {
    pub rounding: Rounding,
    /// Bits of significand that FADD, FSUB, FMUL, FDIV and FSQRT round to: 24, 53 or 64.
    pub precision: u32,
    /// The mask bits of the control word.
    pub masks: u16,
    pub flags: u16,
    /// The last rounding raised the magnitude (C1 of the status word).
    pub up: bool,
}

impl Env {
    pub fn new(control: u16) -> Env {
        let precision = match control >> 8 & 3 {
            0 => 24,
            2 => 53,
            // 1 is reserved; processors take it as extended.
            _ => 64,
        };
        let masks = control & EXCEPTIONS;
        Env { rounding: Rounding::from_control(control), precision, masks, flags: 0, up: false }
    }

    pub fn raise(&mut self, flags: u16) {
        self.flags |= flags;
    }

    fn unmasked(&self, flag: u16) -> bool {
        self.masks & flag == 0
    }

    /// Note a denormal among the operands; for after the invalid cases have been ruled out.
    pub(crate) fn operand(&mut self, a: Arg) {
        if a.denormal {
            self.raise(DENORMAL);
        }
    }

    pub(crate) fn invalid(&mut self) -> F80 {
        self.raise(INVALID);
        F80::INDEFINITE
    }
}

/// The range a result must fit.
#[derive(Clone, Copy)]
struct Format {
    precision: u32,
    /// The exponents of the smallest and largest normal numbers.
    min: i32,
    max: i32,
}

impl Format {
    fn extended(precision: u32) -> Format {
        Format { precision, min: 1 - BIAS, max: BIAS }
    }

    const SINGLE: Format = Format { precision: 24, min: -126, max: 127 };
    const DOUBLE: Format = Format { precision: 53, min: -1022, max: 1023 };
}

/// A rounded result: `significand * 2^(exponent - 63)`; a significand without the integer bit
/// is a denormal (then `exponent` is the format's smallest) or zero.
enum Rounded {
    Finite { exponent: i32, significand: u64 },
    Infinity,
}

/// Round `significand * 2^(exponent - 127)`, bit 127 set, to `precision` bits. `sticky` says
/// that there is something below the last bit.
fn cut(
    negative: bool,
    exponent: i32,
    significand: u128,
    sticky: bool,
    precision: u32,
    rounding: Rounding,
) -> (i32, u64, bool, bool) {
    let shift = 128 - precision;
    let mut kept = (significand >> shift) as u64;
    let rest = significand & ((1u128 << shift) - 1);
    let inexact = rest != 0 || sticky;
    let up = rounding.raises(negative, kept & 1 != 0, rest, 1u128 << (shift - 1), sticky);
    let mut exponent = exponent;
    if up {
        let (sum, over) = kept.overflowing_add(1);
        kept = sum;
        if over || (precision < 64 && kept >> precision != 0) {
            kept = 1 << (precision - 1);
            exponent += 1;
        }
    }
    (exponent, kept << (64 - precision), inexact, up)
}

fn shift_right_sticky(v: u128, by: u32) -> (u128, bool) {
    match by {
        0 => (v, false),
        1..=127 => (v >> by, v << (128 - by) != 0),
        _ => (0, v != 0),
    }
}

/// The one place that rounds, with overflow and underflow. `significand` is normalised.
fn round_to(format: Format, negative: bool, exponent: i32, significand: u128, sticky: bool, env: &mut Env) -> Rounded {
    let (mut e, mut kept, mut inexact, mut up) =
        cut(negative, exponent, significand, sticky, format.precision, env.rounding);
    // Only a register takes a result with its exponent moved: memory gets nothing, so for the
    // narrower formats the exception is all there is.
    let register = format.max == BIAS;
    let outside = e < format.min && env.unmasked(UNDERFLOW) || e > format.max && env.unmasked(OVERFLOW);
    if !register && outside {
        env.raise(if e < format.min { UNDERFLOW } else { OVERFLOW });
        return Rounded::Finite { exponent: format.min, significand: 0 };
    }
    // Tininess is judged after rounding, as if the exponent had no lower bound.
    if e < format.min {
        if env.unmasked(UNDERFLOW) {
            env.raise(UNDERFLOW);
            e += WRAP;
            if e < format.min {
                return Rounded::Finite { exponent: format.min, significand: 0 };
            }
        } else {
            let by = (format.min - exponent).clamp(0, 128) as u32;
            let (shifted, lost) = shift_right_sticky(significand, by);
            (e, kept, inexact, up) = cut(negative, format.min, shifted, sticky || lost, format.precision, env.rounding);
            if inexact {
                env.raise(UNDERFLOW);
            }
        }
    }
    if e > format.max {
        env.raise(OVERFLOW);
        if env.unmasked(OVERFLOW) && e - WRAP <= format.max {
            e -= WRAP;
        } else {
            env.raise(PRECISION);
            let away = match env.rounding {
                Rounding::Nearest => true,
                Rounding::Down => negative,
                Rounding::Up => !negative,
                Rounding::Zero => false,
            };
            env.up = away;
            return if away {
                Rounded::Infinity
            } else {
                Rounded::Finite { exponent: format.max, significand: u64::MAX << (64 - format.precision) }
            };
        }
    }
    if inexact {
        env.raise(PRECISION);
    }
    env.up = up;
    Rounded::Finite { exponent: e, significand: kept }
}

/// Round `significand * 2^(exponent - 127)` to an extended number of `precision` bits.
pub(crate) fn round(
    negative: bool,
    exponent: i32,
    significand: u128,
    sticky: bool,
    precision: u32,
    env: &mut Env,
) -> F80 {
    if significand == 0 {
        return F80::zero(negative);
    }
    let shift = significand.leading_zeros();
    let (exponent, significand) = (exponent - shift as i32, significand << shift);
    let sign = u16::from(negative) << 15;
    match round_to(Format::extended(precision), negative, exponent, significand, sticky, env) {
        Rounded::Infinity => F80::infinity(negative),
        Rounded::Finite { exponent, significand } => {
            let biased = if significand & INTEGER == 0 { 0 } else { (exponent + BIAS) as u16 };
            F80::new(sign | biased, significand)
        }
    }
}

/// What two operands give when either is a NaN or unsupported: `None` when neither is.
pub(crate) fn nans(a: F80, b: F80, env: &mut Env) -> Option<F80> {
    let (x, y) = (a.class(), b.class());
    if x == Class::Unsupported || y == Class::Unsupported {
        return Some(env.invalid());
    }
    let signaling = |c| c == Class::Nan { signaling: true };
    if signaling(x) || signaling(y) {
        env.raise(INVALID);
    }
    let quiet = |v: F80| F80::new(v.sign_exponent, v.significand | QUIET);
    let is_nan = |c| matches!(c, Class::Nan { .. });
    Some(match (is_nan(x), is_nan(y)) {
        (false, false) => return None,
        (true, false) => quiet(a),
        (false, true) => quiet(b),
        // A quiet one goes before a signaling one; else the larger significand, then the positive.
        _ if signaling(x) != signaling(y) => quiet(if signaling(x) { b } else { a }),
        _ => {
            let larger_a = (a.significand, b.sign_exponent) > (b.significand, a.sign_exponent);
            quiet(if larger_a { a } else { b })
        }
    })
}

/// The one-operand form of [`nans`].
pub(crate) fn nan(a: F80, env: &mut Env) -> Option<F80> {
    nans(a, F80::ZERO, env)
}

pub fn add(a: Arg, b: Arg, env: &mut Env) -> F80 {
    sum(a, b, false, env)
}

pub fn sub(a: Arg, b: Arg, env: &mut Env) -> F80 {
    sum(a, b, true, env)
}

fn sum(a: Arg, b: Arg, subtract: bool, env: &mut Env) -> F80 {
    if let Some(r) = nans(a.value, b.value, env) {
        return r;
    }
    // A NaN keeps its sign through a subtraction, so the sign is only turned here.
    let second = if subtract { b.value.negated() } else { b.value };
    let (sa, sb) = (a.value.negative(), second.negative());
    let (x, y) = (a.value.class(), second.class());
    if x == Class::Infinity && y == Class::Infinity && sa != sb {
        return env.invalid();
    }
    env.operand(a);
    env.operand(b);
    // Zero of opposite signs, and exact cancellation, give -0 only when rounding down.
    let cancelled = F80::zero(env.rounding == Rounding::Down);
    let one = |negative, exponent, significand: u64, env: &mut Env| {
        round(negative, exponent, u128::from(significand) << 64, false, env.precision, env)
    };
    match (x, y) {
        (Class::Infinity, _) => F80::infinity(sa),
        (_, Class::Infinity) => F80::infinity(sb),
        (Class::Zero, Class::Zero) if sa == sb => F80::zero(sa),
        (Class::Zero, Class::Zero) => cancelled,
        (Class::Finite { exponent, significand }, Class::Zero) => one(sa, exponent, significand, env),
        (Class::Zero, Class::Finite { exponent, significand }) => one(sb, exponent, significand, env),
        (Class::Finite { exponent: ea, significand: ma }, Class::Finite { exponent: eb, significand: mb }) => {
            // The larger magnitude first.
            let ((sa, ea, ma), (sb, eb, mb)) =
                if (ea, ma) >= (eb, mb) { ((sa, ea, ma), (sb, eb, mb)) } else { ((sb, eb, mb), (sa, ea, ma)) };
            let large = u128::from(ma) << 63;
            let (small, lost) = shift_right_sticky(u128::from(mb) << 63, (ea - eb) as u32);
            let total = if sa == sb { large + small } else { large - small - u128::from(lost) };
            if total == 0 {
                return cancelled;
            }
            round(sa, ea + 1, total, lost, env.precision, env)
        }
        // NaNs and unsupported ones have been answered.
        _ => F80::INDEFINITE,
    }
}

pub fn mul(a: Arg, b: Arg, env: &mut Env) -> F80 {
    if let Some(r) = nans(a.value, b.value, env) {
        return r;
    }
    let negative = a.value.negative() != b.value.negative();
    let (x, y) = (a.value.class(), b.value.class());
    if matches!((x, y), (Class::Infinity, Class::Zero) | (Class::Zero, Class::Infinity)) {
        return env.invalid();
    }
    env.operand(a);
    env.operand(b);
    match (x, y) {
        (Class::Infinity, _) | (_, Class::Infinity) => F80::infinity(negative),
        (Class::Finite { exponent: ea, significand: ma }, Class::Finite { exponent: eb, significand: mb }) => {
            let product = u128::from(ma) * u128::from(mb);
            round(negative, ea + eb + 1, product, false, env.precision, env)
        }
        _ => F80::zero(negative),
    }
}

/// `a / b`.
pub fn div(a: Arg, b: Arg, env: &mut Env) -> F80 {
    if let Some(r) = nans(a.value, b.value, env) {
        return r;
    }
    let negative = a.value.negative() != b.value.negative();
    let (x, y) = (a.value.class(), b.value.class());
    if matches!((x, y), (Class::Infinity, Class::Infinity) | (Class::Zero, Class::Zero)) {
        return env.invalid();
    }
    // Dividing by zero is reported before a denormal dividend.
    if y == Class::Zero && x != Class::Infinity {
        env.raise(ZERO_DIVIDE);
        return F80::infinity(negative);
    }
    env.operand(a);
    env.operand(b);
    match (x, y) {
        (Class::Infinity, _) => F80::infinity(negative),
        (Class::Finite { exponent: ea, significand: ma }, Class::Finite { exponent: eb, significand: mb }) => {
            // ma * 2^126 / mb, in two steps.
            let divisor = u128::from(mb);
            let first = u128::from(ma) << 64;
            let second = (first % divisor) << 62;
            let quotient = ((first / divisor) << 62) + second / divisor;
            round(negative, ea - eb + 1, quotient, second % divisor != 0, env.precision, env)
        }
        _ => F80::zero(negative),
    }
}

pub fn sqrt(a: Arg, env: &mut Env) -> F80 {
    if let Some(r) = nan(a.value, env) {
        return r;
    }
    let negative = a.value.negative();
    match a.value.class() {
        Class::Zero => a.value,
        _ if negative => env.invalid(),
        Class::Finite { exponent, significand } => {
            env.operand(a);
            // An even exponent, and a radicand in [1, 4) with 63 bits of fraction.
            let odd = exponent & 1;
            let radicand = u128::from(significand) << odd;
            // The root of radicand * 2^69, a digit at a time: 67 bits, then the remainder.
            let (mut root, mut rest) = (0u128, 0u128);
            for i in (0..67).rev() {
                let pair = match 2 * i - 69 {
                    low @ 0.. => radicand >> low & 3,
                    -1 => (radicand & 1) << 1,
                    _ => 0,
                };
                rest = rest << 2 | pair;
                let trial = root << 2 | 1;
                root <<= 1;
                if rest >= trial {
                    rest -= trial;
                    root |= 1;
                }
            }
            round(false, (exponent - odd) / 2 + 61, root, rest != 0, env.precision, env)
        }
        _ => a.value,
    }
}

/// How two numbers stand, or that they cannot be ordered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Less,
    Equal,
    Greater,
    Unordered,
}

/// Compare `a` with `b`. A quiet NaN is invalid to FCOM and FCOMI, and not to the FUCOM forms.
pub fn compare(a: Arg, b: Arg, quiet_allowed: bool, env: &mut Env) -> Order {
    let (x, y) = (a.value.class(), b.value.class());
    let bad = |c| c == Class::Unsupported || c == Class::Nan { signaling: true };
    let quiet = |c| c == Class::Nan { signaling: false };
    if bad(x) || bad(y) || (!quiet_allowed && (quiet(x) || quiet(y))) {
        env.raise(INVALID);
        return Order::Unordered;
    }
    if quiet(x) || quiet(y) {
        return Order::Unordered;
    }
    env.operand(a);
    env.operand(b);
    // Ordered as sign and magnitude, with both zeros alike.
    let key = |v: F80, c: Class| {
        let magnitude = match c {
            Class::Zero => return (0, 0, 0),
            Class::Finite { exponent, significand } => (exponent, significand),
            _ => (i32::MAX, 0),
        };
        if v.negative() {
            (-1, -magnitude.0, u64::MAX - magnitude.1)
        } else {
            (1, magnitude.0, magnitude.1)
        }
    };
    match key(a.value, x).cmp(&key(b.value, y)) {
        core::cmp::Ordering::Less => Order::Less,
        core::cmp::Ordering::Equal => Order::Equal,
        core::cmp::Ordering::Greater => Order::Greater,
    }
}

mod convert;
mod reduce;
mod transcendental;
mod wide;

pub use convert::{from_bcd, from_double, from_single, to_bcd, to_double, to_integer, to_single};
pub use reduce::{extract, remainder, round_integer, scale, Remainder};
pub use transcendental::{arctangent, constant, exp2_minus_1, trigonometry, y_log2_x, y_log2_x_plus_1, Constant, Trig};
