//! Moves, extensions, exchanges, the accumulator's and flags' own instructions, and the stack.

use core::mem::offset_of;

use notvm_x86::{Insn, MemRef, Op, Operand};

use super::flags::saved_bit;
use super::{context, mask, size, Emit};
use crate::arm64::asm::*;
use crate::arm64::regs::*;
use crate::ir::{Context, Flags, Place};

/// SS, for the accesses the stack instructions make, and DS.
const SS: u8 = 2;
const DS: u8 = 3;

fn stack(disp: i64) -> MemRef {
    MemRef { seg: SS, base: Some(4), index: None, scale: 1, disp, rip: false }
}

impl Emit {
    pub(super) fn mov(&mut self, insn: &Insn) -> Result {
        let [to, from, _] = insn.operands;
        match (to, from) {
            (Operand::Mem { at, size: bytes }, Operand::Imm(v)) if v & mask(bytes) == 0 => self.store(ZR, &at, bytes),
            (Operand::Mem { at, size: bytes }, _) => {
                let v = self.value(from, bytes, T1)?;
                self.store(v, &at, bytes)
            }
            (Operand::Reg { n, size: bytes }, Operand::Imm(v)) if bytes >= 4 => {
                self.asm.mov_imm(size(bytes), GUEST[usize::from(n)], v & mask(bytes))
            }
            // A load clears what is above it, so 32 and 64 bits go straight in.
            (Operand::Reg { n, size: bytes }, Operand::Mem { at, .. }) if bytes >= 4 => {
                self.load(GUEST[usize::from(n)], &at, bytes)
            }
            _ => {
                let bytes = insn.opsize;
                let v = self.value(from, bytes, T1)?;
                self.write_register(to, bytes, v)
            }
        }
    }

    /// MOVZX, MOVSX and MOVSXD.
    pub(super) fn extend(&mut self, insn: &Insn, signed: bool) -> Result {
        let bytes = insn.opsize;
        let [to, from, _] = insn.operands;
        let source = match from {
            Operand::Reg { size, .. } | Operand::Mem { size, .. } => size,
            _ => 1,
        };
        let v = self.value(from, source, T1)?;
        let out = match to {
            Operand::Reg { n, .. } if bytes >= 4 => GUEST[usize::from(n)],
            _ => T3,
        };
        if !signed {
            self.zero_extend(out, v, source)?;
        } else if source == bytes {
            self.zero_extend(out, v, bytes)?;
        } else {
            self.asm.field(Field::Sbfx, size(bytes), out, v, 0, 8 * u32::from(source))?;
        }
        if out == T3 {
            self.write_register(to, bytes, out)?;
        }
        Ok(())
    }

    pub(super) fn lea(&mut self, insn: &Insn) -> Result {
        let [to, from, _] = insn.operands;
        let Operand::Mem { mut at, .. } = from else { return Err(Error::Form) };
        // An offset, with no segment's base.
        at.seg = 0;
        self.linear(&at, insn.adsize, None)?;
        self.write_register(to, insn.opsize, ADDR)
    }

    pub(super) fn exchange(&mut self, insn: &Insn) -> Result {
        let bytes = insn.opsize;
        let [a, b, _] = insn.operands;
        let (memory, register) = match (a, b) {
            (Operand::Mem { at, .. }, r) | (r, Operand::Mem { at, .. }) => (Some(at), r),
            _ => (None, b),
        };
        if let Some(at) = memory {
            // Locked whether it says so or not.
            let v = self.value(register, bytes, T2)?;
            self.atomic_at(Atomic::Swp, &at, v, T1, bytes)?;
            return self.write_register(register, bytes, T1);
        }
        let x = self.value(a, bytes, T1)?;
        self.asm.mov(Size::X, T1, x);
        let y = self.value(b, bytes, T2)?;
        self.asm.mov(Size::X, T2, y);
        self.write_register(a, bytes, T2)?;
        self.write_register(b, bytes, T1)
    }

    pub(super) fn byte_swap(&mut self, insn: &Insn) -> Result {
        let Operand::Reg { n, .. } = insn.operands[0] else { return Err(Error::Form) };
        let d = GUEST[usize::from(n)];
        match insn.opsize {
            8 => self.asm.dp1(Dp1::Rev, Size::X, d, d),
            4 => self.asm.dp1(Dp1::Rev, Size::W, d, d),
            // Undefined with 16 bits; Intel's processors write zero.
            _ => self.asm.field(Field::Bfi, Size::X, d, ZR, 0, 16),
        }
    }

