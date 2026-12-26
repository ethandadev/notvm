//! Integer arithmetic and logic.

use super::*;

ops!(
    /// ADD and SUB, with or without setting NZCV. CMP and CMN are these with [`ZR`] as the destination.
    AddSub { Add = 0, Adds = 1, Sub = 2, Subs = 3 }
);
ops!(
    /// ADC and SBC.
    Carry { Adc = 0, Adcs = 1, Sbc = 2, Sbcs = 3 }
);
ops!(
    /// The logical operations of a register with a register, inverted or not.
    Logic { And = 0, Bic = 1, Orr = 2, Orn = 3, Eor = 4, Eon = 5, Ands = 6, Bics = 7 }
);
ops!(
    /// How a second register is shifted. ROR is for the logical operations only.
    Shift { Lsl = 0, Lsr = 1, Asr = 2, Ror = 3 }
);
ops!(
    /// How a second register is widened.
    Extend { Uxtb = 0, Uxth = 1, Uxtw = 2, Uxtx = 3, Sxtb = 4, Sxth = 5, Sxtw = 6, Sxtx = 7 }
);
ops!(
    /// Operations with two source registers.
    Dp2 { Udiv = 2, Sdiv = 3, Lslv = 8, Lsrv = 9, Asrv = 10, Rorv = 11 }
);
ops!(
    /// Operations with one source register. REV32 is of an X register only.
    Dp1 { Rbit = 0, Rev16 = 1, Rev32 = 2, Rev = 3, Clz = 4, Cls = 5 }
);
ops!(
    /// The widening multiplies, which make an X register from two W registers and add or subtract it.
    Long { Smaddl = 0x20 << 16, Smsubl = 0x20 << 16 | 1 << 15, Umaddl = 0xa0 << 16, Umsubl = 0xa0 << 16 | 1 << 15 }
);
ops!(
    /// CRC32 and CRC32C (the one SSE4.2 has) of one byte, halfword, word or doubleword.
    Crc { Crc32b = 16, Crc32h = 17, Crc32w = 18, Crc32x = 19, Crc32cb = 20, Crc32ch = 21, Crc32cw = 22, Crc32cx = 23 }
);
ops!(
    /// A condition on NZCV.
    Cond {
        Eq = 0, Ne = 1, Hs = 2, Lo = 3, Mi = 4, Pl = 5, Vs = 6, Vc = 7,
        Hi = 8, Ls = 9, Ge = 10, Lt = 11, Gt = 12, Le = 13, Al = 14, Nv = 15,
    }
);
ops!(
    /// The conditional selects.
    Select { Csel = 0, Csinc = 1 << 10, Csinv = 1 << 30, Csneg = 1 << 30 | 1 << 10 }
);

impl Cond {
    pub(super) fn bits(self) -> u32 {
        self.code()
    }

    /// The condition that holds when this one does not; AL and NV have none.
    pub fn invert(self) -> Option<Cond> {
        (self.code() < 14).then(|| Cond::ALL[(self.code() ^ 1) as usize])
    }
}

/// The N, immr and imms fields of a logical immediate, if `value` is one: a run of ones, rotated, in an
/// element of 2 to 64 bits that is repeated over the register.
pub fn bitmask(size: Size, value: u64) -> Option<(u32, u32, u32)> {
    let value = match size {
        Size::W => u64::from(u32::try_from(value).ok()?) * 0x1_0000_0001,
        Size::X => value,
    };
    if value == 0 || value == u64::MAX {
        return None;
    }
    let mut element = 64;
    while element > 2 {
        let half = element / 2;
        let mask = (1u64 << half) - 1;
        if value & mask != (value >> half) & mask {
            break;
        }
        element = half;
    }
    let mask = u64::MAX >> (64 - element);
    let part = value & mask;
    // The ones must be one run, taken around the element: then exactly one of them follows a zero.
    let starts = part & !((part << 1 | part >> (element - 1)) & mask);
    if starts.count_ones() != 1 {
        return None;
    }
    let rotate = (element - starts.trailing_zeros()) % element;
    let imms = (!(element * 2 - 1) & 0x3f) | (part.count_ones() - 1);
    Some((u32::from(element == 64), rotate, imms))
}

