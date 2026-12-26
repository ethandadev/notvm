//! The processor's system state: descriptor tables, model-specific and debug registers.

use crate::state::{Cpu, Segment, CS};

/// A segment's access rights, laid out as VMX keeps them.
pub mod attr {
    pub const TYPE: u32 = 0xf;
    /// Code or data, not a system segment.
    pub const S: u32 = 1 << 4;
    pub const DPL_SHIFT: u32 = 5;
    pub const P: u32 = 1 << 7;
    pub const L: u32 = 1 << 13;
    pub const DB: u32 = 1 << 14;
    pub const G: u32 = 1 << 15;
    /// Loaded with a null selector: any access through it must fault.
    pub const UNUSABLE: u32 = 1 << 16;
    /// Still what real mode left in CS, so the privilege level is 0 whatever the selector says.
    pub const FROM_REAL: u32 = 1 << 31;
}

/// How fast the time-stamp counter of a machine with a local APIC runs: one tick is a nanosecond.
pub const TSC_HZ: u32 = 1_000_000_000;

/// What GDTR and IDTR hold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Table {
    pub base: u64,
    pub limit: u16,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct System {
    pub gdtr: Table,
    pub idtr: Table,
    pub ldtr: Segment,
    pub tr: Segment,
    pub cr8: u64,
    /// DR0 to DR7. They are kept and read back; no breakpoint is ever raised.
    pub dr: [u64; 8],
    pub star: u64,
    pub lstar: u64,
    pub cstar: u64,
    pub fmask: u64,
    pub kernel_gs_base: u64,
    pub sysenter_cs: u64,
    pub sysenter_esp: u64,
    pub sysenter_eip: u64,
    /// One more for every instruction run; a machine may set it as it likes.
    pub tsc: u64,
    pub tsc_aux: u64,
    /// Zero until a machine that has a local APIC sets it.
    pub apic_base: u64,
    pub pat: u64,
    pub misc_enable: u64,
    pub mtrr_def_type: u64,
    /// The last instruction was STI or a load of SS: no interrupt may be taken before the next one.
    pub inhibit: bool,
}

impl Cpu {
    /// The current privilege level. Virtual 8086 mode is not modelled.
    pub fn cpl(&self) -> u8 {
        if self.cr0 & 1 == 0 || self.seg[CS].attr & attr::FROM_REAL != 0 {
            0
        } else {
            (self.seg[CS].selector & 3) as u8
        }
    }
}

/// Whether bits 63 to 47 of an address agree.
pub const fn canonical(at: u64) -> bool {
    (at as i64) << 16 >> 16 == at as i64
}
