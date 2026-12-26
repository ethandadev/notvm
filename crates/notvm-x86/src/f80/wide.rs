//! A float with 128 bits of significand, for the constants, sines and logarithms. It cuts rather
//! than rounds: its error is far below the 64 bits its results are rounded to.

/// `significand * 2^(exponent - 127)`, bit 127 set, or zero.
#[derive(Clone, Copy, Debug)]
pub(super) struct Wide {
    pub negative: bool,
    pub exponent: i32,
    pub significand: u128,
}

impl Wide {
    pub const ZERO: Wide = Wide { negative: false, exponent: 0, significand: 0 };

    /// `significand * 2^(exponent - 127)`, not normalised.
    pub fn new(negative: bool, exponent: i32, significand: u128) -> Wide {
        if significand == 0 {
            return Wide { negative, ..Wide::ZERO };
        }
        let shift = significand.leading_zeros();
        Wide { negative, exponent: exponent - shift as i32, significand: significand << shift }
    }

    pub fn integer(v: i64) -> Wide {
        Wide::new(v < 0, 127, v.unsigned_abs().into())
    }

    pub fn is_zero(self) -> bool {
        self.significand == 0
    }

    pub fn negated(self) -> Wide {
        Wide { negative: !self.negative, ..self }
    }

    fn below(self, other: Wide) -> bool {
        !other.is_zero() && (self.is_zero() || (self.exponent, self.significand) < (other.exponent, other.significand))
    }

    pub fn add(self, other: Wide) -> Wide {
        let (a, b) = if self.below(other) { (other, self) } else { (self, other) };
        if b.is_zero() {
            return a;
        }
        let apart = (a.exponent - b.exponent) as u32;
        let small = if apart < 128 { b.significand >> apart } else { 0 };
        let lost = apart >= 128 || small << apart != b.significand;
        if a.negative == b.negative {
            let (sum, carry) = a.significand.overflowing_add(small);
            if carry {
                Wide { exponent: a.exponent + 1, significand: sum >> 1 | 1 << 127, ..a }
            } else {
                Wide { significand: sum, ..a }
            }
        } else {
            // Cut towards zero: what was lost takes one more unit off.
            Wide::new(a.negative, a.exponent, a.significand - small - u128::from(lost))
        }
    }

    pub fn sub(self, other: Wide) -> Wide {
        self.add(other.negated())
    }

    pub fn mul(self, other: Wide) -> Wide {
        let negative = self.negative != other.negative;
        let split = |v: u128| (v >> 64, v & u128::from(u64::MAX));
        let (ah, al) = split(self.significand);
        let (bh, bl) = split(other.significand);
        let (mid1, mid2) = (split(ah * bl), split(al * bh));
        let carry = (split(al * bl).0 + mid1.1 + mid2.1) >> 64;
        let high = ah * bh + mid1.0 + mid2.0 + carry;
        Wide::new(negative, self.exponent + other.exponent + 1, high)
    }

    /// `self / other`; `other` is not zero.
    pub fn div(self, other: Wide) -> Wide {
        let negative = self.negative != other.negative;
        let (mut left, divisor) = (self.significand, other.significand);
        let (mut quotient, mut carry) = (0u128, false);
        for _ in 0..128 {
            quotient <<= 1;
            if carry || left >= divisor {
                left = left.wrapping_sub(divisor);
                quotient |= 1;
            }
            carry = left >> 127 != 0;
            left <<= 1;
        }
        Wide::new(negative, self.exponent - other.exponent, quotient)
    }

    /// Whether adding `term` to `self` no longer changes it.
    pub fn swallows(self, term: Wide) -> bool {
        term.is_zero() || (!self.is_zero() && term.exponent < self.exponent - 130)
    }
}
