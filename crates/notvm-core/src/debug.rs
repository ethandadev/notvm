//! Holding the processors for a debugger, and doing what it asks of them.
//!
//! A processor's registers can only be read and written on its own thread, so the debugger leaves its requests here
//! and each processor's thread, held, does them and leaves the answer. While a debugger is attached the guest's debug
//! exceptions come to us: a breakpoint instruction the debugger put in, or a single step it asked for, stops every
//! processor; one the guest put in itself is handed back to the guest as if nothing were between them.
//!
//! Nothing here exists unless notvm is started with `--gdb`.

use crate::emulate::Translation;
use crate::mem::GuestRam;
use notvm_hv::ffi::*;
use notvm_hv::state::debug_counts;
use notvm_hv::Vcpu;
use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// `brk #0`, which debuggers put in for a breakpoint on arm64.
pub const BREAKPOINT: [u8; 4] = 0xd420_0000u32.to_le_bytes();

/// The system registers a debugger is shown besides the general ones, by name, for looking into a kernel.
pub const SYSTEM: [(&str, u16); 13] = [
    ("sp_el0", HV_SYS_REG_SP_EL0),
    ("sp_el1", HV_SYS_REG_SP_EL1),
    ("elr_el1", HV_SYS_REG_ELR_EL1),
    ("spsr_el1", HV_SYS_REG_SPSR_EL1),
    ("esr_el1", HV_SYS_REG_ESR_EL1),
    ("far_el1", HV_SYS_REG_FAR_EL1),
    ("vbar_el1", HV_SYS_REG_VBAR_EL1),
    ("sctlr_el1", HV_SYS_REG_SCTLR_EL1),
    ("tcr_el1", HV_SYS_REG_TCR_EL1),
    ("ttbr0_el1", HV_SYS_REG_TTBR0_EL1),
    ("ttbr1_el1", HV_SYS_REG_TTBR1_EL1),
    ("mair_el1", HV_SYS_REG_MAIR_EL1),
    ("tpidr_el1", HV_SYS_REG_TPIDR_EL1),
];

/// MDSCR_EL1.MDE: breakpoints and watchpoints raise exceptions.
const MDE: u64 = 1 << 15;
/// In both kinds of control register: enabled, at EL1 and EL0.
const ENABLED: u64 = 0b111;

/// What a hardware breakpoint or watchpoint stops at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Execute,
    Write,
    Read,
    /// Either of reading and writing.
    Any,
}

/// A breakpoint or watchpoint the processor holds itself, at a virtual address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Point {
    access: Access,
    address: u64,
    len: u64,
}

impl Point {
    /// The value and control registers it takes, or None if the processor cannot be told of it. A breakpoint is of
    /// one instruction. A watchpoint takes one pair for a range that is a power of two of at least 16 bytes and
    /// aligned to its size, and otherwise one for each doubleword it touches, up to 64 bytes.
    fn registers(&self) -> Option<Vec<(u64, u64)>> {
        let Point { access, address, len } = *self;
        let end = address.checked_add(len)?;
        let kind = match access {
            Access::Execute => return (address % 4 == 0).then(|| vec![(address, ENABLED | 0xf << 5)]),
            Access::Read => 1,
            Access::Write => 2,
            Access::Any => 3,
        };
        let control = ENABLED | kind << 3;
        if len.is_power_of_two() && (16..=1 << 31).contains(&len) && address % len == 0 {
            return Some(vec![(address, control | 0xff << 5 | u64::from(len.trailing_zeros()) << 24)]);
        }
        if len == 0 || len > 64 {
            return None;
        }
        let pairs = (address & !7..end).step_by(8).map(|at| {
            let bytes = (0..8).filter(|i| (address..end).contains(&(at + i))).fold(0u64, |all, i| all | 1 << i);
            (at, control | bytes << 5)
        });
        Some(pairs.collect())
    }

    /// Whether an access that faulted at `address` can have been to it. The address is of the access, which may
    /// begin before what is watched: by up to 64 bytes, which `DC ZVA` writes.
    fn near(&self, address: u64) -> bool {
        address < self.address.saturating_add(self.len).saturating_add(7) && self.address < address.saturating_add(64)
    }
}

/// The guest's own debug registers while the debugger's points are in the processor's: what they held before, and
/// what the guest has written since. They go back into the processor once the points are gone.
#[derive(Default)]
struct Own {
    breakpoints: Vec<(u64, u64)>,
    watchpoints: Vec<(u64, u64)>,
    mdscr: u64,
}

impl Own {
    /// The one the hypervisor calls `reg`, if the processor has it.
    fn register(&mut self, reg: u16) -> Option<&mut u64> {
        if reg == HV_SYS_REG_MDSCR_EL1 {
            return Some(&mut self.mdscr);
        }
        let at = usize::from(reg.checked_sub(HV_SYS_REG_DBGBVR0_EL1 & !7)?);
        let n = at / 8;
        match HV_SYS_REG_DBGBVR0_EL1 & !7 | (at % 8) as u16 {
            HV_SYS_REG_DBGBVR0_EL1 => self.breakpoints.get_mut(n).map(|p| &mut p.0),
            HV_SYS_REG_DBGBCR0_EL1 => self.breakpoints.get_mut(n).map(|p| &mut p.1),
            HV_SYS_REG_DBGWVR0_EL1 => self.watchpoints.get_mut(n).map(|p| &mut p.0),
            HV_SYS_REG_DBGWCR0_EL1 => self.watchpoints.get_mut(n).map(|p| &mut p.1),
            _ => None,
        }
    }
}

/// Read `count` pairs of registers from the pair `first` on.
fn pairs(vcpu: &Vcpu, first: (u16, u16), count: usize) -> Vec<(u64, u64)> {
    let get = |reg| vcpu.get_sys_reg(reg).unwrap_or(0);
    (0..count as u16).map(|n| (get(first.0 + 8 * n), get(first.1 + 8 * n))).collect()
}

/// Write `count` pairs of registers from the pair `first` on: what is in `values`, and off for the rest.
fn set_pairs(vcpu: &Vcpu, first: (u16, u16), count: usize, values: &[(u64, u64)]) -> Result<(), notvm_hv::HvError> {
    for n in 0..count {
        let (value, control) = values.get(n).copied().unwrap_or_default();
        vcpu.set_sys_reg(first.0 + 8 * n as u16, value)?;
        vcpu.set_sys_reg(first.1 + 8 * n as u16, control)?;
    }
    Ok(())
}

/// PSTATE bits.
const SS: u64 = 1 << 21;
const PAN: u64 = 1 << 22;
const SSBS: u64 = 1 << 12;
const IRQ: u64 = 1 << 7;
const FIQ: u64 = 1 << 6;

/// One register, as a debugger names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reg {
    X(u8),
    /// The stack pointer of the current exception level: SP_EL1 at EL1h, SP_EL0 otherwise.
    Sp,
    Pc,
    Cpsr,
    V(u8),
    Fpsr,
    Fpcr,
    /// One of [`SYSTEM`].
    Sys(u16),
}

