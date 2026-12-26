//! The guest's memory: addresses, loads and stores. Every access in the back end is made here, or is an
//! atomic of `alu.rs` that calls [`Emit::may_fault`] itself.

//!
//! With [`Through::Rows`] every access is preceded by a lookup, eight instructions of it on the way through
//! (seven for a byte), and none of them touches NZCV:
//!
//! ```text
//! again:  ubfx x17, lin, #12, #10        the page's row
//!         add  x17, x29, x17, lsl #5
//!         ldr  x30, [x17, #tag]          read or write
//!         add  x25, lin, #size-1         the page of the last byte, so that two pages never match
//!         and  x25, x25, #~0xfff
//!         eor  x30, x30, x25
//!         cbnz x30, miss
//!         ldr  x17, [x17, #offset]
//!         ldr  xd, [lin, x17]
//! ```
//!
//! `miss`, after the block, calls [`Context::miss`] and comes back to `again`.

use core::mem::offset_of;

use notvm_x86::rows::{Row, ROWS};
use notvm_x86::{Access, MemRef};

use super::{context, mask, size, width, Emit};
use crate::arm64::asm::*;
use crate::arm64::regs::*;
use crate::ir::{Context, Site};
use crate::{Order, Through};

/// A way out of the main line to [`Context::miss`], to be written after the block.
pub(super) struct Miss {
    out: Label,
    /// The lookup again.
    back: Label,
    /// Where the linear address is.
    lin: Reg,
    /// Leave whatever a helper would say: no row can make this access.
    leave: bool,
    /// All but the word.
    site: Site,
}

impl Emit {
    pub(super) fn rows(&self) -> bool {
        self.through == Through::Rows
    }

    /// The linear address of a memory operand for a lookup: a guest's register where it is the whole of it,
    /// else computed in x16.
    fn rows_address(&mut self, at: &MemRef) -> core::result::Result<Reg, Error> {
        let whole = self.adsize == 8 && at.seg < 4 && !at.rip && at.index.is_none() && at.disp == 0;
        match at.base {
            Some(n) if whole => Ok(GUEST[usize::from(n)]),
            _ => {
                self.linear(at, self.adsize, None)?;
                Ok(ADDR)
            }
        }
    }

    /// Look up the page of an access of `bytes` at `lin`, and put into x17 what is added to reach it. x25
    /// and x30 are lost. `atomic` also leaves where the access crosses 16 bytes, which LSE, LDAPR and STLR
    /// would answer with a trap.
    fn lookup(&mut self, lin: Reg, bytes: u8, why: Access, atomic: bool) -> Result {
        let again = self.asm.label();
        let site = Site { word: 0, insn: self.index as u32, rip: self.rip, flags: self.places, size: bytes, why };
        let last = u32::from(bytes) - 1;
        if atomic && last != 0 {
            let out = self.asm.label();
            self.asm.and_imm(Size::X, FLAG, lin, 15)?;
            self.asm.add_imm(Size::X, FLAG, FLAG, last)?;
            self.asm.shift_imm(ShiftImm::Lsr, Size::X, FLAG, FLAG, 4)?;
            self.asm.cbnz(Size::X, FLAG, out)?;
            self.misses.push(Miss { out, back: again, lin, leave: true, site });
        }
        let out = self.asm.label();
        self.asm.bind(again)?;
        self.asm.field(Field::Ubfx, Size::X, ADDR2, lin, 12, ROWS.trailing_zeros())?;
        let row = size_of::<Row>().trailing_zeros();
        self.asm.add_sub(AddSub::Add, Size::X, ADDR2, TABLE, ADDR2, Shift::Lsl, row)?;
        let tag = if why == Access::Read { offset_of!(Row, read) } else { offset_of!(Row, write) };
        self.asm.ldr(Width::X, TAG, Addr::off(ADDR2, tag as i64))?;
        if last == 0 {
            self.asm.and_imm(Size::X, FLAG, lin, !0xfff)?;
        } else {
            self.asm.add_imm(Size::X, FLAG, lin, last)?;
            self.asm.and_imm(Size::X, FLAG, FLAG, !0xfff)?;
        }
        self.asm.logic(Logic::Eor, Size::X, TAG, TAG, FLAG, Shift::Lsl, 0)?;
        self.asm.cbnz(Size::X, TAG, out)?;
        self.asm.ldr(Width::X, ADDR2, Addr::off(ADDR2, offset_of!(Row, offset) as i64))?;
        self.misses.push(Miss { out, back: again, lin, leave: false, site });
        Ok(())
    }

