//! The instruction that ends a block leaves the next RIP in x26. A linked block instead remembers an
//! address it knows, to go there itself, and takes its instructions off the budget at its start.

use core::mem::offset_of;

use notvm_x86::rows::{Row, ROWS};
use notvm_x86::{Insn, Operand};

use super::{context, Emit, Refusal};
use crate::arm64::asm::*;
use crate::arm64::regs::*;
use crate::ir::{Context, Flags, Jump, JUMPS};
use crate::Link;

/// Where the last instruction of a linked block goes.
#[derive(Clone, Copy, Default)]
pub(super) enum Exit {
    /// To the address in x26.
    #[default]
    Computed,
    To(u64),
    /// To `to` if `cond`, else to the next instruction.
    Either {
        cond: Cond,
        to: u64,
    },
}

impl Emit {
    /// The target that is in the instruction, if one is. One that is not canonical is left to the
    /// interpreter, which faults if it goes there.
    fn fixed_target(&self, insn: &Insn) -> core::result::Result<Option<u64>, Error> {
        let Operand::Rel(by) = insn.operands[0] else { return Ok(None) };
        let to = self.next.wrapping_add(by as u64);
        if !canonical(to) {
            return Err(Error::Form);
        }
        Ok(Some(to))
    }

    /// Where a near jump or call goes, into `d`.
    fn target(&mut self, insn: &Insn, d: Reg) -> Result {
        if let Some(to) = self.fixed_target(insn)? {
            return self.asm.mov_imm(Size::X, d, to);
        }
        let v = self.value(insn.operands[0], 8, d)?;
        if v != d {
            self.asm.mov(Size::X, d, v);
        }
        Ok(())
    }

    /// Leave before the instruction in hand if `to`, its target, is not canonical. NZCV stays.
    fn refuse_far(&mut self, to: Reg) -> Result {
        self.asm.field(Field::Sbfx, Size::X, T1, to, 0, 48)?;
        self.asm.logic(Logic::Eor, Size::X, T1, T1, to, Shift::Lsl, 0)?;
        self.refuse_unless_zero(T1)
    }

    /// Leave before the instruction in hand if `value` is not zero, for the interpreter to do it. Nothing
    /// of the guest's may have been changed by the instruction yet, and its flags must still be where they
    /// were before it. NZCV stays.
    pub(super) fn refuse_unless_zero(&mut self, value: Reg) -> Result {
        let out = self.asm.label();
        self.asm.cbnz(Size::X, value, out)?;
        self.refusals.push(Refusal { out, flags: self.places, insn: self.index, rip: self.rip });
        Ok(())
    }

    /// Where the refusals go: the flags written out as they were.
    pub(super) fn refusal_tails(&mut self) -> Result {
        for Refusal { out, flags, insn, rip } in core::mem::take(&mut self.refusals) {
            self.asm.bind(out)?;
            self.places = flags;
            self.save(Flags::ALL)?;
            self.asm.mov_imm(Size::X, NEXT, rip)?;
            self.asm.mov_imm(Size::X, T1, insn as u64 + 1)?;
            self.leave_with(T1)?;
        }
        Ok(())
    }

    pub(super) fn jcc(&mut self, insn: &Insn) -> Result {
        let cond = self.condition(insn.cc)?;
        if self.linked {
            let to = self.fixed_target(insn)?.ok_or(Error::Form)?;
            self.exit = Exit::Either { cond, to };
            return Ok(());
        }
        self.target(insn, T1)?;
        self.asm.mov_imm(Size::X, T2, self.next)?;
        self.asm.select(Select::Csel, Size::X, NEXT, T1, T2, cond);
        Ok(())
    }

    /// Whether the linked block in hand can go to the instruction's target by itself.
    fn exit_to_target(&mut self, insn: &Insn) -> core::result::Result<bool, Error> {
        if !self.linked {
            return Ok(false);
        }
        let Some(to) = self.fixed_target(insn)? else { return Ok(false) };
        self.exit = Exit::To(to);
        Ok(true)
    }

