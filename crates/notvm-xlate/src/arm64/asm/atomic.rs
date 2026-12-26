//! Ordered, exclusive and atomic accesses. Every address is a base register alone, but for LDAPUR and STLUR.

use super::*;

ops!(
    /// The ordering of an atomic operation: none, acquire (A), release (L) or both.
    Order { Plain = 0, A = 2, L = 1, Al = 3 }
);
ops!(
    /// The LSE operations that read, combine and write: `[n] = op([n], s)`, with the old value in `t`.
    Atomic {
        Ldadd = 0, Ldclr = 1, Ldeor = 2, Ldset = 3, Ldsmax = 4, Ldsmin = 5, Ldumax = 6, Ldumin = 7, Swp = 8,
    }
);

impl Asm {
    #[allow(clippy::too_many_arguments)]
    fn ordered(&mut self, size: u32, o2: u32, load: u32, o1: u32, o0: u32, s: u32, t2: u32, n: Base, t: u32) {
        let fields = o2 << 23 | load << 22 | o1 << 21 | s << 16 | o0 << 15 | t2 << 10 | n.field() << 5 | t;
        self.word(0x0800_0000 | size << 30 | fields);
    }

    /// LDAR, in sequence with every STLR.
    pub fn ldar(&mut self, width: Width, t: impl RegZr, n: impl Into<Base>) {
        self.ordered(width.code(), 1, 1, 0, 1, 31, 31, n.into(), t.field());
    }

    pub fn stlr(&mut self, width: Width, t: impl RegZr, n: impl Into<Base>) {
        self.ordered(width.code(), 1, 0, 0, 1, 31, 31, n.into(), t.field());
    }

    /// LDAPR, the acquire of x86 and of C++: it may pass an earlier STLR to another place.
    pub fn ldapr(&mut self, width: Width, t: impl RegZr, n: impl Into<Base>) {
        self.word(0x38bf_c000 | width.code() << 30 | n.into().field() << 5 | t.field());
    }

    fn rcpc(&mut self, size: u32, opc: u32, t: u32, n: Base, offset: i64) -> Result {
        let offset = signed(offset, 9).ok_or(Error::Immediate)?;
        self.word(0x1900_0000 | size << 30 | opc << 22 | offset << 12 | n.field() << 5 | t);
        Ok(())
    }

    /// LDAPR with an offset from -256 to 255.
    pub fn ldapur(&mut self, width: Width, t: impl RegZr, n: impl Into<Base>, offset: i64) -> Result {
        self.rcpc(width.code(), 1, t.field(), n.into(), offset)
    }

    pub fn ldapurs(&mut self, how: Signed, t: impl RegZr, n: impl Into<Base>, offset: i64) -> Result {
        self.rcpc(how.code() >> 2, how.code() & 3, t.field(), n.into(), offset)
    }

    /// STLR with an offset from -256 to 255.
    pub fn stlur(&mut self, width: Width, t: impl RegZr, n: impl Into<Base>, offset: i64) -> Result {
        self.rcpc(width.code(), 0, t.field(), n.into(), offset)
    }

    /// LDXR, or LDAXR with `acquire`.
    pub fn ldxr(&mut self, width: Width, acquire: bool, t: impl RegZr, n: impl Into<Base>) {
        self.ordered(width.code(), 0, 1, 0, acquire as u32, 31, 31, n.into(), t.field());
    }

    /// STXR, or STLXR with `release`; `status` (a W register) is 0 if the store was made.
    pub fn stxr(
        &mut self,
        width: Width,
        release: bool,
        status: impl RegZr,
        t: impl RegZr,
        n: impl Into<Base>,
    ) -> Result {
        let (s, t, n) = (status.field(), t.field(), n.into());
        check(s != t && (s != n.field() || s == 31), Error::Register)?;
        self.ordered(width.code(), 0, 0, 0, release as u32, s, 31, n, t);
        Ok(())
    }

    /// LDXP or LDAXP of two W or two X registers.
    pub fn ldxp(&mut self, size: Size, acquire: bool, t: impl RegZr, t2: impl RegZr, n: impl Into<Base>) -> Result {
        check(t.field() != t2.field(), Error::Register)?;
        let width = 2 + (size == Size::X) as u32;
        self.ordered(width, 0, 1, 1, acquire as u32, 31, t2.field(), n.into(), t.field());
        Ok(())
    }

    /// STXP or STLXP.
    pub fn stxp(
        &mut self,
        size: Size,
        release: bool,
        status: impl RegZr,
        t: impl RegZr,
        t2: impl RegZr,
        n: impl Into<Base>,
    ) -> Result {
        let (s, t, t2, n) = (status.field(), t.field(), t2.field(), n.into());
        check(s != t && s != t2 && (s != n.field() || s == 31), Error::Register)?;
        let width = 2 + (size == Size::X) as u32;
        self.ordered(width, 0, 0, 1, release as u32, s, t2, n, t);
        Ok(())
    }

    /// CAS: if `[n]` equals `s`, stores `t` there; `s` gets what `[n]` held.
    pub fn cas(&mut self, width: Width, order: Order, s: impl RegZr, t: impl RegZr, n: impl Into<Base>) {
        let (acquire, release) = (order.code() >> 1, order.code() & 1);
        self.ordered(width.code(), 1, acquire, 1, release, s.field(), 31, n.into(), t.field());
    }

    /// CASP: the same for two registers, `s` with the one after it and `t` with the one after it. Both must
    /// be even; the one after X30 is XZR.
    pub fn casp(&mut self, size: Size, order: Order, s: Reg, t: Reg, n: impl Into<Base>) -> Result {
        check(s.number().is_multiple_of(2) && t.number().is_multiple_of(2), Error::Register)?;
        let (acquire, release) = (order.code() >> 1, order.code() & 1);
        let width = (size == Size::X) as u32;
        self.ordered(width, 0, acquire, 1, release, RegZr::field(s), 31, n.into(), RegZr::field(t));
        Ok(())
    }

    /// With [`ZR`] as `t` and no acquire it is STADD and its like.
    pub fn atomic(&mut self, op: Atomic, width: Width, order: Order, s: impl RegZr, t: impl RegZr, n: impl Into<Base>) {
        let (acquire, release) = (order.code() >> 1, order.code() & 1);
        let fields = acquire << 23 | release << 22 | s.field() << 16 | (op.code() >> 3) << 15;
        let rest = (op.code() & 7) << 12 | n.into().field() << 5 | t.field();
        self.word(0x3820_0000 | width.code() << 30 | fields | rest);
    }
}
