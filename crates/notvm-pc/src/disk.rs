//! The NVMe drive of `notvm-devices` as this PC has it. Three things are different here from a machine whose
//! processors are the Mac's:
//!
//! - **Order.** The drive carries commands out on several threads and answers as they finish. Here one command is
//!   given at a time and waited for, so a machine does the same at every start.
//! - **Code.** Nobody sees the drive write to memory, and code may be kept from what it wrote over. So the
//!   commands are looked at on their way, and [`Dma`] is told of every page they fill.
//! - **The line.** The drive would pull a line of the arm64 interrupt controller. It is kept from doing so, and
//!   the line of this PC follows from the completion queues.

use std::sync::Arc;

use notvm_core::hardware;
use notvm_core::mem::GuestRam;
use notvm_devices::image::Image;
use notvm_devices::nvme::Nvme;
use notvm_devices::pci::{PciConfig, PciFunction};

use crate::dma::Dma;
use crate::pci::Messages;

const MODEL: &str = "notvm NVMe disk";

const INTMS: u64 = 0x0c;
const INTMC: u64 = 0x10;
const CC: u64 = 0x14;
const CSTS: u64 = 0x1c;
const AQA: u64 = 0x24;
const ASQ: u64 = 0x28;
const ACQ: u64 = 0x30;
const DOORBELLS: u64 = 0x1000;
/// As many as the drive has, the admin queues among them.
const QUEUES: usize = 16;

const PAGE: u64 = 4096;
const COMMAND: u64 = 64;
const ANSWER: u64 = 16;

// Admin commands.
const DELETE_SQ: u8 = 0x00;
const CREATE_SQ: u8 = 0x01;
const DELETE_CQ: u8 = 0x04;
const CREATE_CQ: u8 = 0x05;
/// Asynchronous event request, which this drive never answers.
const EVENT_REQUEST: u8 = 0x0c;

/// A queue as the driver made it, and how far this side of it has come: for a submission queue the tail that
/// the drive was last told, for a completion queue where the next answer goes.
#[derive(Clone, Copy, Debug)]
struct Queue {
    base: u64,
    size: u32,
    tail: u32,
}

impl Queue {
    fn entry(&self, size: u64) -> u64 {
        self.base.wrapping_add(u64::from(self.tail) * size)
    }

    fn next(&self) -> u32 {
        (self.tail + 1) % self.size
    }
}

#[derive(Clone, Copy, Debug)]
struct Commands {
    queue: Queue,
    /// Where the driver has put the tail: further than the drive was told while there is no room for answers.
    given: u32,
    /// The number of the completion queue.
    answers: usize,
}

#[derive(Clone, Copy, Debug)]
struct Answers {
    queue: Queue,
    /// How far the driver has read.
    head: u32,
    interrupts: bool,
}

pub struct Drive {
    nvme: Nvme,
    ram: Arc<GuestRam>,
    dma: Arc<Dma>,
    submissions: [Option<Commands>; QUEUES],
    completions: [Option<Answers>; QUEUES],
    /// The interrupt mask the driver set. The drive's own is all ones, which keeps its line quiet.
    masked: u32,
    messages: bool,
}

impl Drive {
    pub fn new(ram: Arc<GuestRam>, dma: Arc<Dma>, disk: Image, serial: &str, sent: Messages) -> std::io::Result<Drive> {
        let send = move |address, data| sent.lock().unwrap().push((address, data));
        let mut nvme = Nvme::new(ram.clone(), disk, 0, send, MODEL, serial, 0)?;
        nvme.set_hardware(hardware::V1_4);
        nvme.bar_write(0, INTMS, 4, u32::MAX.into());
        Ok(Drive {
            nvme,
            ram,
            dma,
            submissions: [None; QUEUES],
            completions: [None; QUEUES],
            masked: 0,
            messages: false,
        })
    }

    /// Whether it pulls its interrupt line: an answer waits, and the driver has not turned messages on.
    pub fn line(&self) -> bool {
        let waits = |c: &Answers| c.interrupts && c.head != c.queue.tail;
        !self.messages && self.masked & 1 == 0 && self.completions.iter().flatten().any(waits)
    }

    fn register(&mut self, at: u64, size: usize) -> u64 {
        self.nvme.bar_read(0, at, size)
    }

    fn ready(&mut self) -> bool {
        self.register(CSTS, 4) & 1 != 0
    }

    /// The driver has switched the controller on or off.
    fn switched(&mut self, on: bool) {
        (self.submissions, self.completions) = ([None; QUEUES], [None; QUEUES]);
        if on {
            let sizes = self.register(AQA, 4) as u32;
            let queue = |base, size| Queue { base, size: (size & 0xfff) + 1, tail: 0 };
            self.submissions[0] = Some(Commands { queue: queue(self.register(ASQ, 8), sizes), given: 0, answers: 0 });
            let queue = queue(self.register(ACQ, 8), sizes >> 16);
            self.completions[0] = Some(Answers { queue, head: 0, interrupts: true });
        } else {
            self.masked = 0;
        }
    }

