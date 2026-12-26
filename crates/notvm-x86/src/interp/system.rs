//! The system instructions: far transfers and INT, SYSCALL and SYSENTER, control, debug and
//! model-specific registers, descriptor tables and what asks about a selector.

use super::event::Source;
use super::far::Link;
use super::{Done, Step, Stop};
use crate::cpuid::cpuid;
use crate::flags::{self, mask};
use crate::insn::{Op, Operand};
use crate::state::{Access, Fault, Mode, Segment, CS, RAX, RCX, RDX, RSP, SS};
use crate::sys::{attr, canonical};

const SCE: u64 = 1;
const LMA: u64 = 1 << 10;

/// A flat segment as SYSCALL and SYSENTER make them up, without reading a descriptor.
fn flat(selector: u16, code: bool, long: bool) -> Segment {
    let privilege = u32::from(selector & 3) << attr::DPL_SHIFT;
    let kind = if code { 11 } else { 3 };
    let size = if long { attr::L } else { attr::DB };
    let rights = kind | attr::S | attr::P | attr::G | size | privilege;
    Segment { selector, base: 0, limit: u32::MAX, big: !long, long, expand_down: false, attr: rights }
}

impl Step<'_> {
    pub(super) fn system(&mut self) -> Option<Done> {
        use Op::*;
        let run: fn(&mut Self) -> Done = match self.insn.op {
            CallFar | JmpFar => Self::far,
            RetFar => Self::return_far,
            Iret => Self::return_from_interrupt,
            Int | Int3 | Int1 | Into => Self::software_interrupt,
            Syscall => Self::syscall,
            Sysret => Self::sysret,
            Sysenter => Self::sysenter,
            Sysexit => Self::sysexit,
            Cpuid => Self::identify,
            _ => return None,
        };
        // A far transfer changes more than `step` gives back after a fault.
        let keep = self.cpu.clone();
        let done = run(self);
        if done.is_err() {
            *self.cpu = keep;
        }
        Some(done)
    }

    /// #GP unless at privilege level 0.
    fn privileged(&mut self) -> Done {
        if self.cpu.cpl() != 0 {
            return Err(Fault::Gp(0).into());
        }
        Ok(())
    }

    /// The offset and selector at a memory operand: the offset first, at the operand size.
    fn far_pointer(&mut self, operand: Operand) -> Result<(u16, u64), Stop> {
        match operand {
            Operand::Far { selector, offset } => Ok((selector, offset.into())),
            Operand::Mem { at, .. } => {
                let size = self.insn.opsize;
                let start = self.offset(&at);
                let second = start.wrapping_add(size.into()) & mask(self.insn.adsize);
                let offset = self.load(self.linear(at.seg, start), size, Access::Read)?;
                let selector = self.load(self.linear(at.seg, second), 2, Access::Read)? as u16;
                Ok((selector, offset))
            }
            _ => Err(Fault::Ud.into()),
        }
    }

    fn far(&mut self) -> Done {
        let (selector, offset) = self.far_pointer(self.insn.operands[0])?;
        let back = (self.insn.op == Op::CallFar).then_some(Link { ip: self.next, size: self.insn.opsize });
        self.core().far_transfer(selector, offset, back)?;
        self.next = self.cpu.rip;
        Ok(())
    }

    fn return_far(&mut self) -> Done {
        let release = match self.insn.operands[0] {
            Operand::Imm(n) => n,
            _ => 0,
        };
        let size = self.insn.opsize;
        self.core().far_return(size, release)?;
        self.next = self.cpu.rip;
        Ok(())
    }

    fn return_from_interrupt(&mut self) -> Done {
        let size = self.insn.opsize;
        self.core().interrupt_return(size)?;
        self.next = self.cpu.rip;
        Ok(())
    }

    /// INT n, INT3, INTO and INT1 go through the IDT as part of the instruction: a fault on the way
    /// is the instruction's.
    fn software_interrupt(&mut self) -> Done {
        let (number, source) = match self.insn.op {
            Op::Int => match self.insn.operands[0] {
                Operand::Imm(n) => (n as u8, Source::Software),
                _ => return Err(Fault::Ud.into()),
            },
            Op::Int3 => (3, Source::Software),
            Op::Int1 => (1, Source::Int1),
            _ if self.flag(flags::OF) => (4, Source::Software),
            _ => return Ok(()),
        };
        self.cpu.rip = self.next;
        let mut core = self.core();
        core.ext = u32::from(source == Source::Int1);
        core.take(number, None, source)?;
        self.next = self.cpu.rip;
        Ok(())
    }

    /// SYSCALL, which Intel's processors have in 64-bit code only.
    fn syscall(&mut self) -> Done {
        if self.mode != Mode::Long64 || self.cpu.efer & SCE == 0 {
            return Err(Fault::Ud.into());
        }
        let selector = (self.cpu.sys.star >> 32) as u16 & !3;
        self.cpu.gpr[RCX] = self.next;
        self.cpu.gpr[11] = self.cpu.flags & !flags::RF;
        self.cpu.flags &= !(self.cpu.sys.fmask | flags::RF);
        self.cpu.flags |= 2;
        self.cpu.seg[CS] = flat(selector, true, true);
        self.cpu.seg[SS] = flat(selector.wrapping_add(8), false, false);
        self.next = self.cpu.sys.lstar;
        Ok(())
    }

    fn sysret(&mut self) -> Done {
        if self.mode != Mode::Long64 || self.cpu.efer & SCE == 0 {
            return Err(Fault::Ud.into());
        }
        self.privileged()?;
        let long = self.insn.opsize == 8;
        let to = if long { self.cpu.gpr[RCX] } else { self.cpu.gpr[RCX] & mask(4) };
        // Intel's processors fault here, still at level 0.
        if !canonical(to) {
            return Err(Fault::Gp(0).into());
        }
        let base = (self.cpu.sys.star >> 48) as u16;
        let code = if long { base.wrapping_add(16) } else { base };
        // RF and VM do not come back, and the reserved bits stay as they are.
        self.cpu.flags = self.cpu.gpr[11] & 0x3c_7fd7 | 2;
        self.cpu.seg[CS] = flat(code | 3, true, long);
        self.cpu.seg[SS] = flat(base.wrapping_add(8) | 3, false, false);
        self.next = to;
        Ok(())
    }

    fn sysenter(&mut self) -> Done {
        let selector = self.cpu.sys.sysenter_cs as u16;
        if self.mode == Mode::Real16 || selector & 0xfffc == 0 {
            return Err(Fault::Gp(0).into());
        }
        let long = self.cpu.efer & LMA != 0;
        let width = if long { u64::MAX } else { mask(4) };
        self.cpu.flags &= !(flags::VM | flags::IF | flags::RF);
        self.cpu.seg[CS] = flat(selector & !3, true, long);
        self.cpu.seg[SS] = flat((selector & !3).wrapping_add(8), false, false);
        self.cpu.gpr[RSP] = self.cpu.sys.sysenter_esp & width;
        self.next = self.cpu.sys.sysenter_eip & width;
        Ok(())
    }

    fn sysexit(&mut self) -> Done {
        let selector = self.cpu.sys.sysenter_cs as u16;
        if self.mode == Mode::Real16 || self.cpu.cpl() != 0 || selector & 0xfffc == 0 {
            return Err(Fault::Gp(0).into());
        }
        let long = self.insn.opsize == 8;
        let width = if long { u64::MAX } else { mask(4) };
        let (to, sp) = (self.cpu.gpr[RDX] & width, self.cpu.gpr[RCX] & width);
        if long && !(canonical(to) && canonical(sp)) {
            return Err(Fault::Gp(0).into());
        }
        let base = (selector & !3).wrapping_add(if long { 32 } else { 16 });
        self.cpu.seg[CS] = flat(base | 3, true, long);
        self.cpu.seg[SS] = flat(base.wrapping_add(8) | 3, false, false);
        self.cpu.gpr[RSP] = sp;
        self.next = to;
        Ok(())
    }

    fn identify(&mut self) -> Done {
        let [a, b, c, d] = cpuid(self.cpu, self.reg(RAX, 4) as u32, self.reg(RCX, 4) as u32);
        for (n, v) in [(RAX, a), (3, b), (RCX, c), (RDX, d)] {
            self.set_reg(n, 4, v.into());
        }
        Ok(())
    }
}
