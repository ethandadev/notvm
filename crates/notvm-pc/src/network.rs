//! The e1000 of `notvm-devices` as this PC has it, with the network behind it that the arm64 machines have.
//! What is different here:
//!
//! - **When frames come.** The card has a thread that writes a frame to memory as soon as the driver has offered
//!   room for one. That must not happen while the processor runs: nobody would hear that code was written over,
//!   and no run would be like another. So the card is shown an empty ring, but while [`Card::listen`] runs.
//! - **Code.** [`Dma`] is told of every page that the card writes to.
//! - **The line.** The card would pull a line of the arm64 interrupt controller. It is never let have a cause it
//!   would do so for: causes and mask are kept here, and the line of this PC follows from them.

use std::sync::Arc;

use notvm_core::mem::GuestRam;
use notvm_devices::e1000::E1000;
use notvm_devices::pci::{PciConfig, PciFunction};

use crate::dma::Dma;

const CTRL: u64 = 0x0000;
const CTRL_RESET: u64 = 1 << 26;
const ICR: u64 = 0x00c0;
const IMS: u64 = 0x00d0;
const IMC: u64 = 0x00d8;
const RDBAL: u64 = 0x2800;
const RDBAH: u64 = 0x2804;
const RDLEN: u64 = 0x2808;
const RDH: u64 = 0x2810;
const RDT: u64 = 0x2818;
const TDBAL: u64 = 0x3800;
const TDBAH: u64 = 0x3804;
const TDLEN: u64 = 0x3808;
const TDH: u64 = 0x3810;
const TDT: u64 = 0x3818;

const DESCRIPTOR: u64 = 16;
/// Where a descriptor of either ring says that the card is done with it, in the lowest bit.
const STATUS: u64 = 12;

pub struct Card {
    e1000: E1000,
    ram: Arc<GuestRam>,
    dma: Arc<Dma>,
    /// The register that the window among the ports shows.
    selected: u64,
    causes: u32,
    enabled: u32,
    /// The receive ring as the driver sees it: the next descriptor to be filled, and the first not offered.
    head: u32,
    tail: u32,
    /// The card's own head and tail, which are the same while the ring is closed.
    closed: u32,
}

impl Card {
    pub fn new(ram: Arc<GuestRam>, dma: Arc<Dma>, mac: [u8; 6]) -> Card {
        let e1000 = E1000::new(ram.clone(), 0, mac);
        Card { e1000, ram, dma, selected: 0, causes: 0, enabled: 0, head: 0, tail: 0, closed: 0 }
    }

    /// Whether it pulls its interrupt line.
    pub fn line(&self) -> bool {
        self.causes & self.enabled != 0
    }

    /// Let frames in, or stop it. The processor must stand still from the one to the other. Answers whether any
    /// have come in between.
    pub fn listen(&mut self, on: bool) -> bool {
        if on {
            self.open();
            return false;
        }
        self.close()
    }

    /// Whether a frame has come since the ring was opened.
    pub fn heard(&mut self) -> bool {
        self.get(RDH) != self.head
    }

    fn get(&mut self, register: u64) -> u32 {
        self.e1000.bar_read(0, register, 4) as u32
    }

    fn set(&mut self, register: u64, value: u32) {
        self.e1000.bar_write(0, register, 4, value.into());
    }

    /// Where a ring is and how many descriptors it has, as the card reckons it.
    fn ring(&mut self, low: u64, high: u64, len: u64) -> (u64, u32) {
        let base = u64::from(self.get(high)) << 32 | u64::from(self.get(low));
        (base, (self.get(len) & 0x000f_ff80) / DESCRIPTOR as u32)
    }

    fn open(&mut self) {
        let (_, count) = self.ring(RDBAL, RDBAH, RDLEN);
        if self.head >= count || self.tail >= count {
            return;
        }
        // The head goes first, which opens the ring up to where the last tail was. If that was not on the way
        // from here to the new tail the driver has made the ring anew, and what comes in this moment is lost.
        let way = |to: u32| (to + count - self.head) % count;
        let anew = self.closed >= count || way(self.closed) > way(self.tail);
        if anew {
            self.e1000.freeze();
        }
        self.set(RDH, self.head);
        self.set(RDT, self.tail);
        if anew {
            self.e1000.thaw();
        }
        self.closed = self.tail;
    }

