//! The PCI bus: one bus with a host bridge in slot 0 and a function in each slot after it. Configuration space
//! is reached in memory (ECAM) and through the ports 0xcf8 and 0xcfc.
//!
//! There is no firmware to give the functions their addresses, so they have them from the start.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use notvm_core::mem::GuestRam;
use notvm_devices::image::Image;
use notvm_devices::pci::{BarKind, PciConfig, PciFunction};

use crate::disk::Drive;
use crate::dma::Dma;
use crate::map;
use crate::network::Card;

/// Intel's Q35, whose bridge needs no driver.
const BRIDGE: (u16, u16) = (0x8086, 0x29c0);
/// The command register: ports and memory are answered for.
const ANSWERS: u64 = 0b11;

/// How often to look whether a frame has come.
const LOOK: Duration = Duration::from_micros(20);

/// Messages the functions have sent and the local APIC has not had: address and data.
pub type Messages = Arc<Mutex<Vec<(u64, u32)>>>;

struct Bridge(PciConfig);

impl PciFunction for Bridge {
    fn config(&mut self) -> &mut PciConfig {
        &mut self.0
    }

    fn bar_read(&mut self, _bar: usize, _offset: u64, _size: usize) -> u64 {
        0
    }

    fn bar_write(&mut self, _bar: usize, _offset: u64, _size: usize, _value: u64) {}
}

enum Function {
    Bridge(Box<Bridge>),
    Drive(Box<Drive>),
    Card(Box<Card>),
}

impl Function {
    fn any(&mut self) -> &mut dyn PciFunction {
        match self {
            Function::Bridge(f) => &mut **f,
            Function::Drive(f) => &mut **f,
            Function::Card(f) => &mut **f,
        }
    }

    /// Whether it pulls its interrupt line.
    fn line(&self) -> bool {
        match self {
            Function::Bridge(_) => false,
            Function::Drive(f) => f.line(),
            Function::Card(f) => f.line(),
        }
    }
}

pub struct Pci {
    /// By slot.
    functions: Vec<Function>,
    ram: Arc<GuestRam>,
    dma: Arc<Dma>,
    messages: Messages,
    /// What was last written to port 0xcf8.
    address: u32,
    /// Where the next registers go.
    memory: u64,
    ports: u64,
}

impl Pci {
    /// A bus with nothing but its bridge. `dma` is told of what the functions write to `ram`.
    pub fn new(ram: Arc<GuestRam>, dma: Arc<Dma>) -> Pci {
        let bridge = Bridge(PciConfig::new(BRIDGE.0, BRIDGE.1, 0x06_0000, 0, 0, 0));
        Pci {
            functions: vec![Function::Bridge(Box::new(bridge))],
            ram,
            dma,
            messages: Messages::default(),
            address: 0,
            memory: map::PCI,
            ports: map::PCI_PORTS.into(),
        }
    }

    pub fn add_disk(&mut self, disk: Image, serial: &str) -> std::io::Result<()> {
        let drive = Drive::new(self.ram.clone(), self.dma.clone(), disk, serial, self.messages.clone())?;
        self.add(Function::Drive(Box::new(drive)));
        Ok(())
    }

    pub fn add_network(&mut self, mac: [u8; 6]) {
        self.add(Function::Card(Box::new(Card::new(self.ram.clone(), self.dma.clone(), mac))));
    }

