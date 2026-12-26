//! The guest's memory: addresses, loads and stores. Every access in the back end is made here, or is an
//! atomic of `alu.rs` that calls [`Emit::may_fault`] itself.

use core::mem::offset_of;

use notvm_x86::{Access, MemRef};

use super::{context, mask, size, width, Emit};
use crate::arm64::asm::*;
use crate::arm64::regs::*;
use crate::ir::{Context, Site};
use crate::Order;

impl Emit {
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
        let addr = self.address(at, bytes)?;
        self.load_at(d, addr, bytes)
    }

    pub(super) fn load_at(&mut self, d: Reg, addr: Addr, bytes: u8) -> Result {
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
        let addr = self.address(at, bytes)?;
        self.store_at(from, addr, bytes)
    }

    pub(super) fn store_at(&mut self, from: impl RegZr, addr: Addr, bytes: u8) -> Result {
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
    // Whoever translates SSE2 uses these two; whoever writes `Through::Rows` makes them go that way too.
    #[allow(dead_code)]
    pub(super) fn load_vector(&mut self, d: VReg, at: &MemRef, bytes: u8) -> Result {
        let addr = self.vector_address(at, bytes)?;
        self.may_fault(bytes, Access::Read);
        self.asm.ldr_v(vector_width(bytes)?, d, addr)
    }

    #[allow(dead_code)]
    pub(super) fn store_vector(&mut self, from: VReg, at: &MemRef, bytes: u8) -> Result {
        let addr = self.vector_address(at, bytes)?;
        self.may_fault(bytes, Access::Write);
        self.asm.str_v(vector_width(bytes)?, from, addr)
    }

    /// Plain loads and stores only: there is no ordered one of 16 bytes.
    fn vector_address(&mut self, at: &MemRef, bytes: u8) -> core::result::Result<Addr, Error> {
        match self.order {
            Order::Tso => self.address(at, bytes),
            Order::Acquire => Err(Error::Form),
        }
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
