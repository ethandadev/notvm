//! Loads and stores of the general registers and of the vector registers.

use super::*;

ops!(
    /// How much a load or store moves, in a general register.
    Width { B = 0, H = 1, W = 2, X = 3 }
);
ops!(
    /// How much a load or store moves, in a vector register.
    VWidth { B = 0, H = 1, S = 2, D = 3, Q = 4 }
);
ops!(
    /// A load that extends the sign: to 32 bits (the upper half cleared) or to 64.
    Signed { BToW = 3, BToX = 2, HToW = 1 << 2 | 3, HToX = 1 << 2 | 2, WToX = 2 << 2 | 2 }
);
ops!(
    /// What a prefetch is for and into which cache.
    Prefetch {
        Pldl1keep = 0, Pldl1strm = 1, Pldl2keep = 2, Pldl2strm = 3, Pldl3keep = 4, Pldl3strm = 5,
        Plil1keep = 8, Plil1strm = 9, Plil2keep = 10, Plil2strm = 11, Plil3keep = 12, Plil3strm = 13,
        Pstl1keep = 16, Pstl1strm = 17, Pstl2keep = 18, Pstl2strm = 19, Pstl3keep = 20, Pstl3strm = 21,
    }
);

impl VWidth {
    /// The size as a power of two.
    fn log(self) -> u32 {
        self.code()
    }
}

/// How an index register is made into an offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Index {
    /// A W register, without its sign.
    Uxtw,
    /// An X register as it is.
    Lsl,
    /// A W register, with its sign.
    Sxtw,
    /// An X register; the same address as [`Index::Lsl`], under another name in the instruction.
    Sxtx,
}

impl Index {
    pub const ALL: &'static [Index] = &[Index::Uxtw, Index::Lsl, Index::Sxtw, Index::Sxtx];

    fn option(self) -> u32 {
        match self {
            Index::Uxtw => 2,
            Index::Lsl => 3,
            Index::Sxtw => 6,
            Index::Sxtx => 7,
        }
    }
}

/// An index register, which may be the zero register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexReg(u8);

impl From<Reg> for IndexReg {
    fn from(register: Reg) -> IndexReg {
        IndexReg(register.number())
    }
}

impl From<Zr> for IndexReg {
    fn from(_: Zr) -> IndexReg {
        IndexReg(31)
    }
}

/// A base register, which may be the stack pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Base(u8);

impl From<Reg> for Base {
    fn from(register: Reg) -> Base {
        Base(register.number())
    }
}

impl From<Sp> for Base {
    fn from(_: Sp) -> Base {
        Base(31)
    }
}

impl Base {
    pub(super) fn field(self) -> u32 {
        u32::from(self.0)
    }
}

/// An address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Addr {
    /// Base and offset: a multiple of the size up to 4095 times it, or any number from -256 to 255.
    Off(Base, i64),
    /// Base and offset from -256 to 255, in the unscaled instruction (LDUR, STUR).
    Unscaled(Base, i64),
    /// Adds -256 to 255 to the base, then moves.
    Pre(Base, i64),
    /// Moves, then adds -256 to 255 to the base.
    Post(Base, i64),
    /// Base and index; with `true` the index is shifted left by the size's power of two.
    Reg(Base, IndexReg, Index, bool),
}

impl Addr {
    pub fn off(base: impl Into<Base>, offset: i64) -> Addr {
        Addr::Off(base.into(), offset)
    }

    pub fn unscaled(base: impl Into<Base>, offset: i64) -> Addr {
        Addr::Unscaled(base.into(), offset)
    }

    pub fn pre(base: impl Into<Base>, offset: i64) -> Addr {
        Addr::Pre(base.into(), offset)
    }

    pub fn post(base: impl Into<Base>, offset: i64) -> Addr {
        Addr::Post(base.into(), offset)
    }

    pub fn reg(base: impl Into<Base>, index: impl Into<IndexReg>, how: Index, scaled: bool) -> Addr {
        Addr::Reg(base.into(), index.into(), how, scaled)
    }
}

/// The size, V and opc bits of a load or store.
#[derive(Clone, Copy)]
struct Kind {
    bits: u32,
    log: u32,
}

impl Kind {
    fn general(size: u32, opc: u32) -> Kind {
        Kind { bits: size << 30 | opc << 22, log: size }
    }

    fn vector(width: VWidth, load: bool) -> Kind {
        let (size, high) = if width == VWidth::Q { (0, 2) } else { (width.log(), 0) };
        Kind { bits: size << 30 | 1 << 26 | (high | load as u32) << 22, log: width.log() }
    }
}