    fn close(&mut self) -> bool {
        // In one write, so that no frame gets in between. It also takes away how far the card had come, which
        // the descriptors still say.
        self.set(RDH, self.closed);
        let (base, count) = self.ring(RDBAL, RDBAH, RDLEN);
        let before = self.head;
        while self.head < count && self.tail < count && self.head != self.tail {
            let at = base.wrapping_add(u64::from(self.head) * DESCRIPTOR);
            if !self.ram.contains(at, DESCRIPTOR as usize) {
                break;
            }
            let mut descriptor = [0; DESCRIPTOR as usize];
            self.ram.read(at, &mut descriptor);
            if descriptor[STATUS as usize] & 1 == 0 {
                break;
            }
            let [buffer, rest] = [0, 8].map(|n| u64::from_le_bytes(descriptor[n..n + 8].try_into().unwrap()));
            self.dma.wrote(buffer, rest & 0xffff);
            self.dma.wrote(at, DESCRIPTOR);
            self.head = (self.head + 1) % count;
        }
        self.gather();
        self.head != before
    }

    /// The driver offers the descriptors up to `tail`. Which of them the card has filled is told by their
    /// statuses, so none may say so yet.
    fn offer(&mut self, tail: u32) {
        let (base, count) = self.ring(RDBAL, RDBAH, RDLEN);
        if tail < count && self.tail < count {
            while self.tail != tail {
                let at = base.wrapping_add(u64::from(self.tail) * DESCRIPTOR + STATUS);
                if self.ram.contains(at, 1) {
                    self.ram.write(at, &[0]);
                    self.dma.wrote(at, 1);
                }
                self.tail = (self.tail + 1) % count;
            }
        }
        self.tail = tail;
    }

    /// Take the causes that the card has found.
    fn gather(&mut self) {
        self.causes |= self.get(ICR);
    }

    fn read(&mut self, register: u64, size: usize) -> u64 {
        let value = match register & !3 {
            ICR => std::mem::take(&mut self.causes),
            IMS => self.enabled,
            RDH => self.head,
            RDT => self.tail,
            _ => return self.e1000.bar_read(0, register, size),
        };
        u64::from(value >> (8 * (register & 3)))
    }

    fn write(&mut self, register: u64, size: usize, value: u64) {
        match register {
            IMS => self.enabled |= value as u32,
            IMC => self.enabled &= !(value as u32),
            RDH => self.head = value as u32,
            RDT => self.offer(value as u32),
            TDT => {
                let (base, count) = self.ring(TDBAL, TDBAH, TDLEN);
                let mut at = self.get(TDH);
                self.e1000.bar_write(0, register, size, value);
                // Each may have been marked as sent.
                let end = self.get(TDH);
                while at < count && at != end {
                    self.dma.wrote(base.wrapping_add(u64::from(at) * DESCRIPTOR), DESCRIPTOR);
                    at = (at + 1) % count;
                }
            }
            _ => self.e1000.bar_write(0, register, size, value),
        }
        self.gather();
        if register == CTRL && value & CTRL_RESET != 0 {
            (self.causes, self.enabled) = (0, 0);
            (self.head, self.tail, self.closed) = (0, 0, 0);
        }
    }
}

impl PciFunction for Card {
    fn config(&mut self) -> &mut PciConfig {
        self.e1000.config()
    }

    fn bar_read(&mut self, bar: usize, offset: u64, size: usize) -> u64 {
        match (bar, offset & 4) {
            (0, _) => self.read(offset, size),
            (_, 0) => self.selected,
            _ => self.read(self.selected, 4),
        }
    }

    fn bar_write(&mut self, bar: usize, offset: u64, size: usize, value: u64) {
        match (bar, offset & 4) {
            (0, _) => self.write(offset, size, value),
            (_, 0) => self.selected = value & 0xffff_ffff,
            _ => self.write(self.selected, size, value),
        }
    }
}
