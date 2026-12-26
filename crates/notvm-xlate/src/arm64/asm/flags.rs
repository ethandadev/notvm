//! The instructions that work on NZCV itself.

use super::*;

impl Asm {
    /// Inverts C: between arm64's borrow and x86's.
    pub fn cfinv(&mut self) {
        self.word(0xd500_401f);
    }

    /// From the flags of an FCMP to the form that has the unordered result in Z and C.
    pub fn axflag(&mut self) {
        self.word(0xd500_405f);
    }

    /// The way back from [`Asm::axflag`].
    pub fn xaflag(&mut self) {
        self.word(0xd500_403f);
    }

    /// RMIF: rotates `n` right by `rotate` and copies those of its low four bits that `mask` picks into NZCV
    /// (mask bit 3 is N).
    pub fn rmif(&mut self, n: impl RegZr, rotate: u32, mask: u32) -> Result {
        check(rotate < 64 && mask < 16, Error::Immediate)?;
        self.word(0xba00_0400 | rotate << 15 | n.field() << 5 | mask);
        Ok(())
    }

    /// Sets N, Z and V as the low byte of `n` has them.
    pub fn setf8(&mut self, n: impl RegZr) {
        self.word(0x3a00_080d | n.field() << 5);
    }

    /// The same for the low halfword.
    pub fn setf16(&mut self, n: impl RegZr) {
        self.word(0x3a00_480d | n.field() << 5);
    }
}
