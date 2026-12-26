//! NEON with numbers: single lanes, immediates and shifts.

use super::*;

ops!(
    /// The shifts by a number that keep the lane's size. SRI and SLI keep the bits shifted out of the way,
    /// SSRA and its kin add to the destination. The value is U and opcode.
    VecShift {
        Sshr = 0, Ushr = 1 << 29, Ssra = 2 << 11, Usra = 1 << 29 | 2 << 11, Srshr = 4 << 11,
        Urshr = 1 << 29 | 4 << 11, Srsra = 6 << 11, Ursra = 1 << 29 | 6 << 11, Sri = 1 << 29 | 8 << 11,
        Shl = 10 << 11, Sli = 1 << 29 | 10 << 11, Sqshlu = 1 << 29 | 12 << 11, Sqshl = 14 << 11,
        Uqshl = 1 << 29 | 14 << 11,
    }
);
ops!(
    /// Shifts right into lanes of half the size; the arrangement and the range are the destination's.
    ShiftNarrow {
        Shrn = 16 << 11, Sqshrun = 1 << 29 | 16 << 11, Rshrn = 17 << 11, Sqrshrun = 1 << 29 | 17 << 11,
        Sqshrn = 18 << 11, Uqshrn = 1 << 29 | 18 << 11, Sqrshrn = 19 << 11, Uqrshrn = 1 << 29 | 19 << 11,
    }
);
ops!(
    /// Widening with a shift left; the arrangement and the range are the source's. With 0 it is SXTL, UXTL.
    ShiftLong { Sshll = 20 << 11, Ushll = 1 << 29 | 20 << 11 }
);
ops!(
    /// Conversions between floats and fixed point numbers in vectors of H, S or D.
    VecFixed { Scvtf = 28 << 11, Ucvtf = 1 << 29 | 28 << 11, Fcvtzs = 31 << 11, Fcvtzu = 1 << 29 | 31 << 11 }
);
ops!(
    /// Multiplications of a vector by one lane of another.
    ByElement {
        Mla = 1 << 29, Mls = 1 << 29 | 4 << 12, Mul = 8 << 12, Sqdmulh = 12 << 12, Sqrdmulh = 13 << 12,
        Fmla = 1 << 12, Fmls = 5 << 12, Fmul = 9 << 12,
    }
);

/// Whether a lane number fits a vector of `lane`s.
fn lane_index(lane: Lane, index: u32) -> Result<u32> {
    let code = lane.code();
    check(index < 16 >> code, Error::Immediate)?;
    Ok((index << (code + 1) | 1 << code) << 16)
}

/// The eight bits that say which bytes of `value` are all ones, if the others are all zeros.
fn byte_mask(value: u64) -> Option<u8> {
    value.to_le_bytes().iter().enumerate().try_fold(0, |mask, (at, &byte)| match byte {
        0 => Some(mask),
        0xff => Some(mask | 1 << at),
        _ => None,
    })
}

/// The cmode, op and the eight bits of a vector MOVI or MVNI that gives each 64 bits of the register `value`.
fn move_imm(value: u64) -> Option<(u32, u32, u8)> {
    // First, so that zero is `movi v.2d, #0`, which Apple's cores know as no work at all.
    if let Some(mask) = byte_mask(value) {
        return Some((14, 1, mask));
    }
    let byte = value as u8;
    if value == u64::from(byte) * 0x0101_0101_0101_0101 {
        return Some((14, 0, byte));
    }
    let word = value as u32;
    if value == u64::from(word) * 0x1_0000_0001 {
        for (op, word) in [(0, word), (1, !word)] {
            let half = word as u16;
            if word == u32::from(half) * 0x1_0001 {
                for at in 0..2 {
                    if half & !(0xff << (at * 8)) == 0 {
                        return Some((8 + 2 * at, op, (half >> (at * 8)) as u8));
                    }
                }
            }
            for at in 0..4 {
                if word & !(0xff << (at * 8)) == 0 {
                    return Some((2 * at, op, (word >> (at * 8)) as u8));
                }
            }
            // MSL: ones shifted in from below.
            for (cmode, at) in [(12, 8), (13, 16)] {
                let ones = (1u32 << at) - 1;
                if word & ones == ones && word >> at <= 0xff {
                    return Some((cmode, op, (word >> at) as u8));
                }
            }
        }
    }
    None
}