/// What one processor holds that a debugger shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Registers {
    pub x: [u64; 31],
    pub sp: u64,
    pub pc: u64,
    pub cpsr: u64,
    pub v: [[u8; 16]; 32],
    pub fpsr: u64,
    pub fpcr: u64,
    /// In the order of [`SYSTEM`].
    pub sys: [u64; SYSTEM.len()],
}

impl Default for Registers {
    fn default() -> Registers {
        Registers { x: [0; 31], sp: 0, pc: 0, cpsr: 0, v: [[0; 16]; 32], fpsr: 0, fpcr: 0, sys: [0; SYSTEM.len()] }
    }
}

impl Registers {
    pub fn system(&self, reg: u16) -> u64 {
        SYSTEM.iter().position(|&(_, r)| r == reg).map_or(0, |i| self.sys[i])
    }

    /// How this processor turns virtual addresses into physical ones.
    pub fn translation(&self) -> Translation {
        Translation {
            sctlr: self.system(HV_SYS_REG_SCTLR_EL1),
            tcr: self.system(HV_SYS_REG_TCR_EL1),
            ttbr0: self.system(HV_SYS_REG_TTBR0_EL1),
            ttbr1: self.system(HV_SYS_REG_TTBR1_EL1),
        }
    }

    fn read(vcpu: &Vcpu) -> Result<Registers, String> {
        let e = |e: notvm_hv::HvError| e.to_string();
        let mut r = Registers::default();
        for (n, x) in r.x.iter_mut().enumerate() {
            *x = vcpu.get_reg(HV_REG_X0 + n as u32).map_err(e)?;
        }
        r.pc = vcpu.get_reg(HV_REG_PC).map_err(e)?;
        r.cpsr = vcpu.get_reg(HV_REG_CPSR).map_err(e)?;
        r.fpsr = vcpu.get_reg(HV_REG_FPSR).map_err(e)?;
        r.fpcr = vcpu.get_reg(HV_REG_FPCR).map_err(e)?;
        for (n, v) in r.v.iter_mut().enumerate() {
            *v = notvm_hv::state::vector(vcpu, n as u32).map_err(e)?;
        }
        for (value, &(_, reg)) in r.sys.iter_mut().zip(&SYSTEM) {
            *value = vcpu.get_sys_reg(reg).map_err(e)?;
        }
        r.sp = r.system(stack_pointer(r.cpsr));
        Ok(r)
    }
}

/// The system register that is SP at the exception level and stack selection of `cpsr`.
fn stack_pointer(cpsr: u64) -> u16 {
    if cpsr & 0xf == 0b0101 {
        HV_SYS_REG_SP_EL1
    } else {
        HV_SYS_REG_SP_EL0
    }
}

fn write(vcpu: &Vcpu, writes: &[(Reg, u128)]) -> Result<(), String> {
    let e = |e: notvm_hv::HvError| e.to_string();
    for &(reg, value) in writes {
        let low = value as u64;
        match reg {
            Reg::X(n) if n < 31 => vcpu.set_reg(HV_REG_X0 + u32::from(n), low),
            Reg::Pc => vcpu.set_reg(HV_REG_PC, low),
            Reg::Cpsr => vcpu.set_reg(HV_REG_CPSR, low),
            Reg::Fpsr => vcpu.set_reg(HV_REG_FPSR, low),
            Reg::Fpcr => vcpu.set_reg(HV_REG_FPCR, low),
            Reg::Sp => {
                let cpsr = vcpu.get_reg(HV_REG_CPSR).map_err(e)?;
                vcpu.set_sys_reg(stack_pointer(cpsr), low)
            }
            Reg::V(n) if n < 32 => notvm_hv::state::set_vector(vcpu, u32::from(n), &value.to_le_bytes()),
            Reg::Sys(r) if SYSTEM.iter().any(|&(_, s)| s == r) => vcpu.set_sys_reg(r, low),
            _ => return Err(format!("no register {reg:?}")),
        }
        .map_err(e)?;
    }
    Ok(())
}

