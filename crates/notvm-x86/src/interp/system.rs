//! The system instructions: far transfers and INT, SYSCALL and SYSENTER, control, debug and
//! model-specific registers, descriptor tables and what asks about a selector.

use super::event::Source;
use super::far::Link;
use super::segment::{null, Descriptor};
use super::{Done, Step, Stop};
use crate::cpuid::cpuid;
use crate::flags::{self, mask, ZF};
use crate::insn::{Op, Operand};
use crate::mmu::{control_written, invlpg, invpcid, write_cr3};
use crate::state::{Access, Fault, Mode, Segment, CS, DS, ES, FS, GS, RAX, RCX, RDX, RSP, SS};
use crate::sys::{attr, canonical, Table};

const CR0_PE: u64 = 1;
const CR0_TS: u64 = 1 << 3;
const CR0_ET: u64 = 1 << 4;
const CR0_NW: u64 = 1 << 29;
const CR0_CD: u64 = 1 << 30;
const CR0_PG: u64 = 1 << 31;
/// PE, MP, EM, TS, ET, NE, WP, AM, NW, CD and PG. The rest of the low half reads as zero.
const CR0_BITS: u64 = 0x3f | 1 << 16 | 1 << 18 | CR0_NW | CR0_CD | CR0_PG;

const CR4_TSD: u64 = 1 << 2;
const CR4_DE: u64 = 1 << 3;
const CR4_PAE: u64 = 1 << 5;
const CR4_PCE: u64 = 1 << 8;
const CR4_PCIDE: u64 = 1 << 17;
const CR4_SMEP: u64 = 1 << 20;
const CR4_SMAP: u64 = 1 << 21;
/// What CPUID offers: TSD to OSXMMEXCPT, PCIDE, SMEP and SMAP.
const CR4_BITS: u64 = 0x7fc | CR4_PCIDE | CR4_SMEP | CR4_SMAP;

const SCE: u64 = 1;
const LME: u64 = 1 << 8;
const LMA: u64 = 1 << 10;
const NXE: u64 = 1 << 11;

/// A flat segment as SYSCALL and SYSENTER make them up, without reading a descriptor.
fn flat(selector: u16, code: bool, long: bool) -> Segment {
    let privilege = u32::from(selector & 3) << attr::DPL_SHIFT;
    let kind = if code { 11 } else { 3 };
    let size = if long { attr::L } else { attr::DB };
    let rights = kind | attr::S | attr::P | attr::G | size | privilege;
    Segment { selector, base: 0, limit: u32::MAX, big: !long, long, expand_down: false, attr: rights }
}

