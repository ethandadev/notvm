//! MMIO bus: routes guest physical accesses to device models.
use crate::state::{damaged, Reader, Writer};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::Duration;

/// What a device says when it has no way to be saved.
pub const UNSAVED: &str = "a device of this machine cannot be saved yet";

pub trait Device: Send {
    fn read(&mut self, offset: u64, size: usize) -> u64;
    fn write(&mut self, offset: u64, size: usize, value: u64);

    /// The machine is about to be saved: stop any work of the device's own that writes guest memory or raises
    /// interrupts. The processors are already held.
    fn freeze(&mut self) {}
    /// It was not saved after all.
    fn thaw(&mut self) {}
    /// The machine is about to be ended: write out what is held only in memory.
    fn power_down(&mut self) {}
    /// Write down what a freshly made device would need to carry on as this one. A device that does not say how
    /// refuses, so that a new one can never be left out of a saved machine by accident.
    fn save(&mut self, _w: &mut Writer) -> Result<(), String> {
        Err(UNSAVED.into())
    }
    /// Carry on from what [`Device::save`] wrote, before any processor runs.
    fn restore(&mut self, _r: &mut Reader) -> Result<(), String> {
        Err(UNSAVED.into())
    }
}

pub type SharedDevice = Arc<Mutex<dyn Device>>;

#[derive(Default)]
pub struct Bus {
    devices: Vec<(u64, u64, SharedDevice)>,
}

impl Bus {
    pub fn add(&mut self, base: u64, size: u64, dev: SharedDevice) {
        self.devices.push((base, size, dev));
    }

    fn find(&self, addr: u64) -> Option<(u64, &SharedDevice)> {
        self.devices.iter().find(|(b, s, _)| addr >= *b && addr < b + s).map(|(b, _, d)| (addr - b, d))
    }

    pub fn freeze(&self) {
        self.devices.iter().for_each(|(_, _, d)| d.lock().unwrap().freeze());
    }

    pub fn thaw(&self) {
        self.devices.iter().for_each(|(_, _, d)| d.lock().unwrap().thaw());
    }

    /// Tell every device that the process is about to end. One that is busy is waited for, but not for ever: whoever
    /// holds it may be the thread that failed, and the machine has to end all the same.
    pub fn power_down(&self) {
        for (_, _, device) in &self.devices {
            for _ in 0..200 {
                match device.try_lock() {
                    Ok(mut device) => device.power_down(),
                    Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner().power_down(),
                    Err(TryLockError::WouldBlock) => {
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                }
                break;
            }
        }
    }

    /// Every device, each under the address it is at.
    pub fn save(&self, w: &mut Writer) -> Result<(), String> {
        w.u32(self.devices.len() as u32);
        for (base, _, device) in &self.devices {
            let mut own = Writer::default();
            device.lock().unwrap().save(&mut own)?;
            w.u64(*base);
            w.bytes(&own.0);
        }
        Ok(())
    }

    /// Give each device its own back. The machine must have the same devices, at the same addresses.
    pub fn restore(&self, r: &mut Reader) -> Result<(), String> {
        const OTHER: &str = "the machine was suspended with other devices";
        if r.u32()? as usize != self.devices.len() {
            return Err(OTHER.into());
        }
        for (base, _, device) in &self.devices {
            if r.u64()? != *base {
                return Err(OTHER.into());
            }
            let mut own = Reader::new(r.bytes()?);
            device.lock().unwrap().restore(&mut own)?;
            own.finish().map_err(|_| damaged())?;
        }
        Ok(())
    }

    pub fn read(&self, addr: u64, size: usize) -> Option<u64> {
        let (off, d) = self.find(addr)?;
        let v = d.lock().unwrap().read(off, size);
        Some(v)
    }

    pub fn write(&self, addr: u64, size: usize, value: u64) -> bool {
        match self.find(addr) {
            Some((off, d)) => {
                d.lock().unwrap().write(off, size, value);
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Kept(u64);

    impl Device for Kept {
        fn read(&mut self, _: u64, _: usize) -> u64 {
            self.0
        }
        fn write(&mut self, _: u64, _: usize, v: u64) {
            self.0 = v;
        }
        fn save(&mut self, w: &mut Writer) -> Result<(), String> {
            w.u64(self.0);
            Ok(())
        }
        fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
            self.0 = r.u64()?;
            Ok(())
        }
    }

    struct Forgetful;

    impl Device for Forgetful {
        fn read(&mut self, _: u64, _: usize) -> u64 {
            0
        }
        fn write(&mut self, _: u64, _: usize, _: u64) {}
    }

    fn bus(at: u64, value: u64) -> Bus {
        let mut bus = Bus::default();
        bus.add(at, 8, Arc::new(Mutex::new(Kept(value))));
        bus
    }

    #[test]
    fn devices_get_their_own_state_back() {
        let mut w = Writer::default();
        bus(0x100, 7).save(&mut w).unwrap();
        let fresh = bus(0x100, 0);
        fresh.restore(&mut Reader::new(&w.0)).unwrap();
        assert_eq!(fresh.read(0x100, 8), Some(7));
        assert!(bus(0x200, 0).restore(&mut Reader::new(&w.0)).is_err());
        assert!(Bus::default().restore(&mut Reader::new(&w.0)).is_err());
    }

    #[test]
    fn one_device_that_cannot_be_saved_stops_the_whole_save() {
        let mut bus = bus(0x100, 1);
        bus.add(0x200, 8, Arc::new(Mutex::new(Forgetful)));
        assert_eq!(bus.save(&mut Writer::default()), Err(UNSAVED.to_string()));
    }
}
