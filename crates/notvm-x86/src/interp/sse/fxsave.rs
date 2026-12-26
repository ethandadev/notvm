//! FXSAVE, FXRSTOR and LDMXCSR: the state as it lies in memory.

use super::Step;
use crate::f80::F80;
use crate::insn::Operand;
use crate::interp::{Done, Stop};
use crate::state::{Access, Fault, Mode};

/// The bits of MXCSR that exist.
const MXCSR_MASK: u32 = 0xffff;

impl Step<'_> {
    pub(super) fn load_mxcsr(&mut self) -> Done {
        let value = self.get(0)? as u32;
        if value & !MXCSR_MASK != 0 {
            return Err(Fault::Gp(0).into());
        }
        self.cpu.mxcsr = value;
        Ok(())
    }

    /// The 512 bytes' address, and how many of them are used: the XMM registers start at 160.
    fn area(&self) -> Result<(u64, u32), Stop> {
        let Operand::Mem { at, .. } = self.insn.operands[0] else {
            return Err(Fault::Ud.into());
        };
        let registers = if self.mode == Mode::Long64 { 16 } else { 8 };
        // Both ends of what is used are asked of the segment.
        let offset = self.offset(&at);
        let linear = self.address(at.seg, offset, 16)?;
        self.address(at.seg, offset.wrapping_add(16 * u64::from(10 + registers) - 16), 16)?;
        let at = linear;
        if !at.is_multiple_of(16) {
            return Err(Fault::Gp(0).into());
        }
        Ok((at, registers))
    }

    pub(super) fn fxsave(&mut self) -> Done {
        let (at, registers) = self.area()?;
        let x87 = &self.cpu.x87;
        let mut image = [0u128; 26];
        // With REX.W the pointers are 64 bits; without it, 32 and a selector.
        let pointer = |at: u64, selector: u16| match self.insn.opsize {
            8 => u128::from(at),
            _ => u128::from(at as u32) | u128::from(selector) << 32,
        };
        // The abridged tag word has a bit for each register that holds something.
        image[0] = u128::from(x87.control)
            | u128::from(x87.status_word()) << 16
            | u128::from(!x87.empty) << 32
            | u128::from(x87.opcode) << 48
            | pointer(x87.instruction, x87.instruction_selector) << 64;
        image[1] =
            pointer(x87.data, x87.data_selector) | u128::from(self.cpu.mxcsr) << 64 | u128::from(MXCSR_MASK) << 96;
        for i in 0..8 {
            let v = x87.registers[x87.physical(i)];
            image[2 + usize::from(i)] = u128::from(v.significand) | u128::from(v.sign_exponent) << 64;
        }
        image[10..10 + registers as usize].copy_from_slice(&self.cpu.xmm[..registers as usize]);
        // The rest of the area is not written. Ask for all that is, lowest first, before writing
        // any of it, so that a fault names the first byte that cannot be written.
        let used = 10 + u64::from(registers);
        for i in 0..2 * used {
            self.load(self.past(at, 8 * i), 8, Access::ReadForWrite)?;
        }
        for (i, part) in (0..used).zip(image) {
            self.store_vector(self.past(at, 16 * i), 16, part)?;
        }
        Ok(())
    }

    pub(super) fn fxrstor(&mut self) -> Done {
        let (at, registers) = self.area()?;
        let mut image = [0u128; 26];
        for (i, part) in (0..10 + u64::from(registers)).zip(&mut image) {
            *part = self.load_vector(self.past(at, 16 * i), 16)?;
        }
        let mxcsr = (image[1] >> 64) as u32;
        if mxcsr & !MXCSR_MASK != 0 {
            return Err(Fault::Gp(0).into());
        }
        let pointer = |v: u64| match self.insn.opsize {
            8 => (v, 0),
            _ => (u64::from(v as u32), (v >> 32) as u16),
        };
        let (instruction, data) = (pointer((image[0] >> 64) as u64), pointer(image[1] as u64));
        let x87 = &mut self.cpu.x87;
        x87.set_control_word(image[0] as u16);
        x87.set_status_word((image[0] >> 16) as u16);
        x87.empty = !((image[0] >> 32) as u8);
        x87.opcode = (image[0] >> 48) as u16 & 0x7ff;
        (x87.instruction, x87.instruction_selector) = instruction;
        (x87.data, x87.data_selector) = data;
        for i in 0..8 {
            let v = image[2 + usize::from(i)];
            let n = x87.physical(i);
            x87.registers[n] = F80::new((v >> 64) as u16, v as u64);
        }
        self.cpu.mxcsr = mxcsr;
        self.cpu.xmm[..registers as usize].copy_from_slice(&image[10..10 + registers as usize]);
        Ok(())
    }
}