    pub(super) fn jmp(&mut self, insn: &Insn) -> Result {
        if self.exit_to_target(insn)? {
            return Ok(());
        }
        self.target(insn, NEXT)?;
        if !matches!(insn.operands[0], Operand::Rel(_)) {
            self.refuse_far(NEXT)?;
        }
        Ok(())
    }

    pub(super) fn call(&mut self, insn: &Insn) -> Result {
        // The target first: it may be read through the stack pointer, or be it.
        if !self.exit_to_target(insn)? {
            self.target(insn, NEXT)?;
            if !matches!(insn.operands[0], Operand::Rel(_)) {
                self.refuse_far(NEXT)?;
            }
        }
        self.asm.mov_imm(Size::X, T1, self.next)?;
        self.push_register(T1, 8)
    }

    pub(super) fn ret(&mut self, insn: &Insn) -> Result {
        let rsp = GUEST[4];
        let extra = match insn.operands[0] {
            Operand::Imm(n) => (n & 0xffff) as u32,
            _ => 0,
        };
        self.load_top(NEXT, 8)?;
        self.refuse_far(NEXT)?;
        if 8 + extra <= 0xfff {
            self.asm.add_imm(Size::X, rsp, rsp, 8 + extra)
        } else {
            self.asm.mov_imm(Size::X, T1, u64::from(8 + extra))?;
            self.asm.add_sub(AddSub::Add, Size::X, rsp, rsp, T1, Shift::Lsl, 0)
        }
    }

    // Linked blocks.

    /// A linked block's start: to `not_now` if a signal waits or fewer than its `instructions` are left,
    /// else they are taken off. Nothing is in NZCV yet.
    pub(super) fn enter_block(&mut self, instructions: usize, not_now: Label) -> Result {
        self.asm.ldr(Width::X, ADDR, context(offset_of!(Context, signals)))?;
        self.asm.ldr(Width::W, ADDR, Addr::off(ADDR, 0))?;
        self.asm.ldr(Width::X, ADDR2, context(offset_of!(Context, mask)))?;
        self.asm.logic(Logic::And, Size::W, ADDR, ADDR, ADDR2, Shift::Lsl, 0)?;
        self.asm.cbnz(Size::W, ADDR, not_now)?;
        self.asm.ldr(Width::X, ADDR, context(offset_of!(Context, left)))?;
        match u32::try_from(instructions) {
            Ok(n) if n <= 0xfff => self.asm.subs_imm(Size::X, ADDR, ADDR, n)?,
            _ => {
                self.asm.mov_imm(Size::X, ADDR2, instructions as u64)?;
                self.asm.add_sub(AddSub::Subs, Size::X, ADDR, ADDR, ADDR2, Shift::Lsl, 0)?;
            }
        }
        self.asm.b_cond(Cond::Lt, not_now)?;
        self.asm.str(Width::X, ADDR, context(offset_of!(Context, left)))
    }

    /// Leave with nothing of the block done.
    pub(super) fn not_entered(&mut self, not_now: Label, start: u64) -> Result {
        self.asm.bind(not_now)?;
        self.asm.mov_imm(Size::X, NEXT, start)?;
        self.leave_at_next()
    }

    /// Leave a linked block with the RIP in x26; the flags are in the context already.
    fn leave_at_next(&mut self) -> Result {
        self.asm.str(Width::X, NEXT, context(offset_of!(Context, rip)))?;
        self.asm.str(Width::X, ZR, context(offset_of!(Context, refused)))?;
        self.go_out()
    }

    /// A linked block's end.
    pub(super) fn go_on(&mut self, ended: bool) -> Result {
        let exit = if ended { self.exit } else { Exit::To(self.next) };
        // This reads NZCV and leaves it, for the condition of a Jcc.
        self.save(Flags::ALL)?;
        self.asm.str(Width::X, SAVED, context(offset_of!(Context, flags)))?;
        match exit {
            Exit::Computed => self.through_jumps(),
            Exit::To(to) => self.go_to(to),
            Exit::Either { cond, to } => {
                let taken = self.asm.label();
                self.asm.b_cond(cond, taken)?;
                self.go_to(self.next)?;
                self.asm.bind(taken)?;
                self.go_to(to)
            }
        }
    }

