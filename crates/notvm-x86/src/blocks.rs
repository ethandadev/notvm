//! The interpreter with its decoded instructions kept by physical address, so that they are read and
//! decoded once.
//!
//! It does what [`Stepper`](crate::engine::Stepper) does and nothing else: each instruction is run by
//! [`execute`], and what fetching it would have checked and marked is checked and marked here. Where
//! that is not simply so (code a chip holds, an instruction over two pages, a fetch that faults) the
//! instruction is left to [`step`].
//!
//! An engine belongs to one memory: what it keeps came from there, and it takes the notes of
//! [`Physical::written`] for itself.

mod cache;
mod fast;
mod repeat;

use crate::engine::{settle, Engine, Exit, Signals};
use crate::interp::{execute, step, Stop};
use crate::mmu::{check_segment, Mmu, Physical};
use crate::state::{Cpu, Mode, Ports, CS};
use cache::{Cache, Kept};
use fast::Fast;

/// The engine a machine uses.
#[derive(Debug, Default)]
pub struct Blocks {
    cache: Cache,
}

impl Blocks {
    pub fn new() -> Blocks {
        Blocks::default()
    }

    /// For use beside an engine that keeps code of its own from the same memory: the pages this one hears
    /// were written are kept for [`Blocks::heard`].
    pub fn beside() -> Blocks {
        Blocks { cache: Cache::telling() }
    }

    /// A written page that [`Physical::written`] told this engine of and no other. To be asked until it says
    /// `None`, after each [`Blocks::turn`].
    pub fn heard(&mut self) -> Option<u64> {
        self.cache.tell.as_mut()?.pop()
    }

    /// The page that holds `at` was written, as somebody else was told.
    pub fn forget(&mut self, at: u64) {
        self.cache.forget(at);
    }

    /// One block, or one instruction where there can be none. `left` is how many instructions may run, not
    /// zero, and is made less by how many did. [`Signals::wanted`] is to be asked before.
    pub fn turn<P: Physical>(
        &mut self,
        cpu: &mut Cpu,
        mem: &mut Mmu<P>,
        ports: &mut dyn Ports,
        signals: &Signals,
        left: &mut u64,
    ) -> Option<Exit> {
        let mut run = Run { cpu, mem, ports, signals, left: *left };
        let exit = run.turn(&mut self.cache);
        *left = run.left;
        exit
    }
}

/// How wide RIP is.
fn code_mask(mode: Mode) -> u64 {
    match mode {
        Mode::Long64 => u64::MAX,
        _ => u32::MAX.into(),
    }
}

/// The linear address of the instruction at RIP, as fetching computes it.
fn linear(cpu: &Cpu, mode: Mode) -> u64 {
    match mode {
        Mode::Long64 => cpu.rip,
        _ => cpu.seg[CS].base.wrapping_add(cpu.rip & code_mask(mode)) & u64::from(u32::MAX),
    }
}

/// Whether CS lets `size` bytes at RIP be fetched.
fn reaches(cpu: &Cpu, mode: Mode, size: u8) -> bool {
    check_segment(cpu, mode, CS as u8, cpu.rip & code_mask(mode), size).is_ok()
}

/// What is left of a run.
struct Run<'a, P> {
    cpu: &'a mut Cpu,
    mem: &'a mut Mmu<P>,
    ports: &'a mut dyn Ports,
    signals: &'a Signals,
    left: u64,
}

impl<P: Physical> Run<'_, P> {
    fn turn(&mut self, cache: &mut Cache) -> Option<Exit> {
        match self.enter(cache) {
            Some((mode, at, kept)) => self.block(cache, mode, at, kept),
            None => self.single(cache),
        }
    }

    /// One instruction as `Stepper` runs it.
    fn single(&mut self, cache: &mut Cache) -> Option<Exit> {
        self.left -= 1;
        let result = step(self.cpu, self.mem, self.ports);
        let exit = settle(self.cpu, self.mem, self.signals, result);
        cache.forget_written(&mut self.mem.physical);
        exit
    }

    /// The instructions kept for where RIP is.
    fn enter(&mut self, cache: &mut Cache) -> Option<(Mode, u64, Kept)> {
        let mode = self.cpu.mode();
        if !reaches(self.cpu, mode, 1) {
            return None;
        }
        let at = self.mem.fetch_address(self.cpu, linear(self.cpu, mode)).ok()?;
        // Walking the tables marks them, and they may be where code is.
        cache.forget_written(&mut self.mem.physical);
        let kept = cache.find(&mut self.mem.physical, at, mode)?;
        Some((mode, at, kept))
    }

    /// Run a block, whose first instruction is at physical address `at` and has been translated. Comes
    /// back where the next instruction has to be looked up again.
    fn block(&mut self, cache: &mut Cache, mode: Mode, mut at: u64, kept: Kept) -> Option<Exit> {
        let mut changes = self.mem.changes();
        for i in kept.from..kept.to {
            let (insn, fast) = cache.instruction(i);
            if i != kept.from {
                if self.left == 0 || self.signals.wanted(self.cpu) {
                    return None;
                }
                // Something cached or forgot a translation: this one may be another now.
                if self.mem.changes() != changes {
                    match self.mem.fetch_address(self.cpu, linear(self.cpu, mode)) {
                        Ok(found) if found == at => changes = self.mem.changes(),
                        // `enter` finds the same, and `step` meets the same fault.
                        _ => return None,
                    }
                    if cache.forget_written(&mut self.mem.physical) && !cache.holds(&kept) {
                        return None;
                    }
                }
            }
            if !reaches(self.cpu, mode, insn.len) {
                return self.single(cache);
            }
            if matches!(fast, Fast::No) {
                let done = repeat::run(self.cpu, self.mem, self.signals, &insn, mode, self.left, at);
                if done != 0 {
                    self.left -= done;
                    cache.forget_written(&mut self.mem.physical);
                    return None;
                }
            }
            let next = self.cpu.rip.wrapping_add(insn.len.into()) & code_mask(mode);
            self.left -= 1;
            let result = match fast {
                Fast::No => execute(self.cpu, self.mem, self.ports, insn, mode),
                _ => fast::run(self.cpu, self.mem, &insn, fast).map_err(Stop::from),
            };
            let failed = result.is_err();
            let exit = settle(self.cpu, self.mem, self.signals, result);
            // The instruction may have written over the ones that follow it.
            let stale = cache.forget_written(&mut self.mem.physical) && !cache.holds(&kept);
            cache.rewritten = stale;
            if exit.is_some() || failed || stale || self.cpu.rip != next {
                return exit;
            }
            at += u64::from(insn.len);
        }
        None
    }
}

impl<P: Physical> Engine<P> for Blocks {
    fn run(&mut self, cpu: &mut Cpu, mem: &mut Mmu<P>, ports: &mut dyn Ports, signals: &Signals, budget: u64) -> Exit {
        let cache = &mut self.cache;
        let mut run = Run { cpu, mem, ports, signals, left: budget };
        while run.left != 0 {
            if run.signals.wanted(run.cpu) {
                return Exit::Signal;
            }
            if let Some(exit) = run.turn(cache) {
                return exit;
            }
        }
        Exit::Budget
    }
}