    /// Wait for so long, or until the network cards have written a frame to memory. Only here do they.
    pub fn listen(&mut self, time: Duration) -> bool {
        let end = Instant::now() + time;
        let mut cards: Vec<&mut Card> = self
            .functions
            .iter_mut()
            .filter_map(|f| if let Function::Card(c) = f { Some(&mut **c) } else { None })
            .collect();
        cards.iter_mut().for_each(|card| _ = card.listen(true));
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() || cards.iter_mut().any(|card| card.heard()) {
                break;
            }
            // Without a card there is nothing to look for.
            std::thread::sleep(if cards.is_empty() { left } else { left.min(LOOK) });
        }
        let mut heard = false;
        for card in cards {
            heard |= card.listen(false);
        }
        heard
    }

    /// Put it in the next slot, with addresses for its registers and the number of its line.
    fn add(&mut self, mut function: Function) {
        let slot = self.functions.len();
        assert!(slot <= map::PCI_SLOTS.into(), "every slot of the PCI bus is taken");
        let config = function.any().config();
        for bar in 0..6 {
            let size = config.bar_size(bar);
            let next = match config.bar_kind(bar) {
                BarKind::None | BarKind::High => continue,
                BarKind::Io => &mut self.ports,
                BarKind::Mem32 | BarKind::Mem64 => &mut self.memory,
            };
            // Behind another's a page apart at least, so that no page of memory holds two functions.
            let at = next.next_multiple_of(size);
            *next = (at + size).next_multiple_of(if config.bar_kind(bar) == BarKind::Io { 1 } else { 4096 });
            config.write(0x10 + 4 * bar, 4, at);
        }
        config.write(0x3c, 1, map::PCI_LINE as u64 + slot as u64 - 1);
        config.write(0x04, 2, ANSWERS);
        self.functions.push(function);
    }

    /// Whether the function in this slot pulls its line.
    pub fn line(&self, slot: u8) -> bool {
        self.functions.get(usize::from(slot)).is_some_and(Function::line)
    }

    /// The messages sent since last asked, in their order.
    pub fn messages(&mut self) -> Vec<(u64, u32)> {
        std::mem::take(&mut self.messages.lock().unwrap())
    }

    /// The machine ends: what is only in memory is written out.
    pub fn power_down(&mut self) {
        self.functions.iter_mut().for_each(|f| f.any().power_down());
    }

    /// An address in [`map::ECAM`] or [`map::PCI`].
    pub fn read(&mut self, at: u64, size: u8) -> u64 {
        if at >= map::ECAM {
            return self.config_read(at - map::ECAM, size);
        }
        match self.find(at, false) {
            Some((f, bar, offset)) => f.any().bar_read(bar, offset, size.into()),
            None => !0,
        }
    }

    pub fn write(&mut self, at: u64, size: u8, value: u64) {
        if at >= map::ECAM {
            self.config_write(at - map::ECAM, size, value);
        } else if let Some((f, bar, offset)) = self.find(at, false) {
            f.any().bar_write(bar, offset, size.into(), value);
        }
    }

    /// `None` where no function has this port.
    pub fn input(&mut self, port: u16, size: u8) -> Option<u32> {
        if port == map::PCI_CONFIG && size == 4 {
            return Some(self.address);
        }
        if let Some(offset) = self.selected(port, size) {
            return Some(offset.map_or(!0, |offset| self.config_read(offset, size) as u32));
        }
        let (f, bar, offset) = self.find(port.into(), true)?;
        Some(f.any().bar_read(bar, offset, size.into()) as u32)
    }

    pub fn output(&mut self, port: u16, size: u8, value: u32) {
        if port == map::PCI_CONFIG && size == 4 {
            self.address = value & 0x80ff_fffc;
        } else if let Some(offset) = self.selected(port, size) {
            if let Some(offset) = offset {
                self.config_write(offset, size, value.into());
            }
        } else if let Some((f, bar, offset)) = self.find(port.into(), true) {
            f.any().bar_write(bar, offset, size.into(), value.into());
        }
    }

    /// For a port from 0xcfc to 0xcff, what of configuration space it is, as an offset into ECAM: `None` inside
    /// while the address is not enabled, or is for a bus that is not there.
    fn selected(&self, port: u16, size: u8) -> Option<Option<u64>> {
        let byte = u64::from(port.checked_sub(map::PCI_CONFIG + 4).filter(|&byte| byte < 4)?);
        let address = u64::from(self.address);
        let there = address >> 31 == 1 && address >> 16 & 0xff == 0 && byte + u64::from(size) <= 4;
        Some(there.then_some((address & 0xff00) << 4 | address & 0xfc | byte))
    }

    /// The slot and register at an offset into ECAM.
    fn place(&mut self, offset: u64) -> Option<(&mut Function, usize)> {
        let (slot, function) = (offset >> 15 & 0x1f, offset >> 12 & 7);
        let f = self.functions.get_mut(slot as usize).filter(|_| function == 0)?;
        Some((f, (offset & 0xfff) as usize))
    }

    fn config_read(&mut self, offset: u64, size: u8) -> u64 {
        self.place(offset).map_or(!0, |(f, register)| f.any().config().read(register, size.into()))
    }

    fn config_write(&mut self, offset: u64, size: u8, value: u64) {
        if let Some((f, register)) = self.place(offset) {
            f.any().config().write(register, size.into(), value);
            f.any().config_written();
        }
    }

    /// The function whose registers are at an address of memory, or at a port, with the BAR and the offset in it.
    fn find(&mut self, at: u64, ports: bool) -> Option<(&mut Function, usize, u64)> {
        let answers = if ports { 1 } else { 2 };
        for f in &mut self.functions {
            let config = f.any().config();
            if config.command() & answers == 0 {
                continue;
            }
            let found = (0..6).find_map(|bar| {
                let fits = match config.bar_kind(bar) {
                    BarKind::Io => ports,
                    BarKind::Mem32 | BarKind::Mem64 => !ports,
                    BarKind::None | BarKind::High => false,
                };
                let offset = at.checked_sub(config.bar_addr(bar)).filter(|&o| fits && o < config.bar_size(bar))?;
                Some((bar, offset))
            });
            if let Some((bar, offset)) = found {
                return Some((f, bar, offset));
            }
        }
        None
    }
}
