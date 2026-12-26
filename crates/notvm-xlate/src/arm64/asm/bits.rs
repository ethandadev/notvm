//! Bit fields.

use super::*;

ops!(
    /// The three bit field moves every other one is made of.
    Bfm { Sbfm = 0, Bfm = 1, Ubfm = 2 }
);
ops!(
    /// Fields named by their lowest bit and width: taken from `lsb` to bit 0 (`...x`) or put at `lsb` from
    /// bit 0 (`...i...`). BFI and BFXIL keep the other bits, the U forms clear them, the S forms extend the sign.
    Field { Sbfx = 0, Ubfx = 1, Bfxil = 2, Sbfiz = 3, Ubfiz = 4, Bfi = 5 }
);
ops!(
    /// Shifts by a fixed amount.
    ShiftImm { Lsl = 0, Lsr = 1, Asr = 2, Ror = 3 }
);
ops!(
    /// Widening of the low byte, halfword or word of a register. The U forms write a W register, which
    /// clears the upper half, whatever the size; SXTW is of size X only.
    Widen { Sxtb = 0, Sxth = 1, Sxtw = 2, Uxtb = 3, Uxth = 4 }
);

impl Asm {
    fn bfm_word(&mut self, op: Bfm, size: Size, d: u32, n: u32, immr: u32, imms: u32) {
        let big = (size == Size::X) as u32;
        self.word(0x1300_0000 | size.sf() | op.code() << 29 | big << 22 | immr << 16 | imms << 10 | n << 5 | d);
    }

    /// SBFM, BFM or UBFM with their own two numbers, each below the width.
    pub fn bfm(&mut self, op: Bfm, size: Size, d: impl RegZr, n: impl RegZr, immr: u32, imms: u32) -> Result {
        check(immr < size.bits() && imms < size.bits(), Error::Immediate)?;
        self.bfm_word(op, size, d.field(), n.field(), immr, imms);
        Ok(())
    }

    /// A field of `width` bits at `lsb`; it must lie within the register.
    pub fn field(&mut self, op: Field, size: Size, d: impl RegZr, n: impl RegZr, lsb: u32, width: u32) -> Result {
        let bits = size.bits();
        check(lsb < bits && width >= 1 && width <= bits - lsb, Error::Immediate)?;
        let (bfm, immr, imms) = match op {
            Field::Sbfx => (Bfm::Sbfm, lsb, lsb + width - 1),
            Field::Ubfx => (Bfm::Ubfm, lsb, lsb + width - 1),
            Field::Bfxil => (Bfm::Bfm, lsb, lsb + width - 1),
            Field::Sbfiz => (Bfm::Sbfm, (bits - lsb) % bits, width - 1),
            Field::Ubfiz => (Bfm::Ubfm, (bits - lsb) % bits, width - 1),
            Field::Bfi => (Bfm::Bfm, (bits - lsb) % bits, width - 1),
        };
        self.bfm_word(bfm, size, d.field(), n.field(), immr, imms);
        Ok(())
    }

    /// A shift or rotate by less than the width.
    pub fn shift_imm(&mut self, op: ShiftImm, size: Size, d: impl RegZr, n: impl RegZr, by: u32) -> Result {
        let bits = size.bits();
        check(by < bits, Error::Immediate)?;
        match op {
            ShiftImm::Lsl => self.bfm_word(Bfm::Ubfm, size, d.field(), n.field(), (bits - by) % bits, bits - 1 - by),
            ShiftImm::Lsr => self.bfm_word(Bfm::Ubfm, size, d.field(), n.field(), by, bits - 1),
            ShiftImm::Asr => self.bfm_word(Bfm::Sbfm, size, d.field(), n.field(), by, bits - 1),
            ShiftImm::Ror => return self.extr(size, d, n, n, by),
        }
        Ok(())
    }

    /// EXTR: the register's worth of bits at `lsb` of the pair `n:m`.
    pub fn extr(&mut self, size: Size, d: impl RegZr, n: impl RegZr, m: impl RegZr, lsb: u32) -> Result {
        check(lsb < size.bits(), Error::Immediate)?;
        let big = (size == Size::X) as u32;
        self.word(0x1380_0000 | size.sf() | big << 22 | m.field() << 16 | lsb << 10 | n.field() << 5 | d.field());
        Ok(())
    }

    pub fn widen(&mut self, op: Widen, size: Size, d: impl RegZr, n: impl RegZr) -> Result {
        let (bfm, size, top) = match (op, size) {
            (Widen::Sxtb, _) => (Bfm::Sbfm, size, 7),
            (Widen::Sxth, _) => (Bfm::Sbfm, size, 15),
            (Widen::Sxtw, Size::X) => (Bfm::Sbfm, size, 31),
            (Widen::Uxtb, _) => (Bfm::Ubfm, Size::W, 7),
            (Widen::Uxth, _) => (Bfm::Ubfm, Size::W, 15),
            _ => return Err(Error::Form),
        };
        self.bfm_word(bfm, size, d.field(), n.field(), 0, top);
        Ok(())
    }
}