    /// CMOVcc: the source is read, and a 32-bit destination written, whatever the condition says.
    pub(super) fn conditional_move(&mut self, insn: &Insn) -> Result {
        let bytes = insn.opsize;
        let [to, from, _] = insn.operands;
        // No load touches NZCV.
        let cond = self.condition(insn.cc)?;
        let source = self.value(from, bytes, T1)?;
        let Operand::Reg { n, .. } = to else { return Err(Error::Form) };
        let d = GUEST[usize::from(n)];
        if bytes == 2 {
            self.asm.mov(Size::X, T3, d);
            self.asm.field(Field::Bfi, Size::X, T3, source, 0, 16)?;
            self.asm.select(Select::Csel, Size::X, d, T3, d, cond);
        } else {
            self.asm.select(Select::Csel, size(bytes), d, source, d, cond);
        }
        Ok(())
    }

    pub(super) fn set_on(&mut self, insn: &Insn) -> Result {
        let cond = self.condition(insn.cc)?;
        self.asm.cset(Size::W, T3, cond)?;
        self.write(insn.operands[0], 1, T3)
    }

    /// CBW, CWDE and CDQE.
    pub(super) fn widen_accumulator(&mut self, insn: &Insn) -> Result {
        let rax = GUEST[0];
        match insn.opsize {
            2 => {
                self.asm.widen(Widen::Sxtb, Size::W, T1, rax)?;
                self.asm.field(Field::Bfi, Size::X, rax, T1, 0, 16)
            }
            4 => self.asm.widen(Widen::Sxth, Size::W, rax, rax),
            _ => self.asm.widen(Widen::Sxtw, Size::X, rax, rax),
        }
    }

    /// CWD, CDQ and CQO.
    pub(super) fn sign_into_rdx(&mut self, insn: &Insn) -> Result {
        let bytes = insn.opsize;
        self.asm.field(Field::Sbfx, Size::X, T1, GUEST[0], 8 * u32::from(bytes) - 1, 1)?;
        self.write_register(Operand::Reg { n: 2, size: bytes }, bytes, T1)
    }

    pub(super) fn lahf(&mut self) -> Result {
        let low = self.effect.reads;
        self.save(low)?;
        // SF, ZF, AF, PF and CF are bits of the low byte, and bit 1 reads as set.
        self.asm.mov_imm(Size::X, T1, u64::from((Flags::ALL - Flags::OF).0))?;
        self.asm.logic(Logic::And, Size::X, T1, T1, SAVED, Shift::Lsr, FLAGS_AT)?;
        self.asm.orr_imm(Size::X, T1, T1, 2)?;
        self.asm.field(Field::Bfi, Size::X, GUEST[0], T1, 8, 8)
    }

    pub(super) fn sahf(&mut self) -> Result {
        let writes = self.effect.writes;
        self.open()?;
        self.set_place(writes, Place::Saved);
        for flag in Flags::EACH {
            if writes.has(flag) {
                self.asm.field(Field::Ubfx, Size::X, T1, GUEST[0], 8 + flag.bit(), 1)?;
                self.asm.field(Field::Bfi, Size::X, SAVED, T1, saved_bit(flag), 1)?;
            }
        }
        Ok(())
    }

    pub(super) fn carry_flag(&mut self, insn: &Insn) -> Result {
        match insn.op {
            Op::Clc => self.set_place(Flags::CF, Place::Zero),
            Op::Stc => {
                self.open()?;
                self.asm.orr_imm(Size::X, SAVED, SAVED, 1 << FLAGS_AT)?;
                self.set_place(Flags::CF, Place::Saved);
            }
            _ => {
                self.save(Flags::CF)?;
                self.asm.eor_imm(Size::X, SAVED, SAVED, 1 << FLAGS_AT)?;
                // NZCV may have it as it was.
                self.set_place(Flags::CF, Place::Saved);
            }
        }
        Ok(())
    }

    pub(super) fn direction_flag(&mut self, insn: &Insn) -> Result {
        let flags = context(offset_of!(Context, flags));
        self.asm.ldr(Width::X, T1, flags)?;
        if insn.op == Op::Std {
            self.asm.orr_imm(Size::X, T1, T1, notvm_x86::flags::DF)?;
        } else {
            self.asm.and_imm(Size::X, T1, T1, !notvm_x86::flags::DF)?;
        }
        self.asm.str(Width::X, T1, flags)
    }

    /// The stack is addressed with 64 bits, whatever the instruction's prefix says of its operand.
    fn on_stack(&mut self, access: impl FnOnce(&mut Emit) -> Result) -> Result {
        let adsize = core::mem::replace(&mut self.adsize, 8);
        let done = access(self);
        self.adsize = adsize;
        done
    }

