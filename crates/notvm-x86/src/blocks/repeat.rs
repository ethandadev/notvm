//! REP MOVS and REP STOS many iterations at a time.
//!
//! Only where every one of them is plain: the instruction, the source and the destination are pages
//! whose translations are cached, so that stepping would not look at the tables, both are RAM, and
//! the destination is not the page the instruction is in.

use super::code_mask;
use crate::engine::Signals;
use crate::flags::{mask, DF, RF};
use crate::insn::{Insn, Op};
use crate::mmu::{check_segment, Mmu, Physical};
use crate::state::{Access, Cpu, Mode, DS, ES, RAX, RCX, RDI, RSI};

/// The source or the destination of the iterations to come.
#[derive(Clone, Copy)]
struct Side {
    /// The physical address of the next element.
    at: u64,
    register: usize,
}

/// How many elements from `offset` in segment `seg` can be done in one go, and where the first is.
#[allow(clippy::too_many_arguments)]
fn side<P: Physical>(
    cpu: &Cpu,
    mem: &Mmu<P>,
    insn: &Insn,
    mode: Mode,
    seg: usize,
    register: usize,
    why: Access,
    most: u64,
) -> Option<(u64, Side)> {
    let size = u64::from(insn.opsize);
    let down = cpu.flags & DF != 0;
    let offset = cpu.gpr[register] & mask(insn.adsize);
    let base = cpu.seg[seg].base;
    let linear = match mode {
        Mode::Long64 if seg < 4 => offset,
        Mode::Long64 => base.wrapping_add(offset),
        _ => base.wrapping_add(offset) & u64::from(u32::MAX),
    };
    let in_page = linear & 0xfff;
    // Up to the end of the page, and of what the address size reaches.
    let count = if down {
        if in_page + size > 0x1000 {
            0
        } else {
            (in_page / size).min(offset / size) + 1
        }
    } else {
        ((0x1000 - in_page) / size).min((mask(insn.adsize) - offset).saturating_add(1) / size)
    };
    let count = count.min(most);
    if count == 0 {
        return None;
    }
    let span = (count - 1) * size;
    let last = if down { offset.wrapping_sub(span) } else { offset.wrapping_add(span) };
    for end in [offset, last] {
        check_segment(cpu, mode, seg as u8, end, insn.opsize).ok()?;
    }
    let at = mem.peek(cpu, linear, why)?;
    mem.physical.ram(at)?;
    Some((count, Side { at, register }))
}

/// Run as many iterations of the instruction at RIP as can be run at once, at most `left`, and say how
/// many: 0 leaves it all to `execute`. `code` is the physical address of the instruction.
pub(super) fn run<P: Physical>(
    cpu: &mut Cpu,
    mem: &mut Mmu<P>,
    signals: &Signals,
    insn: &Insn,
    mode: Mode,
    left: u64,
    code: u64,
) -> u64 {
    let copies = match insn.op {
        Op::Movs if insn.rep.is_some() => true,
        Op::Stos if insn.rep.is_some() => false,
        _ => return 0,
    };
    // After STI the next instruction is the last without interrupts, which is one iteration.
    if cpu.sys.inhibit {
        return 0;
    }
    let total = cpu.gpr[RCX] & mask(insn.adsize);
    let most = total.min(left);
    let Some((mut count, to)) = side(cpu, mem, insn, mode, ES, RDI, Access::Write, most) else { return 0 };
    let mut from = None;
    if copies {
        let seg = insn.seg.map_or(DS, usize::from);
        let Some((n, source)) = side(cpu, mem, insn, mode, seg, RSI, Access::Read, count) else { return 0 };
        (count, from) = (n, Some(source));
    }
    // A write over the instruction is for `execute`, after which it is fetched again.
    if to.at >> 12 == code >> 12 {
        return 0;
    }
    let size = u64::from(insn.opsize);
    let down = cpu.flags & DF != 0;
    let fill = cpu.gpr[RAX] & mask(insn.opsize);
    transfer(&mut mem.physical, to.at, from.map(|f| f.at), fill, size, count, down);

    let by = count * size;
    let by = if down { by.wrapping_neg() } else { by };
    for register in [Some(to.register), from.map(|f| f.register)].into_iter().flatten() {
        set(cpu, register, insn.adsize, cpu.gpr[register].wrapping_add(by));
    }
    set(cpu, RCX, insn.adsize, total - count);
    if total == count {
        cpu.rip = cpu.rip.wrapping_add(insn.len.into()) & code_mask(mode);
    }
    cpu.flags &= !RF;
    cpu.sys.tsc = cpu.sys.tsc.wrapping_add(count);
    signals.set_time(signals.time() + count);
    count
}

/// A general register written at the address size, as [`execute`](crate::execute) writes it.
fn set(cpu: &mut Cpu, n: usize, size: u8, value: u64) {
    let value = value & mask(size);
    let r = &mut cpu.gpr[n];
    *r = if size >= 4 { value } else { *r & !mask(size) | value };
}

/// Move `count` elements of `size` bytes to `to`, from `from` or else all `fill`, going down from the
/// first ones if `down`. All of each side is in one page.
fn transfer<P: Physical>(memory: &mut P, to: u64, from: Option<u64>, fill: u64, size: u64, count: u64, down: bool) {
    let bytes = count * size;
    // Eight bytes at a time where that gives what one element after another does.
    if !down && from.is_none_or(|from| from.abs_diff(to) >= bytes) {
        let fill = (0..8 / size).fold(0, |v, i| v | fill << (8 * size * i));
        let mut done = 0;
        while done < bytes {
            let step = if bytes - done >= 8 { 8 } else { size };
            let value = match from {
                Some(from) => memory.read(from + done, step as u8),
                None => fill & mask(step as u8),
            };
            memory.write(to + done, step as u8, value);
            done += step;
        }
        return;
    }
    for i in 0..count {
        let place = |first: u64| if down { first - i * size } else { first + i * size };
        let value = match from {
            Some(from) => memory.read(place(from), size as u8),
            None => fill,
        };
        memory.write(place(to), size as u8, value);
    }
}
