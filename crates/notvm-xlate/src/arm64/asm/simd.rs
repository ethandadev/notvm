//! NEON: operations on vector registers.

use super::*;

ops!(
    /// How a vector register is cut up: the number of lanes and their size. The value is Q and size.
    Arr { B8 = 0, B16 = 4, H4 = 1, H8 = 5, S2 = 2, S4 = 6, D1 = 3, D2 = 7 }
);
ops!(
    /// The size of one lane, as a power of two bytes.
    Lane { B = 0, H = 1, S = 2, D = 3 }
);

impl Arr {
    pub fn lane(self) -> Lane {
        Lane::ALL[(self.code() & 3) as usize]
    }

    pub(super) fn q(self) -> u32 {
        (self.code() >> 2) << 30
    }

    pub(super) fn size(self) -> u32 {
        self.code() & 3
    }
}

/// Which lane sizes an integer operation has, a bit for each, and whether D is among them.
const BHSD: u32 = 0b1111;
const BHS: u32 = 0b0111;
const HS: u32 = 0b0110;
const BH: u32 = 0b0011;
const B: u32 = 0b0001;

/// An integer operation: U, opcode and the sizes it has.
const fn int(u: u32, opcode: u32, sizes: u32) -> u32 {
    u << 29 | opcode << 11 | sizes
}

/// A floating point one: U, the upper size bit and the opcode.
const fn float(u: u32, a: u32, opcode: u32) -> u32 {
    u << 29 | a << 23 | opcode << 11
}

ops!(
    /// Integer operations on two vectors, lane by lane (the pairwise ones across neighbours).
    VecOp {
        Add = int(0, 16, BHSD), Sub = int(1, 16, BHSD), Addp = int(0, 23, BHSD),
        Mul = int(0, 19, BHS), Mla = int(0, 18, BHS), Mls = int(1, 18, BHS), Pmul = int(1, 19, B),
        Cmeq = int(1, 17, BHSD), Cmgt = int(0, 6, BHSD), Cmge = int(0, 7, BHSD), Cmhi = int(1, 6, BHSD),
        Cmhs = int(1, 7, BHSD), Cmtst = int(0, 17, BHSD),
        Sqadd = int(0, 1, BHSD), Uqadd = int(1, 1, BHSD), Sqsub = int(0, 5, BHSD), Uqsub = int(1, 5, BHSD),
        Sshl = int(0, 8, BHSD), Ushl = int(1, 8, BHSD), Sqshl = int(0, 9, BHSD), Uqshl = int(1, 9, BHSD),
        Srshl = int(0, 10, BHSD), Urshl = int(1, 10, BHSD), Sqrshl = int(0, 11, BHSD), Uqrshl = int(1, 11, BHSD),
        Smax = int(0, 12, BHS), Umax = int(1, 12, BHS), Smin = int(0, 13, BHS), Umin = int(1, 13, BHS),
        Smaxp = int(0, 20, BHS), Umaxp = int(1, 20, BHS), Sminp = int(0, 21, BHS), Uminp = int(1, 21, BHS),
        Sabd = int(0, 14, BHS), Uabd = int(1, 14, BHS), Saba = int(0, 15, BHS), Uaba = int(1, 15, BHS),
        Shadd = int(0, 0, BHS), Uhadd = int(1, 0, BHS), Srhadd = int(0, 2, BHS), Urhadd = int(1, 2, BHS),
        Shsub = int(0, 4, BHS), Uhsub = int(1, 4, BHS),
        Sqdmulh = int(0, 22, HS), Sqrdmulh = int(1, 22, HS),
    }
);
ops!(
    /// The rounding doubling multiplies that add to or take from the destination.
    VecRdm { Sqrdmlah = 0, Sqrdmlsh = 1 << 11 }
);
ops!(
    /// Operations on the bits of two vectors, of 8 or 16 bytes. BSL, BIT and BIF choose between them.
    VecLogic {
        And = 0, Bic = 1 << 22, Orr = 2 << 22, Orn = 3 << 22,
        Eor = 1 << 29, Bsl = 1 << 29 | 1 << 22, Bit = 1 << 29 | 2 << 22, Bif = 1 << 29 | 3 << 22,
    }
);
ops!(
    /// Floating point operations on two vectors, in 2S, 4S, 2D, 4H or 8H.
    VecFp {
        Fadd = float(0, 0, 26), Fsub = float(0, 1, 26), Fmul = float(1, 0, 27), Fdiv = float(1, 0, 31),
        Fmla = float(0, 0, 25), Fmls = float(0, 1, 25), Fmulx = float(0, 0, 27),
        Fmax = float(0, 0, 30), Fmin = float(0, 1, 30), Fmaxnm = float(0, 0, 24), Fminnm = float(0, 1, 24),
        Faddp = float(1, 0, 26), Fmaxp = float(1, 0, 30), Fminp = float(1, 1, 30),
        Fmaxnmp = float(1, 0, 24), Fminnmp = float(1, 1, 24), Fabd = float(1, 1, 26),
        Fcmeq = float(0, 0, 28), Fcmge = float(1, 0, 28), Fcmgt = float(1, 1, 28),
        Facge = float(1, 0, 29), Facgt = float(1, 1, 29),
        Frecps = float(0, 0, 31), Frsqrts = float(0, 1, 31),
    }
);

