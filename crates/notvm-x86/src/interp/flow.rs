//! Jumps, calls, the stack and the instructions that leave.

use super::{code_mask, Done, Step, Stop};
use crate::flags::{self, ZF};
use crate::insn::{Op, Operand};
use crate::mmu::check_segment;
use crate::state::{Access, Fault, Mode, CS, RBP, RCX, RSP, SS};

/// The flags POPF can change at privilege level 0.
const WRITABLE: u64 =
    flags::STATUS | flags::TF | flags::IF | flags::DF | flags::IOPL | flags::NT | flags::AC | flags::ID;

impl Step<'_> {
    pub(super) fn flow(&mut self) -> Option<Done> {
        use Op::*;
        Some(match self.insn.op {
            Jmp => self.target().map(|to| self.next = to),
            Jcc => {
                let taken = flags::condition(self.insn.cc, self.cpu.flags);
                self.branch_if(taken)
            }
            Jcxz => {
                let zero = self.reg(RCX, self.insn.adsize) == 0;
                self.branch_if(zero)
            }
            Loop | Loope | Loopne => self.count_down(),
            Call => self.call(),
            Ret => self.ret(),
            Push => self.push_operand(),
            Pop => self.pop_operand(),
            Pushf => {
                // VM and RF read as zero.
                let v = self.cpu.flags & !(flags::VM | flags::RF);
                self.push(v, self.insn.opsize).map_err(Stop::from)
            }
            Popf => self.pop_flags(),
            Pusha => self.push_all(),
            Popa => self.pop_all(),
            Enter => self.enter(),
            Leave => self.leave(),
            Hlt => self.halt(),
            Syscall if self.mode == Mode::Long64 => Err(Stop::Syscall),
            Int => match self.insn.operands[0] {
                Operand::Imm(n) => Err(Stop::Interrupt(n as u8)),
                _ => Err(Fault::Ud.into()),
            },
            Int3 => self.trap(Fault::Bp),
            Int1 => self.trap(Fault::Db),
            Into if self.flag(flags::OF) => self.trap(Fault::Of),
            Into => Ok(()),
            In => self.port_in(),
            Out => self.port_out(),
            _ => return None,
        })
    }

    /// A trap is taken with the instruction done, so what gets saved is where the next one begins.
    fn trap(&mut self, f: Fault) -> Done {
        self.cpu.rip = self.next;
        Err(f.into())
    }

    /// A near transfer to where the code segment does not reach faults as it is made.
    fn check_target(&self, to: u64) -> Result<(), Fault> {
        check_segment(self.cpu, self.mode, CS as u8, to, 1)
    }

    /// Where a near jump or call goes.
    fn target(&mut self) -> Result<u64, Stop> {
        let mask = match self.insn.opsize {
            2 => 0xffff,
            _ => code_mask(self.mode),
        };
        let to = match self.insn.operands[0] {
            Operand::Rel(by) => self.next.wrapping_add(by as u64) & mask,
            _ => self.get(0)? & mask,
        };
        self.check_target(to)?;
        Ok(to)
    }

    fn branch_if(&mut self, taken: bool) -> Done {
        if taken {
            self.next = self.target()?;
        }
        Ok(())
    }

    /// LOOP: rCX, by the address size, goes down by one, with no flag changed.
    fn count_down(&mut self) -> Done {
        let size = self.insn.adsize;
        let left = self.reg(RCX, size).wrapping_sub(1) & flags::mask(size);
        self.set_reg(RCX, size, left);
        let taken = left != 0
            && match self.insn.op {
                Op::Loope => self.flag(ZF),
                Op::Loopne => !self.flag(ZF),
                _ => true,
            };
        self.branch_if(taken)
    }

    fn call(&mut self) -> Done {
        let to = self.target()?;
        self.push(self.next, self.insn.opsize)?;
        self.next = to;
        Ok(())
    }

    fn ret(&mut self) -> Done {
        let to = self.pop(self.insn.opsize)?;
        self.check_target(to)?;
        self.next = to;
        if let Operand::Imm(n) = self.insn.operands[0] {
            let width = self.stack_width();
            let sp = self.reg(RSP, width).wrapping_add(n & 0xffff);
            self.set_reg(RSP, width, sp);
        }
        Ok(())
    }

    fn push_operand(&mut self) -> Done {
        // PUSH SP stores the value from before.
        let v = self.get(0)?;
        self.push(v, self.insn.opsize)?;
        Ok(())
    }

    fn pop_operand(&mut self) -> Done {
        if let Operand::Seg(n) = self.insn.operands[0] {
            if self.mode != Mode::Real16 {
                return Err(Stop::Unsupported(Op::Pop));
            }
            let selector = self.pop(self.insn.opsize)? as u16;
            let seg = &mut self.cpu.seg[usize::from(n)];
            seg.selector = selector;
            seg.base = u64::from(selector) << 4;
            return Ok(());
        }
        // A destination addressed through RSP sees it already moved.
        let v = self.pop(self.insn.opsize)?;
        self.set(0, v)
    }

    fn pop_flags(&mut self) -> Done {
        let size = self.insn.opsize;
        let v = self.pop(size)?;
        let privilege = match self.mode {
            Mode::Real16 => 0,
            _ => u64::from(self.cpu.seg[CS].selector & 3),
        };
        let mut which = WRITABLE & flags::mask(size);
        if privilege > 0 {
            which &= !flags::IOPL;
        }
        if privilege > (self.cpu.flags & flags::IOPL) >> 12 {
            which &= !flags::IF;
        }
        flags::put(&mut self.cpu.flags, which, v);
        self.cpu.flags &= !flags::RF;
        Ok(())
    }

    fn push_all(&mut self) -> Done {
        let size = self.insn.opsize;
        let sp = self.reg(RSP, size);
        for n in 0..8 {
            let v = if n == RSP { sp } else { self.reg(n, size) };
            self.push(v, size)?;
        }
        Ok(())
    }

    fn pop_all(&mut self) -> Done {
        let size = self.insn.opsize;
        for n in (0..8).rev() {
            let v = self.pop(size)?;
            // The saved stack pointer is dropped.
            if n != RSP {
                self.set_reg(n, size, v);
            }
        }
        Ok(())
    }

    fn enter(&mut self) -> Done {
        let size = self.insn.opsize;
        let (Operand::Imm(frame), Operand::Imm(level)) = (self.insn.operands[0], self.insn.operands[1]) else {
            return Err(Fault::Ud.into());
        };
        let (frame, level) = (frame & 0xffff, level % 32);
        let width = self.stack_width();
        self.push(self.reg(RBP, size), size)?;
        let new = self.reg(RSP, width);
        if level > 0 {
            for _ in 1..level {
                let bp = self.reg(RBP, width).wrapping_sub(size.into()) & flags::mask(width);
                self.set_reg(RBP, width, bp);
                let v = self.load(self.address(SS as u8, bp, size)?, size, Access::Read)?;
                self.push(v, size)?;
            }
            self.push(new, size)?;
        }
        self.set_reg(RBP, width, new);
        let sp = self.reg(RSP, width).wrapping_sub(frame);
        self.set_reg(RSP, width, sp);
        Ok(())
    }

    fn leave(&mut self) -> Done {
        let width = self.stack_width();
        let bp = self.reg(RBP, width);
        self.set_reg(RSP, width, bp);
        let v = self.pop(self.insn.opsize)?;
        self.set_reg(RBP, self.insn.opsize, v);
        Ok(())
    }

    fn halt(&mut self) -> Done {
        if self.mode != Mode::Real16 && self.cpu.seg[CS].selector & 3 != 0 {
            return Err(Fault::Gp(0).into());
        }
        Err(Stop::Halt)
    }

    /// Whether IN and OUT are allowed. The TSS's bitmap, which can allow them above IOPL, is not
    /// modelled yet.
    pub(super) fn may_use_ports(&self) -> Result<(), Fault> {
        let privilege = u64::from(self.cpu.seg[CS].selector & 3);
        if self.mode == Mode::Real16 || privilege <= (self.cpu.flags & flags::IOPL) >> 12 {
            Ok(())
        } else {
            Err(Fault::Gp(0))
        }
    }

    fn port_in(&mut self) -> Done {
        self.may_use_ports()?;
        let port = self.get(1)? as u16;
        let v = self.ports.input(port, self.insn.opsize);
        self.set(0, v.into())
    }

    fn port_out(&mut self) -> Done {
        self.may_use_ports()?;
        // The immediate port is a byte; the operand size cuts only the value.
        let port = match self.insn.operands[0] {
            Operand::Imm(n) => n as u16,
            _ => self.get(0)? as u16,
        };
        let v = self.get(1)? as u32;
        self.ports.output(port, self.insn.opsize, v);
        Ok(())
    }
}
