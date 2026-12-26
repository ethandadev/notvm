//! SIMD: MMX, SSE to SSE4.2 and what came with them, from the manuals of Intel and AMD.
//!
//! The registers are 128-bit numbers with element 0 lowest, and MMX's are the low half of an x87
//! register. An instruction changes nothing until it can no longer fault.

mod crypto;
mod float;
mod fp;
mod fxsave;
mod int;
mod moves;
mod text;

use super::{Done, Step};
use crate::decode::sse::{Vector, V};
use crate::f80::F80;
use crate::insn::{MemRef, Op, Operand};
use crate::state::{Access, Fault, Mode};

/// CR4's bits by which an operating system says it saves the XMM registers and takes #XM.
const OSFXSR: u64 = 1 << 9;
pub(super) const OSXMMEXCPT: u64 = 1 << 10;

impl Step<'_> {
    pub(super) fn vector(&mut self) -> Option<Done> {
        if self.insn.op != Op::Simd {
            return None;
        }
        // What has no name here is nothing an SSE4.2 processor has.
        Some(match self.insn.vector {
            Some(v) => self.simd(v),
            None => Err(Fault::Ud.into()),
        })
    }

    fn simd(&mut self, v: Vector) -> Done {
        self.available(v)?;
        match v.op {
            V::Fxsave => self.fxsave(),
            V::Fxrstor => self.fxrstor(),
            V::Ldmxcsr => self.load_mxcsr(),
            V::Stmxcsr => self.put(self.insn.operands[0], self.cpu.mxcsr.into()),
            V::Lfence | V::Mfence | V::Sfence | V::Prefetchnta | V::Prefetcht0 | V::Prefetcht1 | V::Prefetcht2 => {
                Ok(())
            }
            // It faults as a read of the line would.
            V::Clflush => self.read_vector(0).map(drop),
            V::Emms => {
                self.top_to_zero();
                self.cpu.x87.empty = 0xff;
                Ok(())
            }
            _ => {
                if !(self.moves(v)? || self.floating(v)? || self.integers(v)? || self.strings_and_ciphers(v)?) {
                    return Err(Fault::Ud.into());
                }
                self.enter_mmx(v);
                Ok(())
            }
        }
    }

    fn uses_mmx(&self) -> bool {
        self.insn.operands.iter().any(|o| matches!(o, Operand::Mmx(_)))
    }

    /// The faults that CR0, CR4 and a waiting x87 exception give before the instruction starts.
    fn available(&self, v: Vector) -> Result<(), Fault> {
        const EM: u64 = 1 << 2;
        const TS: u64 = 1 << 3;
        let xmm = self.insn.operands.iter().any(|o| matches!(o, Operand::Xmm(_)));
        let needs_unit = xmm || self.uses_mmx() || matches!(v.op, V::Emms | V::Ldmxcsr | V::Stmxcsr);
        if matches!(v.op, V::Fxsave | V::Fxrstor) {
            if self.cpu.cr0 & (EM | TS) != 0 {
                return Err(Fault::Nm);
            }
        } else if needs_unit {
            let sse = xmm || matches!(v.op, V::Ldmxcsr | V::Stmxcsr);
            if self.cpu.cr0 & EM != 0 || sse && self.cpu.cr4 & OSFXSR == 0 {
                return Err(Fault::Ud);
            }
            if self.cpu.cr0 & TS != 0 {
                return Err(Fault::Nm);
            }
        }
        // CVTPI2PS from memory makes the change to MMX too, so it looks as well.
        // As before an x87 instruction: with CR0.NE clear it is the pin FERR# that tells.
        const NE: u64 = 1 << 5;
        let pending = self.cpu.x87.pending() && self.cpu.cr0 & NE != 0;
        if (self.uses_mmx() || matches!(v.op, V::Emms | V::Cvtpi2ps)) && pending {
            return Err(Fault::Mf);
        }
        Ok(())
    }

    fn top_to_zero(&mut self) {
        let x87 = &mut self.cpu.x87;
        x87.set_status_word(x87.status_word() & !(7 << 11));
    }

    /// An instruction that touches the MMX registers puts TOP at zero and marks all eight used.
    fn enter_mmx(&mut self, v: Vector) {
        // CVTPI2PS does so even from memory, CVTPI2PD only from a register.
        if self.uses_mmx() || v.op == V::Cvtpi2ps {
            self.top_to_zero();
            self.cpu.x87.empty = 0;
        }
    }

    /// The linear address of a memory operand of `size` bytes, if its segment allows them.
    fn operand_address(&self, at: &MemRef, size: u8) -> Result<u64, Fault> {
        self.address(at.seg, self.offset(at), size)
    }

    /// `by` bytes past a linear address.
    fn past(&self, at: u64, by: u64) -> u64 {
        match self.mode {
            Mode::Long64 => at.wrapping_add(by),
            _ => at.wrapping_add(by) & u64::from(u32::MAX),
        }
    }

    /// Sixteen-byte operands of the older instructions have to be aligned.
    fn check_alignment(&self, at: u64, size: u8) -> Result<(), Fault> {
        use V::*;
        let free = self
            .insn
            .vector
            .is_some_and(|v| matches!(v.op, Movu | Movdqu | Lddqu | Pcmpestrm | Pcmpestri | Pcmpistrm | Pcmpistri));
        if size == 16 && !free && !at.is_multiple_of(16) {
            return Err(Fault::Gp(0));
        }
        Ok(())
    }

    fn load_vector(&mut self, at: u64, size: u8) -> Result<u128, Fault> {
        if size <= 8 {
            return Ok(self.load(at, size, Access::Read)?.into());
        }
        let low = self.load(at, 8, Access::Read)?;
        let high = self.load(self.past(at, 8), 8, Access::Read)?;
        Ok(u128::from(low) | u128::from(high) << 64)
    }

    fn store_vector(&mut self, at: u64, size: u8, value: u128) -> Result<(), Fault> {
        if size <= 8 {
            return self.store(at, size, value as u64);
        }
        // Both halves are asked before either is written, the low one first: its fault is the one
        // the processor reports.
        let high = self.past(at, 8);
        self.load(at, 8, Access::ReadForWrite)?;
        self.load(high, 8, Access::ReadForWrite)?;
        self.store(at, 8, value as u64)?;
        self.store(high, 8, (value >> 64) as u64)
    }

    /// Operand `i`, whatever it is, in the low bits.
    fn read_vector(&mut self, i: usize) -> Result<u128, super::Stop> {
        Ok(match self.insn.operands[i] {
            Operand::Xmm(n) => self.cpu.xmm[usize::from(n)],
            Operand::Mmx(n) => u128::from(self.cpu.x87.registers[usize::from(n)].significand),
            Operand::Mem { at, size } => {
                let a = self.operand_address(&at, size)?;
                self.check_alignment(a, size)?;
                self.load_vector(a, size)?
            }
            _ => self.get(i)?.into(),
        })
    }

    /// Write operand `i`: an XMM register whole, anything else as much as it holds.
    fn write_vector(&mut self, i: usize, value: u128) -> Done {
        match self.insn.operands[i] {
            Operand::Xmm(n) => self.cpu.xmm[usize::from(n)] = value,
            // The exponent of the x87 register becomes all ones.
            Operand::Mmx(n) => self.cpu.x87.registers[usize::from(n)] = F80::new(0xffff, value as u64),
            Operand::Mem { at, size } => {
                let a = self.operand_address(&at, size)?;
                self.check_alignment(a, size)?;
                self.store_vector(a, size, value)?;
            }
            operand => self.put(operand, value as u64)?,
        }
        Ok(())
    }

    /// The bytes of the register an instruction works on: 8 for MMX, 16 for XMM.
    fn width(&self) -> u32 {
        if self.uses_mmx() {
            8
        } else {
            16
        }
    }

    /// The byte after the address, or the count of a shift by an immediate.
    fn immediate(&self) -> u8 {
        match self.insn.operands {
            [_, _, Operand::Imm(v)] | [_, Operand::Imm(v), _] => v as u8,
            _ => 0,
        }
    }
}

/// Element `i` of `bits` bits.
fn element(v: u128, i: u32, bits: u32) -> u64 {
    (v >> (i * bits)) as u64 & (u64::MAX >> (64 - bits))
}

fn signed(v: u128, i: u32, bits: u32) -> i64 {
    (element(v, i, bits) << (64 - bits)) as i64 >> (64 - bits)
}

/// A register of `count` elements of `bits` bits, each from `f`.
fn build(count: u32, bits: u32, mut f: impl FnMut(u32) -> u64) -> u128 {
    (0..count).fold(0, |v, i| v | u128::from(f(i) & (u64::MAX >> (64 - bits))) << (i * bits))
}

/// `v` with element `i` replaced.
fn replace(v: u128, i: u32, bits: u32, with: u64) -> u128 {
    let mask = u128::from(u64::MAX >> (64 - bits));
    v & !(mask << (i * bits)) | (u128::from(with) & mask) << (i * bits)
}