impl Asm {
    fn rrr(&mut self, base: u32, d: u32, n: u32, m: u32) {
        self.word(base | m << 16 | n << 5 | d);
    }

    fn add_sub_word(&mut self, op: AddSub, size: Size, d: u32, n: u32, value: u32) -> Result {
        let (shifted, part) = match value {
            0..=0xfff => (0, value),
            _ if value & 0xfff == 0 && value >> 12 <= 0xfff => (1, value >> 12),
            _ => return Err(Error::Immediate),
        };
        self.word(0x1100_0000 | size.sf() | op.code() << 29 | shifted << 22 | part << 10 | n << 5 | d);
        Ok(())
    }

    /// ADD or SUB of a number up to 4095, or of one up to 4095 times 4096.
    pub fn add_imm(&mut self, size: Size, d: impl RegSp, n: impl RegSp, value: u32) -> Result {
        self.add_sub_word(AddSub::Add, size, d.field(), n.field(), value)
    }

    pub fn sub_imm(&mut self, size: Size, d: impl RegSp, n: impl RegSp, value: u32) -> Result {
        self.add_sub_word(AddSub::Sub, size, d.field(), n.field(), value)
    }

    pub fn adds_imm(&mut self, size: Size, d: impl RegZr, n: impl RegSp, value: u32) -> Result {
        self.add_sub_word(AddSub::Adds, size, d.field(), n.field(), value)
    }

    pub fn subs_imm(&mut self, size: Size, d: impl RegZr, n: impl RegSp, value: u32) -> Result {
        self.add_sub_word(AddSub::Subs, size, d.field(), n.field(), value)
    }

