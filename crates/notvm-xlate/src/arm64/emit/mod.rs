//! The back end: one block to arm64 words.
//!
//! Flags are lazy. Before it starts, [`block`] works out backwards which flags anybody looks at
//! after each instruction: a later instruction, the block's end, or a fault. An instruction makes
//! only those, and leaves them where they cost least: N, Z, C and V for SF, ZF, CF and OF, the last
//! result for PF, the operands for AF. [`Emit::save`] moves one into the saved RFLAGS.

use alloc::vec;
use alloc::vec::Vec;

use notvm_x86::{Insn, MemRef, Op, Operand};

use super::asm::*;
use super::regs::*;
use crate::ir::{Context, Effect, FlagState, Flags, Place, Site};
use crate::{Block, Order};

mod alu;
mod bits;
mod flow;
mod shift;
mod transfer;

use core::mem::offset_of;

/// The words and fault table for the first `effects.len()` instructions; `Err` names the one that
/// could not be encoded.
pub(crate) fn block(
    block: &Block,
    effects: &[Effect],
    order: Order,
    keep_flags: bool,
) -> core::result::Result<(Vec<u32>, Vec<Site>), usize> {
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

    let mut e = Emit {
        asm: Asm::new(),
        order,
        places: FlagState::default(),
        sites: Vec::new(),
        after: Flags::ALL,
        effect: Effect::default(),
        index: 0,
        adsize: 8,
        rip: block.start,
        next: block.start,
        refusal: None,
    };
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
    e.refusal_tail().map_err(|_| last)?;
    let sites = core::mem::take(&mut e.sites);
    let words = e.asm.finish().map_err(|_| last)?;
    Ok((words, sites))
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

pub(crate) struct Emit {
    asm: Asm,
    order: Order,
    places: FlagState,
    sites: Vec<Site>,
    /// The flags looked at after the instruction in hand.
    after: Flags,
    effect: Effect,
    index: usize,
    /// The address size of the instruction in hand.
    adsize: u8,
    /// The instruction in hand, and the one after it.
    rip: u64,
    next: u64,
    /// The way out of an instruction that will not be done, to be written after the block.
    refusal: Option<Refusal>,
}

/// A branch already made, and what was so there.
struct Refusal {
    out: Label,
    flags: FlagState,
    rip: u64,
}

impl Emit {
    fn instruction(&mut self, insn: &Insn) -> Result {
        use Op::*;
        self.adsize = insn.adsize;
        match insn.op {
            Nop | Pause | Hint => Ok(()),
            Simd => self.fence(insn),
            Mov | Movnti => self.mov(insn),
            Movzx => self.extend(insn, false),
            Movsx | Movsxd => self.extend(insn, true),
            Lea => self.lea(insn),
            Xchg => self.exchange(insn),
            Bswap => self.byte_swap(insn),
            Cmovcc => self.conditional_move(insn),
            Setcc => self.set_on(insn),
            Cbw => self.widen_accumulator(insn),
            Cwd => self.sign_into_rdx(insn),
            Lahf => self.lahf(),
            Sahf => self.sahf(),
            Clc | Stc | Cmc => self.carry_flag(insn),
            Cld | Std => self.direction_flag(insn),
            Push => self.push(insn),
            Pop => self.pop(insn),
            Leave => self.leave(insn),
            Add | Or | Adc | Sbb | And | Sub | Xor | Cmp | Test => self.binary(insn),
            Inc | Dec | Neg | Not => self.unary(insn),
            Xadd => self.exchange_add(insn),
            Cmpxchg => self.compare_exchange(insn),
            Shl | Shr | Sar | Rol | Ror | Rcl | Rcr => self.shift(insn),
            Shld | Shrd => self.double_shift(insn),
            Mul => self.multiply(insn, false),
            Imul if insn.operands[1] == Operand::None => self.multiply(insn, true),
            Imul => self.multiply_into(insn),
            Bt | Bts | Btr | Btc => self.bit_test(insn),
            Bsf | Tzcnt => self.bit_scan(insn, false),
            Bsr | Lzcnt => self.bit_scan(insn, true),
            Popcnt => self.population(insn),
            Jcc => self.jcc(insn),
            Jmp => self.jmp(insn),
            Call => self.call(insn),
            Ret => self.ret(insn),
            _ => Err(Error::Form),
        }
    }

    fn leave_block(&mut self, ended: bool) -> Result {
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
        self.asm.ret(X30);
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

    // Memory.

    /// The next word may fault.
    fn may_fault(&mut self) {
        let word = self.asm.words().len() as u32;
        self.sites.push(Site { word, insn: self.index as u32, rip: self.rip, flags: self.places });
    }

    /// The linear address of a memory operand, plus `extra` (a register shifted left), in x16.
    fn linear(&mut self, at: &MemRef, adsize: u8, extra: Option<(Reg, u32)>) -> Result {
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
    fn address(&mut self, at: &MemRef, bytes: u8) -> core::result::Result<Addr, Error> {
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
    fn load(&mut self, d: Reg, at: &MemRef, bytes: u8) -> Result {
        let addr = self.address(at, bytes)?;
        self.load_at(d, addr, bytes)
    }

    fn load_at(&mut self, d: Reg, addr: Addr, bytes: u8) -> Result {
        match self.order {
            Order::Tso => {
                self.may_fault();
                self.asm.ldr(width(bytes), d, addr)
            }
            Order::Acquire => {
                self.may_fault();
                self.asm.ldapr(width(bytes), d, ADDR);
                Ok(())
            }
        }
    }

    fn store(&mut self, from: impl RegZr, at: &MemRef, bytes: u8) -> Result {
        let addr = self.address(at, bytes)?;
        self.store_at(from, addr, bytes)
    }

    fn store_at(&mut self, from: impl RegZr, addr: Addr, bytes: u8) -> Result {
        match self.order {
            Order::Tso => {
                self.may_fault();
                self.asm.str(width(bytes), from, addr)
            }
            Order::Acquire => {
                self.may_fault();
                self.asm.stlr(width(bytes), from, ADDR);
                Ok(())
            }
        }
    }

    /// MFENCE, and what orders a locked instruction against everything else.
    fn full_barrier(&mut self) {
        self.asm.dmb(Barrier::Ish);
    }

    fn fence(&mut self, insn: &Insn) -> Result {
        use notvm_x86::decode::sse::V;
        match insn.vector.map(|v| v.op) {
            Some(V::Mfence) => self.full_barrier(),
            Some(V::Lfence) => self.asm.dmb(Barrier::Ishld),
            Some(V::Sfence) => self.asm.dmb(Barrier::Ishst),
            _ => return Err(Error::Form),
        }
        Ok(())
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