impl Asm {
    /// `writeback_clash`: the register loaded or stored is also a base that is written back.
    fn access(&mut self, kind: Kind, t: u32, addr: Addr, vector: bool) -> Result {
        let (word, base) = match addr {
            Addr::Off(base, offset) => {
                let scaled = offset >> kind.log;
                if offset >= 0 && offset == scaled << kind.log && scaled <= 4095 {
                    (0x3900_0000 | (scaled as u32) << 10, base)
                } else {
                    (0x3800_0000 | signed(offset, 9).ok_or(Error::Immediate)? << 12, base)
                }
            }
            Addr::Unscaled(base, offset) => (0x3800_0000 | signed(offset, 9).ok_or(Error::Immediate)? << 12, base),
            Addr::Pre(base, offset) | Addr::Post(base, offset) => {
                let mode = if matches!(addr, Addr::Pre(..)) { 0xc00 } else { 0x400 };
                check(vector || t == 31 || t != base.field(), Error::Register)?;
                (0x3800_0000 | mode | signed(offset, 9).ok_or(Error::Immediate)? << 12, base)
            }
            Addr::Reg(base, index, how, scaled) => {
                let fields = u32::from(index.0) << 16 | how.option() << 13 | (scaled as u32) << 12;
                (0x3820_0800 | fields, base)
            }
        };
        self.word(word | kind.bits | base.field() << 5 | t);
        Ok(())
    }

    pub fn ldr(&mut self, width: Width, t: impl RegZr, addr: Addr) -> Result {
        self.access(Kind::general(width.code(), 1), t.field(), addr, false)
    }

    pub fn str(&mut self, width: Width, t: impl RegZr, addr: Addr) -> Result {
        self.access(Kind::general(width.code(), 0), t.field(), addr, false)
    }

    /// LDRSB, LDRSH or LDRSW.
    pub fn ldrs(&mut self, how: Signed, t: impl RegZr, addr: Addr) -> Result {
        self.access(Kind::general(how.code() >> 2, how.code() & 3), t.field(), addr, false)
    }

    pub fn ldr_v(&mut self, width: VWidth, t: VReg, addr: Addr) -> Result {
        self.access(Kind::vector(width, true), t.field(), addr, true)
    }

    pub fn str_v(&mut self, width: VWidth, t: VReg, addr: Addr) -> Result {
        self.access(Kind::vector(width, false), t.field(), addr, true)
    }

    /// PRFM, with an offset or an index; there is no writeback. PRFUM is [`Addr::Unscaled`].
    pub fn prfm(&mut self, what: Prefetch, addr: Addr) -> Result {
        check(!matches!(addr, Addr::Pre(..) | Addr::Post(..)), Error::Form)?;
        if let Addr::Off(_, offset) = addr {
            check((0..=4095 * 8).contains(&offset) && offset % 8 == 0, Error::Immediate)?;
        }
        self.access(Kind::general(3, 2), what.code(), addr, false)
    }

    /// LDTR, STTR and their signed forms: an access made at EL1 with the rights of EL0.
    fn unprivileged(&mut self, size: u32, opc: u32, t: u32, base: Base, offset: i64) -> Result {
        let offset = signed(offset, 9).ok_or(Error::Immediate)?;
        self.word(0x3800_0800 | size << 30 | opc << 22 | offset << 12 | base.field() << 5 | t);
        Ok(())
    }

    pub fn ldtr(&mut self, width: Width, t: impl RegZr, base: impl Into<Base>, offset: i64) -> Result {
        self.unprivileged(width.code(), 1, t.field(), base.into(), offset)
    }

    pub fn sttr(&mut self, width: Width, t: impl RegZr, base: impl Into<Base>, offset: i64) -> Result {
        self.unprivileged(width.code(), 0, t.field(), base.into(), offset)
    }

    pub fn ldtrs(&mut self, how: Signed, t: impl RegZr, base: impl Into<Base>, offset: i64) -> Result {
        self.unprivileged(how.code() >> 2, how.code() & 3, t.field(), base.into(), offset)
    }

    /// The literal loads: `base` has the opc and V bits.
    fn literal(&mut self, base: u32, t: u32, to: Target) -> Result {
        self.to(base | t, Reach::Words19, to)
    }

    /// LDR of a W or X register from a place in the code.
    pub fn ldr_literal(&mut self, size: Size, t: impl RegZr, to: impl Into<Target>) -> Result {
        self.literal(if size == Size::X { 0x5800_0000 } else { 0x1800_0000 }, t.field(), to.into())
    }

    pub fn ldrsw_literal(&mut self, t: impl RegZr, to: impl Into<Target>) -> Result {
        self.literal(0x9800_0000, t.field(), to.into())
    }

    /// LDR of an S, D or Q register from a place in the code.
    pub fn ldr_v_literal(&mut self, width: VWidth, t: VReg, to: impl Into<Target>) -> Result {
        let base = match width {
            VWidth::S => 0x1c00_0000,
            VWidth::D => 0x5c00_0000,
            VWidth::Q => 0x9c00_0000,
            _ => return Err(Error::Form),
        };
        self.literal(base, t.field(), to.into())
    }
}