/// A two register operation: U and opcode, and the sizes of the source it has.
const fn misc(u: u32, opcode: u32, sizes: u32) -> u32 {
    u << 29 | opcode << 12 | sizes
}

ops!(
    /// Integer operations on one vector. The `...z` ones compare with zero; SADDLP and its kin add
    /// neighbours into lanes twice as wide, the arrangement being the source's.
    VecUnary {
        Abs = misc(0, 11, BHSD), Neg = misc(1, 11, BHSD), Sqabs = misc(0, 7, BHSD), Sqneg = misc(1, 7, BHSD),
        Suqadd = misc(0, 3, BHSD), Usqadd = misc(1, 3, BHSD),
        Cmeqz = misc(0, 9, BHSD), Cmgtz = misc(0, 8, BHSD), Cmgez = misc(1, 8, BHSD), Cmltz = misc(0, 10, BHSD),
        Cmlez = misc(1, 9, BHSD),
        Cls = misc(0, 4, BHS), Clz = misc(1, 4, BHS), Cnt = misc(0, 5, B), Not = misc(1, 5, B),
        Rbit = misc(1, 5, B) | 1 << 22, Rev16 = misc(0, 1, B), Rev32 = misc(1, 0, BH), Rev64 = misc(0, 0, BHS),
        Saddlp = misc(0, 2, BHS), Uaddlp = misc(1, 2, BHS), Sadalp = misc(0, 6, BHS), Uadalp = misc(1, 6, BHS),
    }
);
ops!(
    /// Floating point operations on one vector, in 2S, 4S, 2D, 4H or 8H (the FRINT32 and FRINT64 ones
    /// not in H).
    VecFpUnary {
        Fabs = float_misc(0, 1, 15), Fneg = float_misc(1, 1, 15), Fsqrt = float_misc(1, 1, 31),
        Frintn = float_misc(0, 0, 24), Frintm = float_misc(0, 0, 25), Frintp = float_misc(0, 1, 24),
        Frintz = float_misc(0, 1, 25), Frinta = float_misc(1, 0, 24), Frintx = float_misc(1, 0, 25),
        Frinti = float_misc(1, 1, 25),
        Frint32z = float_misc(0, 0, 30), Frint64z = float_misc(0, 0, 31), Frint32x = float_misc(1, 0, 30),
        Frint64x = float_misc(1, 0, 31),
        Fcvtns = float_misc(0, 0, 26), Fcvtms = float_misc(0, 0, 27), Fcvtas = float_misc(0, 0, 28),
        Fcvtps = float_misc(0, 1, 26), Fcvtzs = float_misc(0, 1, 27), Fcvtnu = float_misc(1, 0, 26),
        Fcvtmu = float_misc(1, 0, 27), Fcvtau = float_misc(1, 0, 28), Fcvtpu = float_misc(1, 1, 26),
        Fcvtzu = float_misc(1, 1, 27), Scvtf = float_misc(0, 0, 29), Ucvtf = float_misc(1, 0, 29),
        Frecpe = float_misc(0, 1, 29), Frsqrte = float_misc(1, 1, 29),
        Fcmeqz = float_misc(0, 1, 13), Fcmgtz = float_misc(0, 1, 12), Fcmgez = float_misc(1, 1, 12),
        Fcmltz = float_misc(0, 1, 14), Fcmlez = float_misc(1, 1, 13),
    }
);

