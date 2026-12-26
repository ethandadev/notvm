//! The processor's state and what it reaches outside itself.

use crate::interp::X87;
use crate::mmu::Invalidate;
use crate::sys::System;

pub const RAX: usize = 0;
pub const RCX: usize = 1;
pub const RDX: usize = 2;
pub const RBX: usize = 3;
pub const RSP: usize = 4;
pub const RBP: usize = 5;
pub const RSI: usize = 6;
pub const RDI: usize = 7;

pub const ES: usize = 0;
pub const CS: usize = 1;
pub const SS: usize = 2;
pub const DS: usize = 3;
pub const FS: usize = 4;
pub const GS: usize = 5;

/// A segment register with what was loaded from its descriptor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Segment {
    pub selector: u16,
    pub base: u64,
    pub limit: u32,
    /// The descriptor's D/B bit: 32-bit code, or a 32-bit stack pointer.
    pub big: bool,
    /// The L bit of a code segment.
    pub long: bool,
    /// A data segment whose offsets run from above the limit up to 0xffff, or with `big` 0xffffffff.
    pub expand_down: bool,
    /// The access rights, as `sys::attr` lays them out.
    pub attr: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Real16,
    Prot16,
    Prot32,
    Long64,
}

/// An exception the guest is to be given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    De,
    Db,
    Bp,
    Of,
    Br,
    Ud,
    Nm,
    Df,
    Ts(u32),
    Np(u32),
    Ss(u32),
    Gp(u32),
    Pf { addr: u64, code: u32 },
    Mf,
    Ac,
    Xm,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cpu {
    pub gpr: [u64; 16],
    pub rip: u64,
    pub flags: u64,
    pub seg: [Segment; 6],
    /// CR0; PE, WP, NW, CD and PG are read by paging.
    pub cr0: u64,
    /// The address of the last page fault that was delivered.
    pub cr2: u64,
    pub cr3: u64,
    /// CR4.
    pub cr4: u64,
    pub xmm: [u128; 16],
    /// SSE's control and status register.
    pub mxcsr: u32,
    pub x87: X87,
    pub efer: u64,
    pub sys: System,
}

impl Cpu {
    /// A processor in 64-bit mode with flat segments and SSE switched on, as user code finds it.
    pub fn long64() -> Cpu {
        let mut seg = [Segment { limit: u32::MAX, ..Segment::default() }; 6];
        seg[CS].long = true;
        Cpu::flat(seg, 1, 1 << 8 | 1 << 10)
    }

    /// A processor in 32-bit protected mode with flat segments.
    pub fn prot32() -> Cpu {
        let seg = [Segment { limit: u32::MAX, big: true, ..Segment::default() }; 6];
        Cpu::flat(seg, 1, 0)
    }

    /// A processor in real mode with every segment at zero.
    pub fn real16() -> Cpu {
        let seg = [Segment { limit: 0xffff, ..Segment::default() }; 6];
        Cpu::flat(seg, 0, 0)
    }

    /// The rest as after a reset: every exception of SSE masked. In protected mode an operating
    /// system has set CR4's OSFXSR and OSXMMEXCPT, without which SSE is undefined.
    fn flat(seg: [Segment; 6], cr0: u64, efer: u64) -> Cpu {
        let (x87, sys) = (X87::default(), System::default());
        Cpu {
            gpr: [0; 16],
            rip: 0,
            flags: 2,
            seg,
            cr0,
            cr2: 0,
            cr3: 0,
            cr4: if cr0 & 1 != 0 { 3 << 9 } else { 0 },
            xmm: [0; 16],
            mxcsr: 0x1f80,
            x87,
            efer,
            sys,
        }
    }

    /// The mode, from CS and the control registers. Virtual 8086 mode is not modelled.
    pub fn mode(&self) -> Mode {
        if self.cr0 & 1 == 0 {
            Mode::Real16
        } else if self.efer & (1 << 10) != 0 && self.seg[CS].long {
            Mode::Long64
        } else if self.seg[CS].big {
            Mode::Prot32
        } else {
            Mode::Prot16
        }
    }
}

/// What a memory access is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Fetch,
    Read,
    /// A read whose value will be written back: it must fault here if the write would.
    ReadForWrite,
    Write,
    /// The processor's own reading of a descriptor table or TSS: supervisor's at any privilege.
    SystemRead,
    /// The same, writing.
    SystemWrite,
}

/// Memory by linear address; `size` is 1, 2, 4 or 8 and the value is little-endian. An access that
/// faults changes nothing.
pub trait Memory {
    fn read(&mut self, cpu: &mut Cpu, at: u64, size: u8, why: Access) -> Result<u64, Fault>;
    fn write(&mut self, cpu: &mut Cpu, at: u64, size: u8, value: u64, why: Access) -> Result<(), Fault>;

    /// Forget cached translations. Memory without paging has none.
    fn invalidate(&mut self, _what: Invalidate) {}

    /// Read what paging keeps from CR3's tables, PAE's pointers: #GP(0) if they are not valid.
    fn reload(&mut self, _cpu: &Cpu) -> Result<(), Fault> {
        Ok(())
    }
}

/// The I/O port space, and the model-specific registers that belong to a chip and not to the processor.
pub trait Ports {
    fn input(&mut self, port: u16, size: u8) -> u32;
    fn output(&mut self, port: u16, size: u8, value: u32);

    /// RDMSR of a register the processor does not have itself; `None` is #GP. `tsc` is the time-stamp
    /// counter now.
    fn read_msr(&mut self, _tsc: u64, _number: u32) -> Option<u64> {
        None
    }

    /// WRMSR of one; false is #GP.
    fn write_msr(&mut self, _tsc: u64, _number: u32, _value: u64) -> bool {
        false
    }

    /// MOV from CR8 where a chip holds the task priority; `None` leaves CR8 to the processor.
    fn read_cr8(&mut self) -> Option<u64> {
        None
    }

    /// MOV to CR8, after the processor has taken the value.
    fn write_cr8(&mut self, _value: u64) {}
}
