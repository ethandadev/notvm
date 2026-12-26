//! The engine. Not written yet: it leaves everything to `Blocks`.

use notvm_x86::{Blocks, Cpu, Engine, Exit, Mmu, Physical, Ports, Signals};

/// What a run did, for measuring.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Instructions done by translated code, and by the interpreter.
    pub translated: u64,
    pub interpreted: u64,
    /// Blocks translated, and dropped because their page was written.
    pub blocks: u64,
    pub dropped: u64,
    /// How often translated code was entered from Rust, and how often it called for a row.
    pub entered: u64,
    pub misses: u64,
}

/// Exact, as every [`Engine`] is. It belongs to one memory.
#[derive(Debug)]
pub struct Native {
    cold: Blocks,
    counts: Counts,
}

impl Native {
    pub fn new() -> Native {
        Native { cold: Blocks::beside(), counts: Counts::default() }
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }
}

impl Default for Native {
    fn default() -> Native {
        Native::new()
    }
}

impl<P: Physical> Engine<P> for Native {
    fn run(&mut self, cpu: &mut Cpu, mem: &mut Mmu<P>, ports: &mut dyn Ports, signals: &Signals, budget: u64) -> Exit {
        let mut left = budget;
        while left != 0 {
            if signals.wanted(cpu) {
                return Exit::Signal;
            }
            let before = left;
            let exit = self.cold.turn(cpu, mem, ports, signals, &mut left);
            self.counts.interpreted += before - left;
            while self.cold.heard().is_some() {}
            if let Some(exit) = exit {
                return exit;
            }
        }
        Exit::Budget
    }
}
