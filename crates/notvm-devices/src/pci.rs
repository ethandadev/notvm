//! A minimal PCIe host: ECAM config space plus a memory window that routes BAR accesses to functions.
use crate::msix;
use notvm_core::bus::{Device, UNSAVED};
use notvm_core::state::{damaged, restore_own, Reader, Writer, OTHER_DEVICES};
use std::sync::{Arc, Mutex};

pub use notvm_core::boot::{PCIE_ECAM_BASE as ECAM_BASE, PCIE_ECAM_SIZE as ECAM_SIZE};
pub use notvm_core::boot::{PCIE_IO_BASE as IO_BASE, PCIE_IO_SIZE as IO_SIZE};
pub use notvm_core::boot::{PCIE_MMIO64_BASE as MMIO64_BASE, PCIE_MMIO64_SIZE as MMIO64_SIZE};
pub use notvm_core::boot::{PCIE_MMIO_BASE as MMIO_BASE, PCIE_MMIO_SIZE as MMIO_SIZE};

#[derive(Clone, Copy, PartialEq)]
pub enum BarKind {
    None,
    Mem32,
    Mem64,
    /// Upper half of a 64-bit BAR.
    High,
    Io,
}

/// PCI configuration header (type 0) with BAR sizing semantics.
pub struct PciConfig {
    data: [u8; 256],
    bar_size: [u64; 6],
    bar_kind: [BarKind; 6],
    /// Where the next capability's offset is to be written, and where the capability goes.
    cap_link: usize,
    cap_free: usize,
    msix: Option<usize>,
}

impl PciConfig {
    pub fn new(vendor: u16, device: u16, class: u32, subsys_vendor: u16, subsys_id: u16, int_pin: u8) -> PciConfig {
        let mut d = [0u8; 256];
        d[0..2].copy_from_slice(&vendor.to_le_bytes());
        d[2..4].copy_from_slice(&device.to_le_bytes());
        d[8] = 0x01; // revision
        d[9] = class as u8; // prog-if
        d[10] = (class >> 8) as u8; // subclass
        d[11] = (class >> 16) as u8; // class
        d[0x2c..0x2e].copy_from_slice(&subsys_vendor.to_le_bytes());
        d[0x2e..0x30].copy_from_slice(&subsys_id.to_le_bytes());
        d[0x3d] = int_pin;
        let (bar_size, bar_kind) = ([0; 6], [BarKind::None; 6]);
        PciConfig { data: d, bar_size, bar_kind, cap_link: 0x34, cap_free: 0x40, msix: None }
    }

    /// Be another maker's part that works the same way. Before the guest has looked.
    pub fn set_ids(&mut self, vendor: u16, device: u16, subsystem_vendor: u16, subsystem: u16) {
        for (at, value) in [(0, vendor), (2, device), (0x2c, subsystem_vendor), (0x2e, subsystem)] {
            self.data[at..at + 2].copy_from_slice(&value.to_le_bytes());
        }
    }

    fn add_bar(&mut self, idx: usize, size: u64, kind: BarKind, flags: u8) {
        // The upper half of a 64-bit BAR is writable in every bit, which is right up to 4 GiB.
        assert!(size.is_power_of_two() && size <= 1 << 32);
        self.bar_size[idx] = size;
        self.bar_kind[idx] = kind;
        self.data[0x10 + idx * 4] = flags;
    }

    /// 64-bit, non-prefetchable memory BAR at slot `idx` (uses slots idx and idx+1).
    pub fn add_bar64(&mut self, idx: usize, size: u64) {
        self.add_bar(idx, size, BarKind::Mem64, 0x04);
        self.bar_kind[idx + 1] = BarKind::High;
    }

    /// 32-bit, non-prefetchable memory BAR.
    pub fn add_bar32(&mut self, idx: usize, size: u64) {
        self.add_bar(idx, size, BarKind::Mem32, 0x00);
    }

    /// I/O port BAR.
    pub fn add_io_bar(&mut self, idx: usize, size: u64) {
        self.add_bar(idx, size, BarKind::Io, 0x01);
    }

    /// Append a vendor-specific capability (ID 0x09); `body` follows the ID, next-pointer and length bytes.
    pub fn add_vendor_capability(&mut self, body: &[u8]) {
        let mut all = vec![body.len() as u8 + 3];
        all.extend_from_slice(body);
        self.add_capability(0x09, &all);
    }

