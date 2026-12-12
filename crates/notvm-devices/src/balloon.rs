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
        unsaved: None,
    };
    let (pci, shared, doorbell) = VirtioPci::new(device, ram, line);
    std::thread::spawn(move || {
        while let Ok(work) = doorbell.recv() {
            if let Work::Queue(q) = work {
                take_reports(&shared, q);
            }
        }
    });
    pci
}

/// Release the pages of every report on queue `q`.
fn take_reports(shared: &Mutex<Shared>, q: usize) {
    loop {
        let (request, ram) = {
            let mut shared = shared.lock().unwrap();
            let Some(request) = shared.take(q) else { return };
            (request, shared.ram.clone())
        };
        // The guest leaves the pages alone until the report is handed back, so the lock is not needed meanwhile.
        for &(address, len) in &request.reply {
            ram.release(address, len as usize);
        }
        shared.lock().unwrap().complete(q, request.head, &[], &[]);
    }
}