    /// The calls of the lookups that found nothing. Each `BLR`'s next word is its site.
    pub(super) fn miss_tails(&mut self) -> Result {
        for Miss { out, back, lin, leave, site } in core::mem::take(&mut self.misses) {
            self.asm.bind(out)?;
            if lin != ADDR {
                self.asm.mov(Size::X, ADDR, lin);
            }
            self.asm.ldr(Width::X, ADDR2, context(offset_of!(Context, miss)))?;
            if leave {
                // The glue's second way in.
                self.asm.add_imm(Size::X, ADDR2, ADDR2, 4)?;
            }
            self.asm.blr(ADDR2);
            let word = self.asm.words().len() as u32;
            self.sites.push(Site { word, ..site });
            self.asm.b(back)?;
        }
        Ok(())
    }

    /// Where an atomic instruction is to reach the address that is in x16: x16 itself, or x17 once looked
    /// up.
    pub(super) fn atomic_address(&mut self, bytes: u8) -> core::result::Result<Reg, Error> {
        if !self.rows() {
            return Ok(ADDR);
        }
        self.lookup(ADDR, bytes, Access::ReadForWrite, true)?;
        self.asm.add_sub(AddSub::Add, Size::X, ADDR2, ADDR, ADDR2, Shift::Lsl, 0)?;
        Ok(ADDR2)
    }

    /// The next word is such an instruction, or a load that goes with it.
    pub(super) fn atomic_may_fault(&mut self, bytes: u8) {
        if !self.rows() {
            self.may_fault(bytes, Access::ReadForWrite);
        }
    }

    fn load_through(&mut self, d: Reg, lin: Reg, bytes: u8) -> Result {
        let why = if self.modifies { Access::ReadForWrite } else { Access::Read };
        match self.order {
            Order::Tso => {
                self.lookup(lin, bytes, why, false)?;
                self.asm.ldr(width(bytes), d, Addr::reg(lin, ADDR2, Index::Lsl, false))
            }
            Order::Acquire => {
                self.lookup(lin, bytes, why, true)?;
                self.asm.add_sub(AddSub::Add, Size::X, ADDR2, lin, ADDR2, Shift::Lsl, 0)?;
                self.asm.ldapr(width(bytes), d, ADDR2);
                Ok(())
            }
        }
    }

    fn store_through(&mut self, from: impl RegZr, lin: Reg, bytes: u8) -> Result {
        match self.order {
            Order::Tso => {
                self.lookup(lin, bytes, Access::Write, false)?;
                self.asm.str(width(bytes), from, Addr::reg(lin, ADDR2, Index::Lsl, false))
            }
            Order::Acquire => {
                self.lookup(lin, bytes, Access::Write, true)?;
                self.asm.add_sub(AddSub::Add, Size::X, ADDR2, lin, ADDR2, Shift::Lsl, 0)?;
                self.asm.stlr(width(bytes), from, ADDR2);
                Ok(())
            }
        }
    }

    /// The next word may fault, reaching `size` bytes for `why`.
    pub(super) fn may_fault(&mut self, size: u8, why: Access) {
        let word = self.asm.words().len() as u32;
        self.sites.push(Site { word, insn: self.index as u32, rip: self.rip, flags: self.places, size, why });
    }

    /// The linear address of a memory operand, plus `extra` (a register shifted left), in x16.
    pub(super) fn linear(&mut self, at: &MemRef, adsize: u8, extra: Option<(Reg, u32)>) -> Result {
        let size = size(adsize);
        let next = if at.rip { self.next } else { 0 };
        let mut disp = (at.disp as u64).wrapping_add(next);
        let base = at.base.map(|n| GUEST[usize::from(n)]);
        let index = at.index.map(|n| GUEST[usize::from(n)]);
        let scale = u32::from(at.scale).trailing_zeros();
        match (base, index) {
            (Some(b), Some(i)) => self.asm.add_sub(AddSub::Add, size, ADDR, b, i, Shift::Lsl, scale)?,
            (Some(b), None) => self.asm.mov(size, ADDR, b),
            (None, Some(i)) => self.asm.add_sub(AddSub::Add, size, ADDR, ZR, i, Shift::Lsl, scale)?,
            (None, None) => {
                self.asm.mov_imm(size, ADDR, disp & mask(adsize))?;
                disp = 0;
            }
        }
        if disp & mask(adsize) != 0 {
            let small = |v: u64| v <= 0xfff || v & 0xfff == 0 && v <= 0xff_f000;
            let negated = disp.wrapping_neg() & mask(adsize);
            if small(disp & mask(adsize)) {
                self.asm.add_imm(size, ADDR, ADDR, (disp & mask(adsize)) as u32)?;
            } else if small(negated) {
                self.asm.sub_imm(size, ADDR, ADDR, negated as u32)?;
            } else {
                self.asm.mov_imm(size, ADDR2, disp & mask(adsize))?;
                self.asm.add_sub(AddSub::Add, size, ADDR, ADDR, ADDR2, Shift::Lsl, 0)?;
            }
        }
        if let Some((r, by)) = extra {
            self.asm.add_sub(AddSub::Add, size, ADDR, ADDR, r, Shift::Lsl, by)?;
        }
        // FS and GS. The others have no base in 64-bit code.
        if at.seg >= 4 {
            let field = if at.seg == 4 { offset_of!(Context, fs_base) } else { offset_of!(Context, gs_base) };
            self.asm.ldr(Width::X, ADDR2, context(field))?;
            self.asm.add_sub(AddSub::Add, Size::X, ADDR, ADDR, ADDR2, Shift::Lsl, 0)?;
        }
        Ok(())
    }

