//! IEEE 754 single and double precision as SSE does them, in integers: the four rounding modes,
//! denormals-are-zero, flush-to-zero, the six exception flags and which NaN comes out.
//!
//! A value is its bits in a `u64`. Every operation takes the [`Env`] that says how to round and
//! collects the flags.

/// The exception flags, as MXCSR has them.
pub const INVALID: u32 = 1 << 0;
pub const DENORMAL: u32 = 1 << 1;
pub const DIVIDE: u32 = 1 << 2;
pub const OVERFLOW: u32 = 1 << 3;
pub const UNDERFLOW: u32 = 1 << 4;
pub const PRECISION: u32 = 1 << 5;
/// Denormals-are-zero, the first of the masks, and flush-to-zero.
pub const DAZ: u32 = 1 << 6;
pub const MASKS: u32 = 7;
pub const FTZ: u32 = 1 << 15;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Round {
    Nearest,
    Down,
    Up,
    Zero,
}

impl Round {
    pub fn from_bits(n: u32) -> Round {
        [Round::Nearest, Round::Down, Round::Up, Round::Zero][(n & 3) as usize]
    }
}

#[derive(Clone, Copy)]
pub struct Format {
    exponent: u32,
    pub fraction: u32,
}

pub const F32: Format = Format { exponent: 8, fraction: 23 };
pub const F64: Format = Format { exponent: 11, fraction: 52 };

impl Format {
    pub const fn sign(self) -> u64 {
        1 << (self.exponent + self.fraction)
    }
    const fn top(self) -> u64 {
        (1 << self.exponent) - 1
    }
    const fn bias(self) -> i32 {
        (1 << (self.exponent - 1)) - 1
    }
    const fn fraction_mask(self) -> u64 {
        (1 << self.fraction) - 1
    }
    const fn quiet(self) -> u64 {
        1 << (self.fraction - 1)
    }
    pub const fn infinity(self) -> u64 {
        self.top() << self.fraction
    }
    /// The NaN an invalid operation makes: negative, quiet, no payload.
    pub const fn default_nan(self) -> u64 {
        self.sign() | self.infinity() | self.quiet()
    }
    const fn largest(self) -> u64 {
        self.infinity() - 1
    }

    pub fn is_nan(self, v: u64) -> bool {
        v & !self.sign() > self.infinity()
    }
    pub fn is_signalling(self, v: u64) -> bool {
        self.is_nan(v) && v & self.quiet() == 0
    }
    pub fn is_denormal(self, v: u64) -> bool {
        v & self.infinity() == 0 && v & self.fraction_mask() != 0
    }
    pub fn is_infinity(self, v: u64) -> bool {
        v & !self.sign() == self.infinity()
    }
    pub fn is_zero(self, v: u64) -> bool {
        v & !self.sign() == 0
    }
    pub fn negative(self, v: u64) -> bool {
        v & self.sign() != 0
    }

    /// The significand and power of two of a finite value: `sig * 2^exp`.
    fn parts(self, v: u64) -> (u128, i32) {
        let biased = (v >> self.fraction & self.top()) as i32;
        let fraction = v & self.fraction_mask();
        let sig = if biased == 0 { fraction } else { fraction | 1 << self.fraction };
        (sig.into(), biased.max(1) - self.bias() - self.fraction as i32)
    }

    /// The same with the significand's top bit at `fraction`, for a value that is not zero.
    fn normal_parts(self, v: u64) -> (u128, i32) {
        let (sig, exp) = self.parts(v);
        let up = sig.leading_zeros() - (127 - self.fraction);
        (sig << up, exp - up as i32)
    }
}

/// How to round, and what has been signalled.
#[derive(Clone, Copy)]
pub struct Env {
    pub mxcsr: u32,
    pub flags: u32,
}

/// `sig >> shift`, rounded. The lowest bit of `sig` may stand for all that was below it.
fn round_shift(sig: u128, shift: i32, negative: bool, round: Round) -> (u64, bool) {
    if shift <= 0 {
        return ((sig << -shift) as u64, false);
    }
    // Past 127 places nothing is left but the fact that there was something.
    let (sig, shift) = if shift > 127 { (u128::from(sig != 0), 127) } else { (sig, shift) };
    let kept = (sig >> shift) as u64;
    let rest = sig & ((1 << shift) - 1);
    let half = 1 << (shift - 1);
    let up = match round {
        Round::Nearest => rest > half || rest == half && kept & 1 != 0,
        Round::Down => negative && rest != 0,
        Round::Up => !negative && rest != 0,
        Round::Zero => false,
    };
    (kept + u64::from(up), rest != 0)
}

