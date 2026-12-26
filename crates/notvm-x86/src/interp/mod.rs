//! One instruction at a time, written for clarity: this is what the translator will be compared with.

mod bcd;
mod event;
mod far;
mod flow;
mod int;
mod segment;
mod sse;
mod string;
mod system;
mod x87;

pub use x87::X87;

pub use event::{deliver, Event};
pub(crate) use flow::WRITABLE;

use crate::decode::decode;
use crate::flags;
use crate::insn::{Insn, MemRef, Op, Operand};
use crate::mmu::check_segment;
use crate::state::{Access, Cpu, Fault, Memory, Mode, Ports, CS, RSP, SS};

/// Why `step` did not finish an ordinary instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// The guest is to be given this exception, with `deliver`. The processor is as it was before
    /// the instruction, except that a repeated string instruction keeps its progress.
    Fault(Fault),
    /// HLT has run.
    Halt,
    /// A fault while delivering a double fault: the processor has shut down.
    Shutdown,
    /// An instruction this interpreter does not have yet. Nothing has changed, and it is not the
    /// guest's fault.
    Unsupported(Op),
}

impl From<Fault> for Stop {
    fn from(f: Fault) -> Stop {
        Stop::Fault(f)
    }
}

pub(crate) type Done = Result<(), Stop>;

/// The instruction in hand, and what it reaches.
pub(crate) struct Step<'a> {
    pub cpu: &'a mut Cpu,
    pub mem: &'a mut dyn Memory,
    pub ports: &'a mut dyn Ports,
    pub insn: Insn,
    pub mode: Mode,
    /// Where the next instruction begins; a branch changes it.
    pub next: u64,
}

/// Run the instruction at RIP.
pub fn step(cpu: &mut Cpu, mem: &mut dyn Memory, ports: &mut dyn Ports) -> Result<(), Stop> {
    let mode = cpu.mode();
    let insn = fetch(cpu, mem, mode)?;
    execute(cpu, mem, ports, insn, mode)
}

/// Run an instruction already decoded from the bytes at RIP in `mode`, the mode the processor is in.
/// The checks that fetching makes (paging, the limit of CS) are the caller's.
pub fn execute(cpu: &mut Cpu, mem: &mut dyn Memory, ports: &mut dyn Ports, insn: Insn, mode: Mode) -> Result<(), Stop> {
    let next = cpu.rip.wrapping_add(u64::from(insn.len)) & code_mask(mode);
    match insn.op {
        Op::Invalid | Op::Absent | Op::Ud1 | Op::Ud2 => return Err(Fault::Ud.into()),
        Op::TooLong => return Err(Fault::Gp(0).into()),
        _ => {}
    }
    // What a faulting instruction must give back.
    let before = (cpu.gpr, cpu.flags, cpu.sys.inhibit);
    cpu.sys.inhibit = false;
    let mut s = Step { cpu, mem, ports, insn, mode, next };
    match s.execute() {
        // A repeated string instruction runs one iteration a step, so its progress stays.
        Err(Stop::Fault(f)) => {
            (s.cpu.gpr, s.cpu.flags, s.cpu.sys.inhibit) = before;
            Err(Stop::Fault(f))
        }
        Err(Stop::Unsupported(op)) => {
            s.cpu.sys.inhibit = before.2;
            Err(Stop::Unsupported(op))
        }
        other => {
            s.cpu.rip = s.next;
            s.cpu.sys.tsc = s.cpu.sys.tsc.wrapping_add(1);
            // RF lasts one instruction, the one IRET returned to.
            if s.insn.op != Op::Iret {
                s.cpu.flags &= !flags::RF;
            }
            other
        }
    }
}

/// How wide RIP is.
fn code_mask(mode: Mode) -> u64 {
    match mode {
        Mode::Long64 => u64::MAX,
        _ => u32::MAX.into(),
    }
}

