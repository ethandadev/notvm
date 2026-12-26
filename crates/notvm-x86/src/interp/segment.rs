//! Descriptors, the loading of segment registers, the TSS and stacks: what far transfers and
//! interrupt delivery are built from.

use super::{Done, Step, Stop};
use crate::flags::mask;
use crate::mmu::within_limit;
use crate::state::{Access, Cpu, Fault, Memory, Mode, Segment, CS, DS, ES, FS, GS, RSP, SS};
use crate::sys::{attr, canonical};

/// The processor and its memory, outside any one instruction.
pub(super) struct Core<'a> {
    pub cpu: &'a mut Cpu,
    pub mem: &'a mut dyn Memory,
    /// The EXT bit of an error code: set while an event from outside the program is delivered.
    pub ext: u32,
}

/// A descriptor as read from the GDT or LDT.
#[derive(Clone, Copy)]
pub(super) struct Descriptor {
    pub selector: u16,
    /// Where it lies.
    pub at: u64,
    pub low: u64,
}

impl Descriptor {
    pub fn rights(&self) -> u32 {
        (self.low >> 40) as u32 & 0xf0ff
    }

    pub fn kind(&self) -> u32 {
        self.rights() & attr::TYPE
    }

    /// Type and S together, as gates and system segments are told apart.
    pub fn system_kind(&self) -> u32 {
        self.rights() & (attr::TYPE | attr::S)
    }

    pub fn dpl(&self) -> u8 {
        (self.rights() >> attr::DPL_SHIFT) as u8 & 3
    }

    pub fn present(&self) -> bool {
        self.rights() & attr::P != 0
    }

    pub fn code_or_data(&self) -> bool {
        self.rights() & attr::S != 0
    }

    pub fn code(&self) -> bool {
        self.code_or_data() && self.kind() & 8 != 0
    }

    pub fn conforming(&self) -> bool {
        self.code() && self.kind() & 4 != 0
    }

    pub fn writable_data(&self) -> bool {
        self.code_or_data() && self.kind() & 0xa == 2
    }

    pub fn readable(&self) -> bool {
        self.code_or_data() && (self.kind() & 8 == 0 || self.kind() & 2 != 0)
    }

    pub fn long(&self) -> bool {
        self.rights() & attr::L != 0
    }

    pub fn big(&self) -> bool {
        self.rights() & attr::DB != 0
    }

    pub fn base(&self) -> u64 {
        (self.low >> 16) & 0xff_ffff | (self.low >> 56) << 24
    }

    pub fn limit(&self) -> u32 {
        let raw = (self.low & 0xffff | (self.low >> 32) & 0xf_0000) as u32;
        if self.rights() & attr::G != 0 {
            raw << 12 | 0xfff
        } else {
            raw
        }
    }

    pub fn segment(&self, selector: u16) -> Segment {
        Segment {
            selector,
            base: self.base(),
            limit: self.limit(),
            big: self.big(),
            long: self.long(),
            // Of a data segment only: in code the same bit says conforming.
            expand_down: self.code_or_data() && self.kind() & 0xc == 4,
            attr: self.rights(),
        }
    }
}

/// What a null selector leaves behind.
pub(super) fn null(selector: u16) -> Segment {
    Segment { selector, attr: attr::UNUSABLE, ..Segment::default() }
}

/// A stack being pushed or popped, whose pointer reaches RSP only when `commit` is called.
#[derive(Clone, Copy)]
pub(super) struct Stack {
    /// The segment it is in; the 64-bit stack's holds nothing and is not asked.
    segment: Segment,
    pub sp: u64,
    /// 2, 4 or 8 bytes of RSP are in use.
    width: u8,
    /// What #SS names when a push finds no room: the selector of a stack just switched to.
    code: u32,
}

impl Stack {
    pub fn new(segment: &Segment, sp: u64) -> Stack {
        Stack { segment: *segment, sp, width: if segment.big { 4 } else { 2 }, code: 0 }
    }

    /// The 64-bit stack, which has no base.
    pub fn flat(sp: u64) -> Stack {
        Stack { segment: Segment::default(), sp, width: 8, code: 0 }
    }

    /// The stack of a more privileged level, taken from the TSS.
    pub fn inner(selector: u16, segment: &Segment, sp: u64) -> Stack {
        Stack { code: u32::from(selector & 0xfffc), ..Stack::new(segment, sp) }
    }

    /// Where the next `size` bytes are, if the stack reaches them.
    fn address(&self, size: u8) -> Option<u64> {
        if self.width == 8 {
            canonical(self.sp).then_some(self.sp)
        } else {
            let offset = self.sp & mask(self.width);
            within_limit(&self.segment, offset, size).then(|| self.segment.base.wrapping_add(offset) & mask(4))
        }
    }

    pub fn push(&mut self, core: &mut Core, size: u8, value: u64) -> Result<(), Fault> {
        self.sp = self.sp.wrapping_sub(size.into());
        let at = self.address(size).ok_or(Fault::Ss(self.code | core.ext))?;
        core.mem.write(core.cpu, at, size, value & mask(size), Access::Write)
    }