impl Env {
    pub fn new(mxcsr: u32) -> Env {
        Env { mxcsr, flags: 0 }
    }

    pub fn rounding(&self) -> Round {
        Round::from_bits(self.mxcsr >> 13)
    }

    fn masked(&self, flag: u32) -> bool {
        self.mxcsr & flag << MASKS != 0
    }

    /// An operand as the operation sees it: a denormal is zero under DAZ.
    pub fn input(&self, f: Format, v: u64) -> u64 {
        if self.mxcsr & DAZ != 0 && f.is_denormal(v) {
            v & f.sign()
        } else {
            v
        }
    }

    fn denormals(&mut self, f: Format, all: &[u64]) {
        if all.iter().any(|&v| f.is_denormal(v)) {
            self.flags |= DENORMAL;
        }
    }

    /// The result when an operand is a NaN: the first that is one, made quiet.
    fn nan(&mut self, f: Format, a: u64, b: u64) -> u64 {
        if f.is_signalling(a) || f.is_signalling(b) {
            self.flags |= INVALID;
        }
        (if f.is_nan(a) { a } else { b }) | f.quiet()
    }

    fn invalid(&mut self, f: Format) -> u64 {
        self.flags |= INVALID;
        f.default_nan()
    }

    /// Round `sig * 2^exp`, which is not zero, to the format.
    fn pack(&mut self, f: Format, negative: bool, sig: u128, exp: i32) -> u64 {
        let round = self.rounding();
        let sign = if negative { f.sign() } else { 0 };
        let high = 127 - sig.leading_zeros() as i32;
        // As if the exponent had no bounds.
        let shift = high - f.fraction as i32;
        let (mut mantissa, inexact) = round_shift(sig, shift, negative, round);
        let mut scale = exp + high;
        if mantissa >> (f.fraction + 1) != 0 {
            mantissa >>= 1;
            scale += 1;
        }
        let lowest = 1 - f.bias();
        if scale > f.bias() {
            self.flags |= OVERFLOW;
            if !self.masked(OVERFLOW) {
                self.flags |= if inexact { PRECISION } else { 0 };
                return sign | f.infinity();
            }
            self.flags |= PRECISION;
            let infinite = match round {
                Round::Nearest => true,
                Round::Down => negative,
                Round::Up => !negative,
                Round::Zero => false,
            };
            return sign | if infinite { f.infinity() } else { f.largest() };
        }
        // Tiny is judged after rounding.
        if scale < lowest {
            if !self.masked(UNDERFLOW) {
                self.flags |= UNDERFLOW | if inexact { PRECISION } else { 0 };
                return sign;
            }
            if self.mxcsr & FTZ != 0 {
                self.flags |= UNDERFLOW | PRECISION;
                return sign;
            }
            let (denormal, lost) = round_shift(sig, lowest - f.fraction as i32 - exp, negative, round);
            if lost {
                self.flags |= UNDERFLOW | PRECISION;
            }
            // A denormal that rounded up to the smallest normal has the right bits already.
            return sign | denormal;
        }
        self.flags |= if inexact { PRECISION } else { 0 };
        sign | ((scale + f.bias()) as u64) << f.fraction | mantissa & f.fraction_mask()
    }

    /// The zero of an exact sum or difference that came to nothing.
    fn zero_sum(&self, f: Format) -> u64 {
        if self.rounding() == Round::Down {
            f.sign()
        } else {
            0
        }
    }

    pub fn add(&mut self, f: Format, a: u64, b: u64) -> u64 {
        self.add_signed(f, a, b, false)
    }

    pub fn sub(&mut self, f: Format, a: u64, b: u64) -> u64 {
        self.add_signed(f, a, b, true)
    }

    fn add_signed(&mut self, f: Format, a: u64, b: u64, subtract: bool) -> u64 {
        let (a, b) = (self.input(f, a), self.input(f, b));
        if f.is_nan(a) || f.is_nan(b) {
            return self.nan(f, a, b);
        }
        // A NaN keeps its sign, so this comes after.
        let b = if subtract { b ^ f.sign() } else { b };
        if f.is_infinity(a) && f.is_infinity(b) && f.negative(a) != f.negative(b) {
            return self.invalid(f);
        }
        self.denormals(f, &[a, b]);
        if f.is_infinity(a) {
            return a;
        }
        if f.is_infinity(b) {
            return b;
        }
        let ((sa, ea), (sb, eb)) = (f.parts(a), f.parts(b));
        let ((na, sa, ea), (nb, sb, eb)) = if ea >= eb {
            ((f.negative(a), sa, ea), (f.negative(b), sb, eb))
        } else {
            ((f.negative(b), sb, eb), (f.negative(a), sa, ea))
        };
        // Line them up: the larger moves up as far as there is room, then the smaller moves down
        // and leaves what it loses in its lowest bit.
        let distance = ea - eb;
        let up = distance.min(64);
        let big = sa << up;
        let down = (distance - up).min(127);
        let small = sb >> down | u128::from(sb & ((1 << down) - 1) != 0);
        let exp = ea - up;
        let (negative, sum) = if na == nb {
            (na, big + small)
        } else if big >= small {
            (na, big - small)
        } else {
            (nb, small - big)
        };
        if sum != 0 {
            return self.pack(f, negative, sum, exp);
        }
        if na == nb {
            if na {
                f.sign()
            } else {
                0
            }
        } else {
            self.zero_sum(f)
        }
    }