    /// An address for a plain load or store: in the instruction itself where it can be.
    pub(super) fn address(&mut self, at: &MemRef, bytes: u8) -> core::result::Result<Addr, Error> {
        let adsize = self.adsize;
        if self.order == Order::Tso && adsize == 8 && at.seg < 4 && !at.rip {
            let base = at.base.map(|n| GUEST[usize::from(n)]);
            match (base, at.index) {
                (Some(b), None) => {
                    let scaled = at.disp % i64::from(bytes) == 0 && (0..=4095 * i64::from(bytes)).contains(&at.disp);
                    if scaled || (-256..=255).contains(&at.disp) {
                        return Ok(Addr::off(b, at.disp));
                    }
                }
                (Some(b), Some(i)) if at.disp == 0 && (at.scale == bytes || at.scale == 1) => {
                    let scaled = at.scale != 1;
                    return Ok(Addr::reg(b, GUEST[usize::from(i)], Index::Lsl, scaled));
                }
                _ => {}
            }
        }
        self.linear(at, adsize, None)?;
        Ok(Addr::off(ADDR, 0))
    }

    /// Load `bytes`, zero-extended, into `d`.
    pub(super) fn load(&mut self, d: Reg, at: &MemRef, bytes: u8) -> Result {
        if self.rows() {
            let lin = self.rows_address(at)?;
            return self.load_through(d, lin, bytes);
        }
        let addr = self.address(at, bytes)?;
        self.load_at(d, addr, bytes)
    }

    /// With rows, the address is the linear one in x16 and `addr` says only that.
    pub(super) fn load_at(&mut self, d: Reg, addr: Addr, bytes: u8) -> Result {
        if self.rows() {
            return self.load_through(d, ADDR, bytes);
        }
        let why = if self.modifies { Access::ReadForWrite } else { Access::Read };
        match self.order {
            Order::Tso => {
                self.may_fault(bytes, why);
                self.asm.ldr(width(bytes), d, addr)
            }
            Order::Acquire => {
                self.may_fault(bytes, why);
                self.asm.ldapr(width(bytes), d, ADDR);
                Ok(())
            }
        }
    }

    pub(super) fn store(&mut self, from: impl RegZr, at: &MemRef, bytes: u8) -> Result {
        if self.rows() {
            let lin = self.rows_address(at)?;
            return self.store_through(from, lin, bytes);
        }
        let addr = self.address(at, bytes)?;
        self.store_at(from, addr, bytes)
    }

    pub(super) fn store_at(&mut self, from: impl RegZr, addr: Addr, bytes: u8) -> Result {
        if self.rows() {
            return self.store_through(from, ADDR, bytes);
        }
        match self.order {
            Order::Tso => {
                self.may_fault(bytes, Access::Write);
                self.asm.str(width(bytes), from, addr)
            }
            Order::Acquire => {
                self.may_fault(bytes, Access::Write);
                self.asm.stlr(width(bytes), from, ADDR);
                Ok(())
            }
        }
    }

    /// Load 4, 8 or 16 bytes into the low end of a vector register, clearing the rest of it.
    // Whoever translates SSE2 uses these two.
    pub(super) fn load_vector(&mut self, d: VReg, at: &MemRef, bytes: u8) -> Result {
        let addr = self.vector_address(at, bytes, Access::Read)?;
        self.asm.ldr_v(vector_width(bytes)?, d, addr)
    }

    pub(super) fn store_vector(&mut self, from: VReg, at: &MemRef, bytes: u8) -> Result {
        let addr = self.vector_address(at, bytes, Access::Write)?;
        self.asm.str_v(vector_width(bytes)?, from, addr)
    }

    /// Where the next word, the vector's load or store, reaches its bytes. Plain ones only: there is no
    /// ordered one of 16 bytes.
    fn vector_address(&mut self, at: &MemRef, bytes: u8, why: Access) -> core::result::Result<Addr, Error> {
        if self.order == Order::Acquire {
            return Err(Error::Form);
        }
        if self.rows() {
            let lin = self.rows_address(at)?;
            self.lookup(lin, bytes, why, false)?;
            return Ok(Addr::reg(lin, ADDR2, Index::Lsl, false));
        }
        let addr = self.address(at, bytes)?;
        self.may_fault(bytes, why);
        Ok(addr)
    }
}

fn vector_width(bytes: u8) -> core::result::Result<VWidth, Error> {
    match bytes {
        4 => Ok(VWidth::S),
        8 => Ok(VWidth::D),
        16 => Ok(VWidth::Q),
        _ => Err(Error::Form),
    }
}
