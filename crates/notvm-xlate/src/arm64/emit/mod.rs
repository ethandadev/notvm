//! The back end: one block to arm64 words.
//!
//! Flags are lazy. Before it starts, [`block`] works out backwards which flags anybody looks at
//! after each instruction: a later instruction, the block's end, or a fault. An instruction makes
//! only those, and leaves them where they cost least: N, Z, C and V for SF, ZF, CF and OF, the last
//! result for PF, the operands for AF. [`Emit::save`] moves one into the saved RFLAGS.

use alloc::vec;
use alloc::vec::Vec;

use notvm_x86::Operand;

use super::asm::*;
use super::regs::*;
use crate::ir::{Context, Effect, FlagState, Flags, Place, Site};
use crate::{Block, Link, Options, Order, Through};

mod alu;
mod bits;
mod dispatch;
mod divide;
mod flow;
mod memory;
mod shift;
mod simd;
mod string;
mod transfer;

use core::mem::offset_of;

/// The words, the fault table and the links.
pub(crate) type Translated = (Vec<u32>, Vec<Site>, Vec<Link>);

/// The words, fault table and links for the first `effects.len()` instructions; `Err` names the one that
/// could not be encoded.
pub(crate) fn block(block: &Block, effects: &[Effect], options: &Options) -> core::result::Result<Translated, usize> {
    let Options { order, keep_flags, through, linked, .. } = *options;
    // What is looked at after each instruction: everything, at the end.
    let mut after = vec![Flags::ALL; effects.len()];
    let mut live = Flags::ALL;
    for (i, effect) in effects.iter().enumerate().rev() {
        after[i] = if keep_flags { Flags::ALL } else { live };
        live = (live - effect.writes) | effect.reads;
        if effect.faults {
            live = Flags::ALL;
        }
    }

    let mut e = Emit::new(block.start, order, through);
    e.linked = linked;
    // Where a linked block goes when it may not start.
    let not_now = e.asm.label();
    if linked {
        e.enter_block(effects.len(), not_now).map_err(|_| 0usize)?;
    }
    if e.rows() && effects.iter().any(|effect| effect.faults) {
        e.asm.ldr(Width::X, TABLE, context(offset_of!(Context, rows))).map_err(|_| 0usize)?;
    }
    e.asm.ldr(Width::X, SAVED, context(offset_of!(Context, flags))).map_err(|_| 0usize)?;
    let mut ended = false;
    for (i, (insn, effect)) in block.insns.iter().zip(effects).enumerate() {
        e.index = i;
        e.rip = e.next;
        e.next = e.rip.wrapping_add(insn.len.into());
        (e.after, e.effect) = (after[i], *effect);
        e.instruction(insn).map_err(|_| i)?;
        if keep_flags {
            e.save(Flags::ALL).map_err(|_| i)?;
        }
        ended = effect.ends;
    }
    let last = effects.len() - 1;
    e.leave_block(ended).map_err(|_| last)?;
    e.refusal_tails().map_err(|_| last)?;
    e.miss_tails().map_err(|_| last)?;
    if linked {
        e.not_entered(not_now, block.start).map_err(|_| last)?;
    }
    let (sites, links) = (core::mem::take(&mut e.sites), core::mem::take(&mut e.links));
    let words = e.asm.finish().map_err(|_| last)?;
    Ok((words, sites, links))
}

fn context(offset: usize) -> Addr {
    Addr::off(CONTEXT, offset as i64)
}

/// The arm64 operand size for an x86 one.
fn size(bytes: u8) -> Size {
    if bytes == 8 {
        Size::X
    } else {
        Size::W
    }
}

fn width(bytes: u8) -> Width {
    match bytes {
        1 => Width::B,
        2 => Width::H,
        4 => Width::W,
        _ => Width::X,
    }
}

fn mask(bytes: u8) -> u64 {
    notvm_x86::flags::mask(bytes)
}

/// A load of `bytes` at RCX into v0 and a store of it at RDX, as whoever translates SSE2 will make them:
/// for the tests, until an instruction does.
pub(crate) fn vector_probe(
    bytes: u8,
    order: Order,
    through: Through,
) -> core::result::Result<(Vec<u32>, Vec<Site>), Error> {
    let at = |base| notvm_x86::MemRef { seg: 3, base: Some(base), index: None, scale: 1, disp: 0, rip: false };
    let mut e = Emit::new(0, order, through);
    e.effect.faults = true;
    if e.rows() {
        e.asm.ldr(Width::X, TABLE, context(offset_of!(Context, rows)))?;
    }
    e.asm.ldr(Width::X, SAVED, context(offset_of!(Context, flags)))?;
    e.load_vector(V0, &at(1), bytes)?;
    e.store_vector(V0, &at(2), bytes)?;
    e.leave_block(false)?;
    e.miss_tails()?;
    let sites = core::mem::take(&mut e.sites);
    Ok((e.asm.finish()?, sites))
}