    /// Append an MSI-X capability: `vectors` messages, with the table and pending bits in BAR `bar` at the given
    /// offsets.
    pub fn add_msix(&mut self, vectors: u16, bar: u8, table: u32, pending: u32) {
        let mut body = (vectors - 1).to_le_bytes().to_vec();
        body.extend_from_slice(&(table | bar as u32).to_le_bytes());
        body.extend_from_slice(&(pending | bar as u32).to_le_bytes());
        self.msix = Some(self.add_capability(0x11, &body));
    }

    /// Append a PCI Express capability (version 2) of a Root Complex Integrated Endpoint. Every function here sits on
    /// the root bus with no root port above it, and a regular Endpoint must have one: Windows does not start a device
    /// that says it is an Endpoint and has none (its installer then found neither the USB controller nor the disc in
    /// it). An integrated endpoint has no link, so the link registers are 0, as the specification asks, and `lspci -vv`
    /// shows no link speed. Every register is read-only here.
    pub fn add_pcie_integrated_endpoint(&mut self) {
        let mut body = vec![0u8; 0x3a];
        let mut put = |at: usize, v: &[u8]| body[at - 2..at - 2 + v.len()].copy_from_slice(v);
        put(2, &0x0092u16.to_le_bytes()); // version 2, Root Complex Integrated Endpoint
        put(4, &0x0000_8001u32.to_le_bytes()); // device capabilities: 256-byte payload, role-based error reporting
        put(8, &0x2010u16.to_le_bytes()); // device control
        put(0x24, &0x0000_0012u32.to_le_bytes()); // device capabilities 2: completion timeout ranges, ARI-less
        self.add_capability(0x10, &body);
    }

    /// Whether the driver has turned MSI-X on, and whether it has masked the whole function.
    pub fn msix_state(&self) -> msix::State {
        let control = self.msix.map_or(0, |at| self.data[at + 3]);
        msix::State { enabled: control & 0x80 != 0, masked: control & 0x40 != 0 }
    }

    /// Append capability `id`, whose bytes after the ID and next-pointer are `body`. Returns where it is.
    fn add_capability(&mut self, id: u8, body: &[u8]) -> usize {
        let (at, len) = (self.cap_free, body.len() + 2);
        assert!(at + len <= 256, "capability list overflows config space");
        self.data[self.cap_link] = at as u8;
        self.data[at] = id;
        self.data[at + 2..at + len].copy_from_slice(body);
        self.data[0x06] |= 0x10; // status: capabilities list
        (self.cap_link, self.cap_free) = (at + 1, (at + len).next_multiple_of(4));
        at
    }

    pub fn bar_kind(&self, idx: usize) -> BarKind {
        self.bar_kind[idx]
    }

    pub fn command(&self) -> u16 {
        u16::from_le_bytes([self.data[4], self.data[5]])
    }

    pub fn bar_addr(&self, idx: usize) -> u64 {
        let lo = u32::from_le_bytes(self.data[0x10 + idx * 4..0x14 + idx * 4].try_into().unwrap()) as u64;
        match self.bar_kind[idx] {
            BarKind::Mem64 => {
                let hi = u32::from_le_bytes(self.data[0x14 + idx * 4..0x18 + idx * 4].try_into().unwrap()) as u64;
                hi << 32 | (lo & !0xf)
            }
            BarKind::Io => lo & !0x3,
            _ => lo & !0xf,
        }
    }

    pub fn bar_size(&self, idx: usize) -> u64 {
        self.bar_size[idx]
    }

    pub fn read(&self, off: usize, size: usize) -> u64 {
        if off + size > 256 {
            return 0;
        }
        let mut v = 0u64;
        for i in 0..size {
            v |= (self.data[off + i] as u64) << (8 * i);
        }
        v
    }

    pub fn write(&mut self, off: usize, size: usize, val: u64) {
        for i in 0..size {
            let (o, b) = (off + i, (val >> (8 * i)) as u8);
            match o {
                0x04 | 0x05 | 0x0c | 0x3c => self.data[o] = b, // command, cache line, interrupt line
                0x10..=0x27 => self.write_bar_byte(o, b),
                // MSI-X message control: only the enable and function-mask bits are writable.
                _ if self.msix.is_some_and(|at| o == at + 3) => self.data[o] = self.data[o] & 0x3f | b & 0xc0,
                _ => {}
            }
        }
    }

