//! The machine: a processor, its memory and chips, and the loop that runs them.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use notvm_core::mem::GuestRam;
use notvm_devices::image::Image;
use notvm_x86::engine::interruptible;
use notvm_x86::{deliver, Cpu, Engine, Event, Exit, Mmu, Op, Signals, Stop};

use crate::board::Board;
use crate::bus::{PcMemory, PcPorts};
use crate::dma::Dma;
use crate::map;
use crate::pci::Pci;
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
        let (ram, dma) = (Arc::new(GuestRam::new(0, ram)), Arc::new(Dma::default()));
        let pci = Pci::new(ram.clone(), dma.clone());
        let board = Arc::new(Mutex::new(Board::new(signals.clone(), started, pci)));
        let mut cpu = Cpu::real16();
        // On, and this is the processor that starts the others.
        cpu.sys.apic_base = map::LAPIC | 1 << 11 | 1 << 8;
        cpu.sys.pat = 0x0007_0406_0007_0406;
        let memory = Mmu::new(PcMemory::new(ram, dma, board.clone()));
        Machine { cpu, memory, ports: PcPorts(board), engine, signals, halted: false, slept: 0 }
    }

    /// Put a disk in the next free slot, an NVMe drive with this serial number. Before the processor runs.
    pub fn attach_disk(&mut self, disk: impl Into<Image>, serial: &str) -> std::io::Result<()> {
        self.board().pci.add_disk(disk.into(), serial)
    }

    /// Put a network card with this address in the next free slot, on a network of its own that leads out through
    /// the Mac. Before the processor runs. What it sends goes out at once; what it receives, see
    /// [`Machine::listen`].
    pub fn attach_network(&mut self, mac: [u8; 6]) {
        self.board().pci.add_network(mac);
    }

    /// Wait so long in real time, or until something has come from the network, which arrives only here: while
    /// [`Machine::run`] runs a machine does the same at every start. Answers whether anything came. Whoever runs
    /// a machine with a network does this between two runs, also for a moment when the guest does not sleep.
    pub fn listen(&mut self, time: Duration) -> bool {
        let mut board = self.board();
        let heard = board.pci.listen(time);
        board.settle();
        heard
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
            if let Some(request) = request {
                self.board().pci.power_down();
                return match request {
                    Request::Off => Stopped::Off,
                    Request::Reset => Stopped::Reset,
                };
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

    /// Let the engine run. CR8 and the local APIC's task priority are one register with two names: the
    /// processor reaches it through the ports, and CR8 in its state is kept the same.
    fn go(&mut self, budget: u64) -> Exit {
        let priority = |ports: &PcPorts| u64::from(ports.0.lock().unwrap().lapic.priority() >> 4);
        self.cpu.sys.cr8 = priority(&self.ports);
        let exit = self.engine.run(&mut self.cpu, &mut self.memory, &mut self.ports, &self.signals, budget);
        self.cpu.sys.cr8 = priority(&self.ports);
        exit
    }

    fn sleep(&mut self, time: u64) {
        self.signals.set_time(self.signals.time() + time);
        self.cpu.sys.tsc = self.cpu.sys.tsc.wrapping_add(time);
        self.slept += time;
    }
}