pub(crate) struct Emit {
    asm: Asm,
    order: Order,
    through: Through,
    /// The lookups' calls, to be written after the block.
    misses: Vec<memory::Miss>,
    linked: bool,
    /// The block's RIP: a linked block goes straight only to addresses in its page.
    start: u64,
    /// Where a linked block's last instruction goes.
    exit: flow::Exit,
    links: Vec<Link>,
    places: FlagState,
    sites: Vec<Site>,
    /// The flags looked at after the instruction in hand.
    after: Flags,
    effect: Effect,
    index: usize,
    /// The address size of the instruction in hand.
    adsize: u8,
    /// It writes back to memory what it read there, so the read faults where the write would.
    modifies: bool,
    /// The instruction in hand, and the one after it.
    rip: u64,
    next: u64,
    /// The ways out of instructions that will not be done, to be written after the block.
    refusals: Vec<Refusal>,
}

/// A branch already made, and what was so there.
struct Refusal {
    out: Label,
    flags: FlagState,
    insn: usize,
    rip: u64,
}

impl Emit {
    fn new(start: u64, order: Order, through: Through) -> Emit {
        Emit {
            asm: Asm::new(),
            order,
            through,
            misses: Vec::new(),
            linked: false,
            start,
            exit: flow::Exit::default(),
            links: Vec::new(),
            places: FlagState::default(),
            sites: Vec::new(),
            after: Flags::ALL,
            effect: Effect::default(),
            index: 0,
            adsize: 8,
            modifies: false,
            rip: start,
            next: start,
            refusals: Vec::new(),
        }
    }

    fn leave_block(&mut self, ended: bool) -> Result {
        if self.linked {
            return self.go_on(ended);
        }
        if !ended {
            self.asm.mov_imm(Size::X, NEXT, self.next)?;
        }
        self.save(Flags::ALL)?;
        self.leave_with(ZR)
    }

    /// Put away the flags, the next RIP and `refused`, and return.
    fn leave_with(&mut self, refused: impl RegZr) -> Result {
        self.asm.str(Width::X, SAVED, context(offset_of!(Context, flags)))?;
        self.asm.str(Width::X, NEXT, context(offset_of!(Context, rip)))?;
        self.asm.str(Width::X, refused, context(offset_of!(Context, refused)))?;
        self.go_out()
    }

    /// Back to whoever entered the code.
    fn go_out(&mut self) -> Result {
        if self.rows() || self.linked {
            // With rows, x29 and x30 are not as they were: the way out puts them back.
            self.asm.ldr(Width::X, ADDR, context(offset_of!(Context, leave)))?;
            self.asm.br(ADDR);
        } else {
            self.asm.ret(X30);
        }
        Ok(())
    }

    // Flags.

    /// The flags of the instruction in hand that somebody will look at.
    fn wanted(&self) -> Flags {
        let may = self.effect.writes;
        self.after & may
    }

    fn place(&self, flag: Flags) -> Place {
        self.places.0[index_of(flag)]
    }

    fn set_place(&mut self, flags: Flags, place: Place) {
        for (at, flag) in Flags::EACH.into_iter().enumerate() {
            if flags.has(flag) {
                self.places.0[at] = place;
            }
        }
    }

    /// Put these flags in their bits of the saved RFLAGS. NZCV is read, not changed.
    fn save(&mut self, flags: Flags) -> Result {
        for flag in Flags::EACH {
            if !flags.has(flag) {
                continue;
            }
            match self.place(flag) {
                Place::Saved => continue,
                Place::Zero => self.asm.field(Field::Bfi, Size::X, SAVED, ZR, flag.bit(), 1)?,
                Place::Nzcv | Place::NzcvInverted => {
                    let cond = self.holds(flag);
                    self.asm.cset(Size::W, FLAG, cond)?;
                    self.asm.field(Field::Bfi, Size::X, SAVED, FLAG, flag.bit(), 1)?;
                }
                Place::Lazy if flag == Flags::PF => {
                    self.parity(FLAG, RESULT)?;
                    self.asm.field(Field::Bfi, Size::X, SAVED, FLAG, flag.bit(), 1)?;
                }
                Place::Lazy => {
                    self.asm.logic(Logic::Eor, Size::W, FLAG, OPERANDS, RESULT, Shift::Lsl, 0)?;
                    self.asm.field(Field::Ubfx, Size::W, FLAG, FLAG, 4, 1)?;
                    self.asm.field(Field::Bfi, Size::X, SAVED, FLAG, flag.bit(), 1)?;
                }
            }
            self.set_place(flag, Place::Saved);
        }
        Ok(())
    }

