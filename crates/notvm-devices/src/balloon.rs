//! Free memory given back to the Mac: a virtio balloon that only takes the guest's reports of free pages ("free page
//! reporting"). Linux sends them a couple of seconds after memory is freed and uses the pages again when it likes.
//! Nothing is ever taken from the guest.
//!
//! virtio is recognisably virtual hardware, so this device exists only when asked for (`--balloon`).
use crate::virtio::{Device, Shared, VirtioPci, Work};
use notvm_core::mem::GuestRam;
use std::sync::{Arc, Mutex};

const F_REPORTING: u64 = 1 << 5;
/// Inflate, deflate, statistics, hints, reports. Only the last is ever used; drivers number it differently, so a
/// report is known by its buffers, which are for the device to write.
const QUEUES: usize = 5;

pub fn new(ram: Arc<GuestRam>, line: Box<dyn Fn(bool) + Send>) -> VirtioPci {
    let device = Device {
        pci_device: 0x1045,
        class: 0x00ff00,
        features: F_REPORTING,
        queues: QUEUES,
        max_request: 4096,
        // The pages the balloon should hold (none), and the pages it does.
        config: vec![0; 8],
        extra: None,
    };
    let (pci, shared, doorbell) = VirtioPci::new(device, ram, line);
    std::thread::spawn(move || {
        while let Ok(work) = doorbell.recv() {
            if let Work::Queue(q) = work {
                if take_reports(&shared, q) {
                    doorbell.again(q);
                }
            }
        }
    });
    pci
}

/// Release the pages of the reports on queue `q`, at most a ring's worth. True if there may be more.
fn take_reports(shared: &Mutex<Shared>, q: usize) -> bool {
    let limit = shared.lock().unwrap().pass_limit(q);
    for _ in 0..limit {
        let (request, ram) = {
            let mut shared = shared.lock().unwrap();
            let Some(request) = shared.take(q) else { return false };
            (request, shared.ram.clone())
        };
        // The guest leaves the pages alone until the report is handed back, so the lock is not needed meanwhile.
        for &(address, len) in &request.reply {
            ram.release(address, len as usize);
        }
        shared.lock().unwrap().complete(q, &request, &[]);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fuzz::Rng;
    use crate::pci::PciFunction;

    /// Rings and reports of any shape, naming any memory at all, their own included.
    #[test]
    fn survives_any_report() {
        for seed in 0..25 {
            let mut rng = Rng::new(seed);
            let device = Device {
                pci_device: 0x1045,
                class: 0x00ff00,
                features: F_REPORTING,
                queues: QUEUES,
                max_request: 4096,
                config: vec![0; 8],
                extra: None,
            };
            let (mut pci, shared, _doorbell) = VirtioPci::new(device, rng.ram(), Box::new(|_| {}));
            for q in 0..QUEUES {
                pci.bar_write(0, 0x16, 2, q as u64);
                pci.bar_write(0, 0x18, 2, 1 << rng.below(11));
                // The descriptors, the available ring and the used ring.
                for register in [0x20, 0x28, 0x30] {
                    pci.bar_write(0, register, 8, rng.value());
                }
                pci.bar_write(0, 0x1c, 2, 1);
                take_reports(&shared, q);
            }
        }
    }

    /// A ring that says it holds far more than it can, or whose used ring lies over its available index.
    #[test]
    fn a_pass_is_a_ring_full_and_overlapping_rings_are_left_alone() {
        let device = || Device {
            pci_device: 0x1045,
            class: 0x00ff00,
            features: F_REPORTING,
            queues: QUEUES,
            max_request: 4096,
            config: vec![0; 8],
            extra: None,
        };
        let (mut pci, shared, _doorbell) = VirtioPci::new(device(), Rng::new(1).ram(), Box::new(|_| {}));
        let base = shared.lock().unwrap().ram.base;
        shared.lock().unwrap().ram.write(base, &[0; 0x2000]);
        // 100 reports announced on a ring of 4 whose descriptors are all zero: empty reports.
        shared.lock().unwrap().ram.write(base + 0x102, &100u16.to_le_bytes());
        let index_at = |shared: &Mutex<Shared>, at| {
            let mut b = [0; 2];
            shared.lock().unwrap().ram.read(at, &mut b);
            u16::from_le_bytes(b)
        };
        let set_up = |pci: &mut VirtioPci, used: u64| {
            pci.bar_write(0, 0x16, 2, 0);
            pci.bar_write(0, 0x18, 2, 4);
            for (register, at) in [(0x20, base), (0x28, base + 0x100), (0x30, used)] {
                pci.bar_write(0, register, 8, at);
            }
            pci.bar_write(0, 0x1c, 2, 1);
        };
        set_up(&mut pci, base + 0x100 - 2);
        assert!(!take_reports(&shared, 0));
        assert_eq!(index_at(&shared, base + 0x100 - 2), 0);
        set_up(&mut pci, base + 0x1000);
        assert!(take_reports(&shared, 0));
        assert_eq!(index_at(&shared, base + 0x1002), 4);
    }
}
