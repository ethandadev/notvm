//! MMIO bus: routes guest physical accesses to device models.
use std::sync::{Arc, Mutex};

pub trait Device: Send {
    fn read(&mut self, offset: u64, size: usize) -> u64;
    fn write(&mut self, offset: u64, size: usize, value: u64);
}

#[derive(Default)]
pub struct Bus {
    devices: Vec<(u64, u64, Arc<Mutex<dyn Device>>)>,
}

impl Bus {
    pub fn add(&mut self, base: u64, size: u64, dev: Arc<Mutex<dyn Device>>) {
        self.devices.push((base, size, dev));
    }

    fn find(&self, addr: u64) -> Option<(u64, &Arc<Mutex<dyn Device>>)> {
        self.devices.iter().find(|(b, s, _)| addr >= *b && addr < b + s).map(|(b, _, d)| (addr - b, d))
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