/// Why the processors stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The debugger asked them to.
    Interrupted,
    /// A processor came to one of the debugger's breakpoints.
    Breakpoint,
    /// The processor the debugger stepped has done its instruction.
    Step,
    /// A processor is about to touch what one of the debugger's watchpoints, of this kind, is on.
    Watchpoint(Access, u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stop {
    pub cpu: usize,
    pub why: Why,
}

enum Ask {
    Read,
    Write(Vec<(Reg, u128)>),
}

enum Answer {
    Read(Result<Box<Registers>, String>),
    Written(Result<(), String>),
}

/// A single step set up on a processor, and what it changed to do it.
struct Armed {
    pc: u64,
    /// The interrupt masks before the step, which masks them so as not to step into an interrupt handler.
    masks: u64,
    mdscr: u64,
    /// The instruction stepped, if it could be read.
    instruction: Option<u32>,
}

#[derive(Default)]
struct Cpu {
    /// Running, rather than switched off by the guest or not yet switched on.
    online: bool,
    /// Held where the debugger can ask things of it.
    parked: bool,
    ask: Option<Ask>,
    answer: Option<Answer>,
    /// Whether its debug exceptions come to us.
    trapping: bool,
    armed: Option<Armed>,
    /// Set while its debug registers hold the debugger's points.
    own: Option<Own>,
}

struct Breakpoint {
    physical: u64,
    /// What the breakpoint instruction replaced.
    original: [u8; 4],
}

struct State {
    /// Debug exceptions come to us while a debugger is attached.
    attached: bool,
    /// No debugger may attach: the machine is being suspended.
    shut_out: bool,
    /// Every processor is to stay held.
    halted: bool,
    /// While not halted, only this processor runs, for one instruction.
    step: Option<usize>,
    /// The first reason to stop since the processors were last set going.
    stop: Option<Stop>,
    cpus: Vec<Cpu>,
    /// By the address the debugger gave.
    breakpoints: BTreeMap<u64, Breakpoint>,
    /// The hardware's ones.
    points: Vec<Point>,
    /// How many register pairs for breakpoints and for watchpoints a processor has.
    registers: (usize, usize),
}

pub struct Debugger {
    state: Mutex<State>,
    /// Told of every change, to the processors and to the debugger.
    changed: Condvar,
    ram: Arc<GuestRam>,
}

extern "C" {
    fn sys_icache_invalidate(start: *mut std::ffi::c_void, len: usize);
}

impl Debugger {
    /// For a machine of `cpus` processors. `halted`: they wait for the debugger before running at all.
    pub fn new(cpus: usize, ram: Arc<GuestRam>, halted: bool) -> Debugger {
        let state = State {
            attached: halted,
            shut_out: false,
            halted,
            step: None,
            stop: halted.then_some(Stop { cpu: 0, why: Why::Interrupted }),
            cpus: (0..cpus).map(|_| Cpu::default()).collect(),
            breakpoints: BTreeMap::new(),
            points: Vec::new(),
            // What the architecture promises, until a processor says.
            registers: (2, 2),
        };
        Debugger { state: Mutex::new(state), changed: Condvar::new(), ram }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Wait for a change, but not for long.
    fn wait<'a>(&self, state: MutexGuard<'a, State>, at_most: Duration) -> MutexGuard<'a, State> {
        self.changed.wait_timeout(state, at_most).unwrap_or_else(|e| e.into_inner()).0
    }

    // What the debugger does. The machine holds and releases the processors; these say what holding means.

    /// Debug exceptions come to us from now on, or no longer.
    pub fn set_attached(&self, on: bool) {
        self.lock().attached = on;
        self.changed.notify_all();
    }

    /// Every processor is to stop. The machine makes them exit to see it.
    pub fn halt(&self) {
        let mut s = self.lock();
        s.halted = true;
        s.step = None;
        self.changed.notify_all();
    }

    /// Set them going: all of them, or with `step` only that one, for one instruction.
    pub fn resume(&self, step: Option<usize>) {
        let mut s = self.lock();
        s.halted = false;
        s.step = step;
        s.stop = None;
        self.changed.notify_all();
    }

    /// A debugger attaches, unless the machine is being suspended. False if it may not.
    pub fn attach(&self) -> bool {
        let mut s = self.lock();
        if s.shut_out {
            return false;
        }
        s.attached = true;
        self.changed.notify_all();
        true
    }

    /// No debugger may attach from now on, until [`Debugger::let_in`]: the machine is being suspended, and the
    /// breakpoints it put in memory would be saved with it. Fails if one is attached already.
    pub fn shut_out(&self) -> Result<(), String> {
        let mut s = self.lock();
        if s.attached {
            return Err("a debugger is attached; detach it first".into());
        }
        s.shut_out = true;
        Ok(())
    }

    pub fn let_in(&self) {
        self.lock().shut_out = false;
    }

    pub fn is_attached(&self) -> bool {
        self.lock().attached
    }

    pub fn is_halted(&self) -> bool {
        self.lock().halted
    }

    /// The processors that are switched on.
    pub fn online(&self) -> Vec<usize> {
        self.lock().cpus.iter().enumerate().filter(|(_, c)| c.online).map(|(i, _)| i).collect()
    }

    /// Wait until every processor that is on is held, and at least one is on. False if they are not by `deadline`.
    pub fn wait_parked(&self, deadline: Instant) -> bool {
        let mut s = self.lock();
        loop {
            let on = s.cpus.iter().filter(|c| c.online);
            if s.cpus.iter().any(|c| c.online) && on.clone().all(|c| c.parked) {
                return true;
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()) else { return false };
            s = self.wait(s, left.min(Duration::from_millis(5)));
        }
    }

    /// Why they stopped, waiting at most `at_most` for a reason.
    pub fn wait_stop(&self, at_most: Duration) -> Option<Stop> {
        let deadline = Instant::now() + at_most;
        let mut s = self.lock();
        loop {
            if let Some(stop) = s.stop {
                return Some(stop);
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            s = self.wait(s, left);
        }
    }

    /// Note that the debugger stopped them itself, if nothing else has.
    pub fn interrupted(&self, cpu: usize) -> Stop {
        *self.lock().stop.get_or_insert(Stop { cpu, why: Why::Interrupted })
    }

    fn ask(&self, cpu: usize, ask: Ask) -> Result<Answer, String> {
        let mut s = self.lock();
        let c = s.cpus.get_mut(cpu).ok_or("no such processor")?;
        if !(c.online && c.parked) {
            return Err("that processor is not stopped".into());
        }
        c.answer = None;
        c.ask = Some(ask);
        self.changed.notify_all();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(answer) = s.cpus[cpu].answer.take() {
                return Ok(answer);
            }
            if !s.cpus[cpu].online {
                return Err("that processor was switched off".into());
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                s.cpus[cpu].ask = None;
                return Err("that processor did not answer".into());
            };
            s = self.wait(s, left);
        }
    }

    /// A stopped processor's registers.
    pub fn registers(&self, cpu: usize) -> Result<Registers, String> {
        match self.ask(cpu, Ask::Read)? {
            Answer::Read(r) => r.map(|r| *r),
            Answer::Written(_) => unreachable!(),
        }
    }

    pub fn set_registers(&self, cpu: usize, writes: Vec<(Reg, u128)>) -> Result<(), String> {
        match self.ask(cpu, Ask::Write(writes))? {
            Answer::Written(r) => r,
            Answer::Read(_) => unreachable!(),
        }
    }

    /// Where `address` is in guest RAM, `len` bytes of it: as it is with `translation`, or itself without.
    fn physical(&self, translation: Option<&Translation>, address: u64, len: usize) -> Option<u64> {
        let pa = match translation {
            None => address,
            Some(t) => t.physical(address, |a| self.ram.contains(a, 8).then(|| self.ram.read_u64(a)))?,
        };
        self.ram.contains(pa, len).then_some(pa)
    }

    /// Up to `len` bytes of memory at `address`, as far as it is RAM and mapped. Breakpoints read as what they
    /// replaced.
    pub fn read(&self, translation: Option<&Translation>, address: u64, len: usize) -> Vec<u8> {
        let s = self.lock();
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            let at = address.wrapping_add(out.len() as u64);
            let n = (len - out.len()).min(0x1000 - (at & 0xfff) as usize);
            let Some(pa) = self.physical(translation, at, n) else { break };
            let mut chunk = vec![0; n];
            self.ram.read(pa, &mut chunk);
            for b in s.breakpoints.values() {
                for (i, &byte) in b.original.iter().enumerate() {
                    if let Some(off) = (b.physical + i as u64).checked_sub(pa).filter(|&o| o < n as u64) {
                        chunk[off as usize] = byte;
                    }
                }
            }
            out.extend_from_slice(&chunk);
        }
        out
    }

    /// Write `data` at `address`, as far as it is RAM and mapped; returns how much was written. Over a breakpoint,
    /// what it replaced is changed instead, and the breakpoint stays.
    pub fn write(&self, translation: Option<&Translation>, address: u64, data: &[u8]) -> usize {
        let mut s = self.lock();
        let mut done = 0;
        while done < data.len() {
            let at = address.wrapping_add(done as u64);
            let n = (data.len() - done).min(0x1000 - (at & 0xfff) as usize);
            let Some(pa) = self.physical(translation, at, n) else { break };
            let mut chunk = data[done..done + n].to_vec();
            for b in s.breakpoints.values_mut() {
                for (i, (kept, &brk)) in b.original.iter_mut().zip(&BREAKPOINT).enumerate() {
                    if let Some(off) = (b.physical + i as u64).checked_sub(pa).filter(|&o| o < n as u64) {
                        *kept = chunk[off as usize];
                        chunk[off as usize] = brk;
                    }
                }
            }
            self.put(pa, &chunk);
            done += n;
        }
        done
    }

    /// Write guest RAM that may hold instructions.
    fn put(&self, pa: u64, data: &[u8]) {
        self.ram.write(pa, data);
        if let Some(host) = self.ram.host_at(pa, data.len()) {
            // SAFETY: the range is guest RAM, mapped in this process.
            unsafe { sys_icache_invalidate(host.cast(), data.len()) };
        }
    }

    /// Put a breakpoint instruction at `address`.
    pub fn insert(&self, translation: Option<&Translation>, address: u64) -> Result<(), String> {
        let mut s = self.lock();
        if s.breakpoints.contains_key(&address) {
            return Ok(());
        }
        let pa = self.physical(translation, address, 4).ok_or("the address is not in guest RAM")?;
        if s.breakpoints.values().any(|b| b.physical == pa) {
            return Err("there is a breakpoint there already, at another address".into());
        }
        let mut original = [0; 4];
        self.ram.read(pa, &mut original);
        self.put(pa, &BREAKPOINT);
        s.breakpoints.insert(address, Breakpoint { physical: pa, original });
        Ok(())
    }

    /// Take the breakpoint at `address` out again. False if there was none.
    pub fn remove(&self, address: u64) -> bool {
        let Some(b) = self.lock().breakpoints.remove(&address) else { return false };
        self.put(b.physical, &b.original);
        true
    }

    /// How many watchpoint register pairs a processor has.
    pub fn watchpoint_registers(&self) -> usize {
        self.lock().registers.1
    }

    /// Stop at `access` to the `len` bytes at the virtual address `address`, by the processor's own registers. Every
    /// processor has them from the next time it runs.
    pub fn insert_hardware(&self, access: Access, address: u64, len: u64) -> Result<(), String> {
        let mut s = self.lock();
        let point = Point { access, address, len: if access == Access::Execute { 4 } else { len } };
        if s.points.contains(&point) {
            return Ok(());
        }
        let wanted = point.registers().ok_or("the processor cannot stop at that")?.len();
        let execute = access == Access::Execute;
        let used: usize = s
            .points
            .iter()
            .filter(|p| (p.access == Access::Execute) == execute)
            .filter_map(|p| Some(p.registers()?.len()))
            .sum();
        if used + wanted > if execute { s.registers.0 } else { s.registers.1 } {
            return Err("the processor has no more such registers".into());
        }
        s.points.push(point);
        Ok(())
    }

    /// Take out what [`Debugger::insert_hardware`] put in. False if there was none.
    pub fn remove_hardware(&self, access: Access, address: u64, len: u64) -> bool {
        let mut s = self.lock();
        let point = Point { access, address, len: if access == Access::Execute { 4 } else { len } };
        let before = s.points.len();
        s.points.retain(|p| *p != point);
        s.points.len() != before
    }

    pub fn remove_all(&self) {
        self.lock().points.clear();
        let all = std::mem::take(&mut self.lock().breakpoints);
        for b in all.values() {
            self.put(b.physical, &b.original);
        }
    }

    // What a processor's thread does.

    /// Before a processor runs, and while it is held: do what the debugger asked of it, set it up as the debugger
    /// wants, and say whether it is to stay held. When it is, this waits a little first.
    pub fn service(&self, vcpu: &Vcpu, idx: usize) -> bool {
        let mut s = self.lock();
        let (attached, halted, step) = (s.attached, s.halted, s.step);
        if !s.cpus[idx].online {
            if let Ok(dfr0) = vcpu.get_sys_reg(HV_SYS_REG_ID_AA64DFR0_EL1) {
                s.registers = debug_counts(dfr0);
            }
        }
        let State { cpus, points, registers, .. } = &mut *s;
        let cpu = &mut cpus[idx];
        let mut changed = !cpu.online;
        cpu.online = true;
        if cpu.trapping != attached {
            match vcpu.set_trap_debug_exceptions(attached) {
                Ok(()) => cpu.trapping = attached,
                Err(e) => eprintln!("notvm: cpu{idx}: {e}"),
            }
        }
        if let Some(ask) = cpu.ask.take() {
            cpu.answer = Some(match ask {
                Ask::Read => Answer::Read(Registers::read(vcpu).map(Box::new)),
                Ask::Write(writes) => Answer::Written(write(vcpu, &writes)),
            });
            changed = true;
        }
        let stepping = !halted && step == Some(idx);
        if !stepping {
            if let Some(armed) = cpu.armed.take() {
                disarm(vcpu, armed);
            }
        }
        // Before a step is set up, which keeps what MDSCR_EL1 held.
        if cpu.armed.is_none() {
            if let Err(e) = program(vcpu, cpu, points, *registers) {
                eprintln!("notvm: cpu{idx}: {e}");
            }
        }
        if stepping && cpu.armed.is_none() {
            cpu.armed = Some(arm(vcpu, &self.ram));
        }
        let hold = halted || step.is_some_and(|s| s != idx);
        if cpu.parked != hold {
            cpu.parked = hold;
            changed = true;
        }
        if changed {
            self.changed.notify_all();
        }
        if hold {
            drop(self.wait(s, Duration::from_millis(5)));
        }
        hold
    }

    /// The guest read the system register `reg`, or wrote `write` to it, and the access came to us. If it is a debug
    /// register that the debugger's points are in the way of, the guest's own is read or written, and returned.
    pub fn guest_register(&self, idx: usize, reg: u16, write: Option<u64>) -> Option<u64> {
        let mut s = self.lock();
        let slot = s.cpus[idx].own.as_mut()?.register(reg)?;
        if let Some(value) = write {
            *slot = value;
        }
        Some(*slot)
    }

    /// The processor is switched off, and can be asked nothing until it is on again.
    pub fn offline(&self, idx: usize) {
        let mut s = self.lock();
        let cpu = &mut s.cpus[idx];
        cpu.online = false;
        cpu.parked = false;
        cpu.armed = None;
        // It starts again with nothing in its debug registers (see `reset_debug`), and service() takes the guest's
        // copy afresh.
        cpu.own = None;
        if s.step == Some(idx) && s.stop.is_none() {
            // The step ended with it: stop on another one.
            let other = s.cpus.iter().position(|c| c.online).unwrap_or(idx);
            s.stop = Some(Stop { cpu: other, why: Why::Step });
            s.halted = true;
        }
        self.changed.notify_all();
    }

    /// Record a reason to stop, unless they are stopping already, and hold the processors. Returns true: the machine
    /// is to make them exit.
    fn report(&self, s: &mut State, stop: Stop) -> bool {
        if s.stop.is_none() && !s.halted {
            s.stop = Some(stop);
        }
        s.halted = true;
        s.step = None;
        self.changed.notify_all();
        true
    }

    /// The processor came out of `run` for an exception and that has been dealt with. If it was being stepped, the
    /// step is done. True if the processors are to be held.
    pub fn instruction_done(&self, vcpu: &Vcpu, idx: usize) -> bool {
        let mut s = self.lock();
        let Some(armed) = s.cpus[idx].armed.take() else { return false };
        disarm(vcpu, armed);
        self.report(&mut s, Stop { cpu: idx, why: Why::Step })
    }

    /// A debug exception (exception class 0x30 to 0x3c). The debugger's own stop the processors; the guest's own go
    /// back to it. True if the processors are to be held.
    pub fn exception(&self, vcpu: &Vcpu, idx: usize, syndrome: u64, address: u64) -> bool {
        let mut s = self.lock();
        let class = syndrome >> 26;
        let armed = s.cpus[idx].armed.take();
        let stepped = armed.is_some();
        if let Some(armed) = armed {
            disarm(vcpu, armed);
        }
        // While its debug registers are ours, the guest has nothing in them.
        if s.cpus[idx].own.is_some() {
            let pc = vcpu.get_reg(HV_REG_PC).unwrap_or(0);
            if let Some(why) = hit(&s.points, syndrome, pc, address) {
                return self.report(&mut s, Stop { cpu: idx, why });
            }
            // The breakpoint or watchpoint of a debugger that went away while this processor ran: the guest never
            // set it, and service() takes it out before the processor runs again.
            if matches!(class, 0x30 | 0x31 | 0x34 | 0x35) {
                return stepped && self.report(&mut s, Stop { cpu: idx, why: Why::Step });
            }
        }
        let ours = match class {
            // A software step: ours if we were stepping.
            0x32 | 0x33 => stepped,
            0x3c => {
                let pc = vcpu.get_reg(HV_REG_PC).unwrap_or(0);
                let translation = Translation {
                    sctlr: vcpu.get_sys_reg(HV_SYS_REG_SCTLR_EL1).unwrap_or(0),
                    tcr: vcpu.get_sys_reg(HV_SYS_REG_TCR_EL1).unwrap_or(0),
                    ttbr0: vcpu.get_sys_reg(HV_SYS_REG_TTBR0_EL1).unwrap_or(0),
                    ttbr1: vcpu.get_sys_reg(HV_SYS_REG_TTBR1_EL1).unwrap_or(0),
                };
                let pa = self.physical(Some(&translation), pc, 4);
                if pa.is_some_and(|pa| s.breakpoints.values().any(|b| b.physical == pa)) {
                    return self.report(&mut s, Stop { cpu: idx, why: Why::Breakpoint });
                }
                let mut word = [0; 4];
                if let Some(pa) = pa {
                    self.ram.read(pa, &mut word);
                }
                if !is_breakpoint(u32::from_le_bytes(word)) {
                    // One of ours that has been taken out since this processor came to it: run what is there now.
                    return stepped && self.report(&mut s, Stop { cpu: idx, why: Why::Step });
                }
                false
            }
            _ => false,
        };
        if ours {
            let why = if class == 0x3c { Why::Breakpoint } else { Why::Step };
            return self.report(&mut s, Stop { cpu: idx, why });
        }
        inject(vcpu, syndrome, address);
        stepped && self.report(&mut s, Stop { cpu: idx, why: Why::Step })
    }
}