    /// PF of the low byte of `from`, in bit 0 of `d`; the bits above are to be ignored.
    fn parity(&mut self, d: Reg, from: Reg) -> Result {
        self.asm.logic(Logic::Eor, Size::W, d, from, from, Shift::Lsr, 4)?;
        self.asm.logic(Logic::Eor, Size::W, d, d, d, Shift::Lsr, 2)?;
        // Not the parity: PF is set for an even number of ones.
        self.asm.logic(Logic::Eon, Size::W, d, d, d, Shift::Lsr, 1)
    }

    /// The condition on NZCV that is true when a flag held there is set.
    fn holds(&self, flag: Flags) -> Cond {
        match (flag, self.place(flag)) {
            (Flags::SF, _) => Cond::Mi,
            (Flags::ZF, _) => Cond::Eq,
            (Flags::OF, _) => Cond::Vs,
            (_, Place::NzcvInverted) => Cond::Lo,
            _ => Cond::Hs,
        }
    }

    /// NZCV is about to be overwritten: save what is in it and still wanted.
    fn free_nzcv(&mut self, keep: Flags) -> Result {
        let mut held = Flags::NONE;
        for flag in Flags::EACH {
            if matches!(self.place(flag), Place::Nzcv | Place::NzcvInverted) {
                held = held | flag;
            }
        }
        // A fault later in this instruction wants every flag as it was before it.
        let keep = if self.effect.faults { Flags::ALL } else { keep };
        self.save(held & keep)?;
        self.set_place(held, Place::Saved);
        Ok(())
    }

    /// Before an instruction that sets all of NZCV: what it does not write itself must survive.
    fn free_nzcv_for_writes(&mut self) -> Result {
        let keep = self.after - self.effect.writes;
        self.free_nzcv(keep)
    }

    /// CF as 0 or 1 in `d`, leaving NZCV alone.
    fn carry_value(&mut self, d: Reg) -> Result {
        match self.place(Flags::CF) {
            Place::Saved => self.asm.field(Field::Ubfx, Size::X, d, SAVED, 0, 1),
            Place::Zero => self.asm.mov_imm(Size::W, d, 0),
            _ => {
                let cond = self.holds(Flags::CF);
                self.asm.cset(Size::W, d, cond)
            }
        }
    }

    /// Have CF in C, as it is or (`inverted`) the other way round. The rest of NZCV stays.
    fn carry_to_c(&mut self, inverted: bool) -> Result {
        match self.place(Flags::CF) {
            Place::Nzcv if inverted => self.asm.cfinv(),
            Place::NzcvInverted if !inverted => self.asm.cfinv(),
            Place::Nzcv | Place::NzcvInverted => {}
            Place::Zero => {
                self.asm.rmif(ZR, 0, 0b0010)?;
                if inverted {
                    self.asm.cfinv();
                }
            }
            _ => {
                // CF is bit 0; turned left by one it lands on C.
                self.asm.rmif(SAVED, 63, 0b0010)?;
                if inverted {
                    self.asm.cfinv();
                }
            }
        }
        let place = if inverted { Place::NzcvInverted } else { Place::Nzcv };
        self.set_place(Flags::CF, place);
        Ok(())
    }