    /// ADD or SUB with the second register shifted left or right by less than the width.
    #[allow(clippy::too_many_arguments)]
    pub fn add_sub(
        &mut self,
        op: AddSub,
        size: Size,
        d: impl RegZr,
        n: impl RegZr,
        m: impl RegZr,
        shift: Shift,
        by: u32,
    ) -> Result {
        check(shift != Shift::Ror, Error::Form)?;
        check(by < size.bits(), Error::Immediate)?;
        let base = 0x0b00_0000 | size.sf() | op.code() << 29 | shift.code() << 22 | by << 10;
        self.rrr(base, d.field(), n.field(), m.field());
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn extended(&mut self, op: AddSub, size: Size, d: u32, n: u32, m: u32, extend: Extend, by: u32) -> Result {
        check(by <= 4, Error::Immediate)?;
        let base = 0x0b20_0000 | size.sf() | op.code() << 29 | extend.code() << 13 | by << 10;
        self.rrr(base, d, n, m);
        Ok(())
    }

    /// ADD or SUB of a widened register shifted left by up to 4: the form that takes the stack pointer.
    pub fn add_ext(
        &mut self,
        size: Size,
        d: impl RegSp,
        n: impl RegSp,
        m: impl RegZr,
        extend: Extend,
        by: u32,
    ) -> Result {
        self.extended(AddSub::Add, size, d.field(), n.field(), m.field(), extend, by)
    }

    pub fn sub_ext(
        &mut self,
        size: Size,
        d: impl RegSp,
        n: impl RegSp,
        m: impl RegZr,
        extend: Extend,
        by: u32,
    ) -> Result {
        self.extended(AddSub::Sub, size, d.field(), n.field(), m.field(), extend, by)
    }

    pub fn adds_ext(
        &mut self,
        size: Size,
        d: impl RegZr,
        n: impl RegSp,
        m: impl RegZr,
        extend: Extend,
        by: u32,
    ) -> Result {
        self.extended(AddSub::Adds, size, d.field(), n.field(), m.field(), extend, by)
    }

    pub fn subs_ext(
        &mut self,
        size: Size,
        d: impl RegZr,
        n: impl RegSp,
        m: impl RegZr,
        extend: Extend,
        by: u32,
    ) -> Result {
        self.extended(AddSub::Subs, size, d.field(), n.field(), m.field(), extend, by)
    }

    pub fn carry(&mut self, op: Carry, size: Size, d: impl RegZr, n: impl RegZr, m: impl RegZr) {
        self.rrr(0x1a00_0000 | size.sf() | op.code() << 29, d.field(), n.field(), m.field());
    }

    /// A logical operation with the second register shifted or rotated by less than the width.
    #[allow(clippy::too_many_arguments)]
    pub fn logic(
        &mut self,
        op: Logic,
        size: Size,
        d: impl RegZr,
        n: impl RegZr,
        m: impl RegZr,
        shift: Shift,
        by: u32,
    ) -> Result {
        check(by < size.bits(), Error::Immediate)?;
        let base = 0x0a00_0000 | size.sf() | (op.code() >> 1) << 29 | (op.code() & 1) << 21;
        self.rrr(base | shift.code() << 22 | by << 10, d.field(), n.field(), m.field());
        Ok(())
    }

    /// MOV of one register to another.
    pub fn mov(&mut self, size: Size, d: impl RegZr, m: impl RegZr) {
        self.rrr(0x2a00_0000 | size.sf(), d.field(), 31, m.field());
    }

    /// MOV to or from the stack pointer.
    pub fn mov_sp(&mut self, size: Size, d: impl RegSp, n: impl RegSp) {
        self.word(0x1100_0000 | size.sf() | n.field() << 5 | d.field());
    }

    fn logic_word(&mut self, opc: u32, size: Size, d: u32, n: u32, value: u64) -> Result {
        let (big, immr, imms) = bitmask(size, value).ok_or(Error::Immediate)?;
        self.word(0x1200_0000 | size.sf() | opc << 29 | big << 22 | immr << 16 | imms << 10 | n << 5 | d);
        Ok(())
    }

    /// AND with a logical immediate (see [`bitmask`]). For a W operation the value has 32 bits.
    pub fn and_imm(&mut self, size: Size, d: impl RegSp, n: impl RegZr, value: u64) -> Result {
        self.logic_word(0, size, d.field(), n.field(), value)
    }

    pub fn orr_imm(&mut self, size: Size, d: impl RegSp, n: impl RegZr, value: u64) -> Result {
        self.logic_word(1, size, d.field(), n.field(), value)
    }

    pub fn eor_imm(&mut self, size: Size, d: impl RegSp, n: impl RegZr, value: u64) -> Result {
        self.logic_word(2, size, d.field(), n.field(), value)
    }

    /// AND that sets NZCV; with [`ZR`] as the destination it is TST.
    pub fn ands_imm(&mut self, size: Size, d: impl RegZr, n: impl RegZr, value: u64) -> Result {
        self.logic_word(3, size, d.field(), n.field(), value)
    }

    pub fn dp2(&mut self, op: Dp2, size: Size, d: impl RegZr, n: impl RegZr, m: impl RegZr) {
        self.rrr(0x1ac0_0000 | size.sf() | op.code() << 10, d.field(), n.field(), m.field());
    }

    pub fn dp1(&mut self, op: Dp1, size: Size, d: impl RegZr, n: impl RegZr) -> Result {
        let opcode = match (op, size) {
            (Dp1::Rev32, Size::W) => return Err(Error::Form),
            (Dp1::Rev, Size::W) => 2,
            _ => op.code(),
        };
        self.word(0x5ac0_0000 | size.sf() | opcode << 10 | n.field() << 5 | d.field());
        Ok(())
    }

    /// `d` and `n` are W registers; `m` is an X register for the doubleword forms only.
    pub fn crc(&mut self, op: Crc, d: impl RegZr, n: impl RegZr, m: impl RegZr) {
        let size = if op.code() & 3 == 3 { Size::X } else { Size::W };
        self.rrr(0x1ac0_0000 | size.sf() | op.code() << 10, d.field(), n.field(), m.field());
    }

    /// MADD: `d = a + n * m`. With [`ZR`] as `a` it is MUL.
    pub fn madd(&mut self, size: Size, d: impl RegZr, n: impl RegZr, m: impl RegZr, a: impl RegZr) {
        self.rrr(0x1b00_0000 | size.sf() | a.field() << 10, d.field(), n.field(), m.field());
    }

    /// MSUB: `d = a - n * m`.
    pub fn msub(&mut self, size: Size, d: impl RegZr, n: impl RegZr, m: impl RegZr, a: impl RegZr) {
        self.rrr(0x1b00_8000 | size.sf() | a.field() << 10, d.field(), n.field(), m.field());
    }

    /// `d` and `a` are X registers, `n` and `m` W registers.
    pub fn long(&mut self, op: Long, d: impl RegZr, n: impl RegZr, m: impl RegZr, a: impl RegZr) {
        self.rrr(0x9b00_0000 | op.code() | a.field() << 10, d.field(), n.field(), m.field());
    }

    pub fn smulh(&mut self, d: impl RegZr, n: impl RegZr, m: impl RegZr) {
        self.rrr(0x9b40_7c00, d.field(), n.field(), m.field());
    }

    pub fn umulh(&mut self, d: impl RegZr, n: impl RegZr, m: impl RegZr) {
        self.rrr(0x9bc0_7c00, d.field(), n.field(), m.field());
    }

    pub fn select(&mut self, op: Select, size: Size, d: impl RegZr, n: impl RegZr, m: impl RegZr, cond: Cond) {
        self.rrr(0x1a80_0000 | size.sf() | op.code() | cond.code() << 12, d.field(), n.field(), m.field());
    }

    /// CSET: 1 if the condition holds, else 0.
    pub fn cset(&mut self, size: Size, d: impl RegZr, cond: Cond) -> Result {
        let inverse = cond.invert().ok_or(Error::Immediate)?;
        self.select(Select::Csinc, size, d, ZR, ZR, inverse);
        Ok(())
    }

    /// CSETM: all ones if the condition holds, else 0.
    pub fn csetm(&mut self, size: Size, d: impl RegZr, cond: Cond) -> Result {
        let inverse = cond.invert().ok_or(Error::Immediate)?;
        self.select(Select::Csinv, size, d, ZR, ZR, inverse);
        Ok(())
    }

    fn conditional_compare(&mut self, base: u32, n: u32, second: u32, nzcv: u32, cond: Cond) -> Result {
        check(nzcv < 16, Error::Immediate)?;
        self.word(base | second << 16 | cond.code() << 12 | n << 5 | nzcv);
        Ok(())
    }

    /// CCMP: if the condition holds, the flags of `n - m`, else `nzcv`.
    pub fn ccmp(&mut self, size: Size, n: impl RegZr, m: impl RegZr, nzcv: u32, cond: Cond) -> Result {
        self.conditional_compare(0x7a40_0000 | size.sf(), n.field(), m.field(), nzcv, cond)
    }

    /// CCMN: the same for `n + m`.
    pub fn ccmn(&mut self, size: Size, n: impl RegZr, m: impl RegZr, nzcv: u32, cond: Cond) -> Result {
        self.conditional_compare(0x3a40_0000 | size.sf(), n.field(), m.field(), nzcv, cond)
    }

    /// CCMP with a number from 0 to 31.
    pub fn ccmp_imm(&mut self, size: Size, n: impl RegZr, value: u32, nzcv: u32, cond: Cond) -> Result {
        check(value < 32, Error::Immediate)?;
        self.conditional_compare(0x7a40_0800 | size.sf(), n.field(), value, nzcv, cond)
    }

    pub fn ccmn_imm(&mut self, size: Size, n: impl RegZr, value: u32, nzcv: u32, cond: Cond) -> Result {
        check(value < 32, Error::Immediate)?;
        self.conditional_compare(0x3a40_0800 | size.sf(), n.field(), value, nzcv, cond)
    }
}