    /// Load what the stack pointer is at.
    pub(super) fn load_top(&mut self, d: Reg, bytes: u8) -> Result {
        self.on_stack(|e| e.load(d, &stack(0), bytes))
    }

    /// Store below the stack pointer, then move it.
    pub(super) fn push_register(&mut self, v: Reg, bytes: u8) -> Result {
        self.on_stack(|e| e.store(v, &stack(-i64::from(bytes)), bytes))?;
        self.asm.sub_imm(Size::X, GUEST[4], GUEST[4], bytes.into())
    }

    pub(super) fn push(&mut self, insn: &Insn) -> Result {
        let bytes = insn.opsize;
        let v = self.value(insn.operands[0], bytes, T1)?;
        self.push_register(v, bytes)
    }

    pub(super) fn pop(&mut self, insn: &Insn) -> Result {
        let bytes = insn.opsize;
        let rsp = GUEST[4];
        self.load_top(T1, bytes)?;
        match insn.operands[0] {
            Operand::Mem { mut at, size } => {
                // A destination addressed through RSP sees it already moved.
                if at.base == Some(4) {
                    at.disp = at.disp.wrapping_add(bytes.into());
                }
                self.store(T1, &at, size)?;
                self.asm.add_imm(Size::X, rsp, rsp, bytes.into())
            }
            to => {
                self.asm.add_imm(Size::X, rsp, rsp, bytes.into())?;
                self.write_register(to, bytes, T1)
            }
        }
    }

    pub(super) fn leave(&mut self, insn: &Insn) -> Result {
        let bytes = insn.opsize;
        let (rsp, rbp) = (GUEST[4], GUEST[5]);
        self.on_stack(|e| e.load(T1, &MemRef { base: Some(5), ..stack(0) }, bytes))?;
        self.asm.add_imm(Size::X, rsp, rbp, bytes.into())?;
        self.write_register(Operand::Reg { n: 5, size: bytes }, bytes, T1)
    }

    /// PUSHF: VM and RF read as zero.
    pub(super) fn push_flags(&mut self, insn: &Insn) -> Result {
        self.save(Flags::ALL)?;
        self.asm.ldr(Width::X, T1, context(offset_of!(Context, flags)))?;
        self.asm.logic(Logic::Orr, Size::X, T1, T1, SAVED, Shift::Lsr, FLAGS_AT)?;
        self.asm.field(Field::Bfi, Size::X, T1, ZR, 16, 2)?;
        self.push_register(T1, insn.opsize)
    }

    /// XLAT: AL from the table at rBX.
    pub(super) fn translate_byte(&mut self, insn: &Insn) -> Result {
        let table = MemRef { seg: insn.seg.unwrap_or(DS), base: Some(3), ..stack(0) };
        self.asm.field(Field::Ubfx, Size::X, T1, GUEST[0], 0, 8)?;
        self.linear(&table, insn.adsize, Some((T1, 0)))?;
        self.load_at(T1, Addr::off(ADDR, 0), 1)?;
        self.asm.field(Field::Bfi, Size::X, GUEST[0], T1, 0, 8)
    }

    /// ENTER with no nesting.
    pub(super) fn enter(&mut self, insn: &Insn) -> Result {
        let Operand::Imm(frame) = insn.operands[0] else { return Err(Error::Form) };
        let (rsp, rbp) = (GUEST[4], GUEST[5]);
        self.push_register(rbp, 8)?;
        self.asm.add_imm(Size::X, rbp, rsp, 0)?;
        self.asm.mov_imm(Size::X, T1, frame & 0xffff)?;
        self.asm.add_sub(AddSub::Sub, Size::X, rsp, rsp, T1, Shift::Lsl, 0)
    }

    /// LOOP and JCXZ end a block. NZCV stays, and rCX is counted by the address size.
    pub(super) fn count_down(&mut self, insn: &Insn) -> Result {
        let Operand::Rel(by) = insn.operands[0] else { return Err(Error::Form) };
        let to = self.next.wrapping_add(by as u64);
        // Left to the interpreter, which faults if it goes there.
        if (to as i64) << 16 >> 16 != to as i64 {
            return Err(Error::Form);
        }
        if matches!(insn.op, Op::Loope | Op::Loopne) {
            self.save(Flags::ZF)?;
        }
        let (rcx, counted) = (GUEST[1], size(insn.adsize));
        self.asm.mov_imm(Size::X, NEXT, self.next)?;
        let out = self.asm.label();
        if insn.op == Op::Jcxz {
            self.asm.cbnz(counted, rcx, out)?;
        } else {
            self.asm.sub_imm(counted, rcx, rcx, 1)?;
            self.asm.cbz(counted, rcx, out)?;
            match insn.op {
                Op::Loope => self.asm.tbz(SAVED, saved_bit(Flags::ZF), out)?,
                Op::Loopne => self.asm.tbnz(SAVED, saved_bit(Flags::ZF), out)?,
                _ => {}
            }
        }
        self.asm.mov_imm(Size::X, NEXT, to)?;
        self.asm.bind(out)
    }

