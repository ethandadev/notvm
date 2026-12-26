//! MOVS, CMPS, STOS, LODS, SCAS, INS and OUTS, with and without REP.

use super::{Done, Step};
use crate::flags::{self, DF, STATUS, ZF};
use crate::insn::Op;
use crate::state::{Access, Fault, Mode, DS, ES, RAX, RCX, RDI, RDX, RSI};

impl Step<'_> {
    pub(super) fn string(&mut self) -> Option<Done> {
        if !matches!(self.insn.op, Op::Movs | Op::Cmps | Op::Stos | Op::Lods | Op::Scas | Op::Ins | Op::Outs) {
            return None;
        }
        Some(self.repeat())
    }

    /// One iteration a `step`: with REP, RIP stays on the instruction until it is done, so that
    /// interrupts and faults find the progress in rCX, rSI and rDI.
    fn repeat(&mut self) -> Done {
        if matches!(self.insn.op, Op::Ins | Op::Outs) {
            self.may_use_ports()?;
        }
        let adsize = self.insn.adsize;
        if self.insn.rep.is_none() {
            return Ok(self.one()?);
        }
        if self.reg(RCX, adsize) == 0 {
            return Ok(());
        }
        self.one()?;
        let left = self.reg(RCX, adsize).wrapping_sub(1) & flags::mask(adsize);
        self.set_reg(RCX, adsize, left);
        // Only CMPS and SCAS stop on ZF: REPE with F3, REPNE with F2.
        let stopped =
            matches!(self.insn.op, Op::Cmps | Op::Scas) && (self.cpu.flags & ZF != 0) != (self.insn.rep == Some(0xf3));
        if left != 0 && !stopped {
            self.next = self.cpu.rip;
        }
        Ok(())
    }

    /// Move an index register on by the operand size, or back with DF set.
    fn advance(&mut self, n: usize) {
        let by = u64::from(self.insn.opsize);
        let v =
            if self.cpu.flags & DF == 0 { self.cpu.gpr[n].wrapping_add(by) } else { self.cpu.gpr[n].wrapping_sub(by) };
        self.set_reg(n, self.insn.adsize, v);
    }

    /// The source, at DS:rSI unless a prefix names another segment.
    fn source(&self) -> u64 {
        let seg = match self.insn.seg {
            Some(s) if self.mode != Mode::Long64 || s >= 4 => s,
            _ => DS as u8,
        };
        self.linear(seg, self.reg(RSI, self.insn.adsize))
    }

    /// The destination, always at ES:rDI.
    fn destination(&self) -> u64 {
        self.linear(ES as u8, self.reg(RDI, self.insn.adsize))
    }

    fn one(&mut self) -> Result<(), Fault> {
        let size = self.insn.opsize;
        match self.insn.op {
            Op::Movs => {
                let v = self.load(self.source(), size, Access::Read)?;
                self.store(self.destination(), size, v)?;
                self.advance(RSI);
                self.advance(RDI);
            }
            Op::Cmps => {
                let a = self.load(self.source(), size, Access::Read)?;
                let b = self.load(self.destination(), size, Access::Read)?;
                flags::put(&mut self.cpu.flags, STATUS, flags::sub(a, b, false, size).1);
                self.advance(RSI);
                self.advance(RDI);
            }
            Op::Stos => {
                self.store(self.destination(), size, self.reg(RAX, size))?;
                self.advance(RDI);
            }
            Op::Lods => {
                let v = self.load(self.source(), size, Access::Read)?;
                self.set_reg(RAX, size, v);
                self.advance(RSI);
            }
            Op::Scas => {
                let b = self.load(self.destination(), size, Access::Read)?;
                let (_, f) = flags::sub(self.reg(RAX, size), b, false, size);
                flags::put(&mut self.cpu.flags, STATUS, f);
                self.advance(RDI);
            }
            Op::Ins => {
                // Ask memory first: what a port gave cannot be given back.
                let at = self.destination();
                self.load(at, size, Access::ReadForWrite)?;
                let v = self.ports.input(self.reg(RDX, 2) as u16, size);
                self.store(at, size, v.into())?;
                self.advance(RDI);
            }
            _ => {
                let v = self.load(self.source(), size, Access::Read)?;
                self.ports.output(self.reg(RDX, 2) as u16, size, v as u32);
                self.advance(RSI);
            }
        }
        Ok(())
    }
}
