//! Segment limits, from volume 3 of Intel's manual (chapter 5).

use crate::state::{Cpu, Fault, Mode, SS};

/// Bits 63 to 47 are all the same.
fn canonical(linear: u64) -> bool {
    ((linear as i64) << 16 >> 16) as u64 == linear
}

/// Whether `size` bytes at `offset` may be reached through segment register `seg`: inside its limit,
/// or in 64-bit code at a canonical address. #SS(0) for the stack segment, else #GP(0).
///
/// The segment's type and a null selector are not checked.
pub fn check_segment(cpu: &Cpu, mode: Mode, seg: u8, offset: u64, size: u8) -> Result<(), Fault> {
    let n = usize::from(seg);
    let s = &cpu.seg[n];
    let more = u64::from(size) - 1;
    let ok = if mode == Mode::Long64 {
        // Only FS and GS have a base.
        let first = if n >= 4 { s.base.wrapping_add(offset) } else { offset };
        canonical(first) && canonical(first.wrapping_add(more))
    } else {
        let last = offset.saturating_add(more);
        if s.expand_down {
            let top = if s.big { u32::MAX.into() } else { 0xffff };
            offset > u64::from(s.limit) && last <= top
        } else {
            // A flat segment wraps at 4 GiB.
            s.limit == u32::MAX || last <= u64::from(s.limit)
        }
    };
    match ok {
        true => Ok(()),
        false if n == SS => Err(Fault::Ss(0)),
        false => Err(Fault::Gp(0)),
    }
}