    pub fn mul(&mut self, f: Format, a: u64, b: u64) -> u64 {
        let (a, b) = (self.input(f, a), self.input(f, b));
        if f.is_nan(a) || f.is_nan(b) {
            return self.nan(f, a, b);
        }
        let sign = (a ^ b) & f.sign();
        let infinite = f.is_infinity(a) || f.is_infinity(b);
        let zero = f.is_zero(a) || f.is_zero(b);
        if infinite && zero {
            return self.invalid(f);
        }
        self.denormals(f, &[a, b]);
        if infinite {
            return sign | f.infinity();
        }
        if zero {
            return sign;
        }
        let ((sa, ea), (sb, eb)) = (f.parts(a), f.parts(b));
        self.pack(f, sign != 0, sa * sb, ea + eb)
    }

    pub fn div(&mut self, f: Format, a: u64, b: u64) -> u64 {
        let (a, b) = (self.input(f, a), self.input(f, b));
        if f.is_nan(a) || f.is_nan(b) {
            return self.nan(f, a, b);
        }
        let sign = (a ^ b) & f.sign();
        if f.is_infinity(a) && f.is_infinity(b) || f.is_zero(a) && f.is_zero(b) {
            return self.invalid(f);
        }
        if f.is_zero(b) && !f.is_infinity(a) {
            self.flags |= DIVIDE;
            return sign | f.infinity();
        }
        self.denormals(f, &[a, b]);
        if f.is_infinity(a) {
            return sign | f.infinity();
        }
        if f.is_infinity(b) || f.is_zero(a) {
            return sign;
        }
        let ((sa, ea), (sb, eb)) = (f.normal_parts(a), f.normal_parts(b));
        let dividend = sa << 64;
        let quotient = (dividend / sb) | u128::from(!dividend.is_multiple_of(sb));
        self.pack(f, sign != 0, quotient, ea - eb - 64)
    }

    pub fn sqrt(&mut self, f: Format, a: u64) -> u64 {
        let a = self.input(f, a);
        if f.is_nan(a) {
            return self.nan(f, a, a);
        }
        if f.is_zero(a) {
            return a;
        }
        if f.negative(a) {
            return self.invalid(f);
        }
        self.denormals(f, &[a]);
        if f.is_infinity(a) {
            return a;
        }
        let (sig, exp) = f.normal_parts(a);
        // Up by enough places to leave an even exponent and more bits than the result keeps.
        let up = 72 + (exp & 1);
        let square = sig << up;
        let root = square.isqrt();
        let root = root | u128::from(root * root != square);
        self.pack(f, false, root, (exp - up) / 2)
    }

    /// MIN and MAX give the second operand whenever the first does not win outright: for NaNs,
    /// which are invalid even when quiet, and for two zeros.
    pub fn min_max(&mut self, f: Format, a: u64, b: u64, max: bool) -> u64 {
        let (a, b) = (self.input(f, a), self.input(f, b));
        if f.is_nan(a) || f.is_nan(b) {
            self.flags |= INVALID;
            return b;
        }
        self.denormals(f, &[a, b]);
        let first = if max { order(f, a, b).is_gt() } else { order(f, a, b).is_lt() };
        if first {
            a
        } else {
            b
        }
    }

    /// `None` when unordered. `loud` also signals for a quiet NaN.
    pub fn compare(&mut self, f: Format, a: u64, b: u64, loud: bool) -> Option<core::cmp::Ordering> {
        let (a, b) = (self.input(f, a), self.input(f, b));
        if f.is_nan(a) || f.is_nan(b) {
            if loud || f.is_signalling(a) || f.is_signalling(b) {
                self.flags |= INVALID;
            }
            return None;
        }
        self.denormals(f, &[a, b]);
        Some(order(f, a, b))
    }