    pub fn pop(&mut self, core: &mut Core, size: u8) -> Result<u64, Fault> {
        let at = self.address(size).ok_or(Fault::Ss(core.ext))?;
        let v = core.mem.read(core.cpu, at, size, Access::Read)?;
        self.sp = self.sp.wrapping_add(size.into());
        Ok(v)
    }

    pub fn commit(&self, cpu: &mut Cpu) {
        let r = &mut cpu.gpr[RSP];
        *r = match self.width {
            2 => *r & !0xffff | self.sp & 0xffff,
            4 => self.sp & mask(4),
            _ => self.sp,
        };
    }
}

impl Core<'_> {
    pub fn long_mode_active(&self) -> bool {
        self.cpu.efer & (1 << 10) != 0
    }

    pub fn real(&self) -> bool {
        self.cpu.cr0 & 1 == 0
    }

    /// The stack in use, by the mode the processor is in now.
    pub fn stack(&self) -> Stack {
        if self.cpu.mode() == Mode::Long64 {
            Stack::flat(self.cpu.gpr[RSP])
        } else {
            Stack::new(&self.cpu.seg[SS], self.cpu.gpr[RSP])
        }
    }

    /// The error code that names a selector.
    pub fn code_of(&self, selector: u16) -> u32 {
        u32::from(selector & 0xfffc) | self.ext
    }

    pub fn gp(&self, selector: u16) -> Stop {
        Fault::Gp(self.code_of(selector)).into()
    }

    /// A linear address inside a system structure.
    fn within(&self, base: u64, offset: u64) -> u64 {
        let at = base.wrapping_add(offset);
        if self.long_mode_active() {
            at
        } else {
            at & mask(4)
        }
    }

    pub fn system_read(&mut self, base: u64, offset: u64, size: u8) -> Result<u64, Fault> {
        let at = self.within(base, offset);
        self.mem.read(self.cpu, at, size, Access::SystemRead)
    }

    /// The descriptor a selector names, or nothing if it lies outside its table.
    pub fn lookup(&mut self, selector: u16) -> Result<Option<Descriptor>, Fault> {
        let (base, limit) = if selector & 4 == 0 {
            (self.cpu.sys.gdtr.base, u32::from(self.cpu.sys.gdtr.limit))
        } else if self.cpu.sys.ldtr.attr & attr::P != 0 {
            (self.cpu.sys.ldtr.base, self.cpu.sys.ldtr.limit)
        } else {
            return Ok(None);
        };
        let offset = u32::from(selector & !7);
        if offset + 7 > limit {
            return Ok(None);
        }
        let low = self.system_read(base, offset.into(), 8)?;
        Ok(Some(Descriptor { selector, at: self.within(base, offset.into()), low }))
    }

    /// The same, where an index outside the table is a fault.
    pub fn descriptor(&mut self, selector: u16, fault: fn(u32) -> Fault) -> Result<Descriptor, Stop> {
        let found = self.lookup(selector)?;
        found.ok_or_else(|| fault(self.code_of(selector)).into())
    }

    /// The upper half of a system descriptor or call gate in long mode, which takes two entries.
    pub fn upper(&mut self, d: &Descriptor) -> Result<u64, Stop> {
        let limit = if d.selector & 4 == 0 { u32::from(self.cpu.sys.gdtr.limit) } else { self.cpu.sys.ldtr.limit };
        if u32::from(d.selector & !7) + 15 > limit {
            return Err(self.gp(d.selector));
        }
        let high = self.system_read(d.at, 8, 8)?;
        if (high >> 40) & 0x1f != 0 {
            return Err(self.gp(d.selector));
        }
        Ok(high)
    }

    /// Set a bit of a descriptor's type, in memory and in the copy: accessed, or a TSS's busy.
    pub fn set_type_bit(&mut self, d: &mut Descriptor, bit: u64) -> Result<(), Fault> {
        if d.low & bit << 40 == 0 {
            d.low |= bit << 40;
            let at = self.within(d.at, 5);
            self.mem.write(self.cpu, at, 1, d.low >> 40 & 0xff, Access::SystemWrite)?;
        }
        Ok(())
    }

    /// Load any segment register but CS.
    pub fn load_data(&mut self, n: usize, selector: u16) -> Result<(), Stop> {
        if self.real() {
            let s = &mut self.cpu.seg[n];
            s.selector = selector;
            s.base = u64::from(selector) << 4;
            s.attr &= !attr::UNUSABLE;
            return Ok(());
        }
        let cpl = self.cpu.cpl();
        let rpl = (selector & 3) as u8;
        let loaded = if n == SS {
            let long = self.cpu.mode() == Mode::Long64;
            self.stack_segment(selector, cpl, long, Fault::Gp)?
        } else if selector & 0xfffc == 0 {
            null(selector)
        } else {
            let mut d = self.descriptor(selector, Fault::Gp)?;
            let privileged = !d.conforming() && d.dpl() < cpl.max(rpl);
            if !d.readable() || privileged {
                return Err(self.gp(selector));
            }
            if !d.present() {
                return Err(Fault::Np(self.code_of(selector)).into());
            }
            self.set_type_bit(&mut d, 1)?;
            d.segment(selector)
        };
        self.cpu.seg[n] = loaded;
        Ok(())
    }

    /// Check a selector for SS at a privilege level. `fault` is what a bad one raises: #GP for a
    /// load, #TS for one taken from a TSS. A null one is allowed only in 64-bit code below ring 3.
    pub fn stack_segment(
        &mut self,
        selector: u16,
        cpl: u8,
        long: bool,
        fault: fn(u32) -> Fault,
    ) -> Result<Segment, Stop> {
        let rpl = (selector & 3) as u8;
        if selector & 0xfffc == 0 {
            if long && cpl != 3 && rpl == cpl {
                return Ok(null(selector));
            }
            return Err(fault(self.ext).into());
        }
        let mut d = self.descriptor(selector, fault)?;
        if rpl != cpl || d.dpl() != cpl || !d.writable_data() {
            return Err(fault(self.code_of(selector)).into());
        }
        if !d.present() {
            return Err(Fault::Ss(self.code_of(selector)).into());
        }
        self.set_type_bit(&mut d, 1)?;
        Ok(d.segment(selector))
    }

    /// Put a code segment in CS at a privilege level.
    pub fn load_code(&mut self, mut d: Descriptor, cpl: u8) -> Result<(), Stop> {
        self.set_type_bit(&mut d, 1)?;
        let mut s = d.segment(d.selector & !3 | u16::from(cpl));
        // L means nothing outside long mode.
        s.long &= self.long_mode_active();
        self.cpu.seg[CS] = s;
        Ok(())
    }

    /// CS in real mode: the selector and the base change, the rest stays.
    pub fn load_real_code(&mut self, selector: u16) {
        let s = &mut self.cpu.seg[CS];
        s.selector = selector;
        s.base = u64::from(selector) << 4;
        s.long = false;
    }

    /// Set RIP to an offset in the code segment just loaded, which must hold it.
    pub fn enter_at(&mut self, offset: u64) -> Result<(), Stop> {
        let cs = &self.cpu.seg[CS];
        let inside = if cs.long { canonical(offset) } else { offset <= u64::from(cs.limit) };
        if !inside {
            return Err(Fault::Gp(self.ext).into());
        }
        self.cpu.rip = offset;
        Ok(())
    }

    /// A field of the current TSS.
    pub fn tss(&mut self, offset: u64, size: u8) -> Result<u64, Stop> {
        let tr = self.cpu.sys.tr;
        if offset + u64::from(size) - 1 > u64::from(tr.limit) {
            return Err(Fault::Ts(self.code_of(tr.selector)).into());
        }
        Ok(self.system_read(tr.base, offset, size)?)
    }

    /// The stack the TSS gives a more privileged level, outside long mode: its segment and pointer.
    pub fn inner_stack(&mut self, level: u8) -> Result<(u16, Segment, u64), Stop> {
        // Bit 3 of the type tells a 32-bit TSS from a 16-bit one.
        let wide = self.cpu.sys.tr.attr & 8 != 0;
        let level64 = u64::from(level);
        let (selector, sp) = if wide {
            let sp = self.tss(4 + 8 * level64, 4)?;
            (self.tss(8 + 8 * level64, 2)? as u16, sp)
        } else {
            let sp = self.tss(2 + 4 * level64, 2)?;
            (self.tss(4 + 4 * level64, 2)? as u16, sp)
        };
        let segment = self.stack_segment(selector, level, false, Fault::Ts)?;
        Ok((selector, segment, sp))
    }

    /// After a return to an outer level, a data segment it may not use is made null.
    pub fn drop_privileged_segments(&mut self) {
        let cpl = self.cpu.cpl();
        for n in [ES, DS, FS, GS] {
            // FS and GS keep the base WRMSR or SWAPGS gave them under a null selector.
            if n >= FS && self.cpu.seg[n].selector & 0xfffc == 0 {
                continue;
            }
            let rights = self.cpu.seg[n].attr;
            let conforming = rights & (attr::S | 0xc) == attr::S | 0xc;
            if !conforming && ((rights >> attr::DPL_SHIFT) as u8 & 3) < cpl {
                self.cpu.seg[n] = null(0);
            }
        }
    }
}

impl Step<'_> {
    pub(super) fn core(&mut self) -> Core<'_> {
        Core { cpu: self.cpu, mem: self.mem, ext: 0 }
    }

    /// MOV, POP and the far loads into a segment register.
    pub(super) fn load_segment(&mut self, n: u8, selector: u16) -> Done {
        self.core().load_data(n.into(), selector)?;
        // No interrupt comes between a load of SS and the instruction after it.
        if usize::from(n) == SS {
            self.cpu.sys.inhibit = true;
        }
        Ok(())
    }
}
