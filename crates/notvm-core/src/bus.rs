//! MMIO bus: routes guest physical accesses to device models.
use crate::state::{restore_own, Reader, Writer, OTHER_DEVICES};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::{Duration, Instant};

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

/// What the processors spent on one device's registers (counted only with `--timings`).
#[derive(Default)]
struct Spent {
    accesses: AtomicU64,
    /// Waiting for the device's lock, because another processor or thread had it.
    waiting: AtomicU64,
    /// Inside the device's own code.
    inside: AtomicU64,
}

#[derive(Default)]
pub struct Bus {
    devices: Vec<(u64, u64, SharedDevice)>,
    spent: Vec<Spent>,
}

impl Bus {
    pub fn add(&mut self, base: u64, size: u64, dev: SharedDevice) {
        self.devices.push((base, size, dev));
        self.spent.push(Spent::default());
    }

    /// For each device, by address: register accesses, and the nanoseconds spent waiting for it and in it.
    pub fn spent(&self) -> Vec<(u64, u64, u64, u64)> {
        let load = |a: &AtomicU64| a.load(Ordering::Relaxed);
        let rows = self.devices.iter().zip(&self.spent);
        rows.map(|((base, ..), s)| (*base, load(&s.accesses), load(&s.waiting), load(&s.inside))).collect()
    }

    /// Run `work` on the device at `addr` under its lock, and count the time if `--timings` asked for it.
    fn with<R>(&self, addr: u64, work: impl FnOnce(&mut dyn Device, u64) -> R) -> Option<R> {
        let at = self.devices.iter().position(|(b, s, _)| addr >= *b && addr < b + s)?;
        let (base, _, device) = &self.devices[at];
        if !crate::timing::enabled() {
            return Some(work(&mut *device.lock().unwrap(), addr - base));
        }
        let (asked, spent) = (Instant::now(), &self.spent[at]);
        let mut guard = device.lock().unwrap();
        let (got, ns) = (Instant::now(), |a: Instant, b: Instant| b.duration_since(a).as_nanos() as u64);
        let result = work(&mut *guard, addr - base);
        spent.accesses.fetch_add(1, Ordering::Relaxed);
        spent.waiting.fetch_add(ns(asked, got), Ordering::Relaxed);
        spent.inside.fetch_add(ns(got, Instant::now()), Ordering::Relaxed);
        Some(result)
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
        if r.u32()? as usize != self.devices.len() {
            return Err(OTHER_DEVICES.into());
        }
        for (base, _, device) in &self.devices {
            if r.u64()? != *base {
                return Err(OTHER_DEVICES.into());
            }
            restore_own(r.bytes()?, |own| device.lock().unwrap().restore(own))?;
        }
        Ok(())
    }

    pub fn read(&self, addr: u64, size: usize) -> Option<u64> {
        self.with(addr, |device, off| device.read(off, size))
    }

    pub fn write(&self, addr: u64, size: usize, value: u64) -> bool {
        self.with(addr, |device, off| device.write(off, size, value)).is_some()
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

    /// Keeps two numbers where [`Kept`] keeps one, as one network card does beside another.
    struct Longer;

    impl Device for Longer {
        fn read(&mut self, _: u64, _: usize) -> u64 {
            0
        }
        fn write(&mut self, _: u64, _: usize, _: u64) {}
        fn save(&mut self, w: &mut Writer) -> Result<(), String> {
            w.u64(1);
            w.u64(2);
            Ok(())
        }
        fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
            r.u64()?;
            r.u64()?;
            Ok(())
        }
    }

    #[test]
    fn another_device_at_the_same_address_is_not_called_damage() {
        let mut longer = Bus::default();
        longer.add(0x100, 8, Arc::new(Mutex::new(Longer)));
        let shorter = bus(0x100, 7);
        for (saved, by) in [(&longer, &shorter), (&shorter, &longer)] {
            let mut w = Writer::default();
            saved.save(&mut w).unwrap();
            assert_eq!(by.restore(&mut Reader::new(&w.0)), Err(OTHER_DEVICES.to_string()));
        }
    }

    #[test]
    fn one_device_that_cannot_be_saved_stops_the_whole_save() {
        let mut bus = bus(0x100, 1);
        bus.add(0x200, 8, Arc::new(Mutex::new(Forgetful)));
        assert_eq!(bus.save(&mut Writer::default()), Err(UNSAVED.to_string()));
    }
}