    fn write_bar_byte(&mut self, o: usize, b: u8) {
        let slot = (o - 0x10) / 4;
        let byte = (o - 0x10) % 4;
        match self.bar_kind[slot] {
            BarKind::None => {}
            BarKind::High => self.data[o] = b,
            kind => {
                // Low dword: address bits above the size are writable, the low flag bits are read-only.
                let size = self.bar_size[slot];
                let flag_bits: u32 = if kind == BarKind::Io { 0x3 } else { 0xf };
                let mask = (!(size - 1)) as u32 & !flag_bits;
                let mask_byte = (mask >> (8 * byte)) as u8;
                let flags = if byte == 0 { self.data[o] & flag_bits as u8 } else { 0 };
                self.data[o] = (b & mask_byte) | flags;
            }
        }
    }
}

/// A PCI function: config header plus BAR-backed MMIO.
pub trait PciFunction: Send {
    fn config(&mut self) -> &mut PciConfig;
    fn bar_read(&mut self, bar: usize, offset: u64, size: usize) -> u64;
    fn bar_write(&mut self, bar: usize, offset: u64, size: usize, value: u64);
    /// The driver has written to configuration space.
    fn config_written(&mut self) {}

    /// As on [`Device`]: stop and restart the function's own work, and save and restore everything but its
    /// configuration space, which the host sees to.
    fn freeze(&mut self) {}
    fn thaw(&mut self) {}
    fn power_down(&mut self) {}
    fn save(&mut self, _w: &mut Writer) -> Result<(), String> {
        Err(UNSAVED.into())
    }
    fn restore(&mut self, _r: &mut Reader) -> Result<(), String> {
        Err(UNSAVED.into())
    }
}

/// The Bus Master bit of a function that moves data itself: with it cleared, the guest's memory is not the function's
/// to touch, and what it has not begun waits. Only clearing the bit halts a function, so a driver that never sets it is
/// served as before. The function asks [`BusMaster::halted`] what it is, and tells it of config writes, doorbells and
/// resets.
#[derive(Default)]
pub struct BusMaster {
    /// The bit as the last config write left it.
    on: bool,
    halt: Option<Halt>,
}

struct Halt {
    /// Where the BARs were, and whether they have been written since.
    bars: [u64; 6],
    moved: bool,
}

/// What a config write asks of a function.
#[derive(Debug, PartialEq)]
pub enum Turn {
    Same,
    Halt,
    GoOn,
}

fn bars(cfg: &PciConfig) -> [u64; 6] {
    std::array::from_fn(|i| cfg.bar_addr(i))
}

impl BusMaster {
    /// After every config write, and after the config space of a suspended machine has come back.
    ///
    /// A system that starts measures every BAR by writing to it. The rings are then those of the system before, whose
    /// memory it has, and it sets the bit before it resets the function: only that reset, or a doorbell, has the
    /// function go on. A driver that only had the bit off for a while leaves the BARs alone, and is served at once.
    pub fn written(&mut self, cfg: &PciConfig) -> Turn {
        let on = cfg.command() & 1 << 2 != 0;
        let before = std::mem::replace(&mut self.on, on);
        let bars = bars(cfg);
        let Some(halt) = &mut self.halt else {
            if !before || on {
                return Turn::Same;
            }
            self.halt = Some(Halt { bars, moved: false });
            return Turn::Halt;
        };
        halt.moved |= halt.bars != bars;
        if !on || halt.moved {
            return Turn::Same;
        }
        self.halt = None;
        Turn::GoOn
    }

    pub fn halted(&self) -> bool {
        self.halt.is_some()
    }

    /// A doorbell. A driver that has the bit on means what is in its rings: says whether the function goes on now.
    pub fn rung(&mut self) -> bool {
        self.on && self.halt.take().is_some()
    }

    /// The function was reset, so what was in its rings is forgotten. Says whether it is still halted, which it is
    /// while the bit is off.
    pub fn reset(&mut self, cfg: &PciConfig) -> bool {
        let off = self.halt.is_some() && !self.on;
        self.halt = off.then(|| Halt { bars: bars(cfg), moved: false });
        off
    }