    /// Put into NZCV what condition `cc` looks at, and say which arm64 condition means it.
    fn condition(&mut self, cc: u8) -> core::result::Result<Cond, Error> {
        let needed = crate::x86::condition_reads(cc);
        if needed == Flags::PF {
            self.save(Flags::PF)?;
            // PF goes into Z, where ZF may be.
            if matches!(self.place(Flags::ZF), Place::Nzcv) {
                self.save(Flags::ZF)?;
            }
            self.asm.rmif(SAVED, 0, 0b0100)?;
            return Ok(if cc & 1 == 0 { Cond::Eq } else { Cond::Ne });
        }
        for (flag, turn, bit) in [(Flags::SF, 4, 0b1000), (Flags::ZF, 4, 0b0100), (Flags::OF, 11, 0b0001)] {
            if needed.has(flag) && !matches!(self.place(flag), Place::Nzcv) {
                match self.place(flag) {
                    Place::Zero => self.asm.rmif(ZR, 0, bit)?,
                    _ => self.asm.rmif(SAVED, turn, bit)?,
                }
                self.set_place(flag, Place::Nzcv);
            }
        }
        if needed.has(Flags::CF) && !matches!(self.place(Flags::CF), Place::Nzcv | Place::NzcvInverted) {
            self.carry_to_c(false)?;
        }
        // Unsigned "below or equal" is arm64's LS only with the carry as a subtraction leaves it.
        if cc >> 1 == 3 && self.place(Flags::CF) == Place::Nzcv {
            self.carry_to_c(true)?;
        }
        let cond = match cc >> 1 {
            0 => Cond::Vs,
            1 => self.holds(Flags::CF),
            2 => Cond::Eq,
            3 => Cond::Ls,
            4 => Cond::Mi,
            6 => Cond::Lt,
            _ => Cond::Le,
        };
        if cc & 1 == 0 {
            Ok(cond)
        } else {
            cond.invert().ok_or(Error::Form)
        }
    }

    // Registers.

    /// `bytes` of `from`, zero-extended into `d`.
    fn zero_extend(&mut self, d: Reg, from: Reg, bytes: u8) -> Result {
        match bytes {
            1 => self.asm.widen(Widen::Uxtb, Size::W, d, from),
            2 => self.asm.widen(Widen::Uxth, Size::W, d, from),
            _ => {
                if bytes == 4 || d != from {
                    self.asm.mov(size(bytes), d, from);
                }
                Ok(())
            }
        }
    }

    fn sign_extend(&mut self, d: Reg, from: Reg, bytes: u8) -> Result {
        match bytes {
            8 => {
                self.asm.mov(Size::X, d, from);
                Ok(())
            }
            _ => self.asm.field(Field::Sbfx, Size::X, d, from, 0, 8 * u32::from(bytes)),
        }
    }

    /// The operand in a register whose low `bytes` are its value; above them may be anything.
    /// A guest's register is named as it is, anything else lands in `tmp`.
    fn value(&mut self, operand: Operand, bytes: u8, tmp: Reg) -> core::result::Result<Reg, Error> {
        Ok(match operand {
            Operand::Reg { n, .. } => GUEST[usize::from(n)],
            Operand::High(n) => {
                self.asm.field(Field::Ubfx, Size::X, tmp, GUEST[usize::from(n)], 8, 8)?;
                tmp
            }
            Operand::Imm(v) => {
                self.asm.mov_imm(size(bytes), tmp, v & mask(bytes))?;
                tmp
            }
            Operand::Mem { at, size } => {
                self.load(tmp, &at, size)?;
                tmp
            }
            _ => return Err(Error::Form),
        })
    }

    /// Write the low `bytes` of `from` to a register operand, as x86 does: 32 bits clear the upper
    /// half, 8 and 16 keep the rest.
    fn write_register(&mut self, to: Operand, bytes: u8, from: Reg) -> Result {
        match to {
            Operand::Reg { n, .. } => {
                let d = GUEST[usize::from(n)];
                match bytes {
                    1 => self.asm.field(Field::Bfi, Size::X, d, from, 0, 8),
                    2 => self.asm.field(Field::Bfi, Size::X, d, from, 0, 16),
                    4 => {
                        self.asm.mov(Size::W, d, from);
                        Ok(())
                    }
                    _ => {
                        if d != from {
                            self.asm.mov(Size::X, d, from);
                        }
                        Ok(())
                    }
                }
            }
            Operand::High(n) => self.asm.field(Field::Bfi, Size::X, GUEST[usize::from(n)], from, 8, 8),
            _ => Err(Error::Form),
        }
    }

    /// Write to a register or to memory.
    fn write(&mut self, to: Operand, bytes: u8, from: Reg) -> Result {
        match to {
            Operand::Mem { at, size } => self.store(from, &at, size),
            _ => self.write_register(to, bytes, from),
        }
    }
}

fn index_of(flag: Flags) -> usize {
    match flag {
        Flags::CF => 0,
        Flags::PF => 1,
        Flags::AF => 2,
        Flags::ZF => 3,
        Flags::SF => 4,
        _ => 5,
    }
}
