//! Every engine against the reference: the same state after the same number of instructions.

use notvm_x86::{Blocks, Cpu, Engine, Exit, Mmu, Physical, Ports, Signals, Stepper};

struct Ram(Vec<u8>);

impl Physical for Ram {
    fn read(&mut self, at: u64, size: u8) -> u64 {
        (0..u64::from(size)).fold(0, |v, i| v | u64::from(self.0[(at + i) as usize]) << (8 * i))
    }
    fn write(&mut self, at: u64, size: u8, value: u64) {
        for i in 0..usize::from(size) {
            self.0[at as usize + i] = (value >> (8 * i)) as u8;
        }
    }
}

struct NoPorts;

impl Ports for NoPorts {
    fn input(&mut self, _: u16, _: u8) -> u32 {
        !0
    }
    fn output(&mut self, _: u16, _: u8, _: u32) {}
}

/// mov ecx, 1000; again: add rax, rcx; mov [0x2000], rax; dec ecx; jnz again; hlt
const LOOP: &[u8] = b"\xb9\xe8\x03\0\0\x48\x01\xc8\x48\x89\x04\x25\0\x20\0\0\xff\xc9\x75\xf1\xf4";

fn run(engine: &mut dyn Engine<Ram>, budget: u64) -> (Cpu, Vec<u8>, u64, Exit) {
    let mut ram = Ram(vec![0; 0x4000]);
    ram.0[0x1000..0x1000 + LOOP.len()].copy_from_slice(LOOP);
    let (mut cpu, mut mem, signals) = (Cpu::long64(), Mmu::new(ram), Signals::default());
    cpu.rip = 0x1000;
    let exit = engine.run(&mut cpu, &mut mem, &mut NoPorts, &signals, budget);
    (cpu, mem.physical.0, signals.time(), exit)
}

#[test]
fn engines_agree_at_every_budget() {
    for budget in (0..40).chain([999, 4001, 4002, 5000]) {
        let wanted = run(&mut Stepper, budget);
        assert_eq!(wanted.2, budget.min(4002));
        assert_eq!(wanted.3, if budget < 4002 { Exit::Budget } else { Exit::Halt });
        assert!(run(&mut Blocks::new(), budget) == wanted, "after {budget}");
    }
}

#[test]
fn a_signal_brings_an_engine_out_before_the_next_instruction() {
    let engines: [&mut dyn Engine<Ram>; 2] = [&mut Stepper, &mut Blocks::new()];
    for engine in engines {
        let (mut cpu, mut mem, signals) = (Cpu::long64(), Mmu::new(Ram(vec![0x90; 0x2000])), Signals::default());
        signals.raise(Signals::INTERRUPT);
        assert_eq!(engine.run(&mut cpu, &mut mem, &mut NoPorts, &signals, 5), Exit::Budget);
        cpu.flags |= notvm_x86::flags::IF;
        assert_eq!(engine.run(&mut cpu, &mut mem, &mut NoPorts, &signals, 5), Exit::Signal);
        assert_eq!((cpu.rip, signals.time()), (5, 5));
    }
}