const fn float_misc(u: u32, a: u32, opcode: u32) -> u32 {
    u << 29 | a << 23 | opcode << 12
}

ops!(
    /// The estimates of 32-bit fixed point numbers, in 2S or 4S.
    VecEstimate { Urecpe = misc(0, 28, 0) | 1 << 23, Ursqrte = misc(1, 28, 0) | 1 << 23 }
);
ops!(
    /// Narrowing to half the lane: into the lower half of the destination with a 64-bit arrangement, into
    /// the upper half (XTN2) with a 128-bit one. The arrangement is the destination's.
    VecNarrow { Xtn = misc(0, 18, 0), Sqxtun = misc(1, 18, 0), Sqxtn = misc(0, 20, 0), Uqxtn = misc(1, 20, 0) }
);
ops!(
    /// Reductions of a whole vector to one number. SADDLV and UADDLV give one twice as wide.
    VecAcross {
        Addv = misc(0, 27, 0), Smaxv = misc(0, 10, 0), Umaxv = misc(1, 10, 0), Sminv = misc(0, 26, 0),
        Uminv = misc(1, 26, 0), Saddlv = misc(0, 3, 0), Uaddlv = misc(1, 3, 0),
    }
);
ops!(
    /// The floating point reductions, of 4S, 4H or 8H.
    VecFpAcross {
        Fmaxnmv = 12 << 12, Fminnmv = 12 << 12 | 1 << 23, Fmaxv = 15 << 12, Fminv = 15 << 12 | 1 << 23,
    }
);
ops!(
    /// Operations that widen: the named arrangement is the narrow one, and a 128-bit one takes the upper
    /// halves (the `2` of the name). The W forms have a wide first source; ADDHN and its kin narrow two
    /// wide sources.
    VecWiden {
        Saddl = misc(0, 0, BHS), Uaddl = misc(1, 0, BHS), Saddw = misc(0, 1, BHS), Uaddw = misc(1, 1, BHS),
        Ssubl = misc(0, 2, BHS), Usubl = misc(1, 2, BHS), Ssubw = misc(0, 3, BHS), Usubw = misc(1, 3, BHS),
        Addhn = misc(0, 4, BHS), Raddhn = misc(1, 4, BHS), Sabal = misc(0, 5, BHS), Uabal = misc(1, 5, BHS),
        Subhn = misc(0, 6, BHS), Rsubhn = misc(1, 6, BHS), Sabdl = misc(0, 7, BHS), Uabdl = misc(1, 7, BHS),
        Smlal = misc(0, 8, BHS), Umlal = misc(1, 8, BHS), Smlsl = misc(0, 10, BHS), Umlsl = misc(1, 10, BHS),
        Smull = misc(0, 12, BHS), Umull = misc(1, 12, BHS), Sqdmlal = misc(0, 9, HS),
        Sqdmlsl = misc(0, 11, HS), Sqdmull = misc(0, 13, HS), Pmull = misc(0, 14, 0b1001),
    }
);
ops!(
    /// Dot products of bytes into words, in 2S or 4S.
    VecDot { Sdot = 0, Udot = 1 << 29 }
);
ops!(
    /// Rearrangements of two vectors.
    VecPermute { Uzp1 = 1, Trn1 = 2, Zip1 = 3, Uzp2 = 5, Trn2 = 6, Zip2 = 7 }
);
ops!(
    /// The reductions of the two lanes of one vector to one number (ADDP and FADDP of a scalar).
    Pairwise {
        Addp = 0, Faddp = 13 << 12, Fmaxp = 15 << 12, Fminp = 15 << 12 | 1 << 23, Fmaxnmp = 12 << 12,
        Fminnmp = 12 << 12 | 1 << 23,
    }
);
ops!(
    /// The AES rounds, on 16 bytes.
    Aes { Aese = 4, Aesd = 5, Aesmc = 6, Aesimc = 7 }
);

impl Asm {
    fn vvv(&mut self, word: u32, d: VReg, n: VReg, m: VReg) {
        self.word(word | m.field() << 16 | n.field() << 5 | d.field());
    }

    fn vv(&mut self, word: u32, d: VReg, n: VReg) {
        self.word(word | n.field() << 5 | d.field());
    }

