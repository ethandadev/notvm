//! The machine: a processor, its memory and chips, and the loop that runs them.

use std::sync::{Arc, Mutex, MutexGuard};

use notvm_x86::engine::interruptible;
use notvm_x86::{deliver, Cpu, Engine, Event, Exit, Mmu, Op, Signals, Stop};

use crate::board::Board;
use crate::bus::{PcMemory, PcPorts};
use crate::map;
use crate::power::Request;

/// Why [`Machine::run`] came back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stopped {
    /// The time asked for is reached.
    Time,
    /// The processor sleeps and no timer will wake it: only something from outside can.
    Idle,
    Off,
    Reset,
    /// A triple fault.
    Shutdown,
    /// The interpreter lacks this instruction; RIP is on it.
    Unsupported(Op),
}

pub struct Machine {
    pub cpu: Cpu,
    pub memory: Mmu<PcMemory>,
    ports: PcPorts,
    engine: Box<dyn Engine<PcMemory> + Send>,
    signals: Arc<Signals>,
    halted: bool,
    slept: u64,
}

impl Machine {
    /// With `ram` bytes of memory, the processor as after a reset but for the local APIC and PAT, which
    /// firmware has set up, and `started` the time of day in seconds since 1970.
    pub fn new(ram: usize, engine: Box<dyn Engine<PcMemory> + Send>, started: u64) -> Machine {
        let signals = Arc::new(Signals::default());
        let board = Arc::new(Mutex::new(Board::new(signals.clone(), started)));
        let mut cpu = Cpu::real16();
        // On, and this is the processor that starts the others.
        cpu.sys.apic_base = map::LAPIC | 1 << 11 | 1 << 8;
        cpu.sys.pat = 0x0007_0406_0007_0406;
        let memory = Mmu::new(PcMemory::new(ram, board.clone()));
        Machine { cpu, memory, ports: PcPorts(board), engine, signals, halted: false, slept: 0 }
    }

    pub fn board(&self) -> MutexGuard<'_, Board> {
        self.ports.0.lock().unwrap()
    }

    /// All of RAM, before the processor runs.
    pub fn ram_mut(&mut self) -> &mut [u8] {
        self.memory.physical.ram_mut()
    }

    /// Nanoseconds since the start, one for each instruction and those slept through.
    pub fn time(&self) -> u64 {
        self.signals.time()
    }

    /// How much of that the processor slept. Sleeping takes no real time here; whoever wants a clock that
    /// people can watch waits as long as this grew.
    pub fn slept(&self) -> u64 {
        self.slept
    }

    /// Type on the serial console; answers with how many bytes there was room for.
    pub fn type_in(&mut self, bytes: &[u8]) -> usize {
        let mut board = self.board();
        let taken = bytes.iter().take_while(|&&b| board.uart.receive(b)).count();
        board.settle();
        taken
    }

    /// What the guest printed since the last call.
    pub fn printed(&mut self) -> Vec<u8> {
        self.board().uart.take_sent()
    }

    /// Run until [`Machine::time`] is `until`, or something ends it sooner.
    pub fn run(&mut self, until: u64) -> Stopped {
        loop {
            let now = self.time();
            self.signals.clear(Signals::LOOK);
            let (next, request) = {
                let mut board = self.board();
                board.lapic.tick(now);
                board.settle();
                (board.lapic.next(), board.power.request())
            };
            match request {
                Some(Request::Off) => return Stopped::Off,
                Some(Request::Reset) => return Stopped::Reset,
                None => {}
            }
            if interruptible(&self.cpu) {
                let vector = self.board().lapic.take();
                if let Some(vector) = vector {
                    self.halted = false;
                    self.board().settle();
                    match deliver(&mut self.cpu, &mut self.memory, Event::Interrupt(vector)) {
                        Ok(()) => {}
                        Err(Stop::Unsupported(op)) => return Stopped::Unsupported(op),
                        Err(_) => return Stopped::Shutdown,
                    }
                }
            }
            if now >= until {
                return Stopped::Time;
            }
            let stop = next.unwrap_or(until).clamp(now + 1, until);
            if self.halted {
                if next.is_none() || !interruptible(&self.cpu) {
                    return Stopped::Idle;
                }
                self.sleep(stop - now);
                continue;
            }
            match self.go(stop - now) {
                Exit::Budget | Exit::Signal => {}
                Exit::Halt => self.halted = true,
                Exit::Shutdown => return Stopped::Shutdown,
                Exit::Unsupported(op) => return Stopped::Unsupported(op),
            }
        }
    }

    /// Let the engine run. CR8 and the local APIC's task priority are one register with two names.
    ///
    /// The engine keeps CR8 to itself, so a change is seen only when it comes out. While the priority
    /// holds anything back, it therefore comes out after every instruction: a guest that lowers CR8 gets
    /// what waited before the next one.
    fn go(&mut self, budget: u64) -> Exit {
        let before = {
            let mut board = self.board();
            board.priority_written = false;
            board.lapic.priority() >> 4
        };
        self.cpu.sys.cr8 = before.into();
        let budget = if before == 0 { budget } else { 1 };
        let exit = self.engine.run(&mut self.cpu, &mut self.memory, &mut self.ports, &self.signals, budget);
        let mut board = self.ports.0.lock().unwrap();
        // A write to the register ends the run, so it is newer than any change of CR8.
        if !board.priority_written && self.cpu.sys.cr8 != u64::from(before) {
            board.lapic.set_priority((self.cpu.sys.cr8 as u8) << 4);
            board.settle();
        }
        // A write to the task priority's register shows in CR8 too.
        self.cpu.sys.cr8 = u64::from(board.lapic.priority() >> 4);
        drop(board);
        exit
    }

    fn sleep(&mut self, time: u64) {
        self.signals.set_time(self.signals.time() + time);
        self.cpu.sys.tsc = self.cpu.sys.tsc.wrapping_add(time);
        self.slept += time;
    }
}