    /// Hand on the commands of queue `n` that the driver has put there, as far as there is room for answers.
    fn submit(&mut self, n: usize) {
        while let Some(Commands { queue, given, answers }) = self.submissions[n] {
            let full = self.completions[answers].is_none_or(|a| a.queue.next() == a.head);
            if queue.tail == given || full {
                return;
            }
            let entry = queue.entry(COMMAND);
            let mut command = [0; COMMAND as usize];
            // Where there is no memory the drive finds nothing and stops.
            if self.ram.contains(entry, command.len()) {
                self.ram.read(entry, &mut command);
                self.fills(n, &command);
            }
            let tail = queue.next();
            self.submissions[n] = Some(Commands { queue: Queue { tail, ..queue }, given, answers });
            self.nvme.bar_write(0, DOORBELLS + 8 * n as u64, 4, tail.into());
            // It comes back when nothing is under way any more.
            self.nvme.freeze();
            if n != 0 || command[0] != EVENT_REQUEST {
                self.answered(n, answers, &command);
            }
        }
    }

    /// Tell of the memory that a command has the drive write to.
    fn fills(&self, queue: usize, command: &[u8; COMMAND as usize]) {
        // The lowest two bits of every opcode say which way its data goes: 2 is to memory.
        if command[0] & 3 != 2 {
            return;
        }
        let (first, second) = (long(command, 24), long(command, 32));
        // For an admin command the most there is.
        let len = if queue == 0 { PAGE } else { (u64::from(word(command, 48) & 0xffff) + 1) * 512 };
        let head = (PAGE - first % PAGE).min(len);
        self.dma.wrote(first, head);
        let mut left = len - head;
        if left <= PAGE {
            return self.dma.wrote(second, left);
        }
        // A list of pages, whose last entry leads to the next list if there is more than that page to go. The
        // drive counts 512 entries from where the list begins, so this does.
        let (mut list, mut n) = (second, 0);
        while left > 0 {
            let entry = list.wrapping_add(8 * n);
            if !self.ram.contains(entry, 8) {
                return;
            }
            let page = self.ram.read_u64(entry);
            if n == PAGE / 8 - 1 && left > PAGE {
                (list, n) = (page, 0);
                continue;
            }
            self.dma.wrote(page, left.min(PAGE));
            left -= left.min(PAGE);
            n += 1;
        }
    }

    /// The drive has answered a command of queue `n`.
    fn answered(&mut self, n: usize, answers: usize, command: &[u8; COMMAND as usize]) {
        let Some(answers) = &mut self.completions[answers] else { return };
        let entry = answers.queue.entry(ANSWER);
        self.dma.wrote(entry, ANSWER);
        answers.queue.tail = answers.queue.next();
        // The status is over the phase bit.
        let mut status = [0; 4];
        if self.ram.contains(entry, ANSWER as usize) {
            self.ram.read(entry + 12, &mut status);
        }
        if n == 0 && u32::from_le_bytes(status) >> 17 == 0 {
            self.administered(command);
        }
    }

    /// An admin command has worked: keep up with the queues there are.
    fn administered(&mut self, command: &[u8; COMMAND as usize]) {
        let (base, what, how) = (long(command, 24), word(command, 40), word(command, 44));
        let n = (what & 0xffff) as usize;
        let queue = Queue { base, size: (what >> 16) + 1, tail: 0 };
        if n == 0 || n >= QUEUES {
            return;
        }
        match command[0] {
            DELETE_SQ => self.submissions[n] = None,
            CREATE_SQ => {
                self.submissions[n] = Some(Commands { queue, given: 0, answers: (how >> 16) as usize % QUEUES });
            }
            DELETE_CQ => self.completions[n] = None,
            CREATE_CQ => self.completions[n] = Some(Answers { queue, head: 0, interrupts: how & 2 != 0 }),
            _ => {}
        }
    }
}

fn word(command: &[u8; COMMAND as usize], at: usize) -> u32 {
    u32::from_le_bytes([command[at], command[at + 1], command[at + 2], command[at + 3]])
}

fn long(command: &[u8; COMMAND as usize], at: usize) -> u64 {
    u64::from(word(command, at)) | u64::from(word(command, at + 4)) << 32
}

impl PciFunction for Drive {
    fn config(&mut self) -> &mut PciConfig {
        self.nvme.config()
    }

    fn config_written(&mut self) {
        self.nvme.config_written();
        self.messages = self.nvme.config().msix_state().enabled;
    }

    fn bar_read(&mut self, _bar: usize, offset: u64, size: usize) -> u64 {
        match offset {
            INTMS | INTMC => self.masked.into(),
            _ => self.nvme.bar_read(0, offset, size),
        }
    }

    fn bar_write(&mut self, _bar: usize, offset: u64, size: usize, value: u64) {
        match offset {
            INTMS => self.masked |= value as u32,
            INTMC => self.masked &= !(value as u32),
            CC => {
                let before = self.ready();
                self.nvme.bar_write(0, offset, size, value);
                let on = self.ready();
                if on != before {
                    self.switched(on);
                }
            }
            DOORBELLS.. if offset < DOORBELLS + 8 * QUEUES as u64 => {
                let (n, tail) = ((offset - DOORBELLS) as usize / 8, value as u32 & 0xffff);
                if offset.is_multiple_of(8) {
                    if let Some(commands) = self.submissions[n].as_mut().filter(|c| tail < c.queue.size) {
                        commands.given = tail;
                    }
                    return self.submit(n);
                }
                if let Some(answers) = self.completions[n].as_mut().filter(|a| tail < a.queue.size) {
                    answers.head = tail;
                }
                self.nvme.bar_write(0, offset, size, value);
                // There may be room for more answers now.
                for queue in 0..QUEUES {
                    if self.submissions[queue].is_some_and(|c| c.answers == n) {
                        self.submit(queue);
                    }
                }
            }
            _ => self.nvme.bar_write(0, offset, size, value),
        }
    }

    fn power_down(&mut self) {
        self.nvme.power_down();
    }
}
