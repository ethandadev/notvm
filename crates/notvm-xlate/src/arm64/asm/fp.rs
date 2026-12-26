//! Scalar floating point.

use super::*;

ops!(
    /// The precision of a scalar operation: half, single or double.
    Precision { H = 3, S = 0, D = 1 }
);
ops!(
    /// Operations on one value. The FRINT32 and FRINT64 forms have no half precision.
    Fp1 {
        Fmov = 0, Fabs = 1, Fneg = 2, Fsqrt = 3,
        Frintn = 8, Frintp = 9, Frintm = 10, Frintz = 11, Frinta = 12, Frintx = 14, Frinti = 15,
        Frint32z = 16, Frint32x = 17, Frint64z = 18, Frint64x = 19,
    }
);
ops!(
    /// Operations on two values.
    Fp2 { Fmul = 0, Fdiv = 1, Fadd = 2, Fsub = 3, Fmax = 4, Fmin = 5, Fmaxnm = 6, Fminnm = 7, Fnmul = 8 }
);
ops!(
    /// Fused multiply and add, `a` being what is added to.
    Fp3 { Fmadd = 0, Fmsub = 1 << 15, Fnmadd = 1 << 21, Fnmsub = 1 << 21 | 1 << 15 }
);
ops!(
    /// Float to integer, by the rounding in the name: N to nearest even, P up, M down, Z to zero, A to
    /// nearest away; S signed, U unsigned. The value is rmode and opcode.
    ToInt {
        Fcvtns = 0, Fcvtnu = 1, Fcvtas = 4, Fcvtau = 5, Fcvtps = 8, Fcvtpu = 9, Fcvtms = 16, Fcvtmu = 17,
        Fcvtzs = 24, Fcvtzu = 25,
    }
);
ops!(
    /// Integer to float.
    FromInt { Scvtf = 2, Ucvtf = 3 }
);

impl Precision {
    fn kind(self) -> u32 {
        self.code() << 22
    }
}

/// The 8 bits of an FMOV immediate, if `value` is one: ±(16 to 31)/16 times 2^-3 to 2^4.
pub fn fp_imm(value: f64) -> Option<u32> {
    let bits = value.to_bits();
    if bits & 0xffff_ffff_ffff != 0 {
        return None;
    }
    let top = (bits >> 48) as u32;
    // The exponent is NOT(b) followed by eight copies of b, then two bits of its own.
    let b = top >> 13 & 1;
    let copies = top >> 6 & 0xff;
    let good = copies == b * 0xff && top >> 14 & 1 == b ^ 1;
    good.then_some((top >> 15) << 7 | b << 6 | (top & 0x3f))
}

impl Asm {
    fn fp(&mut self, word: u32, d: u32, n: u32) {
        self.word(word | n << 5 | d);
    }

    pub fn fp1(&mut self, op: Fp1, size: Precision, d: VReg, n: VReg) -> Result {
        check(size != Precision::H || op.code() < 16, Error::Form)?;
        self.fp(0x1e20_4000 | size.kind() | op.code() << 15, d.field(), n.field());
        Ok(())
    }

    /// FCVT from one precision to another.
    pub fn fcvt(&mut self, to: Precision, from: Precision, d: VReg, n: VReg) -> Result {
        check(to != from, Error::Form)?;
        let target = match to {
            Precision::S => 4,
            Precision::D => 5,
            Precision::H => 7,
        };
        self.fp(0x1e20_4000 | from.kind() | target << 15, d.field(), n.field());
        Ok(())
    }

    pub fn fp2(&mut self, op: Fp2, size: Precision, d: VReg, n: VReg, m: VReg) {
        self.fp(0x1e20_0800 | size.kind() | m.field() << 16 | op.code() << 12, d.field(), n.field());
    }

    pub fn fp3(&mut self, op: Fp3, size: Precision, d: VReg, n: VReg, m: VReg, a: VReg) {
        let word = 0x1f00_0000 | size.kind() | op.code() | m.field() << 16 | a.field() << 10;
        self.fp(word, d.field(), n.field());
    }

    /// FCMP, or FCMPE with `signaling`.
    pub fn fcmp(&mut self, size: Precision, signaling: bool, n: VReg, m: VReg) {
        let word = 0x1e20_2000 | size.kind() | m.field() << 16 | (signaling as u32) << 4;
        self.fp(word, 0, n.field());
    }

