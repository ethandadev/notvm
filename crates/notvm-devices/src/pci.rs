//! A minimal PCIe host: ECAM config space plus a memory window that routes BAR accesses to functions.
use notvm_core::bus::Device;
use std::sync::{Arc, Mutex};

pub const ECAM_BASE: u64 = 0x3f00_0000;
pub const ECAM_SIZE: u64 = 0x0100_0000; // buses 0..15
pub const MMIO_BASE: u64 = 0x1000_0000;
pub const MMIO_SIZE: u64 = 0x2eff_0000;

/// PCI configuration header (type 0) with BAR sizing semantics.
pub struct PciConfig {
    data: [u8; 256],
    bar_size: [u64; 3], // 64-bit memory BARs occupying slots (0,1), (2,3), (4,5)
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
        PciConfig { data: d, bar_size: [0; 3] }
    }

    /// Declare a 64-bit, non-prefetchable memory BAR at slot `idx` (0, 2 or 4).
    pub fn add_bar64(&mut self, idx: usize, size: u64) {
        assert!(size.is_power_of_two() && idx % 2 == 0);
        self.bar_size[idx / 2] = size;
        self.data[0x10 + idx * 4] = 0x04; // memory, 64-bit
    }

    pub fn bar_addr(&self, idx: usize) -> u64 {
        let lo = u32::from_le_bytes(self.data[0x10 + idx * 4..0x14 + idx * 4].try_into().unwrap()) as u64 & !0xf;
        let hi = u32::from_le_bytes(self.data[0x14 + idx * 4..0x18 + idx * 4].try_into().unwrap()) as u64;
        hi << 32 | lo
    }

    pub fn bar_size(&self, idx: usize) -> u64 {
        self.bar_size[idx / 2]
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
                _ => {}
            }
        }
    }

    fn write_bar_byte(&mut self, o: usize, b: u8) {
        let slot = (o - 0x10) / 4;
        let pair = slot / 2;
        let size = self.bar_size[pair];
        if size == 0 {
            return;
        }
        let byte = (o - 0x10) % 4;
        if slot % 2 == 0 {
            // low dword: low bits are address-aligned to the BAR size, flags are read-only
            let mask = !(size - 1) as u32;
            let mask_byte = (mask >> (8 * byte)) as u8;
            let keep = if byte == 0 { 0x0f } else { 0 };
            self.data[o] = (b & mask_byte) | (self.data[o] & keep);
            if byte == 0 {
                self.data[o] = (b & mask_byte) | 0x04;
            }
        } else {
            self.data[o] = b;
        }
    }
}

/// A PCI function: config header plus BAR-backed MMIO.
pub trait PciFunction: Send {
    fn config(&mut self) -> &mut PciConfig;
    fn bar_read(&mut self, bar: usize, offset: u64, size: usize) -> u64;
    fn bar_write(&mut self, bar: usize, offset: u64, size: usize, value: u64);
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
        }
    }
}

/// PCI memory window: routes an access to whichever function's BAR contains it.
pub struct MmioWindow(pub Arc<Mutex<PciHost>>);

impl MmioWindow {
    fn locate(host: &mut PciHost, addr: u64) -> Option<(&mut Box<dyn PciFunction>, usize, u64)> {
        for (_, f) in host.slots.iter_mut() {
            for bar in [0usize, 2, 4] {
                let (base, size) = (f.config().bar_addr(bar), f.config().bar_size(bar));
                if size != 0 && base != 0 && addr >= base && addr < base + size {
                    return Some((f, bar, addr - base));
                }
            }
        }
        None
    }
}

impl Device for MmioWindow {
    fn read(&mut self, off: u64, size: usize) -> u64 {
        let mut host = self.0.lock().unwrap();
        match Self::locate(&mut host, MMIO_BASE + off) {
            Some((f, bar, o)) => f.bar_read(bar, o, size),
            None => u64::MAX >> (64 - size * 8),
        }
    }

    fn write(&mut self, off: u64, size: usize, val: u64) {
        let mut host = self.0.lock().unwrap();
        if let Some((f, bar, o)) = Self::locate(&mut host, MMIO_BASE + off) {
            f.bar_write(bar, o, size, val);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_sizing_and_programming() {
        let mut c = PciConfig::new(0x144d, 0xa808, 0x010802, 0x144d, 0xa801, 1);
        c.add_bar64(0, 0x4000);
        c.write(0x10, 4, 0xffff_ffff);
        c.write(0x14, 4, 0xffff_ffff);
        assert_eq!(c.read(0x10, 4) as u32, 0xffff_c004);
        c.write(0x10, 4, 0x1000_0000);
        c.write(0x14, 4, 0);
        assert_eq!(c.bar_addr(0), 0x1000_0000);
        assert_eq!(c.read(0, 2), 0x144d);
    }
}