/// Put the debugger's points in a processor's registers, or what it had there back once there are none. They are
/// written every time it is about to run, so that nothing that resets them meanwhile is left standing.
fn program(vcpu: &Vcpu, cpu: &mut Cpu, points: &[Point], registers: (usize, usize)) -> Result<(), notvm_hv::HvError> {
    let (breakpoints, watchpoints) =
        ((HV_SYS_REG_DBGBVR0_EL1, HV_SYS_REG_DBGBCR0_EL1), (HV_SYS_REG_DBGWVR0_EL1, HV_SYS_REG_DBGWCR0_EL1));
    if points.is_empty() {
        let Some(own) = cpu.own.take() else { return Ok(()) };
        set_pairs(vcpu, breakpoints, own.breakpoints.len(), &own.breakpoints)?;
        set_pairs(vcpu, watchpoints, own.watchpoints.len(), &own.watchpoints)?;
        vcpu.set_sys_reg(HV_SYS_REG_MDSCR_EL1, own.mdscr)?;
        return vcpu.set_trap_debug_reg_accesses(false);
    }
    if cpu.own.is_none() {
        vcpu.set_trap_debug_reg_accesses(true)?;
        cpu.own = Some(Own {
            breakpoints: pairs(vcpu, breakpoints, registers.0),
            watchpoints: pairs(vcpu, watchpoints, registers.1),
            mdscr: vcpu.get_sys_reg(HV_SYS_REG_MDSCR_EL1)?,
        });
    }
    let of = |execute: bool| -> Vec<(u64, u64)> {
        let wanted = points.iter().filter(|p| (p.access == Access::Execute) == execute);
        wanted.filter_map(Point::registers).flatten().collect()
    };
    set_pairs(vcpu, breakpoints, registers.0, &of(true))?;
    set_pairs(vcpu, watchpoints, registers.1, &of(false))?;
    let mdscr = cpu.own.as_ref().map_or(0, |own| own.mdscr);
    vcpu.set_sys_reg(HV_SYS_REG_MDSCR_EL1, mdscr | MDE)
}

