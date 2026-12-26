//! Exceptions and interrupts, delivered through the IVT or the IDT.

use super::segment::{null, Core, Stack};
use super::Stop;
use crate::flags::{self, mask};
use crate::insn::Op;
use crate::state::{Cpu, Fault, Memory, CS, SS};
use crate::sys::canonical;

/// Something that interrupts the program from outside its instructions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// What `step` answered with.
    Exception(Fault),
    /// From an interrupt controller. The caller asks first whether one may be taken: IF set, and
    /// `cpu.sys.inhibit` clear.
    Interrupt(u8),
    Nmi,
}

/// What kind of thing is being delivered.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    Exception,
    External,
    /// INT n, INT3 and INTO, which the gate's DPL can refuse.
    Software,
    /// INT1, which it cannot.
    Int1,
}

fn vector(f: Fault) -> u8 {
    match f {
        Fault::De => 0,
        Fault::Db => 1,
        Fault::Bp => 3,
        Fault::Of => 4,
        Fault::Br => 5,
        Fault::Ud => 6,
        Fault::Nm => 7,
        Fault::Df => 8,
        Fault::Ts(_) => 10,
        Fault::Np(_) => 11,
        Fault::Ss(_) => 12,
        Fault::Gp(_) => 13,
        Fault::Pf { .. } => 14,
        Fault::Mf => 16,
        Fault::Ac => 17,
        Fault::Xm => 19,
    }
}

fn error_code(f: Fault) -> Option<u32> {
    match f {
        Fault::Df | Fault::Ac => Some(0),
        Fault::Ts(c) | Fault::Np(c) | Fault::Ss(c) | Fault::Gp(c) | Fault::Pf { code: c, .. } => Some(c),
        _ => None,
    }
}

fn contributory(f: Fault) -> bool {
    matches!(f, Fault::De | Fault::Ts(_) | Fault::Np(_) | Fault::Ss(_) | Fault::Gp(_))
}

/// Whether a second fault, met while delivering the first, makes a double fault.
fn doubles(first: Fault, second: Fault) -> bool {
    let page = |f| matches!(f, Fault::Pf { .. });
    contributory(first) && contributory(second) || page(first) && (page(second) || contributory(second))
}

/// Deliver an event, with RIP where the handler is to return to. A fault met on the way is delivered
/// in its place, or as a double fault; one met delivering that shuts the processor down.
pub fn deliver(cpu: &mut Cpu, mem: &mut dyn Memory, event: Event) -> Result<(), Stop> {
    let mut event = event;
    loop {
        let (number, code, source, fault) = match event {
            Event::Exception(f) => (vector(f), error_code(f), Source::Exception, Some(f)),
            Event::Interrupt(n) => (n, None, Source::External, None),
            Event::Nmi => (2, None, Source::External, None),
        };
        if let Some(Fault::Pf { addr, .. }) = fault {
            cpu.cr2 = addr;
        }
        let keep = cpu.clone();
        let mut core = Core { cpu, mem, ext: 1 };
        match core.take(number, code, source) {
            Ok(()) => {
                cpu.sys.inhibit = false;
                return Ok(());
            }
            Err(stop) => {
                *cpu = keep;
                let Stop::Fault(second) = stop else { return Err(stop) };
                // CR2 is written as the fault happens, whatever becomes of it.
                if let Fault::Pf { addr, .. } = second {
                    cpu.cr2 = addr;
                }
                event = Event::Exception(match fault {
                    Some(Fault::Df) => return Err(Stop::Shutdown),
                    Some(first) if doubles(first, second) => Fault::Df,
                    _ => second,
                });
            }
        }
    }
}

