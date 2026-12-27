//! The back end: one block to arm64 words.
//!
//! Flags are lazy: see [`flags`]. Before it starts, [`block`] works out backwards which flags anybody looks at
//! after each instruction, and apart from that which a later instruction looks at before they change.

use alloc::vec;
use alloc::vec::Vec;

use notvm_x86::{Op, Operand};

use super::asm::*;
use super::regs::*;
use crate::ir::{Context, Effect, FlagState, Flags, Place, Site};
use crate::{Block, Link, Options, Order, Through};

mod alu;
mod bits;
mod dispatch;
mod divide;
mod flags;
mod flow;
mod memory;
mod shift;
mod simd;
mod string;
mod transfer;

pub(crate) use flags::settle;
pub use flow::LOOK;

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
    // What is looked at as a condition or a carry, for which NZCV is the place.
    let mut soon = vec![Flags::NONE; effects.len()];
    let mut at_once = Flags::NONE;
    for (i, effect) in effects.iter().enumerate().rev() {
        soon[i] = at_once;
        at_once = (at_once - effect.writes) | crate::x86::reads_at_once(&block.insns[i], effect);
        after[i] = if keep_flags { Flags::ALL } else { live };
        live = (live - effect.writes) | effect.reads;
        if effect.faults || linked && block.insns[i].op == Op::Jcc {
            live = Flags::ALL;
        }
    }

    let mut e = Emit::new(block.start, order, through);
    if linked {
        e.linked = true;
        e.count = effects.len();
        e.open = false;
        e.places = FlagState([Place::Before; 6]);
    }
    // Where a linked block goes when it may not start.
    let not_now = e.asm.label();
    if linked {
        e.enter_block(effects.len(), not_now).map_err(|_| 0usize)?;
    }
    let mut ended = false;
    for (i, (insn, effect)) in block.insns.iter().zip(effects).enumerate() {
        e.index = i;
        e.rip = e.next;
        e.next = e.rip.wrapping_add(insn.len.into());
        (e.after, e.soon, e.effect) = (after[i], soon[i], *effect);
        e.instruction(insn).map_err(|_| i)?;
        if keep_flags {
            e.save(Flags::ALL).map_err(|_| i)?;
        }
        ended = effect.ends;
    }
    let last = effects.len() - 1;
    e.leave_block(ended).map_err(|_| last)?;
    e.branch_tails().map_err(|_| last)?;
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
    /// Which flags are in NZCV besides where `places` says: CF maybe the other way round.
    cached: [Option<bool>; 6],
    /// The upper part of [`SAVED`] holds saved flags of this block. Until then it is as the block before left it.
    open: bool,
    /// Which of [`FIRST`] and [`SECOND`] the instruction in hand has put something into.
    taken: [bool; 2],
    /// The guest's registers that the instruction in hand writes, a bit for each.
    written: u16,
    sites: Vec<Site>,
    /// The flags looked at after the instruction in hand.
    after: Flags,
    /// Those that a later instruction takes from NZCV before they change.
    soon: Flags,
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
    /// The same for the conditional jumps of a linked block.
    branches: Vec<Branch>,
    /// How many instructions the block has.
    count: usize,
}

/// A branch already made, and what was so there.
struct Refusal {
    out: Label,
    flags: flags::Now,
    insn: usize,
    rip: u64,
}

/// A conditional jump out of a linked block, and how many instructions of the block come after it.
struct Branch {
    out: Label,
    flags: flags::Now,
    to: u64,
    undone: u32,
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
            cached: [None; 6],
            open: true,
            taken: [false; 2],
            written: 0,
            sites: Vec::new(),
            after: Flags::ALL,
            soon: Flags::NONE,
            effect: Effect::default(),
            index: 0,
            adsize: 8,
            modifies: false,
            rip: start,
            next: start,
            refusals: Vec::new(),
            branches: Vec::new(),
            count: 0,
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

    /// Put away the next RIP and `refused`, and return: the glue does the rest.
    fn leave_with(&mut self, refused: impl RegZr) -> Result {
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