/// Fetch byte by byte, so that an instruction ending on the last byte of a page does not touch the
/// next one.
fn fetch(cpu: &mut Cpu, mem: &mut dyn Memory, mode: Mode) -> Result<Insn, Fault> {
    let mut bytes = [0u8; 16];
    let base = if mode == Mode::Long64 { 0 } else { cpu.seg[CS].base };
    let mut have = 0;
    loop {
        let offset = cpu.rip.wrapping_add(have as u64) & code_mask(mode);
        check_segment(cpu, mode, CS as u8, offset, 1)?;
        let mut at = base.wrapping_add(offset);
        if mode != Mode::Long64 {
            at &= u32::MAX as u64;
        }
        bytes[have] = mem.read(cpu, at, 1, Access::Fetch)? as u8;
        have += 1;
        // Past 15 bytes the decoder answers that the instruction is too long.
        if let Ok(insn) = decode(&bytes[..have], mode) {
            return Ok(insn);
        }
    }
}

impl Step<'_> {
    fn execute(&mut self) -> Done {
        use Op::*;
        // Each family is asked only about its own, and says `None` for what it does not have.
        let done = match self.insn.op {
            Mov | Movnti | Movzx | Movsx | Movsxd | Lea | Xchg | Cmovcc | Setcc | Bswap | Xlat | Cbw | Cwd | Lahf
            | Sahf | Clc | Stc | Cmc | Cld | Std | Cli | Sti | Nop | Pause => self.data(),
            Add | Or | Adc | Sbb | And | Sub | Xor | Cmp | Test | Inc | Dec | Neg | Not | Rol | Ror | Rcl | Rcr
            | Shl | Shr | Sar | Shld | Shrd | Mul | Imul | Div | Idiv | Bt | Bts | Btr | Btc | Bsf | Tzcnt | Bsr
            | Lzcnt | Popcnt | Xadd | Cmpxchg | Cmpxchg8b => self.integer(),
            Jmp | Jcc | Jcxz | Loop | Loope | Loopne | Call | Ret | Push | Pop | Pushf | Popf | Pusha | Popa
            | Enter | Leave | Bound | Hlt | In | Out => self.flow(),
            Movs | Cmps | Stos | Lods | Scas | Ins | Outs => self.string(),
            X87 | Fwait => self.x87(),
            Daa | Das | Aaa | Aas | Aam | Aad => self.bcd(),
            Simd => self.vector(),
            _ => self.system(),
        };
        done.unwrap_or(Err(Stop::Unsupported(self.insn.op)))
    }

    pub fn flag(&self, f: u64) -> bool {
        self.cpu.flags & f != 0
    }

    pub fn set_flag(&mut self, f: u64, on: bool) {
        flags::put(&mut self.cpu.flags, f, if on { f } else { 0 });
    }

    /// Register `n`, `size` bytes of it.
    pub fn reg(&self, n: usize, size: u8) -> u64 {
        self.cpu.gpr[n] & flags::mask(size)
    }

    /// Write `size` bytes of register `n`: 32 bits clear the upper half, 8 and 16 keep the rest.
    pub fn set_reg(&mut self, n: usize, size: u8, value: u64) {
        let value = value & flags::mask(size);
        let r = &mut self.cpu.gpr[n];
        *r = if size >= 4 { value } else { *r & !flags::mask(size) | value };
    }

    /// The offset a memory operand names, before the segment's base.
    pub fn offset(&self, m: &MemRef) -> u64 {
        let mut a = m.disp as u64;
        if let Some(b) = m.base {
            a = a.wrapping_add(self.cpu.gpr[usize::from(b)]);
        }
        if let Some(i) = m.index {
            a = a.wrapping_add(self.cpu.gpr[usize::from(i)].wrapping_mul(u64::from(m.scale)));
        }
        if m.rip {
            a = a.wrapping_add(self.next);
        }
        a & flags::mask(self.insn.adsize)
    }

    /// The linear address of `size` bytes at an offset in a segment, if the segment allows them.
    pub fn address(&self, seg: u8, offset: u64, size: u8) -> Result<u64, Fault> {
        check_segment(self.cpu, self.mode, seg, offset, size)?;
        Ok(self.linear(seg, offset))
    }

    /// The same without the check. In 64-bit code only FS and GS have a base.
    pub fn linear(&self, seg: u8, offset: u64) -> u64 {
        let base = self.cpu.seg[usize::from(seg)].base;
        match self.mode {
            Mode::Long64 if seg < 4 => offset,
            Mode::Long64 => base.wrapping_add(offset),
            _ => base.wrapping_add(offset) & u64::from(u32::MAX),
        }
    }

    pub fn load(&mut self, at: u64, size: u8, why: Access) -> Result<u64, Fault> {
        self.mem.read(self.cpu, at, size, why)
    }

    pub fn store(&mut self, at: u64, size: u8, value: u64) -> Result<(), Fault> {
        self.mem.write(self.cpu, at, size, value & flags::mask(size), Access::Write)
    }

    /// The value of an operand, cut to its own size; an immediate is cut to the instruction's.
    pub fn get_for(&mut self, operand: Operand, why: Access) -> Result<u64, Stop> {
        Ok(match operand {
            Operand::Reg { n, size } => self.reg(n.into(), size),
            Operand::High(n) => self.cpu.gpr[usize::from(n)] >> 8 & 0xff,
            Operand::Mem { at, size } => {
                let a = self.address(at.seg, self.offset(&at), size)?;
                self.load(a, size, why)?
            }
            Operand::Imm(v) => v & flags::mask(self.insn.opsize.max(1)),
            Operand::Seg(n) => self.cpu.seg[usize::from(n)].selector.into(),
            Operand::None | Operand::Rel(_) | Operand::Far { .. } | Operand::Xmm(_) | Operand::Mmx(_) => {
                return Err(Stop::Unsupported(self.insn.op))
            }
        })
    }

    pub fn get(&mut self, i: usize) -> Result<u64, Stop> {
        self.get_for(self.insn.operands[i], Access::Read)
    }

    /// Read an operand that will be written back.
    pub fn get_to_change(&mut self, i: usize) -> Result<u64, Stop> {
        self.get_for(self.insn.operands[i], Access::ReadForWrite)
    }

    pub fn put(&mut self, operand: Operand, value: u64) -> Done {
        match operand {
            Operand::Reg { n, size } => self.set_reg(n.into(), size, value),
            Operand::High(n) => {
                let r = &mut self.cpu.gpr[usize::from(n)];
                *r = *r & !0xff00 | (value & 0xff) << 8;
            }
            Operand::Mem { at, size } => {
                let a = self.address(at.seg, self.offset(&at), size)?;
                self.store(a, size, value)?;
            }
            _ => return Err(Stop::Unsupported(self.insn.op)),
        }
        Ok(())
    }

    pub fn set(&mut self, i: usize, value: u64) -> Done {
        self.put(self.insn.operands[i], value)
    }

    /// The width of the stack pointer: 2, 4 or 8 bytes.
    pub fn stack_width(&self) -> u8 {
        match self.mode {
            Mode::Long64 => 8,
            _ if self.cpu.seg[SS].big => 4,
            _ => 2,
        }
    }

    pub fn push(&mut self, value: u64, size: u8) -> Result<(), Fault> {
        let width = self.stack_width();
        let sp = self.cpu.gpr[RSP].wrapping_sub(size.into()) & flags::mask(width);
        self.store(self.address(SS as u8, sp, size)?, size, value)?;
        self.set_reg(RSP, width, sp);
        Ok(())
    }

    pub fn pop(&mut self, size: u8) -> Result<u64, Fault> {
        let width = self.stack_width();
        let sp = self.reg(RSP, width);
        let value = self.load(self.address(SS as u8, sp, size)?, size, Access::Read)?;
        self.set_reg(RSP, width, sp.wrapping_add(size.into()));
        Ok(value)
    }
}