impl Core<'_> {
    /// Enter the handler of a vector. On a fault the caller puts the processor back.
    pub fn take(&mut self, number: u8, code: Option<u32>, source: Source) -> Result<(), Stop> {
        // The flags saved for a fault have RF set, so that it resumes without a breakpoint.
        let trap = matches!(number, 1 | 3 | 4);
        let resume = if source == Source::Exception && !trap { flags::RF } else { 0 };
        let image = self.cpu.flags & !flags::VM | resume;
        if self.real() {
            self.real_vector(number, image)
        } else if self.long_mode_active() {
            self.long_gate(number, code, source, image)
        } else {
            self.protected_gate(number, code, source, image)
        }
    }

    fn real_vector(&mut self, number: u8, image: u64) -> Result<(), Stop> {
        let offset = u64::from(number) * 4;
        if offset + 3 > u64::from(self.cpu.sys.idtr.limit) {
            return Err(Fault::Gp(0).into());
        }
        let entry = self.system_read(self.cpu.sys.idtr.base, offset, 4)?;
        let mut stack = self.stack();
        for v in [image, self.cpu.seg[CS].selector.into(), self.cpu.rip] {
            stack.push(self, 2, v)?;
        }
        stack.commit(self.cpu);
        self.cpu.flags &= !(flags::IF | flags::TF | flags::AC | flags::RF);
        self.load_real_code((entry >> 16) as u16);
        self.enter_at(entry & 0xffff)
    }

    /// The error code that names an IDT entry.
    fn idt_code(&self, number: u8) -> u32 {
        (u32::from(number) * 8 + 2) | self.ext
    }

    fn protected_gate(&mut self, number: u8, code: Option<u32>, source: Source, image: u64) -> Result<(), Stop> {
        if source == Source::Software {
            self.ext = 0;
        }
        let bad = Fault::Gp(self.idt_code(number));
        let offset = u64::from(number) * 8;
        if offset + 7 > u64::from(self.cpu.sys.idtr.limit) {
            return Err(bad.into());
        }
        let gate = self.system_read(self.cpu.sys.idtr.base, offset, 8)?;
        let kind = (gate >> 40) as u32 & 0x1f;
        let cpl = self.cpu.cpl();
        if !matches!(kind, 5..=7 | 14 | 15) || (source == Source::Software && ((gate >> 45) as u8 & 3) < cpl) {
            return Err(bad.into());
        }
        if gate >> 47 & 1 == 0 {
            return Err(Fault::Np(self.idt_code(number)).into());
        }
        if kind == 5 {
            return Err(Stop::Unsupported(Op::Int));
        }
        let selector = (gate >> 16) as u16;
        if selector & 0xfffc == 0 {
            return Err(Fault::Gp(self.ext).into());
        }
        let d = self.descriptor(selector, Fault::Gp)?;
        if !d.code() || d.dpl() > cpl {
            return Err(self.gp(selector));
        }
        if !d.present() {
            return Err(Fault::Np(self.code_of(selector)).into());
        }
        let (size, target) = if kind & 8 != 0 { (4, gate & 0xffff | (gate >> 48) << 16) } else { (2, gate & 0xffff) };
        let level = if d.conforming() { cpl } else { d.dpl() };
        let old_cs = u64::from(self.cpu.seg[CS].selector);
        let ip = self.cpu.rip;
        let mut stack = if level < cpl {
            let old_ss = u64::from(self.cpu.seg[SS].selector);
            let old_sp = self.stack().sp;
            let (new_ss, ss, sp) = self.inner_stack(level)?;
            self.load_code(d, level)?;
            self.cpu.seg[SS] = ss;
            let mut stack = Stack::inner(new_ss, &ss, sp);
            stack.push(self, size, old_ss)?;
            stack.push(self, size, old_sp)?;
            stack
        } else {
            let stack = self.stack();
            self.load_code(d, level)?;
            stack
        };
        for v in [image, old_cs, ip] {
            stack.push(self, size, v)?;
        }
        if let Some(code) = code {
            stack.push(self, size, code.into())?;
        }
        stack.commit(self.cpu);
        self.gate_flags(kind);
        self.enter_at(target & mask(size))
    }

    fn long_gate(&mut self, number: u8, code: Option<u32>, source: Source, image: u64) -> Result<(), Stop> {
        if source == Source::Software {
            self.ext = 0;
        }
        let bad = Fault::Gp(self.idt_code(number));
        let offset = u64::from(number) * 16;
        if offset + 15 > u64::from(self.cpu.sys.idtr.limit) {
            return Err(bad.into());
        }
        let gate = self.system_read(self.cpu.sys.idtr.base, offset, 8)?;
        let high = self.system_read(self.cpu.sys.idtr.base, offset + 8, 8)?;
        let kind = (gate >> 40) as u32 & 0x1f;
        let cpl = self.cpu.cpl();
        if !matches!(kind, 14 | 15) || (source == Source::Software && ((gate >> 45) as u8 & 3) < cpl) {
            return Err(bad.into());
        }
        if gate >> 47 & 1 == 0 {
            return Err(Fault::Np(self.idt_code(number)).into());
        }
        let selector = (gate >> 16) as u16;
        if selector & 0xfffc == 0 {
            return Err(Fault::Gp(self.ext).into());
        }
        let d = self.descriptor(selector, Fault::Gp)?;
        if !d.code() || d.dpl() > cpl || !d.long() || d.big() {
            return Err(self.gp(selector));
        }
        if !d.present() {
            return Err(Fault::Np(self.code_of(selector)).into());
        }
        let level = if d.conforming() { cpl } else { d.dpl() };
        let ist = (gate >> 32) & 7;
        let old_ss = u64::from(self.cpu.seg[SS].selector);
        let old_sp = self.cpu.gpr[crate::state::RSP];
        let old_cs = u64::from(self.cpu.seg[CS].selector);
        let ip = self.cpu.rip;
        let sp = if ist != 0 {
            self.tss(36 + 8 * (ist - 1), 8)?
        } else if level < cpl {
            self.tss(4 + 8 * u64::from(level), 8)?
        } else {
            old_sp
        };
        if !canonical(sp) {
            return Err(Fault::Ss(self.ext).into());
        }
        self.load_code(d, level)?;
        if level < cpl {
            self.cpu.seg[SS] = null(level.into());
        }
        // The frame starts on 16 bytes wherever the stack was.
        let mut stack = Stack::flat(sp & !15);
        for v in [old_ss, old_sp, image, old_cs, ip] {
            stack.push(self, 8, v)?;
        }
        if let Some(code) = code {
            stack.push(self, 8, code.into())?;
        }
        stack.commit(self.cpu);
        self.gate_flags(kind);
        self.enter_at(gate & 0xffff | (gate >> 48) << 16 | (high & mask(4)) << 32)
    }

    /// An interrupt gate, of even type, also masks interrupts.
    fn gate_flags(&mut self, kind: u32) {
        self.cpu.flags &= !(flags::TF | flags::NT | flags::RF | flags::VM);
        if kind & 1 == 0 {
            self.cpu.flags &= !flags::IF;
        }
    }
}