impl Asm {
    /// `q_op` has the Q bit, the op bit and, for half precision, bit 11.
    fn modified(&mut self, q_op: u32, cmode: u32, imm: u32, d: VReg) {
        let fields = (imm >> 5) << 16 | cmode << 12 | (imm & 31) << 5;
        self.word(0x0f00_0400 | q_op | fields | d.field());
    }

    /// MOVI or MVNI that fills each 64 bits of the register with `value` (of the low half only, with
    /// `whole` false), if one instruction can.
    pub fn movi(&mut self, whole: bool, d: VReg, value: u64) -> Result {
        let (cmode, op, imm) = move_imm(value).ok_or(Error::Immediate)?;
        self.modified((whole as u32) << 30 | op << 29, cmode, u32::from(imm), d);
        Ok(())
    }

    /// ORR of one byte, shifted left by `shift` bits, into every H or S lane; BIC with `clear`.
    pub fn vec_bits(&mut self, clear: bool, arr: Arr, d: VReg, byte: u32, shift: u32) -> Result {
        let (cmode, lanes) = match arr.lane() {
            Lane::H => (9, 2),
            Lane::S => (1, 4),
            _ => return Err(Error::Form),
        };
        check(byte <= 0xff && shift.is_multiple_of(8) && shift / 8 < lanes, Error::Immediate)?;
        self.modified(arr.q() | (clear as u32) << 29, cmode + 2 * (shift / 8), byte, d);
        Ok(())
    }

    /// FMOV of one number into every lane.
    pub fn vec_fmov_imm(&mut self, arr: Arr, d: VReg, value: f64) -> Result {
        let imm = fp_imm(value).ok_or(Error::Immediate)?;
        let kind = match arr {
            Arr::H4 | Arr::H8 => 1 << 11,
            Arr::S2 | Arr::S4 => 0,
            Arr::D2 => 1 << 29,
            _ => return Err(Error::Form),
        };
        self.modified(arr.q() | kind, 15, imm, d);
        Ok(())
    }

    /// The `immh:immb` field: esize plus the shift for a left shift, twice esize less it for a right one.
    fn shifted(&mut self, word: u32, lane: Lane, right: bool, by: u32, d: VReg, n: VReg) -> Result {
        let esize = 8 << lane.code();
        let field = if right {
            check(by >= 1 && by <= esize, Error::Immediate)?;
            2 * esize - by
        } else {
            check(by < esize, Error::Immediate)?;
            esize + by
        };
        self.word(word | field << 16 | n.field() << 5 | d.field());
        Ok(())
    }

    pub fn vec_shift(&mut self, op: VecShift, arr: Arr, d: VReg, n: VReg, by: u32) -> Result {
        check(arr != Arr::D1, Error::Form)?;
        // SHL, SLI, SQSHLU, SQSHL and UQSHL go left.
        let left = (op.code() >> 11 & 31) >= 10;
        self.shifted(0x0f00_0400 | arr.q() | op.code(), arr.lane(), !left, by, d, n)
    }

    pub fn shift_narrow(&mut self, op: ShiftNarrow, to: Arr, d: VReg, n: VReg, by: u32) -> Result {
        check(to.lane() != Lane::D, Error::Form)?;
        self.shifted(0x0f00_0400 | to.q() | op.code(), to.lane(), true, by, d, n)
    }

    pub fn shift_long(&mut self, op: ShiftLong, from: Arr, d: VReg, n: VReg, by: u32) -> Result {
        check(from.lane() != Lane::D, Error::Form)?;
        self.shifted(0x0f00_0400 | from.q() | op.code(), from.lane(), false, by, d, n)
    }

    pub fn vec_fixed(&mut self, op: VecFixed, arr: Arr, d: VReg, n: VReg, fbits: u32) -> Result {
        check(arr.lane() != Lane::B && arr != Arr::D1, Error::Form)?;
        self.shifted(0x0f00_0400 | arr.q() | op.code(), arr.lane(), true, fbits, d, n)
    }