/// Which of the debugger's points a debug exception with `syndrome` is for: at `pc`, or for data at `address`.
fn hit(points: &[Point], syndrome: u64, pc: u64, address: u64) -> Option<Why> {
    match syndrome >> 26 {
        0x30 | 0x31 => {
            let ours = points.iter().any(|p| p.access == Access::Execute && p.address == pc);
            ours.then_some(Why::Breakpoint)
        }
        0x34 | 0x35 => {
            // Only a point of the access's own direction (WnR, bit 6) can have fired, when there is one: `watch`
            // and `rwatch` may both be on one address. An instruction that reads and writes may say either, so with
            // none of its direction any can have.
            let access = if syndrome & (1 << 6) != 0 { Access::Write } else { Access::Read };
            let of_it = |p: &Point| p.access == access || p.access == Access::Any;
            let all = || points.iter().filter(|p| p.access != Access::Execute);
            let fits = all().any(of_it);
            let watched = || all().filter(move |p| !fits || of_it(p));
            // One the address is in goes before one it is only near: the neighbour of what was written.
            let holds = |p: &Point| (p.address..p.address + p.len).contains(&address);
            let exact = watched().find(|p| holds(p));
            let near = || watched().filter(|p| p.near(address)).min_by_key(|p| p.address.saturating_sub(address));
            let point = exact.or_else(near).or_else(|| watched().next())?;
            // The debugger finds its watchpoint by an address within it.
            let within = holds(point);
            Some(Why::Watchpoint(point.access, if within { address } else { point.address }))
        }
        _ => None,
    }
}

/// Whether `insn` is a BRK instruction, whatever its number.
fn is_breakpoint(insn: u32) -> bool {
    insn & 0xffe0_001f == 0xd420_0000
}

/// Whether `insn` sets the interrupt masks itself, or returns from an exception, which sets them from SPSR.
fn sets_masks(insn: u32) -> bool {
    insn & 0xffff_f0df == 0xd503_40df // MSR DAIFSet or DAIFClr, #imm
        || insn & 0xffff_ffe0 == 0xd51b_4220 // MSR DAIF, Xt
        || insn == 0xd69f_03e0 // ERET
}