impl Step<'_> {
    pub(super) fn system(&mut self) -> Option<Done> {
        use Op::*;
        let run: fn(&mut Self) -> Done = match self.insn.op {
            CallFar | JmpFar => Self::far,
            RetFar => Self::return_far,
            Iret => Self::return_from_interrupt,
            Int | Int3 | Int1 | Into => Self::software_interrupt,
            Syscall => Self::syscall,
            Sysret => Self::sysret,
            Sysenter => Self::sysenter,
            Sysexit => Self::sysexit,
            MovCr => Self::control_register,
            MovDr => Self::debug_register,
            Rdmsr => Self::read_msr,
            Wrmsr => Self::write_msr,
            Rdtsc | Rdtscp => Self::time_stamp,
            Rdpmc => Self::performance_counter,
            Cpuid => Self::identify,
            Lgdt | Lidt => Self::load_table,
            Sgdt | Sidt => Self::store_table,
            Sldt | Str => Self::store_selector,
            Lldt => Self::load_ldt,
            Ltr => Self::load_task_register,
            Lar | Lsl | Verr | Verw => Self::probe,
            Arpl => Self::adjust_privilege,
            Les | Lds | Lss | Lfs | Lgs => Self::load_far_pointer,
            Smsw => Self::store_status_word,
            Lmsw => Self::load_status_word,
            Clts => Self::clear_task_switched,
            Invd | Wbinvd | Wbnoinvd => Self::privileged,
            Invlpg => Self::invalidate_page,
            Invpcid => Self::invalidate_pcid,
            Swapgs => Self::swap_gs,
            Clac | Stac => Self::supervisor_access,
            Hint => return Some(Ok(())),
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

    /// #GP unless at privilege level 0.
    fn privileged(&mut self) -> Done {
        if self.cpu.cpl() != 0 {
            return Err(Fault::Gp(0).into());
        }
        Ok(())
    }

    /// #UD in real mode, where there are no descriptors to speak of.
    fn protected_only(&self) -> Result<(), Fault> {
        if self.mode == Mode::Real16 {
            return Err(Fault::Ud);
        }
        Ok(())
    }

    /// The offset and selector at a memory operand: the offset first, at the operand size.
    fn far_pointer(&mut self, operand: Operand) -> Result<(u16, u64), Stop> {
        match operand {
            Operand::Far { selector, offset } => Ok((selector, offset.into())),
            Operand::Mem { at, .. } => {
                let size = self.insn.opsize;
                let start = self.offset(&at);
                let second = start.wrapping_add(size.into()) & mask(self.insn.adsize);
                let offset = self.load(self.address(at.seg, start, size)?, size, Access::Read)?;
                let selector = self.load(self.address(at.seg, second, 2)?, 2, Access::Read)? as u16;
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

    /// SYSCALL, which Intel's processors have in 64-bit code only.
    fn syscall(&mut self) -> Done {
        if self.mode != Mode::Long64 || self.cpu.efer & SCE == 0 {
            return Err(Fault::Ud.into());
        }
        let selector = (self.cpu.sys.star >> 32) as u16 & !3;
        self.cpu.gpr[RCX] = self.next;
        self.cpu.gpr[11] = self.cpu.flags & !flags::RF;
        self.cpu.flags &= !(self.cpu.sys.fmask | flags::RF);
        self.cpu.flags |= 2;
        self.cpu.seg[CS] = flat(selector, true, true);
        self.cpu.seg[SS] = flat(selector.wrapping_add(8), false, false);
        self.next = self.cpu.sys.lstar;
        Ok(())
    }

    fn sysret(&mut self) -> Done {
        if self.mode != Mode::Long64 || self.cpu.efer & SCE == 0 {
            return Err(Fault::Ud.into());
        }
        self.privileged()?;
        let long = self.insn.opsize == 8;
        let to = if long { self.cpu.gpr[RCX] } else { self.cpu.gpr[RCX] & mask(4) };
        // Intel's processors fault here, still at level 0.
        if !canonical(to) {
            return Err(Fault::Gp(0).into());
        }
        let base = (self.cpu.sys.star >> 48) as u16;
        let code = if long { base.wrapping_add(16) } else { base };
        // RF and VM do not come back, and the reserved bits stay as they are.
        self.cpu.flags = self.cpu.gpr[11] & 0x3c_7fd7 | 2;
        self.cpu.seg[CS] = flat(code | 3, true, long);
        self.cpu.seg[SS] = flat(base.wrapping_add(8) | 3, false, false);
        self.next = to;
        Ok(())
    }

    fn sysenter(&mut self) -> Done {
        let selector = self.cpu.sys.sysenter_cs as u16;
        if self.mode == Mode::Real16 || selector & 0xfffc == 0 {
            return Err(Fault::Gp(0).into());
        }
        let long = self.cpu.efer & LMA != 0;
        let width = if long { u64::MAX } else { mask(4) };
        self.cpu.flags &= !(flags::VM | flags::IF | flags::RF);
        self.cpu.seg[CS] = flat(selector & !3, true, long);
        self.cpu.seg[SS] = flat((selector & !3).wrapping_add(8), false, false);
        self.cpu.gpr[RSP] = self.cpu.sys.sysenter_esp & width;
        self.next = self.cpu.sys.sysenter_eip & width;
        Ok(())
    }

    fn sysexit(&mut self) -> Done {
        let selector = self.cpu.sys.sysenter_cs as u16;
        if self.mode == Mode::Real16 || self.cpu.cpl() != 0 || selector & 0xfffc == 0 {
            return Err(Fault::Gp(0).into());
        }
        let long = self.insn.opsize == 8;
        let width = if long { u64::MAX } else { mask(4) };
        let (to, sp) = (self.cpu.gpr[RDX] & width, self.cpu.gpr[RCX] & width);
        if long && !(canonical(to) && canonical(sp)) {
            return Err(Fault::Gp(0).into());
        }
        let base = (selector & !3).wrapping_add(if long { 32 } else { 16 });
        self.cpu.seg[CS] = flat(base | 3, true, long);
        self.cpu.seg[SS] = flat(base.wrapping_add(8) | 3, false, false);
        self.cpu.gpr[RSP] = sp;
        self.next = to;
        Ok(())
    }

    fn control_register(&mut self) -> Done {
        let writes = matches!(self.insn.operands[0], Operand::Imm(_));
        let (which, register) = match self.insn.operands {
            [Operand::Imm(n), Operand::Reg { n: r, .. }, _] | [Operand::Reg { n: r, .. }, Operand::Imm(n), _] => (n, r),
            _ => return Err(Fault::Ud.into()),
        };
        if !matches!(which, 0 | 2 | 3 | 4 | 8) {
            return Err(Fault::Ud.into());
        }
        self.privileged()?;
        if !writes {
            let v = match which {
                0 => self.cpu.cr0,
                2 => self.cpu.cr2,
                3 => self.cpu.cr3,
                4 => self.cpu.cr4,
                _ => self.ports.read_cr8().unwrap_or(self.cpu.sys.cr8),
            };
            self.set_reg(register.into(), self.insn.opsize, v);
            return Ok(());
        }
        let v = self.reg(register.into(), self.insn.opsize);
        match which {
            0 => self.write_cr0(v)?,
            2 => self.cpu.cr2 = v,
            3 => write_cr3(self.cpu, self.mem, v)?,
            4 => self.write_cr4(v)?,
            _ if v > 15 => return Err(Fault::Gp(0).into()),
            _ => {
                self.cpu.sys.cr8 = v;
                self.ports.write_cr8(v);
            }
        }
        Ok(())
    }

    /// Setting PG with LME set turns long mode on; clearing it turns it off.
    fn write_cr0(&mut self, v: u64) -> Done {
        let gp = Err(Fault::Gp(0).into());
        let before = self.control();
        let old = self.cpu.cr0;
        let paging = v & CR0_PG != 0;
        if v >> 32 != 0 || paging && v & CR0_PE == 0 || v & CR0_NW != 0 && v & CR0_CD == 0 {
            return gp;
        }
        if paging && old & CR0_PG == 0 && self.cpu.efer & LME != 0 {
            if self.cpu.cr4 & CR4_PAE == 0 || self.cpu.seg[CS].attr & attr::L != 0 {
                return gp;
            }
            self.cpu.efer |= LMA;
        }
        if !paging && old & CR0_PG != 0 {
            if self.mode == Mode::Long64 {
                return gp;
            }
            self.cpu.efer &= !LMA;
        }
        if v & CR0_PE != 0 && old & CR0_PE == 0 {
            self.cpu.seg[CS].attr |= attr::FROM_REAL;
        }
        self.cpu.cr0 = v & CR0_BITS | CR0_ET;
        control_written(self.cpu, self.mem, before)?;
        Ok(())
    }

    fn write_cr4(&mut self, v: u64) -> Done {
        if v & !CR4_BITS != 0 || self.cpu.efer & LMA != 0 && v & CR4_PAE == 0 {
            return Err(Fault::Gp(0).into());
        }
        let before = self.control();
        self.cpu.cr4 = v;
        control_written(self.cpu, self.mem, before)?;
        Ok(())
    }

    /// What `control_written` puts back after a fault.
    fn control(&self) -> (u64, u64, u64) {
        (self.cpu.cr0, self.cpu.cr4, self.cpu.efer)
    }

    fn debug_register(&mut self) -> Done {
        let writes = matches!(self.insn.operands[0], Operand::Imm(_));
        let (mut which, register) = match self.insn.operands {
            [Operand::Imm(n), Operand::Reg { n: r, .. }, _] | [Operand::Reg { n: r, .. }, Operand::Imm(n), _] => {
                (n as usize, r)
            }
            _ => return Err(Fault::Ud.into()),
        };
        // DR4 and DR5 are DR6 and DR7 unless CR4.DE says they are nothing.
        if which > 7 || matches!(which, 4 | 5) && self.cpu.cr4 & CR4_DE != 0 {
            return Err(Fault::Ud.into());
        }
        self.privileged()?;
        if matches!(which, 4 | 5) {
            which += 2;
        }
        if writes {
            let v = self.reg(register.into(), self.insn.opsize);
            if which >= 6 && v >> 32 != 0 {
                return Err(Fault::Gp(0).into());
            }
            self.cpu.sys.dr[which] = v;
        } else {
            self.set_reg(register.into(), self.insn.opsize, self.cpu.sys.dr[which]);
        }
        Ok(())
    }

    /// EDX:EAX.
    fn pair(&self) -> u64 {
        self.reg(RDX, 4) << 32 | self.reg(RAX, 4)
    }

    fn set_pair(&mut self, v: u64) {
        self.set_reg(RAX, 4, v);
        self.set_reg(RDX, 4, v >> 32);
    }

    fn read_msr(&mut self) -> Done {
        self.privileged()?;
        let cpu = &*self.cpu;
        let v = match self.reg(RCX, 4) as u32 {
            0x10 => cpu.sys.tsc,
            0x1b if cpu.sys.apic_base != 0 => cpu.sys.apic_base,
            // The platform, the microcode's revision, machine checks and MTRRs: none of each.
            0x17 | 0x8b | 0xfe | 0x179 | 0x17a => 0,
            0x174 => cpu.sys.sysenter_cs,
            0x175 => cpu.sys.sysenter_esp,
            0x176 => cpu.sys.sysenter_eip,
            0x1a0 => cpu.sys.misc_enable,
            0x277 => cpu.sys.pat,
            0x2ff => cpu.sys.mtrr_def_type,
            0xc000_0080 => cpu.efer,
            0xc000_0081 => cpu.sys.star,
            0xc000_0082 => cpu.sys.lstar,
            0xc000_0083 => cpu.sys.cstar,
            0xc000_0084 => cpu.sys.fmask,
            0xc000_0100 => cpu.seg[FS].base,
            0xc000_0101 => cpu.seg[GS].base,
            0xc000_0102 => cpu.sys.kernel_gs_base,
            0xc000_0103 => cpu.sys.tsc_aux,
            other => self.ports.read_msr(cpu.sys.tsc, other).ok_or(Fault::Gp(0))?,
        };
        self.set_pair(v);
        Ok(())
    }

    fn write_msr(&mut self) -> Done {
        self.privileged()?;
        let gp = Fault::Gp(0);
        let v = self.pair();
        let address = || if canonical(v) { Ok(v) } else { Err(gp) };
        let paging = self.cpu.cr0 & CR0_PG != 0;
        let cpu = &mut *self.cpu;
        match cpu.gpr[RCX] as u32 {
            0x10 => cpu.sys.tsc = v,
            0x1b if cpu.sys.apic_base != 0 => cpu.sys.apic_base = v,
            0x8b => {}
            0x174 => cpu.sys.sysenter_cs = v,
            0x175 => cpu.sys.sysenter_esp = address()?,
            0x176 => cpu.sys.sysenter_eip = address()?,
            0x1a0 => cpu.sys.misc_enable = v,
            0x277 => {
                // Each of the eight types must be one there is: 0, 1, 4, 5, 6 or 7.
                if v.to_le_bytes().iter().any(|&t| t > 7 || t == 2 || t == 3) {
                    return Err(gp.into());
                }
                cpu.sys.pat = v;
            }
            0x2ff => cpu.sys.mtrr_def_type = v,
            0xc000_0080 => {
                if v & !(SCE | LME | LMA | NXE) != 0 || paging && (v ^ cpu.efer) & LME != 0 {
                    return Err(gp.into());
                }
                // LMA is the processor's to set.
                let before = (cpu.cr0, cpu.cr4, cpu.efer);
                cpu.efer = v & !LMA | cpu.efer & LMA;
                control_written(cpu, self.mem, before)?;
            }
            0xc000_0081 => cpu.sys.star = v,
            0xc000_0082 => cpu.sys.lstar = address()?,
            0xc000_0083 => cpu.sys.cstar = address()?,
            0xc000_0084 => cpu.sys.fmask = v & mask(4),
            0xc000_0100 => cpu.seg[FS].base = address()?,
            0xc000_0101 => cpu.seg[GS].base = address()?,
            0xc000_0102 => cpu.sys.kernel_gs_base = address()?,
            0xc000_0103 => cpu.sys.tsc_aux = v & mask(4),
            other if self.ports.write_msr(cpu.sys.tsc, other, v) => {}
            _ => return Err(gp.into()),
        }
        Ok(())
    }

    fn time_stamp(&mut self) -> Done {
        if self.cpu.cr4 & CR4_TSD != 0 {
            self.privileged()?;
        }
        self.set_pair(self.cpu.sys.tsc);
        if self.insn.op == Op::Rdtscp {
            self.set_reg(RCX, 4, self.cpu.sys.tsc_aux);
        }
        Ok(())
    }

    /// There are no performance counters, so every number is a bad one.
    fn performance_counter(&mut self) -> Done {
        if self.cpu.cr4 & CR4_PCE == 0 {
            self.privileged()?;
        }
        Err(Fault::Gp(0).into())
    }

    fn identify(&mut self) -> Done {
        let [a, b, c, d] = cpuid(self.cpu, self.reg(RAX, 4) as u32, self.reg(RCX, 4) as u32);
        for (n, v) in [(RAX, a), (3, b), (RCX, c), (RDX, d)] {
            self.set_reg(n, 4, v.into());
        }
        Ok(())
    }

    /// A memory operand's segment and offset.
    fn place(&self) -> Result<(u8, u64), Fault> {
        match self.insn.operands[0] {
            Operand::Mem { at, .. } => Ok((at.seg, self.offset(&at))),
            _ => Err(Fault::Ud),
        }
    }

    /// The address of the base in a table operand, after its 16-bit limit.
    fn after_limit(&self, seg: u8, offset: u64, size: u8) -> Result<u64, Fault> {
        self.address(seg, offset.wrapping_add(2) & mask(self.insn.adsize), size)
    }

    fn load_table(&mut self) -> Done {
        self.privileged()?;
        let (seg, offset) = self.place()?;
        let size = self.insn.opsize;
        let limit = self.load(self.address(seg, offset, 2)?, 2, Access::Read)? as u16;
        let mut base = self.load(self.after_limit(seg, offset, size.max(4))?, size.max(4), Access::Read)?;
        // A 16-bit load takes 24 bits of the base.
        if size == 2 {
            base &= 0xff_ffff;
        }
        if size == 8 && !canonical(base) {
            return Err(Fault::Gp(0).into());
        }
        let table = Table { base, limit };
        if self.insn.op == Op::Lgdt {
            self.cpu.sys.gdtr = table;
        } else {
            self.cpu.sys.idtr = table;
        }
        Ok(())
    }

    fn store_table(&mut self) -> Done {
        let (seg, offset) = self.place()?;
        let table = if self.insn.op == Op::Sgdt { self.cpu.sys.gdtr } else { self.cpu.sys.idtr };
        self.store(self.address(seg, offset, 2)?, 2, table.limit.into())?;
        let size = if self.mode == Mode::Long64 { 8 } else { 4 };
        self.store(self.after_limit(seg, offset, size)?, size, table.base)?;
        Ok(())
    }

    fn store_selector(&mut self) -> Done {
        self.protected_only()?;
        let held = if self.insn.op == Op::Sldt { self.cpu.sys.ldtr } else { self.cpu.sys.tr };
        self.set(0, held.selector.into())
    }

    /// A system descriptor from the GDT for LLDT or LTR, with its base completed in long mode.
    fn system_segment(&mut self, selector: u16, kinds: &[u32]) -> Result<(Descriptor, Segment), Stop> {
        let mut core = self.core();
        if selector & 4 != 0 {
            return Err(core.gp(selector));
        }
        let d = core.descriptor(selector, Fault::Gp)?;
        if d.code_or_data() || !kinds.contains(&d.kind()) {
            return Err(core.gp(selector));
        }
        if !d.present() {
            return Err(Fault::Np(core.code_of(selector)).into());
        }
        let mut s = d.segment(selector);
        if core.long_mode_active() {
            s.base |= (core.upper(&d)? & mask(4)) << 32;
            if !canonical(s.base) {
                return Err(core.gp(selector));
            }
        }
        Ok((d, s))
    }

    fn load_ldt(&mut self) -> Done {
        self.protected_only()?;
        self.privileged()?;
        let selector = self.get(0)? as u16;
        self.cpu.sys.ldtr =
            if selector & 0xfffc == 0 { null(selector) } else { self.system_segment(selector, &[2])?.1 };
        Ok(())
    }

    fn load_task_register(&mut self) -> Done {
        self.protected_only()?;
        self.privileged()?;
        let selector = self.get(0)? as u16;
        if selector & 0xfffc == 0 {
            return Err(Fault::Gp(0).into());
        }
        // An available TSS: 16-bit (1) or 32-bit (9), and in long mode the 64-bit one only.
        let kinds: &[u32] = if self.cpu.efer & LMA != 0 { &[9] } else { &[1, 9] };
        let (mut d, mut s) = self.system_segment(selector, kinds)?;
        self.core().set_type_bit(&mut d, 2)?;
        s.attr |= 2;
        self.cpu.sys.tr = s;
        Ok(())
    }

    /// LAR, LSL, VERR and VERW: ZF says whether this level may see or use the selector.
    fn probe(&mut self) -> Done {
        use Op::*;
        self.protected_only()?;
        let op = self.insn.op;
        let selector = if matches!(op, Lar | Lsl) { self.get(1)? } else { self.get(0)? } as u16;
        let cpl = self.cpu.cpl();
        let long = self.cpu.efer & LMA != 0;
        let found = if selector & 0xfffc == 0 { None } else { self.core().lookup(selector)? };
        let found = found.filter(|d| {
            let seen = d.conforming() || d.dpl() >= cpl.max((selector & 3) as u8);
            let right = match op {
                Verr => d.readable(),
                Verw => d.writable_data(),
                _ if d.code_or_data() => true,
                Lar if long => matches!(d.kind(), 2 | 9 | 11 | 12),
                Lar => matches!(d.kind(), 1..=5 | 9 | 11 | 12),
                _ if long => matches!(d.kind(), 2 | 9 | 11),
                _ => matches!(d.kind(), 1..=3 | 9 | 11),
            };
            seen && right
        });
        if let Some(d) = found {
            match op {
                Lar => self.set(0, d.low >> 32 & 0x00f0_ff00)?,
                Lsl => self.set(0, d.limit().into())?,
                _ => {}
            }
        }
        self.set_flag(ZF, found.is_some());
        Ok(())
    }

    fn adjust_privilege(&mut self) -> Done {
        self.protected_only()?;
        let to = self.get_to_change(0)?;
        let from = self.get(1)?;
        let raise = to & 3 < from & 3;
        if raise {
            self.set(0, to & !3 | from & 3)?;
        }
        self.set_flag(ZF, raise);
        Ok(())
    }

    fn load_far_pointer(&mut self) -> Done {
        let (selector, offset) = self.far_pointer(self.insn.operands[1])?;
        let seg = match self.insn.op {
            Op::Les => ES,
            Op::Lds => DS,
            Op::Lss => SS,
            Op::Lfs => FS,
            _ => GS,
        };
        self.load_segment(seg as u8, selector)?;
        self.set(0, offset)
    }

    fn store_status_word(&mut self) -> Done {
        self.set(0, self.cpu.cr0)
    }

    /// LMSW reaches PE, MP, EM and TS, and cannot leave protected mode.
    fn load_status_word(&mut self) -> Done {
        self.privileged()?;
        let v = self.get(0)?;
        self.write_cr0(self.cpu.cr0 & !0xe | v & 0xf)
    }

    fn clear_task_switched(&mut self) -> Done {
        self.privileged()?;
        self.cpu.cr0 &= !CR0_TS;
        Ok(())
    }

    fn invalidate_page(&mut self) -> Done {
        self.privileged()?;
        let (seg, offset) = self.place()?;
        let at = self.linear(seg, offset);
        invlpg(self.cpu, self.mem, at)?;
        Ok(())
    }

    fn invalidate_pcid(&mut self) -> Done {
        self.privileged()?;
        let kind = self.get(0)?;
        let Operand::Mem { at, size } = self.insn.operands[1] else { return Err(Fault::Ud.into()) };
        let start = self.address(at.seg, self.offset(&at), size)?;
        let first = self.load(start, 8, Access::Read)?;
        let linear = self.load(start.wrapping_add(8), 8, Access::Read)?;
        invpcid(self.cpu, self.mem, kind, [first, linear])?;
        Ok(())
    }

    fn swap_gs(&mut self) -> Done {
        self.privileged()?;
        core::mem::swap(&mut self.cpu.seg[GS].base, &mut self.cpu.sys.kernel_gs_base);
        Ok(())
    }

    /// CLAC and STAC, which SMAP brings.
    fn supervisor_access(&mut self) -> Done {
        if self.cpu.cpl() != 0 {
            return Err(Fault::Ud.into());
        }
        self.set_flag(flags::AC, self.insn.op == Op::Stac);
        Ok(())
    }
}
