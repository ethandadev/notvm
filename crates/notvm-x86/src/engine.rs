//! What runs a processor for a while: the seam between a machine and the interpreter, its block cache or,
//! later, the translator.

use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::flags::IF;
use crate::insn::Op;
use crate::interp::{deliver, step, Event, Stop};
use crate::mmu::{Mmu, Physical};
use crate::state::{Cpu, Fault, Ports};

/// What a running engine and the machine's chips tell each other.
///
/// Time is counted in instructions: one is a nanosecond, one tick of the time-stamp counter. An
/// instruction that faults counts too, together with the delivery, and so does each iteration of a
/// repeated string instruction. So a machine does the same every time it is started.
#[derive(Debug, Default)]
pub struct Signals {
    time: AtomicU64,
    bits: AtomicU32,
}

impl Signals {
    /// An interrupt waits at the local APIC: come out as soon as the processor may take one.
    pub const INTERRUPT: u32 = 1 << 0;
    /// Come out at once: a timer was set, or the machine is to stop.
    pub const LOOK: u32 = 1 << 1;

    pub fn time(&self) -> u64 {
        self.time.load(Ordering::Relaxed)
    }

    /// Only the engine while it runs, and the machine while it does not.
    pub fn set_time(&self, time: u64) {
        self.time.store(time, Ordering::Relaxed);
    }

    pub fn bits(&self) -> u32 {
        self.bits.load(Ordering::Acquire)
    }

    /// Where the bits are, for translated code to look at.
    pub fn bits_address(&self) -> *const u32 {
        self.bits.as_ptr()
    }

    pub fn raise(&self, bits: u32) {
        self.bits.fetch_or(bits, Ordering::Release);
    }

    pub fn clear(&self, bits: u32) {
        self.bits.fetch_and(!bits, Ordering::Release);
    }

    /// Whether an engine has to come out before the next instruction.
    pub fn wanted(&self, cpu: &Cpu) -> bool {
        let bits = self.bits();
        bits & Signals::LOOK != 0 || bits & Signals::INTERRUPT != 0 && interruptible(cpu)
    }
}

/// Whether the processor may be given an interrupt before its next instruction.
pub fn interruptible(cpu: &Cpu) -> bool {
    cpu.flags & IF != 0 && !cpu.sys.inhibit
}

/// Why an engine came out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    /// As many instructions as asked for have run.
    Budget,
    /// [`Signals::wanted`].
    Signal,
    /// HLT has run; RIP is after it.
    Halt,
    /// A fault while delivering a double fault.
    Shutdown,
    /// An instruction the interpreter does not have; RIP is on it.
    Unsupported(Op),
}

/// Runs a processor. Exceptions are delivered in here; interrupts are the machine's to deliver.
///
/// Every engine is exact: from the same state it leaves the same state as [`Stepper`] after the same
/// `budget`, comes out before the same instruction, and has [`Signals::time`] right whenever memory's
/// chips, a port or a model-specific register is reached. That is what lets two of them be compared.
pub trait Engine<P: Physical> {
    fn run(&mut self, cpu: &mut Cpu, mem: &mut Mmu<P>, ports: &mut dyn Ports, signals: &Signals, budget: u64) -> Exit;
}

/// One instruction at a time with nothing kept: the reference.
#[derive(Debug, Default)]
pub struct Stepper;

impl<P: Physical> Engine<P> for Stepper {
    fn run(&mut self, cpu: &mut Cpu, mem: &mut Mmu<P>, ports: &mut dyn Ports, signals: &Signals, budget: u64) -> Exit {
        for _ in 0..budget {
            if signals.wanted(cpu) {
                return Exit::Signal;
            }
            let result = step(cpu, mem, ports);
            if let Some(exit) = settle(cpu, mem, signals, result) {
                return exit;
            }
        }
        Exit::Budget
    }
}

/// What follows an instruction in every engine: the time, and the exception if there was one.
pub fn settle<P: Physical>(
    cpu: &mut Cpu,
    mem: &mut Mmu<P>,
    signals: &Signals,
    result: Result<(), Stop>,
) -> Option<Exit> {
    let exit = match result {
        Ok(()) => None,
        Err(Stop::Halt) => Some(Exit::Halt),
        Err(Stop::Fault(fault)) => {
            // `step` counts only what it finished.
            cpu.sys.tsc = cpu.sys.tsc.wrapping_add(1);
            raise(cpu, mem, fault)
        }
        Err(Stop::Shutdown) => return Some(Exit::Shutdown),
        Err(Stop::Unsupported(op)) => return Some(Exit::Unsupported(op)),
    };
    signals.set_time(signals.time() + 1);
    exit
}

fn raise<P: Physical>(cpu: &mut Cpu, mem: &mut Mmu<P>, fault: Fault) -> Option<Exit> {
    match deliver(cpu, mem, Event::Exception(fault)) {
        Ok(()) => None,
        Err(Stop::Unsupported(op)) => Some(Exit::Unsupported(op)),
        Err(_) => Some(Exit::Shutdown),
    }
}