/// The register `insn` reads the interrupt masks into, if it is `mrs xt, daif`; not for XZR, which reads nothing.
fn reads_masks(insn: u32) -> Option<u32> {
    (insn & 0xffff_ffe0 == 0xd53b_4220).then_some(insn & 0x1f).filter(|&rt| rt != 31)
}

/// What a stepped `mrs xt, daif` should have read: the guest's own masks, not the ones the step put on.
fn as_read(armed: &Armed, value: u64) -> u64 {
    (value & !(IRQ | FIQ)) | armed.masks
}

/// Set a processor up to run one instruction and then exit: MDSCR_EL1.SS and PSTATE.SS, with interrupts masked.
fn arm(vcpu: &Vcpu, ram: &GuestRam) -> Armed {
    let cpsr = vcpu.get_reg(HV_REG_CPSR).unwrap_or(0);
    let pc = vcpu.get_reg(HV_REG_PC).unwrap_or(0);
    let mdscr = vcpu.get_sys_reg(HV_SYS_REG_MDSCR_EL1).unwrap_or(0);
    let sys = |r| vcpu.get_sys_reg(r).unwrap_or(0);
    let translation = Translation {
        sctlr: sys(HV_SYS_REG_SCTLR_EL1),
        tcr: sys(HV_SYS_REG_TCR_EL1),
        ttbr0: sys(HV_SYS_REG_TTBR0_EL1),
        ttbr1: sys(HV_SYS_REG_TTBR1_EL1),
    };
    let instruction = translation
        .physical(pc, |a| ram.contains(a, 8).then(|| ram.read_u64(a)))
        .filter(|&pa| ram.contains(pa, 4))
        .map(|pa| {
            let mut word = [0; 4];
            ram.read(pa, &mut word);
            u32::from_le_bytes(word)
        });
    let _ = vcpu.set_sys_reg(HV_SYS_REG_MDSCR_EL1, mdscr | 1);
    let _ = vcpu.set_reg(HV_REG_CPSR, cpsr | SS | IRQ | FIQ);
    Armed { pc, masks: cpsr & (IRQ | FIQ), mdscr, instruction }
}

/// Undo what [`arm`] did, and put the interrupt masks back as they were, unless the instruction changed them.
fn disarm(vcpu: &Vcpu, armed: Armed) {
    let _ = vcpu.set_sys_reg(HV_SYS_REG_MDSCR_EL1, armed.mdscr);
    let cpsr = vcpu.get_reg(HV_REG_CPSR).unwrap_or(0);
    let pc = vcpu.get_reg(HV_REG_PC).unwrap_or(0);
    let vbar = vcpu.get_sys_reg(HV_SYS_REG_VBAR_EL1).unwrap_or(0);
    let elr = vcpu.get_sys_reg(HV_SYS_REG_ELR_EL1).unwrap_or(0);
    let (cpsr, spsr) = restored(&armed, cpsr, pc, vbar, elr, vcpu.get_sys_reg(HV_SYS_REG_SPSR_EL1).unwrap_or(0));
    let _ = vcpu.set_reg(HV_REG_CPSR, cpsr);
    if let Some(spsr) = spsr {
        let _ = vcpu.set_sys_reg(HV_SYS_REG_SPSR_EL1, spsr);
    }
    // The guest saved the masks, as `local_irq_save` does, and would put the step's back later.
    if let Some(rt) = armed.instruction.and_then(reads_masks).filter(|_| pc == armed.pc.wrapping_add(4)) {
        if let Ok(value) = vcpu.get_reg(HV_REG_X0 + rt) {
            let _ = vcpu.set_reg(HV_REG_X0 + rt, as_read(&armed, value));
        }
    }
}

/// PSTATE after a step, and SPSR_EL1 if the step took an exception, which saved the masks the step had put on.
fn restored(armed: &Armed, cpsr: u64, pc: u64, vbar: u64, elr: u64, spsr: u64) -> (u64, Option<u64>) {
    let cpsr = cpsr & !SS;
    let took_exception =
        (vbar..vbar.wrapping_add(0x800)).contains(&pc) && (elr == armed.pc || elr == armed.pc.wrapping_add(4));
    if took_exception {
        return (cpsr, Some((spsr & !(SS | IRQ | FIQ)) | armed.masks));
    }
    if armed.instruction.is_some_and(sets_masks) {
        return (cpsr, None);
    }
    ((cpsr & !(IRQ | FIQ)) | armed.masks, None)
}

/// Hand an exception that came to us back to the guest, as the processor would have taken it at EL1.
fn inject(vcpu: &Vcpu, syndrome: u64, address: u64) {
    let cpsr = vcpu.get_reg(HV_REG_CPSR).unwrap_or(0);
    let pc = vcpu.get_reg(HV_REG_PC).unwrap_or(0);
    let sctlr = vcpu.get_sys_reg(HV_SYS_REG_SCTLR_EL1).unwrap_or(0);
    let vbar = vcpu.get_sys_reg(HV_SYS_REG_VBAR_EL1).unwrap_or(0);
    let (esr, entry, pstate) = entry(syndrome, cpsr, sctlr);
    let _ = vcpu.set_sys_reg(HV_SYS_REG_ELR_EL1, pc);
    let _ = vcpu.set_sys_reg(HV_SYS_REG_SPSR_EL1, cpsr);
    let _ = vcpu.set_sys_reg(HV_SYS_REG_ESR_EL1, esr);
    if matches!(syndrome >> 26, 0x34 | 0x35) {
        let _ = vcpu.set_sys_reg(HV_SYS_REG_FAR_EL1, address);
    }
    let _ = vcpu.set_reg(HV_REG_CPSR, pstate);
    let _ = vcpu.set_reg(HV_REG_PC, vbar.wrapping_add(entry));
}