    /// CMPXCHG8B, and CMPXCHG16B with REX.W: only ZF changes.
    pub(super) fn compare_exchange_pair(&mut self, insn: &Insn) -> Result {
        let Operand::Mem { at, .. } = insn.operands[0] else { return Err(Error::Form) };
        let (rax, rcx, rdx, rbx) = (GUEST[0], GUEST[1], GUEST[2], GUEST[3]);
        // As LOCK CMPXCHG: where stores are plain, one may not pass a compare that fails.
        let fence = self.order == crate::Order::Tso && insn.lock;
        if insn.opsize == 8 {
            self.linear(&at, self.adsize, None)?;
            self.asm.and_imm(Size::X, T1, ADDR, 15)?;
            self.refuse_unless_zero(T1)?;
            // Before FLAG is taken, which a lookup needs.
            let address = self.atomic_address(16)?;
            // CASP's registers: T1 and T2 for what is compared, T3 and FLAG for what is stored.
            self.asm.mov(Size::X, T1, rax);
            self.asm.mov(Size::X, T2, rdx);
            self.asm.mov(Size::X, T3, rbx);
            self.asm.mov(Size::X, FLAG, rcx);
            if fence {
                self.full_barrier();
            }
            self.atomic_may_fault(16);
            self.asm.casp(Size::X, crate::arm64::asm::Order::Al, T1, T3, address)?;
            self.full_barrier();
            self.asm.logic(Logic::Eor, Size::X, T3, T1, rax, Shift::Lsl, 0)?;
            self.asm.logic(Logic::Eor, Size::X, FLAG, T2, rdx, Shift::Lsl, 0)?;
            self.asm.logic(Logic::Orr, Size::X, T3, T3, FLAG, Shift::Lsl, 0)?;
            self.zero_flag_of(T3)?;
            // Where they are equal, nothing changes.
            self.asm.mov(Size::X, rax, T1);
            self.asm.mov(Size::X, rdx, T2);
            return Ok(());
        }
        // EDX:EAX in T2, ECX:EBX in T4.
        self.asm.mov(Size::W, T2, rax);
        self.asm.field(Field::Bfi, Size::X, T2, rdx, 32, 32)?;
        self.asm.mov(Size::W, T4, rbx);
        self.asm.field(Field::Bfi, Size::X, T4, rcx, 32, 32)?;
        if insn.lock {
            self.linear(&at, self.adsize, None)?;
            let address = self.atomic_address(8)?;
            self.asm.mov(Size::X, T1, T2);
            if fence {
                self.full_barrier();
            }
            self.atomic_may_fault(8);
            self.asm.cas(Width::X, crate::arm64::asm::Order::Al, T1, T4, address);
            self.full_barrier();
            self.asm.logic(Logic::Eor, Size::X, T3, T1, T2, Shift::Lsl, 0)?;
        } else {
            let modifies = core::mem::replace(&mut self.modifies, true);
            let loaded = self.load(T1, &at, 8);
            self.modifies = modifies;
            loaded?;
            self.asm.logic(Logic::Eor, Size::X, T3, T1, T2, Shift::Lsl, 0)?;
            // Memory is written either way, what was there if they differ.
            self.free_nzcv(Flags::ALL)?;
            self.asm.subs_imm(Size::X, ZR, T3, 0)?;
            self.asm.select(Select::Csel, Size::X, T4, T4, T1, Cond::Eq);
            self.store(T4, &at, 8)?;
        }
        self.zero_flag_of(T3)?;
        self.asm.mov(Size::W, T4, T1);
        self.asm.select(Select::Csel, Size::X, rax, rax, T4, Cond::Eq);
        self.asm.shift_imm(ShiftImm::Lsr, Size::X, T4, T1, 32)?;
        self.asm.select(Select::Csel, Size::X, rdx, rdx, T4, Cond::Eq);
        Ok(())
    }

    /// ZF, in Z, says whether `value` is zero; the other flags are saved.
    fn zero_flag_of(&mut self, value: Reg) -> Result {
        self.free_nzcv(self.after - Flags::ZF)?;
        self.asm.subs_imm(Size::X, ZR, value, 0)?;
        self.set_place(Flags::ZF, Place::Nzcv);
        Ok(())
    }
}