    pub fn vec(&mut self, op: VecOp, arr: Arr, d: VReg, n: VReg, m: VReg) -> Result {
        check(op.code() & 1 << arr.size() != 0 && arr != Arr::D1, Error::Form)?;
        self.vvv(0x0e20_0400 | arr.q() | arr.size() << 22 | op.code() & !0xf, d, n, m);
        Ok(())
    }

    pub fn vec_rdm(&mut self, op: VecRdm, arr: Arr, d: VReg, n: VReg, m: VReg) -> Result {
        check(matches!(arr.lane(), Lane::H | Lane::S), Error::Form)?;
        self.vvv(0x2e00_8400 | arr.q() | arr.size() << 22 | op.code(), d, n, m);
        Ok(())
    }

    pub fn vec_logic(&mut self, op: VecLogic, arr: Arr, d: VReg, n: VReg, m: VReg) -> Result {
        check(matches!(arr, Arr::B8 | Arr::B16), Error::Form)?;
        self.vvv(0x0e20_1c00 | arr.q() | op.code(), d, n, m);
        Ok(())
    }

    /// MOV of a whole register, or of its lower half with `B8`.
    pub fn vec_mov(&mut self, arr: Arr, d: VReg, n: VReg) -> Result {
        self.vec_logic(VecLogic::Orr, arr, d, n, n)
    }

    pub fn vec_fp(&mut self, op: VecFp, arr: Arr, d: VReg, n: VReg, m: VReg) -> Result {
        let word = match arr {
            Arr::S2 | Arr::S4 => 0x0e20_0400 | op.code(),
            Arr::D2 => 0x0e60_0400 | op.code(),
            // Half precision has an encoding of its own, with only the low three bits of the opcode.
            Arr::H4 | Arr::H8 => 0x0e40_0400 | op.code() & !(24 << 11),
            _ => return Err(Error::Form),
        };
        self.vvv(word | arr.q(), d, n, m);
        Ok(())
    }

    pub fn vec_unary(&mut self, op: VecUnary, arr: Arr, d: VReg, n: VReg) -> Result {
        check(op.code() & 1 << arr.size() != 0 && arr != Arr::D1, Error::Form)?;
        self.vv(0x0e20_0800 | arr.q() | arr.size() << 22 | op.code() & !0xf, d, n);
        Ok(())
    }

    pub fn vec_fp_unary(&mut self, op: VecFpUnary, arr: Arr, d: VReg, n: VReg) -> Result {
        // FRINT32 and FRINT64 are opcodes 30 and 31 with the upper size bit clear.
        let rounds_to_integer = op.code() & (1 << 23) == 0 && (op.code() >> 12 & 31) >= 30;
        let word = match arr {
            Arr::S2 | Arr::S4 => 0x0e20_0800,
            Arr::D2 => 0x0e60_0800,
            Arr::H4 | Arr::H8 if !rounds_to_integer => 0x0e70_0800 | 1 << 19,
            _ => return Err(Error::Form),
        };
        // The half precision forms have opcodes 12 to 15 and 24 to 29 as single precision does.
        self.vv(word | arr.q() | op.code(), d, n);
        Ok(())
    }

    pub fn vec_estimate(&mut self, op: VecEstimate, arr: Arr, d: VReg, n: VReg) -> Result {
        check(matches!(arr, Arr::S2 | Arr::S4), Error::Form)?;
        self.vv(0x0e20_0800 | arr.q() | op.code(), d, n);
        Ok(())
    }

    pub fn vec_narrow(&mut self, op: VecNarrow, to: Arr, d: VReg, n: VReg) -> Result {
        check(to.lane() != Lane::D, Error::Form)?;
        self.vv(0x0e20_0800 | to.q() | to.size() << 22 | op.code(), d, n);
        Ok(())
    }

    /// FCVTL: from half to single (`from` is 4H or 8H) or single to double (2S or 4S).
    pub fn fcvtl(&mut self, from: Arr, d: VReg, n: VReg) -> Result {
        let size = match from {
            Arr::H4 | Arr::H8 => 0,
            Arr::S2 | Arr::S4 => 1,
            _ => return Err(Error::Form),
        };
        self.vv(0x0e21_7800 | from.q() | size << 22, d, n);
        Ok(())
    }