    /// `arr` is that of the vectors; `index` picks the lane of `m`. With H lanes `m` must be below V16.
    pub fn by_element(&mut self, op: ByElement, arr: Arr, d: VReg, n: VReg, m: VReg, index: u32) -> Result {
        let float = matches!(op, ByElement::Fmla | ByElement::Fmls | ByElement::Fmul);
        let (size, bits) = match arr {
            Arr::H4 | Arr::H8 => {
                check(index < 8, Error::Immediate)?;
                check(m.number() < 16, Error::Register)?;
                (if float { 0 } else { 1 }, (index >> 2) << 11 | (index >> 1 & 1) << 21 | (index & 1) << 20)
            }
            Arr::S2 | Arr::S4 => {
                check(index < 4, Error::Immediate)?;
                (2, (index >> 1) << 11 | (index & 1) << 21)
            }
            Arr::D2 if float => {
                check(index < 2, Error::Immediate)?;
                (3, index << 11)
            }
            _ => return Err(Error::Form),
        };
        let word = 0x0f00_0000 | arr.q() | size << 22 | op.code() | bits;
        self.word(word | m.field() << 16 | n.field() << 5 | d.field());
        Ok(())
    }

    /// DUP: one lane of `n` into every lane of `d`.
    pub fn dup(&mut self, arr: Arr, d: VReg, n: VReg, index: u32) -> Result {
        check(arr != Arr::D1, Error::Form)?;
        let imm = lane_index(arr.lane(), index)?;
        self.word(0x0e00_0400 | arr.q() | imm | n.field() << 5 | d.field());
        Ok(())
    }

    /// DUP of a general register into every lane: a W register, or an X register for 2D.
    pub fn dup_from(&mut self, arr: Arr, d: VReg, n: impl RegZr) -> Result {
        check(arr != Arr::D1, Error::Form)?;
        let imm = lane_index(arr.lane(), 0)?;
        self.word(0x0e00_0c00 | arr.q() | imm | n.field() << 5 | d.field());
        Ok(())
    }

    /// One lane into a register of its own, the rest of it cleared (MOV of a scalar).
    pub fn dup_scalar(&mut self, lane: Lane, d: VReg, n: VReg, index: u32) -> Result {
        let imm = lane_index(lane, index)?;
        self.word(0x5e00_0400 | imm | n.field() << 5 | d.field());
        Ok(())
    }

    /// INS from a general register into one lane; the others stay.
    pub fn ins_from(&mut self, lane: Lane, d: VReg, index: u32, n: impl RegZr) -> Result {
        let imm = lane_index(lane, index)?;
        self.word(0x4e00_1c00 | imm | n.field() << 5 | d.field());
        Ok(())
    }

    /// INS from a lane of `n` into a lane of `d`.
    pub fn ins(&mut self, lane: Lane, d: VReg, index: u32, n: VReg, from: u32) -> Result {
        let imm = lane_index(lane, index)?;
        lane_index(lane, from)?;
        self.word(0x6e00_0400 | imm | (from << lane.code()) << 11 | n.field() << 5 | d.field());
        Ok(())
    }

    /// UMOV: one lane into a general register, without its sign (into X only for a D lane).
    pub fn umov(&mut self, lane: Lane, d: impl RegZr, n: VReg, index: u32) -> Result {
        let imm = lane_index(lane, index)?;
        let q = (lane == Lane::D) as u32;
        self.word(0x0e00_3c00 | q << 30 | imm | n.field() << 5 | d.field());
        Ok(())
    }

    /// SMOV: the same with its sign, a B or H lane into W or X, an S lane into X.
    pub fn smov(&mut self, size: Size, lane: Lane, d: impl RegZr, n: VReg, index: u32) -> Result {
        check(lane != Lane::D && (lane != Lane::S || size == Size::X), Error::Form)?;
        let imm = lane_index(lane, index)?;
        let q = (size == Size::X) as u32;
        self.word(0x0e00_2c00 | q << 30 | imm | n.field() << 5 | d.field());
        Ok(())
    }
}
