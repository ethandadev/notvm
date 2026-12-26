//! The system instructions: far transfers and INT, SYSCALL and SYSENTER, control, debug and
//! model-specific registers, descriptor tables and what asks about a selector.

use super::event::Source;
use super::far::Link;
use super::{Done, Step, Stop};
use crate::flags::{self, mask};
use crate::insn::{Op, Operand};
use crate::state::{Access, Fault};

impl Step<'_> {
    pub(super) fn system(&mut self) -> Option<Done> {
        use Op::*;
        let run: fn(&mut Self) -> Done = match self.insn.op {
            CallFar | JmpFar => Self::far,
            RetFar => Self::return_far,
            Iret => Self::return_from_interrupt,
            Int | Int3 | Int1 | Into => Self::software_interrupt,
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
}
