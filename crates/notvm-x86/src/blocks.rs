//! The interpreter with its decoded instructions kept by physical address, so that they are read and
//! decoded once. So far this only steps.

use crate::engine::{Engine, Exit, Signals, Stepper};
use crate::mmu::{Mmu, Physical};
use crate::state::{Cpu, Ports};

/// The engine a machine uses.
#[derive(Debug, Default)]
pub struct Blocks {
    stepper: Stepper,
}

impl Blocks {
    pub fn new() -> Blocks {
        Blocks::default()
    }
}

impl<P: Physical> Engine<P> for Blocks {
    fn run(&mut self, cpu: &mut Cpu, mem: &mut Mmu<P>, ports: &mut dyn Ports, signals: &Signals, budget: u64) -> Exit {
        self.stepper.run(cpu, mem, ports, signals, budget)
    }
}