    /// Last in the function's state, and there only of a halted one, so that the state of any other is as it was.
    pub fn save(&self, w: &mut Writer) {
        if let Some(halt) = &self.halt {
            w.bool(halt.moved);
        }
    }

    /// Says whether the function was halted.
    pub fn restore(&mut self, r: &mut Reader, cfg: &PciConfig) -> Result<bool, String> {
        self.halt = None;
        if !r.at_end() {
            self.halt = Some(Halt { bars: bars(cfg), moved: r.bool()? });
        }
        Ok(self.halted())
    }
}

/// What a driver and a system that starts do to a function, for the tests of each.
#[cfg(test)]
pub mod driver {
    use super::PciFunction;

    pub fn bus_master(function: &mut dyn PciFunction, on: bool) {
        function.config().write(4, 2, if on { 6 } else { 2 });
        function.config_written();
    }

    /// Measure the BARs, and put them back.
    pub fn measure_bars(function: &mut dyn PciFunction) {
        for register in (0x10..0x28).step_by(4) {
            let was = function.config().read(register, 4);
            for value in [0xffff_ffff, was] {
                function.config().write(register, 4, value);
                function.config_written();
            }
        }
    }
}

#[derive(Default)]
pub struct PciHost {
    slots: Vec<(u8, Box<dyn PciFunction>)>, // (device number on bus 0, function)
}

impl PciHost {
    pub fn add(&mut self, dev: u8, f: Box<dyn PciFunction>) {
        self.slots.push((dev, f));
    }

    fn func(&mut self, dev: u8) -> Option<&mut Box<dyn PciFunction>> {
        self.slots.iter_mut().find(|(d, _)| *d == dev).map(|(_, f)| f)
    }

    fn save(&mut self, w: &mut Writer) -> Result<(), String> {
        w.u32(self.slots.len() as u32);
        for (dev, function) in &mut self.slots {
            let mut own = Writer::default();
            function.save(&mut own)?;
            w.u8(*dev);
            w.bytes(&function.config().data);
            w.bytes(&own.0);
        }
        Ok(())
    }

    fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        if r.u32()? as usize != self.slots.len() {
            return Err(OTHER_DEVICES.into());
        }
        for (dev, function) in &mut self.slots {
            if r.u8()? != *dev {
                return Err(OTHER_DEVICES.into());
            }
            let config = r.bytes()?;
            function.config().data = config.try_into().map_err(|_| damaged())?;
            function.config_written();
            restore_own(r.bytes()?, |own| function.restore(own))?;
        }
        Ok(())
    }
}

/// ECAM region: config space reads/writes.
pub struct Ecam(pub Arc<Mutex<PciHost>>);

impl Device for Ecam {
    fn read(&mut self, off: u64, size: usize) -> u64 {
        let (bus, dev, func, reg) = ((off >> 20) & 0xff, (off >> 15) & 0x1f, (off >> 12) & 7, (off & 0xfff) as usize);
        let mut host = self.0.lock().unwrap();
        match (bus, func, host.func(dev as u8)) {
            (0, 0, Some(f)) => f.config().read(reg, size),
            _ => u64::MAX >> (64 - size * 8), // no device: all ones
        }
    }

    fn write(&mut self, off: u64, size: usize, val: u64) {
        let (bus, dev, func, reg) = ((off >> 20) & 0xff, (off >> 15) & 0x1f, (off >> 12) & 7, (off & 0xfff) as usize);
        let mut host = self.0.lock().unwrap();
        if let (0, 0, Some(f)) = (bus, func, host.func(dev as u8)) {
            f.config().write(reg, size, val);
            f.config_written();
        }
    }

    // The functions are reached through this and both windows; they are saved here, once.
    fn freeze(&mut self) {
        self.0.lock().unwrap().slots.iter_mut().for_each(|(_, f)| f.freeze());
    }

    fn thaw(&mut self) {
        self.0.lock().unwrap().slots.iter_mut().for_each(|(_, f)| f.thaw());
    }

    fn power_down(&mut self) {
        self.0.lock().unwrap().slots.iter_mut().for_each(|(_, f)| f.power_down());
    }

    fn save(&mut self, w: &mut Writer) -> Result<(), String> {
        self.0.lock().unwrap().save(w)
    }

    fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        self.0.lock().unwrap().restore(r)
    }
}

/// PCI window (memory or I/O): routes an access to whichever function's BAR contains it.
pub struct MmioWindow {
    host: Arc<Mutex<PciHost>>,
    io: bool,
    /// The address the window starts at (I/O ports are counted from 0).
    base: u64,
}

impl MmioWindow {
    pub fn memory(host: Arc<Mutex<PciHost>>) -> MmioWindow {
        MmioWindow { host, io: false, base: MMIO_BASE }
    }

    /// The window above 4 GiB, for large 64-bit BARs.
    pub fn memory64(host: Arc<Mutex<PciHost>>) -> MmioWindow {
        MmioWindow { host, io: false, base: MMIO64_BASE }
    }

    pub fn io(host: Arc<Mutex<PciHost>>) -> MmioWindow {
        MmioWindow { host, io: true, base: 0 }
    }

    fn locate(&self, host: &mut PciHost, off: u64) -> Option<(*mut Box<dyn PciFunction>, usize, u64)> {
        let (addr, cmd_bit) = (self.base + off, if self.io { 1u16 } else { 2u16 });
        for (_, f) in host.slots.iter_mut() {
            if f.config().command() & cmd_bit == 0 {
                continue;
            }
            for bar in 0..6 {
                let kind = f.config().bar_kind(bar);
                let matches =
                    if self.io { kind == BarKind::Io } else { matches!(kind, BarKind::Mem32 | BarKind::Mem64) };
                let (base, size) = (f.config().bar_addr(bar), f.config().bar_size(bar));
                if matches && addr >= base && addr < base + size {
                    return Some((f as *mut _, bar, addr - base));
                }
            }
        }
        None
    }
}

impl Device for MmioWindow {
    fn read(&mut self, off: u64, size: usize) -> u64 {
        let mut host = self.host.lock().unwrap();
        match self.locate(&mut host, off) {
            // SAFETY: the pointer refers into `host`, which stays locked for the duration of the call.
            Some((f, bar, o)) => unsafe { (*f).bar_read(bar, o, size) },
            None => u64::MAX >> (64 - size * 8),
        }
    }

    fn write(&mut self, off: u64, size: usize, val: u64) {
        let mut host = self.host.lock().unwrap();
        if let Some((f, bar, o)) = self.locate(&mut host, off) {
            // SAFETY: as above.
            unsafe { (*f).bar_write(bar, o, size, val) }
        }
    }

    // A window holds nothing: see `Ecam`.
    fn save(&mut self, _w: &mut Writer) -> Result<(), String> {
        Ok(())
    }

    fn restore(&mut self, _r: &mut Reader) -> Result<(), String> {
        Ok(())
    }
}

/// What each device saves, held against what it saved when its state was last given a number.
#[cfg(test)]
pub(crate) mod saved {
    use super::{BusMaster, Halt};

    /// `bytes` is what `device` saves with every field set to something of its own; `pin` is their length and FNV-1a.
    #[track_caller]
    pub fn pinned(device: &str, bytes: &[u8], pin: (usize, u64)) {
        let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
        assert!(
            (bytes.len(), hash) == pin,
            "what {device} saves has changed. A release before would call such a machine damaged. If this is the first \
             change since the last release, give the saved states a bit of their own (`WRITTEN_BY_1_6` in \
             crates/notvm-cli/src/suspend.rs), and read the older ones on; then put ({}, {hash:#x}) here",
            bytes.len()
        );
    }

