//! Far jumps, calls and returns, call gates and IRET.

use super::segment::{null, Core, Descriptor, Stack};
use super::{Stop, WRITABLE};
use crate::flags::{self, mask};
use crate::insn::Op;
use crate::state::{Fault, Mode, CS, RSP, SS};

/// What a far transfer pushes to get back.
#[derive(Clone, Copy)]
pub(super) struct Link {
    /// The offset of the next instruction.
    pub ip: u64,
    pub size: u8,
}

impl Core<'_> {
    /// JMP ptr16:off or m16:off, and CALL when `back` says what to push.
    pub fn far_transfer(&mut self, selector: u16, offset: u64, back: Option<Link>) -> Result<(), Stop> {
        if self.real() {
            if let Some(link) = back {
                let mut stack = self.stack();
                stack.push(self, link.size, self.cpu.seg[CS].selector.into())?;
                stack.push(self, link.size, link.ip)?;
                stack.commit(self.cpu);
            }
            self.load_real_code(selector);
            return self.enter_at(offset);
        }
        if selector & 0xfffc == 0 {
            return Err(Fault::Gp(0).into());
        }
        let d = self.descriptor(selector, Fault::Gp)?;
        let cpl = self.cpu.cpl();
        if !d.code_or_data() {
            return match d.system_kind() {
                4 | 12 => self.call_gate(d, back),
                // A TSS or a task gate switches tasks, which long mode cannot.
                1 | 5 | 9 if !self.long_mode_active() => {
                    Err(Stop::Unsupported(if back.is_some() { Op::CallFar } else { Op::JmpFar }))
                }
                _ => Err(self.gp(selector)),
            };
        }
        let rpl = (selector & 3) as u8;
        let allowed = if d.conforming() { d.dpl() <= cpl } else { rpl <= cpl && d.dpl() == cpl };
        if !d.code() || !allowed || (self.long_mode_active() && d.long() && d.big()) {
            return Err(self.gp(selector));
        }
        if !d.present() {
            return Err(Fault::Np(self.code_of(selector)).into());
        }
        if let Some(link) = back {
            let mut stack = self.stack();
            stack.push(self, link.size, self.cpu.seg[CS].selector.into())?;
            stack.push(self, link.size, link.ip)?;
            stack.commit(self.cpu);
        }
        self.load_code(d, cpl)?;
        self.enter_at(offset)
    }

    fn call_gate(&mut self, gate: Descriptor, back: Option<Link>) -> Result<(), Stop> {
        let cpl = self.cpu.cpl();
        let rpl = (gate.selector & 3) as u8;
        let long = self.long_mode_active();
        // Long mode has only the 64-bit gate, which took the 32-bit one's type.
        if gate.dpl() < cpl.max(rpl) || (long && gate.system_kind() != 12) {
            return Err(self.gp(gate.selector));
        }
        if !gate.present() {
            return Err(Fault::Np(self.code_of(gate.selector)).into());
        }
        let (size, mut offset) = if long {
            (8, gate.low & 0xffff | (gate.low >> 48) << 16 | (self.upper(&gate)? & mask(4)) << 32)
        } else if gate.system_kind() == 12 {
            (4, gate.low & 0xffff | (gate.low >> 48) << 16)
        } else {
            (2, gate.low & 0xffff)
        };
        let selector = (gate.low >> 16) as u16;
        if selector & 0xfffc == 0 {
            return Err(Fault::Gp(self.ext).into());
        }
        let d = self.descriptor(selector, Fault::Gp)?;
        if !d.code() || d.dpl() > cpl || (long && (!d.long() || d.big())) {
            return Err(self.gp(selector));
        }
        // Only a call may go inward.
        if back.is_none() && !d.conforming() && d.dpl() != cpl {
            return Err(self.gp(selector));
        }
        if !d.present() {
            return Err(Fault::Np(self.code_of(selector)).into());
        }
        offset &= mask(size);
        let level = if d.conforming() { cpl } else { d.dpl() };
        if let Some(Link { ip, .. }) = back {
            let old_cs = u64::from(self.cpu.seg[CS].selector);
            if level < cpl {
                let old_ss = u64::from(self.cpu.seg[SS].selector);
                let mut old = self.stack();
                let old_sp = old.sp;
                if long {
                    let sp = self.tss(4 + 8 * u64::from(level), 8)?;
                    self.load_code(d, level)?;
                    self.cpu.seg[SS] = null(level.into());
                    let mut stack = Stack::flat(sp);
                    for v in [old_ss, old_sp, old_cs, ip] {
                        stack.push(self, 8, v)?;
                    }
                    stack.commit(self.cpu);
                } else {
                    let (new_ss, ss, sp) = self.inner_stack(level)?;
                    let mut parameters = [0; 31];
                    let count = (gate.low >> 32) as usize & 31;
                    for p in &mut parameters[..count] {
                        *p = old.pop(self, size)?;
                    }
                    self.load_code(d, level)?;
                    self.cpu.seg[SS] = ss;
                    let mut stack = Stack::inner(new_ss, &ss, sp);
                    stack.push(self, size, old_ss)?;
                    stack.push(self, size, old_sp)?;
                    for &p in parameters[..count].iter().rev() {
                        stack.push(self, size, p)?;
                    }
                    stack.push(self, size, old_cs)?;
                    stack.push(self, size, ip)?;
                    stack.commit(self.cpu);
                }
                return self.enter_at(offset);
            }
            // A 64-bit gate pushes on the 64-bit stack even from compatibility mode, in 64-bit code
            // already, so that memory takes all of RSP.
            let mut stack = if long { Stack::flat(self.cpu.gpr[RSP]) } else { self.stack() };
            self.load_code(d, level)?;
            stack.push(self, size, old_cs)?;
            stack.push(self, size, ip)?;
            stack.commit(self.cpu);
        } else {
            self.load_code(d, level)?;
        }
        self.enter_at(offset)
    }

    /// RETF, with the bytes of parameters it releases from each stack.
    pub fn far_return(&mut self, size: u8, release: u64) -> Result<(), Stop> {
        let mut stack = self.stack();
        let ip = stack.pop(self, size)?;
        let selector = stack.pop(self, size)? as u16;
        if self.real() {
            stack.sp = stack.sp.wrapping_add(release);
            stack.commit(self.cpu);
            self.load_real_code(selector);
            return self.enter_at(ip);
        }
        self.go_back(stack, size, ip, selector, release, false)
    }

    /// The part RETF and IRET share once CS:IP has been popped: check the code segment returned to,
    /// and change stacks if it is an outer one. `always` pops SS:SP even without that.
    fn go_back(
        &mut self,
        mut stack: Stack,
        size: u8,
        ip: u64,
        selector: u16,
        release: u64,
        always: bool,
    ) -> Result<(), Stop> {
        let cpl = self.cpu.cpl();
        let rpl = (selector & 3) as u8;
        if selector & 0xfffc == 0 {
            return Err(Fault::Gp(0).into());
        }
        let d = self.descriptor(selector, Fault::Gp)?;
        let fits = if d.conforming() { d.dpl() <= rpl } else { d.dpl() == rpl };
        if !d.code() || rpl < cpl || !fits || (self.long_mode_active() && d.long() && d.big()) {
            return Err(self.gp(selector));
        }
        if !d.present() {
            return Err(Fault::Np(self.code_of(selector)).into());
        }
        stack.sp = stack.sp.wrapping_add(release);
        if rpl == cpl && !always {
            self.load_code(d, rpl)?;
            stack.commit(self.cpu);
            return self.enter_at(ip);
        }
        let sp = stack.pop(self, size)?;
        let ss = stack.pop(self, size)? as u16;
        let to_long = self.long_mode_active() && d.long();
        let segment = self.stack_segment(ss, rpl, to_long, Fault::Gp)?;
        self.load_code(d, rpl)?;
        self.cpu.seg[SS] = segment;
        let mut new = if to_long { Stack::flat(sp) } else { Stack::new(&segment, sp) };
        // A 16-bit return gives 16 bits of the pointer and no more.
        if to_long && size < 8 {
            new.sp &= mask(size);
        }
        new.sp = new.sp.wrapping_add(release);
        new.commit(self.cpu);
        if rpl > cpl {
            self.drop_privileged_segments();
        }
        self.enter_at(ip)
    }

    /// IRET. Task returns and virtual 8086 mode are not modelled.
    pub fn interrupt_return(&mut self, size: u8) -> Result<(), Stop> {
        let long = self.long_mode_active();
        if !self.real() && self.cpu.flags & flags::NT != 0 {
            return Err(if long { Fault::Gp(0).into() } else { Stop::Unsupported(Op::Iret) });
        }
        let mut stack = self.stack();
        let ip = stack.pop(self, size)?;
        let selector = stack.pop(self, size)? as u16;
        let image = stack.pop(self, size)?;
        let cpl = self.cpu.cpl();
        let mut which = WRITABLE & mask(size);
        if cpl > 0 {
            which &= !flags::IOPL;
        }
        if u64::from(cpl) > (self.cpu.flags & flags::IOPL) >> 12 {
            which &= !flags::IF;
        }
        which |= flags::RF & mask(size);
        if self.real() {
            stack.commit(self.cpu);
            self.load_real_code(selector);
            self.enter_at(ip)?;
        } else {
            if !long && cpl == 0 && image & mask(size) & flags::VM != 0 {
                return Err(Stop::Unsupported(Op::Iret));
            }
            let always = self.cpu.mode() == Mode::Long64;
            self.go_back(stack, size, ip, selector, 0, always)?;
        }
        flags::put(&mut self.cpu.flags, which, image);
        Ok(())
    }
}