    /// A signed integer of `bits` bits. What does not fit, and NaN, is the smallest one.
    pub fn round_to_int(&mut self, f: Format, a: u64, bits: u32, round: Round) -> u64 {
        let a = self.input(f, a);
        let indefinite = 1 << (bits - 1);
        if f.is_nan(a) || f.is_infinity(a) {
            self.flags |= INVALID;
            return indefinite;
        }
        let (sig, exp) = f.parts(a);
        // Every significand has at most 53 bits, so 2^64 and up is out of range.
        if sig != 0 && exp > 64 {
            self.flags |= INVALID;
            return indefinite;
        }
        let negative = f.negative(a);
        let (magnitude, inexact) = if exp >= 0 {
            (sig << exp.min(64), false)
        } else {
            let (m, inexact) = round_shift(sig, -exp, negative, round);
            (m.into(), inexact)
        };
        let limit = u128::from(indefinite);
        if magnitude > limit || magnitude == limit && !negative {
            self.flags |= INVALID;
            return indefinite;
        }
        self.flags |= if inexact { PRECISION } else { 0 };
        let magnitude = magnitude as u64;
        let v = if negative { magnitude.wrapping_neg() } else { magnitude };
        v & u64::MAX >> (64 - bits)
    }

    pub fn float_of(&mut self, f: Format, v: i64) -> u64 {
        if v == 0 {
            return 0;
        }
        self.pack(f, v < 0, v.unsigned_abs().into(), 0)
    }

    /// Between the two formats.
    pub fn convert(&mut self, from: Format, to: Format, a: u64) -> u64 {
        let a = self.input(from, a);
        let sign = if from.negative(a) { to.sign() } else { 0 };
        if from.is_nan(a) {
            if from.is_signalling(a) {
                self.flags |= INVALID;
            }
            let payload = a & from.fraction_mask();
            let payload = if to.fraction > from.fraction {
                payload << (to.fraction - from.fraction)
            } else {
                payload >> (from.fraction - to.fraction)
            };
            return sign | to.infinity() | to.quiet() | payload;
        }
        self.denormals(from, &[a]);
        if from.is_infinity(a) {
            return sign | to.infinity();
        }
        if from.is_zero(a) {
            return sign;
        }
        let (sig, exp) = from.parts(a);
        self.pack(to, sign != 0, sig, exp)
    }

    /// ROUNDPS and the like: to an integral value of the same format. No denormal exception.
    pub fn integral(&mut self, f: Format, a: u64, round: Round, inexact_counts: bool) -> u64 {
        let a = self.input(f, a);
        if f.is_nan(a) {
            return self.nan(f, a, a);
        }
        let (sig, exp) = f.parts(a);
        if f.is_infinity(a) || f.is_zero(a) || exp >= 0 {
            return a;
        }
        let sign = a & f.sign();
        let (whole, inexact) = round_shift(sig, -exp, f.negative(a), round);
        if inexact && inexact_counts {
            self.flags |= PRECISION;
        }
        if whole == 0 {
            sign
        } else {
            sign | self.pack(f, false, whole.into(), 0)
        }
    }

    /// The approximate reciprocal, or reciprocal of the square root, of a single. Makers differ; the
    /// choice here is the exact value rounded to twelve significant bits, which is within their
    /// bound of 1.5 * 2^-12. MXCSR has no say and nothing is signalled.
    pub fn approximate(a: u64, root: bool) -> u64 {
        let f = F32;
        let sign = a & f.sign();
        if f.is_nan(a) {
            return a | f.quiet();
        }
        // Denormals count as zero.
        if a & f.infinity() == 0 {
            return sign | f.infinity();
        }
        if root && sign != 0 {
            return f.default_nan();
        }
        if f.is_infinity(a) {
            return sign;
        }
        // In double precision the value is exact enough that rounding it again is safe.
        let mut exact = Env::new(0x1f80);
        let wide = exact.convert(F32, F64, a);
        let wide = if root { exact.sqrt(F64, wide) } else { wide };
        let one = exact.float_of(F64, 1);
        let inverse = exact.div(F64, one, wide);
        let step = F64.fraction - 11;
        let short = (inverse + (1 << (step - 1))) & !((1 << step) - 1);
        let narrow = exact.convert(F64, F32, short);
        // A reciprocal too small to be normal is zero.
        if narrow & f.infinity() == 0 {
            sign
        } else {
            narrow
        }
    }
}

/// The order of two values that are not NaNs; the zeros are equal.
fn order(f: Format, a: u64, b: u64) -> core::cmp::Ordering {
    let number = |v: u64| {
        let magnitude = (v & !f.sign()) as i64;
        if f.negative(v) {
            -magnitude
        } else {
            magnitude
        }
    };
    number(a).cmp(&number(b))
}