    /// As it is in a function that a driver has halted, after its BARs were moved.
    pub fn halted() -> BusMaster {
        BusMaster { on: false, halt: Some(Halt { bars: [0; 6], moved: true }) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_is_pinned() {
        let mut host = PciHost::default();
        host.add(3, Box::new(Card(PciConfig::new(0x1234, 0x5678, 0x010203, 4, 5, 1), 2)));
        host.add(5, Box::new(Card(PciConfig::new(0x4321, 0x8765, 0x030201, 5, 4, 1), 1)));
        let mut w = Writer::default();
        host.save(&mut w).unwrap();
        saved::pinned("the PCI bus", &w.0, (574, 0x9cd1_9d80_0ce6_2f5f));
    }

    /// The virtio-gpu adapter without 3D, from outside: what 3D adds holds pictures of the Mac's GPU, and is not
    /// pinned here.
    #[test]
    fn what_the_display_adapter_saves_is_pinned() {
        use notvm_core::fb::{Framebuffer, CURSOR_SIZE};
        let mut w = Writer::default();
        [1, 2].iter().for_each(|&v| w.u32(v));
        w.u64(3);
        w.u8(4);
        w.u16(1);
        w.u32(5);
        w.u8(6);
        w.u8(1);
        for q in 1..=2u64 {
            w.u16(64);
            w.bool(false);
            [q << 12, q << 13, q << 14].iter().for_each(|&v| w.u64(v));
            w.u16(7);
        }
        // One picture, which is a part of the screen's and the pointer's.
        w.u32(1);
        [1, CURSOR_SIZE, CURSOR_SIZE].iter().for_each(|&v| w.u32(v));
        w.bool(true);
        w.bytes(&(0..CURSOR_SIZE * CURSOR_SIZE * 4).map(|b| b as u8).collect::<Vec<_>>());
        w.u32(1);
        w.u64(0x4000_0000);
        w.u32(CURSOR_SIZE * CURSOR_SIZE * 4);
        w.bool(true);
        [1, 2, 3, 32, 16].iter().for_each(|&v| w.u32(v));
        w.u32(1);
        w.bool(true);
        [8, 9, 10, 11].iter().for_each(|&v| w.u32(v));
        [640, 480].iter().for_each(|&v| w.u32(v));
        w.bool(false);

        let ram = std::sync::Arc::new(notvm_core::mem::GuestRam::new(0x4000_0000, 1 << 16));
        let screen = std::sync::Arc::new(Framebuffer::new(64, 64));
        let mut gpu = crate::virtio_gpu::VirtioGpu::with_irq(ram, screen, Box::new(|_| {}), false);
        let mut r = Reader::new(&w.0);
        gpu.restore(&mut r).unwrap();
        r.finish().unwrap();
        let mut again = Writer::default();
        gpu.save(&mut again).unwrap();
        assert!(again.0 == w.0, "see `saved::pinned` for what to do");
    }

    /// A card that keeps this many numbers, as two network cards in one slot keep different ones.
    struct Card(PciConfig, usize);

    impl PciFunction for Card {
        fn config(&mut self) -> &mut PciConfig {
            &mut self.0
        }
        fn bar_read(&mut self, _: usize, _: u64, _: usize) -> u64 {
            0
        }
        fn bar_write(&mut self, _: usize, _: u64, _: usize, _: u64) {}
        fn save(&mut self, w: &mut Writer) -> Result<(), String> {
            (0..self.1).for_each(|_| w.u64(0));
            Ok(())
        }
        fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
            (0..self.1).try_for_each(|_| r.u64().map(drop))
        }
    }

    #[test]
    fn another_card_in_the_same_slot_is_not_called_damage() {
        let host = |length| {
            let mut host = PciHost::default();
            host.add(1, Box::new(Card(PciConfig::new(1, 2, 3, 4, 5, 1), length)));
            host
        };
        for (saved, by) in [(1, 2), (2, 1)] {
            let mut w = Writer::default();
            host(saved).save(&mut w).unwrap();
            assert_eq!(host(by).restore(&mut Reader::new(&w.0)), Err(OTHER_DEVICES.to_string()));
            host(saved).restore(&mut Reader::new(&w.0)).unwrap();
        }
    }

    #[test]
    fn bar_sizing_and_programming() {
        let mut c = PciConfig::new(0x144d, 0xa808, 0x010802, 0x144d, 0xa801, 1);
        c.add_bar64(0, 0x4000);
        c.add_io_bar(2, 0x40);
        c.write(0x10, 4, 0xffff_ffff);
        c.write(0x14, 4, 0xffff_ffff);
        assert_eq!(c.read(0x10, 4) as u32, 0xffff_c004);
        c.write(0x10, 4, 0x1000_0000);
        c.write(0x14, 4, 0);
        assert_eq!(c.bar_addr(0), 0x1000_0000);
        c.write(0x18, 4, 0xffff_ffff);
        assert_eq!(c.read(0x18, 4) as u32, 0xffff_ffc1);
        c.write(0x18, 4, 0x1000);
        assert_eq!(c.bar_addr(2), 0x1000);
        assert_eq!(c.read(0, 2), 0x144d);
    }

    #[test]
    fn a_4_gib_bar_is_sized_and_placed_above_4_gib() {
        let mut c = PciConfig::new(0x144d, 0xa808, 0x010802, 0x144d, 0xa801, 1);
        c.add_bar64(2, 1 << 32);
        c.write(0x18, 4, 0xffff_ffff);
        c.write(0x1c, 4, 0xffff_ffff);
        assert_eq!((c.read(0x18, 4), c.read(0x1c, 4)), (0x4, 0xffff_ffff));
        c.write(0x18, 4, 0);
        c.write(0x1c, 4, 4);
        assert_eq!(c.bar_addr(2), 0x4_0000_0000);
    }

    #[test]
    fn capabilities_form_a_list_and_msix_is_switched_by_its_control_word() {
        let mut c = PciConfig::new(0x144d, 0xa808, 0x010802, 0x144d, 0xa801, 1);
        c.add_vendor_capability(&[1, 2]);
        c.add_msix(16, 0, 0x2000, 0x3000);
        let first = c.read(0x34, 1) as usize;
        let second = c.read(first + 1, 1) as usize;
        assert_eq!((c.read(first, 1), c.read(second, 1), c.read(second + 1, 1)), (0x09, 0x11, 0));
        assert_eq!((c.read(second + 2, 2), c.read(second + 4, 4), c.read(second + 8, 4)), (15, 0x2000, 0x3000));
        assert!(!c.msix_state().enabled);
        c.write(second + 2, 2, 0xffff);
        assert_eq!(c.read(second + 2, 2), 0xc00f);
        assert!(c.msix_state().enabled && c.msix_state().masked);
    }

    #[test]
    fn a_pcie_capability_is_that_of_an_integrated_endpoint_with_no_link() {
        let mut c = PciConfig::new(0x144d, 0xa808, 0x010802, 0x144d, 0xa801, 1);
        c.add_pcie_integrated_endpoint();
        let at = c.read(0x34, 1) as usize;
        assert_eq!(c.read(at, 1), 0x10);
        assert_eq!(c.read(at + 2, 2) >> 4 & 0xf, 9, "not 0, an Endpoint: Windows wants a root port above one");
        assert_eq!(c.read(at + 2, 2) & 0xf, 2);
        // Link capabilities, control and status, and the second set of them.
        for link in [0x0c, 0x10, 0x2c, 0x30] {
            assert_eq!(c.read(at + link, 4), 0, "{link:#x}");
        }
        c.write(at + 2, 2, 0xffff);
        assert_eq!(c.read(at + 2, 2), 0x92, "read-only");
    }

    #[test]
    fn survives_any_access() {
        use crate::fuzz::Rng;
        struct Dummy(PciConfig);
        impl PciFunction for Dummy {
            fn config(&mut self) -> &mut PciConfig {
                &mut self.0
            }
            fn bar_read(&mut self, _: usize, _: u64, _: usize) -> u64 {
                0
            }
            fn bar_write(&mut self, _: usize, _: u64, _: usize, _: u64) {}
        }
        let mut cfg = PciConfig::new(0x8086, 0x100e, 0x020000, 0x8086, 1, 1);
        cfg.add_bar64(0, 0x4000);
        cfg.add_io_bar(2, 0x40);
        cfg.add_bar32(3, 0x1000);
        let host = Arc::new(Mutex::new(PciHost::default()));
        host.lock().unwrap().add(1, Box::new(Dummy(cfg)));
        let mut ecam = Ecam(host.clone());
        let mut windows = [MmioWindow::memory(host.clone()), MmioWindow::io(host)];
        for seed in 0..200 {
            let mut rng = Rng::new(seed);
            for _ in 0..500 {
                let size = 1 << rng.below(4);
                let register = (1 << 15) | rng.below(0x1000);
                ecam.write(register, size, rng.value());
                ecam.read(register, size);
                // Addresses at the very top of the window and beyond any BAR.
                let at = if rng.below(2) == 0 { rng.value() % MMIO_SIZE } else { rng.below(0x1_0000) };
                for w in &mut windows {
                    w.write(at, size, rng.value());
                    w.read(at, size);
                }
            }
        }
    }
}