    /// To an address known now: in the block's page by a word that can be made a branch to the block
    /// there, else through the table.
    fn go_to(&mut self, to: u64) -> Result {
        if to >> 12 != self.start >> 12 {
            self.asm.mov_imm(Size::X, NEXT, to)?;
            return self.through_jumps();
        }
        let link = self.asm.label();
        self.asm.bind(link)?;
        self.links.push(Link { word: self.asm.words().len() as u32, to });
        // Until it is changed, to the word after it.
        self.asm.word(branch_word(false, 4)?);
        self.asm.adr(ADDR2, link)?;
        self.asm.str(Width::X, ADDR2, context(offset_of!(Context, link)))?;
        self.asm.mov_imm(Size::X, NEXT, to)?;
        self.leave_at_next()
    }

    /// To the block that [`Jump`]'s row for x26 names, if the page it was made from is still there to be
    /// fetched from; else leave.
    fn through_jumps(&mut self) -> Result {
        let out = self.asm.label();
        let jump = size_of::<Jump>().trailing_zeros();
        let row = size_of::<Row>().trailing_zeros();
        let at = |base, offset: usize| Addr::off(base, offset as i64);
        self.asm.ldr(Width::X, ADDR, context(offset_of!(Context, jumps)))?;
        self.asm.and_imm(Size::X, ADDR2, NEXT, JUMPS as u64 - 1)?;
        self.asm.add_sub(AddSub::Add, Size::X, ADDR, ADDR, ADDR2, Shift::Lsl, jump)?;
        self.asm.ldr(Width::X, ADDR2, at(ADDR, offset_of!(Jump, code)))?;
        self.asm.cbz(Size::X, ADDR2, out)?;
        self.asm.ldr(Width::X, ADDR2, at(ADDR, offset_of!(Jump, rip)))?;
        self.asm.logic(Logic::Eor, Size::X, ADDR2, ADDR2, NEXT, Shift::Lsl, 0)?;
        self.asm.cbnz(Size::X, ADDR2, out)?;
        self.asm.ldr(Width::X, TAG, context(offset_of!(Context, rows)))?;
        self.asm.field(Field::Ubfx, Size::X, ADDR2, NEXT, 12, ROWS.trailing_zeros())?;
        self.asm.add_sub(AddSub::Add, Size::X, TAG, TAG, ADDR2, Shift::Lsl, row)?;
        self.asm.ldr(Width::X, ADDR2, at(TAG, offset_of!(Row, fetch)))?;
        self.asm.and_imm(Size::X, FLAG, NEXT, !0xfff)?;
        self.asm.logic(Logic::Eor, Size::X, ADDR2, ADDR2, FLAG, Shift::Lsl, 0)?;
        self.asm.cbnz(Size::X, ADDR2, out)?;
        self.asm.ldr(Width::X, ADDR2, at(TAG, offset_of!(Row, offset)))?;
        self.asm.ldr(Width::X, FLAG, at(ADDR, offset_of!(Jump, offset)))?;
        self.asm.logic(Logic::Eor, Size::X, ADDR2, ADDR2, FLAG, Shift::Lsl, 0)?;
        self.asm.cbnz(Size::X, ADDR2, out)?;
        self.asm.ldr(Width::X, ADDR2, at(ADDR, offset_of!(Jump, code)))?;
        self.asm.br(ADDR2);
        self.asm.bind(out)?;
        self.leave_at_next()
    }
}

/// Whether bits 63 to 47 are all the same, as 48-bit linear addresses ask.
fn canonical(at: u64) -> bool {
    (at as i64) << 16 >> 16 == at as i64
}