    /// The same against zero.
    pub fn fcmp_zero(&mut self, size: Precision, signaling: bool, n: VReg) {
        self.fp(0x1e20_2008 | size.kind() | (signaling as u32) << 4, 0, n.field());
    }

    /// FCCMP, or FCCMPE with `signaling`.
    pub fn fccmp(&mut self, size: Precision, signaling: bool, n: VReg, m: VReg, nzcv: u32, cond: Cond) -> Result {
        check(nzcv < 16, Error::Immediate)?;
        let word = 0x1e20_0400 | size.kind() | m.field() << 16 | cond.bits() << 12 | (signaling as u32) << 4;
        self.fp(word, nzcv, n.field());
        Ok(())
    }

    pub fn fcsel(&mut self, size: Precision, d: VReg, n: VReg, m: VReg, cond: Cond) {
        self.fp(0x1e20_0c00 | size.kind() | m.field() << 16 | cond.bits() << 12, d.field(), n.field());
    }

    pub fn fmov_imm(&mut self, size: Precision, d: VReg, value: f64) -> Result {
        let imm = fp_imm(value).ok_or(Error::Immediate)?;
        self.word(0x1e20_1000 | size.kind() | imm << 13 | d.field());
        Ok(())
    }

    fn convert(&mut self, gp: Size, size: Precision, code: u32, d: u32, n: u32) {
        self.fp(0x1e20_0000 | gp.sf() | size.kind() | code << 16, d, n);
    }

    pub fn to_int(&mut self, op: ToInt, gp: Size, size: Precision, d: impl RegZr, n: VReg) {
        self.convert(gp, size, op.code(), d.field(), n.field());
    }

    pub fn from_int(&mut self, op: FromInt, gp: Size, size: Precision, d: VReg, n: impl RegZr) {
        self.convert(gp, size, op.code(), d.field(), n.field());
    }

    fn fixed(&mut self, gp: Size, size: Precision, code: u32, fbits: u32, d: u32, n: u32) -> Result {
        check(fbits >= 1 && fbits <= gp.bits(), Error::Immediate)?;
        self.fp(0x1e00_0000 | gp.sf() | size.kind() | code << 16 | (64 - fbits) << 10, d, n);
        Ok(())
    }

    /// FCVTZS or FCVTZU to a fixed point number with `fbits` bits below the point.
    pub fn to_fixed(&mut self, op: ToInt, gp: Size, size: Precision, d: impl RegZr, n: VReg, fbits: u32) -> Result {
        check(matches!(op, ToInt::Fcvtzs | ToInt::Fcvtzu), Error::Form)?;
        self.fixed(gp, size, op.code(), fbits, d.field(), n.field())
    }

    /// SCVTF or UCVTF of a fixed point number.
    pub fn from_fixed(&mut self, op: FromInt, gp: Size, size: Precision, d: VReg, n: impl RegZr, fbits: u32) -> Result {
        self.fixed(gp, size, op.code(), fbits, d.field(), n.field())
    }

    /// FMOV of bits from a general register: W to H or S, X to H or D.
    pub fn fmov_from(&mut self, gp: Size, size: Precision, d: VReg, n: impl RegZr) -> Result {
        check(fits(gp, size), Error::Form)?;
        self.convert(gp, size, 7, d.field(), n.field());
        Ok(())
    }

    /// FMOV of bits to a general register.
    pub fn fmov_to(&mut self, gp: Size, size: Precision, d: impl RegZr, n: VReg) -> Result {
        check(fits(gp, size), Error::Form)?;
        self.convert(gp, size, 6, d.field(), n.field());
        Ok(())
    }

    /// FMOV of an X register to the upper half of a vector register.
    pub fn fmov_from_high(&mut self, d: VReg, n: impl RegZr) {
        self.fp(0x9eaf_0000, d.field(), n.field());
    }

    pub fn fmov_to_high(&mut self, d: impl RegZr, n: VReg) {
        self.fp(0x9eae_0000, d.field(), n.field());
    }
}

fn fits(gp: Size, size: Precision) -> bool {
    match size {
        Precision::H => true,
        Precision::S => gp == Size::W,
        Precision::D => gp == Size::X,
    }
}