/// For an exception the hypervisor saw come from a lower level, taken at EL1 instead: its syndrome there, the offset
/// of its vector, and PSTATE in the handler.
fn entry(syndrome: u64, cpsr: u64, sctlr: u64) -> (u64, u64, u64) {
    let from_el1 = cpsr & 0b1100 == 0b0100;
    let class = syndrome >> 26;
    // Breakpoints, steps and watchpoints say whether they came from the level they are taken at.
    let class = if matches!(class, 0x30..=0x35) && from_el1 { class | 1 } else { class };
    let esr = (syndrome & ((1 << 26) - 1)) | (class << 26);
    let entry = match cpsr & 0x1f {
        0b00100 => 0x000,            // EL1 with SP_EL0
        0b00101 => 0x200,            // EL1 with SP_EL1
        m if m & 0x10 != 0 => 0x600, // AArch32 EL0
        _ => 0x400,                  // AArch64 EL0
    };
    let mut pstate = 0x3c5 | (cpsr & PAN);
    if sctlr & (1 << 23) == 0 {
        pstate |= PAN; // SCTLR_EL1.SPAN
    }
    if sctlr & (1 << 44) != 0 {
        pstate |= SSBS; // SCTLR_EL1.DSSBS
    }
    (esr, entry, pstate)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ram() -> Arc<GuestRam> {
        Arc::new(GuestRam::new(0x4000_0000, 1 << 20))
    }

    #[test]
    fn breakpoints_read_as_what_they_replaced_and_go_away_again() {
        let ram = ram();
        ram.write(0x4000_1000, &[1, 2, 3, 4, 5, 6, 7, 8]);
        let d = Debugger::new(1, ram.clone(), false);
        d.insert(None, 0x4000_1002).unwrap();
        assert!(d.insert(None, 0x4000_1002).is_ok());
        let mut raw = [0; 8];
        ram.read(0x4000_1000, &mut raw);
        assert_eq!(raw, [1, 2, 0x00, 0x00, 0x20, 0xd4, 7, 8]);
        assert_eq!(d.read(None, 0x4000_1000, 8), [1, 2, 3, 4, 5, 6, 7, 8]);
        // A write over it changes what comes back when it is taken out.
        assert_eq!(d.write(None, 0x4000_1003, &[9]), 1);
        assert_eq!(d.read(None, 0x4000_1000, 8), [1, 2, 3, 9, 5, 6, 7, 8]);
        ram.read(0x4000_1000, &mut raw);
        assert_eq!(raw[2..6], BREAKPOINT);
        assert!(d.remove(0x4000_1002));
        assert!(!d.remove(0x4000_1002));
        ram.read(0x4000_1000, &mut raw);
        assert_eq!(raw, [1, 2, 3, 9, 5, 6, 7, 8]);
    }

    #[test]
    fn memory_ends_where_ram_does() {
        let d = Debugger::new(1, ram(), false);
        assert_eq!(d.read(None, 0x4000_0000 + (1 << 20) - 3, 8).len(), 3);
        assert!(d.read(None, 0x1000, 8).is_empty());
        assert_eq!(d.write(None, 0x4000_0000 + (1 << 20) - 2, &[0; 8]), 2);
        assert!(d.insert(None, 0x1000).is_err());
    }

    #[test]
    fn memory_is_read_through_the_page_tables() {
        let ram = ram();
        // One 4 KiB page at virtual 0xffff_0000_0000_0000 + 0x5000, three levels down from a 39-bit table.
        let t = Translation { sctlr: 1, tcr: 25 << 16 | 2 << 30, ttbr0: 0, ttbr1: 0x4000_1000 };
        let va = 0xffff_ff80_0000_5000u64;
        ram.write(0x4000_1000 + ((va >> 30) & 0x1ff) * 8, &(0x4000_2000u64 | 3).to_le_bytes());
        ram.write(0x4000_2000 + ((va >> 21) & 0x1ff) * 8, &(0x4000_3000u64 | 3).to_le_bytes());
        ram.write(0x4000_3000 + ((va >> 12) & 0x1ff) * 8, &(0x4000_8000u64 | 3).to_le_bytes());
        ram.write(0x4000_8ffe, b"hello");
        let d = Debugger::new(1, ram, false);
        // The page after is not mapped: the read stops at its end.
        assert_eq!(d.read(Some(&t), va + 0xffe, 5), b"he");
    }

    #[test]
    fn the_instructions_that_set_the_interrupt_masks() {
        assert!(sets_masks(0xd50343df)); // msr daifset, #3
        assert!(sets_masks(0xd50342ff)); // msr daifclr, #2
        assert!(sets_masks(0xd51b4221)); // msr daif, x1
        assert!(sets_masks(0xd69f03e0)); // eret
        assert!(!sets_masks(0xd503201f)); // nop
        assert!(!sets_masks(0xd53b4221)); // mrs x1, daif
        assert!(is_breakpoint(0xd4200000) && is_breakpoint(0xd4210000) && !is_breakpoint(0xd4000001));
    }

    #[test]
    fn a_step_reads_the_guests_own_masks() {
        assert_eq!(reads_masks(0xd53b4220), Some(0)); // mrs x0, daif
        assert_eq!(reads_masks(0xd53b4221), Some(1)); // mrs x1, daif
        assert_eq!(reads_masks(0xd53b423f), None); // mrs xzr, daif
        assert_eq!(reads_masks(0xd51b4221), None); // msr daif, x1
        assert_eq!(reads_masks(0xd53be040), None); // mrs x0, cntvct_el0
                                                   // Interrupts were on: what the step read says they still are. D and A are the guest's.
        let armed = Armed { pc: 0x1000, masks: 0, mdscr: 0, instruction: Some(0xd53b4220) };
        assert_eq!(as_read(&armed, IRQ | FIQ | 0x300), 0x300);
        // FIQs were masked already: that stays.
        assert_eq!(as_read(&Armed { masks: FIQ, ..armed }, IRQ | FIQ), FIQ);
    }

    #[test]
    fn a_step_puts_the_masks_back() {
        let armed = Armed { pc: 0x1000, masks: 0, mdscr: 0, instruction: Some(0xd503201f) };
        // An ordinary instruction: the masks the step put on come off again, and so does SS.
        assert_eq!(restored(&armed, 0x3c5 | SS, 0x1004, 0x8000, 0, 0), (0x305, None));
        // msr daifset, #3: what it did stays.
        let masking = Armed { instruction: Some(0xd50343df), ..armed };
        assert_eq!(restored(&masking, 0x3c5, 0x1004, 0x8000, 0, 0), (0x3c5, None));
        // A fault into the vectors: the handler's masks stay, and the saved ones are the guest's own.
        let faulted = restored(&masking, 0x3c5, 0x8200, 0x8000, 0x1000, 0x3c5 | SS);
        assert_eq!(faulted, (0x3c5, Some(0x305)));
    }

    #[test]
    fn exceptions_are_handed_back_as_the_guest_would_take_them() {
        // brk #0x800 at EL1h: same syndrome, the current-level vector, masked, PAN set as SCTLR.SPAN is clear.
        let brk = 0x3c << 26 | 1 << 25 | 0x800;
        assert_eq!(entry(brk, 0x3c5, 0), (brk, 0x200, 0x3c5 | PAN));
        // From EL0, to the lower-level vector; SPAN set keeps PAN as it was.
        assert_eq!(entry(brk, 0x0, 1 << 23), (brk, 0x400, 0x3c5));
        // A hardware breakpoint from EL1 becomes one "from the current level".
        assert_eq!(entry(0x30 << 26, 0x5, 1 << 23).0, 0x31 << 26);
        assert_eq!(entry(0x32 << 26, 0x4, 1 << 23), (0x33 << 26, 0x000, 0x3c5));
    }

    #[test]
    fn hardware_points_as_the_registers_have_them() {
        let pairs = |access, address, len| Point { access, address, len }.registers();
        assert_eq!(pairs(Access::Execute, 0x1000, 4), Some(vec![(0x1000, 0x1e7)]));
        assert_eq!(pairs(Access::Execute, 0x1002, 4), None);
        // Four bytes written, in the upper half of a doubleword.
        assert_eq!(pairs(Access::Write, 0x2004, 4), Some(vec![(0x2000, 0xf0 << 5 | 2 << 3 | 7)]));
        assert_eq!(pairs(Access::Read, 0x2001, 1), Some(vec![(0x2000, 0x02 << 5 | 1 << 3 | 7)]));
        // Across two doublewords.
        let both = vec![(0x2000, 0xc0 << 5 | 3 << 3 | 7), (0x2008, 0x03 << 5 | 3 << 3 | 7)];
        assert_eq!(pairs(Access::Any, 0x2006, 4), Some(both));
        // A large aligned range is one pair, with its size as a mask.
        assert_eq!(pairs(Access::Write, 0x4000, 4096), Some(vec![(0x4000, 12 << 24 | 0xff << 5 | 2 << 3 | 7)]));
        assert_eq!(pairs(Access::Write, 0x4001, 4096), None);
        assert_eq!(pairs(Access::Write, 0x4000, 0), None);
        assert_eq!(pairs(Access::Write, u64::MAX - 2, 8), None);
    }

    #[test]
    fn hardware_points_are_as_many_as_there_are_registers() {
        let d = Debugger::new(1, ram(), false);
        d.insert_hardware(Access::Execute, 0x1000, 4).unwrap();
        d.insert_hardware(Access::Execute, 0x2000, 4).unwrap();
        d.insert_hardware(Access::Execute, 0x2000, 4).unwrap();
        assert!(d.insert_hardware(Access::Execute, 0x3000, 4).is_err());
        // Watchpoints have their own, and this one needs two.
        d.insert_hardware(Access::Write, 0x2006, 4).unwrap();
        assert!(d.insert_hardware(Access::Read, 0x3000, 1).is_err());
        assert!(d.remove_hardware(Access::Write, 0x2006, 4));
        assert!(!d.remove_hardware(Access::Write, 0x2006, 4));
        d.insert_hardware(Access::Read, 0x3000, 1).unwrap();
        d.remove_all();
        assert!(!d.remove_hardware(Access::Execute, 0x1000, 4));
        assert_eq!(debug_counts(5 << 12 | 3 << 20), (6, 4));
    }

    #[test]
    fn a_debug_exception_is_told_to_its_point() {
        let point = |access, address, len| Point { access, address, len };
        let points =
            [point(Access::Execute, 0x1000, 4), point(Access::Write, 0x2000, 4), point(Access::Read, 0x3000, 8)];
        let (breakpoint, read, write) = (0x30 << 26, 0x34 << 26, 0x34 << 26 | 1 << 6);
        assert_eq!(hit(&points, breakpoint, 0x1000, 0), Some(Why::Breakpoint));
        assert_eq!(hit(&points, breakpoint, 0x1004, 0), None);
        assert_eq!(hit(&points, read, 0, 0x3004), Some(Why::Watchpoint(Access::Read, 0x3004)));
        // A wider store that began below what is watched.
        assert_eq!(hit(&points, write, 0, 0x1ff8), Some(Why::Watchpoint(Access::Write, 0x2000)));
        assert_eq!(hit(&points[..1], write, 0, 0x2000), None);
        assert_eq!(hit(&points, 0x3c << 26, 0x1000, 0), None);
        let neighbours = [point(Access::Write, 0x2000, 4), point(Access::Write, 0x2004, 4)];
        assert_eq!(hit(&neighbours, write, 0, 0x2004), Some(Why::Watchpoint(Access::Write, 0x2004)));
        // `watch` and `rwatch` on one address: the direction of the access says which.
        let both = [point(Access::Write, 0x2000, 4), point(Access::Read, 0x2000, 4)];
        assert_eq!(hit(&both, read, 0, 0x2000), Some(Why::Watchpoint(Access::Read, 0x2000)));
        assert_eq!(hit(&both, write, 0, 0x2000), Some(Why::Watchpoint(Access::Write, 0x2000)));
        // A load that faults near a watched write, not on it, belongs to the read watch beside it.
        let beside = [point(Access::Write, 0x2000, 4), point(Access::Read, 0x2008, 4)];
        assert_eq!(hit(&beside, read, 0, 0x2004), Some(Why::Watchpoint(Access::Read, 0x2008)));
        // `ldp q0, q1` reads 32 bytes: the read watch at their end, not the write watch far above.
        let pair = [point(Access::Write, 0x2000, 4), point(Access::Read, 0x9018, 4)];
        assert_eq!(hit(&pair, read, 0, 0x9000), Some(Why::Watchpoint(Access::Read, 0x9018)));
        // Of two the access may have reached, the nearer one.
        let two = [point(Access::Write, 0x9030, 4), point(Access::Write, 0x9008, 4)];
        assert_eq!(hit(&two, write, 0, 0x9000), Some(Why::Watchpoint(Access::Write, 0x9008)));
    }

    #[test]
    fn the_guests_own_debug_registers_are_kept_while_ours_are_in() {
        let mut own = Own { breakpoints: vec![(1, 2); 6], watchpoints: vec![(3, 4); 4], mdscr: 5 };
        assert_eq!(own.register(HV_SYS_REG_MDSCR_EL1).copied(), Some(5));
        assert_eq!(own.register(HV_SYS_REG_DBGBVR0_EL1).copied(), Some(1));
        assert_eq!(own.register(HV_SYS_REG_DBGBCR0_EL1 + 8 * 5).copied(), Some(2));
        *own.register(HV_SYS_REG_DBGWCR0_EL1 + 8 * 3).unwrap() = 9;
        assert_eq!(own.watchpoints[3], (3, 9));
        // More than the processor has, and registers that are not for debugging.
        assert_eq!(own.register(HV_SYS_REG_DBGWVR0_EL1 + 8 * 4), None);
        assert_eq!(own.register(0x8010), None); // MDCCINT_EL1
        assert_eq!(own.register(HV_SYS_REG_SCTLR_EL1), None);
    }

    #[test]
    fn no_debugger_attaches_while_the_machine_is_suspended() {
        let d = Debugger::new(1, ram(), false);
        d.shut_out().unwrap();
        assert!(!d.attach() && !d.is_attached());
        d.let_in();
        assert!(d.attach() && d.is_attached());
        assert!(d.shut_out().is_err());
        d.set_attached(false);
        assert!(d.shut_out().is_ok());
    }

    #[test]
    fn a_processor_switched_off_forgets_the_guests_debug_registers() {
        let d = Debugger::new(1, ram(), false);
        d.lock().cpus[0].own = Some(Own { mdscr: MDE, ..Own::default() });
        assert_eq!(d.guest_register(0, HV_SYS_REG_MDSCR_EL1, None), Some(MDE));
        d.offline(0);
        assert_eq!(d.guest_register(0, HV_SYS_REG_MDSCR_EL1, None), None);
    }

    #[test]
    fn a_processor_that_is_off_cannot_be_asked() {
        let d = Debugger::new(2, ram(), true);
        assert!(d.registers(1).is_err());
        assert!(d.registers(5).is_err());
        assert!(!d.wait_parked(Instant::now()));
        assert_eq!(d.wait_stop(Duration::ZERO), Some(Stop { cpu: 0, why: Why::Interrupted }));
    }
}
