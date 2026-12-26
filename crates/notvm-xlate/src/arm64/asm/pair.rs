//! Loads and stores of two registers.

use super::*;

/// The address of a pair. Offsets are multiples of the size of one register, -64 to 63 times it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairAddr {
    Off(Base, i64),
    Pre(Base, i64),
    Post(Base, i64),
    /// LDNP and STNP: a hint that the data will not be wanted again soon. Not for LDPSW.
    NonTemporal(Base, i64),
}

impl PairAddr {
    pub fn off(base: impl Into<Base>, offset: i64) -> PairAddr {
        PairAddr::Off(base.into(), offset)
    }

    pub fn pre(base: impl Into<Base>, offset: i64) -> PairAddr {
        PairAddr::Pre(base.into(), offset)
    }

    pub fn post(base: impl Into<Base>, offset: i64) -> PairAddr {
        PairAddr::Post(base.into(), offset)
    }

    pub fn non_temporal(base: impl Into<Base>, offset: i64) -> PairAddr {
        PairAddr::NonTemporal(base.into(), offset)
    }
}

impl Asm {
    fn pair(&mut self, bits: u32, log: u32, load: bool, t: u32, t2: u32, addr: PairAddr) -> Result {
        let (mode, base, offset) = match addr {
            PairAddr::NonTemporal(base, offset) => (0, base, offset),
            PairAddr::Post(base, offset) => (1, base, offset),
            PairAddr::Off(base, offset) => (2, base, offset),
            PairAddr::Pre(base, offset) => (3, base, offset),
        };
        // Loading one register twice has no defined result.
        check(!load || t != t2, Error::Register)?;
        let vector = bits & 1 << 26 != 0;
        if !vector && matches!(mode, 1 | 3) && base.field() != 31 {
            check(t != base.field() && t2 != base.field(), Error::Register)?;
        }
        check(offset % (1 << log) == 0, Error::Immediate)?;
        let scaled = signed(offset >> log, 7).ok_or(Error::Immediate)?;
        let fields = mode << 23 | (load as u32) << 22 | scaled << 15 | t2 << 10 | base.field() << 5 | t;
        self.word(0x2800_0000 | bits | fields);
        Ok(())
    }

    fn general_pair(&mut self, size: Size, load: bool, t: u32, t2: u32, addr: PairAddr) -> Result {
        let (opc, log) = if size == Size::X { (2, 3) } else { (0, 2) };
        self.pair(opc << 30, log, load, t, t2, addr)
    }

    pub fn ldp(&mut self, size: Size, t: impl RegZr, t2: impl RegZr, addr: PairAddr) -> Result {
        self.general_pair(size, true, t.field(), t2.field(), addr)
    }

    pub fn stp(&mut self, size: Size, t: impl RegZr, t2: impl RegZr, addr: PairAddr) -> Result {
        self.general_pair(size, false, t.field(), t2.field(), addr)
    }

    /// Two words, each with its sign extended to 64 bits.
    pub fn ldpsw(&mut self, t: impl RegZr, t2: impl RegZr, addr: PairAddr) -> Result {
        check(!matches!(addr, PairAddr::NonTemporal(..)), Error::Form)?;
        self.pair(1 << 30, 2, true, t.field(), t2.field(), addr)
    }

    fn vector_pair(&mut self, width: VWidth, load: bool, t: VReg, t2: VReg, addr: PairAddr) -> Result {
        let (opc, log) = match width {
            VWidth::S => (0, 2),
            VWidth::D => (1, 3),
            VWidth::Q => (2, 4),
            _ => return Err(Error::Form),
        };
        self.pair(opc << 30 | 1 << 26, log, load, t.field(), t2.field(), addr)
    }

    /// A pair of S, D or Q registers.
    pub fn ldp_v(&mut self, width: VWidth, t: VReg, t2: VReg, addr: PairAddr) -> Result {
        self.vector_pair(width, true, t, t2, addr)
    }

    pub fn stp_v(&mut self, width: VWidth, t: VReg, t2: VReg, addr: PairAddr) -> Result {
        self.vector_pair(width, false, t, t2, addr)
    }
}