    /// FCVTN: the way back, `to` being the narrow arrangement. With `odd` it is FCVTXN, double to single
    /// only, which keeps a later rounding right.
    pub fn fcvtn(&mut self, to: Arr, odd: bool, d: VReg, n: VReg) -> Result {
        let size = match to {
            Arr::H4 | Arr::H8 if !odd => 0,
            Arr::S2 | Arr::S4 => 1,
            _ => return Err(Error::Form),
        };
        self.vv(0x0e21_6800 | to.q() | (odd as u32) << 29 | size << 22, d, n);
        Ok(())
    }

    /// SHLL: widens and shifts left by the width of the narrow lane.
    pub fn shll(&mut self, from: Arr, d: VReg, n: VReg) -> Result {
        check(from.lane() != Lane::D, Error::Form)?;
        self.vv(0x2e21_3800 | from.q() | from.size() << 22, d, n);
        Ok(())
    }

    pub fn across(&mut self, op: VecAcross, arr: Arr, d: VReg, n: VReg) -> Result {
        check(arr.lane() != Lane::D && arr != Arr::S2, Error::Form)?;
        self.vv(0x0e30_0800 | arr.q() | arr.size() << 22 | op.code(), d, n);
        Ok(())
    }

    pub fn fp_across(&mut self, op: VecFpAcross, arr: Arr, d: VReg, n: VReg) -> Result {
        let word = match arr {
            Arr::S4 => 0x6e30_0800,
            Arr::H4 => 0x0e30_0800,
            Arr::H8 => 0x4e30_0800,
            _ => return Err(Error::Form),
        };
        self.vv(word | op.code(), d, n);
        Ok(())
    }

    pub fn vec_widen(&mut self, op: VecWiden, narrow: Arr, d: VReg, n: VReg, m: VReg) -> Result {
        check(op.code() & 1 << narrow.size() != 0, Error::Form)?;
        self.vvv(0x0e20_0000 | narrow.q() | narrow.size() << 22 | op.code() & !0xf, d, n, m);
        Ok(())
    }

    pub fn vec_dot(&mut self, op: VecDot, arr: Arr, d: VReg, n: VReg, m: VReg) -> Result {
        check(matches!(arr, Arr::S2 | Arr::S4), Error::Form)?;
        self.vvv(0x0e80_9400 | arr.q() | op.code(), d, n, m);
        Ok(())
    }

    pub fn permute(&mut self, op: VecPermute, arr: Arr, d: VReg, n: VReg, m: VReg) -> Result {
        check(arr != Arr::D1, Error::Form)?;
        self.vvv(0x0e00_0800 | arr.q() | arr.size() << 22 | op.code() << 12, d, n, m);
        Ok(())
    }

    /// EXT: the vector that starts `from` bytes into the pair `m:n`; of 8B or 16B.
    pub fn ext(&mut self, arr: Arr, d: VReg, n: VReg, m: VReg, from: u32) -> Result {
        let bytes = match arr {
            Arr::B8 => 8,
            Arr::B16 => 16,
            _ => return Err(Error::Form),
        };
        check(from < bytes, Error::Immediate)?;
        self.vvv(0x2e00_0000 | arr.q() | from << 11, d, n, m);
        Ok(())
    }

    /// TBL, or TBX with `keep`: looks each byte of `m` up in a table of 1 to 4 registers, `table` and those
    /// after it (V0 follows V31).
    pub fn tbl(&mut self, keep: bool, arr: Arr, d: VReg, table: VReg, registers: u32, m: VReg) -> Result {
        check(matches!(arr, Arr::B8 | Arr::B16), Error::Form)?;
        check((1..=4).contains(&registers), Error::Immediate)?;
        self.vvv(0x0e00_0000 | arr.q() | (registers - 1) << 13 | (keep as u32) << 12, d, table, m);
        Ok(())
    }

    pub fn pairwise(&mut self, op: Pairwise, size: Precision, d: VReg, n: VReg) -> Result {
        let word = match (op, size) {
            (Pairwise::Addp, Precision::D) => 0x5ef1_b800,
            (Pairwise::Addp, _) => return Err(Error::Form),
            (_, Precision::S) => 0x7e30_0800 | op.code(),
            (_, Precision::D) => 0x7e70_0800 | op.code(),
            (_, Precision::H) => 0x5e30_0800 | op.code(),
        };
        self.vv(word, d, n);
        Ok(())
    }

    pub fn aes(&mut self, op: Aes, d: VReg, n: VReg) {
        self.vv(0x4e28_0800 | op.code() << 12, d, n);
    }
}
