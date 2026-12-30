//! A shared folder: virtio-fs over modern virtio-pci. The guest's own virtiofs driver sends FUSE requests, which
//! `server` carries out inside one directory of the Mac.
//!
//! virtio is recognisably virtual hardware, so this device exists only when a folder is shared (`--share`).
mod server;
#[cfg(test)]
mod sides;
mod state;
#[cfg(test)]
mod stress;

pub use server::{Limits, FILE_MAX};

use crate::virtio::{Device, VirtioPci, Work};
use notvm_core::mem::GuestRam;
use server::Server;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// What the guest mounts: `mount -t virtiofs host /mnt`.
pub const TAG: &str = "host";

/// The largest request we take: the biggest write and its headers.
const MAX_REQUEST: usize = server::MAX_WRITE + 4096;

/// Share the directory `root` with the guest. `line` drives the device's interrupt.
pub fn new(
    ram: Arc<GuestRam>,
    root: &Path,
    read_only: bool,
    line: Box<dyn Fn(bool) + Send>,
) -> std::io::Result<VirtioPci> {
    new_with_limits(ram, root, read_only, Limits::default(), line)
}

/// As [`new`], with `limits` on how much the guest may grow what it shares (`--share-quota`, `--share-file-max`).
pub fn new_with_limits(
    ram: Arc<GuestRam>,
    root: &Path,
    read_only: bool,
    limits: Limits,
    line: Box<dyn Fn(bool) + Send>,
) -> std::io::Result<VirtioPci> {
    Ok(device(ram, Server::with_limits(root, read_only, limits)?, line))
}

/// The device that hands `server` what the guest asks.
fn device(ram: Arc<GuestRam>, server: Server, line: Box<dyn Fn(bool) + Send>) -> VirtioPci {
    let server = Arc::new(Mutex::new(server));
    // The mount tag, and one request queue.
    let mut config = vec![0u8; 40];
    config[..TAG.len()].copy_from_slice(TAG.as_bytes());
    config[36] = 1;
    let device = Device {
        pci_device: 0x105a,
        class: 0x018000,
        features: 0,
        queues: 2, // high priority, requests
        max_request: MAX_REQUEST,
        config,
        extra: Some(server.clone()),
    };
    let (pci, shared, doorbell) = VirtioPci::new(device, ram, line);
    // File access can take long, so it runs off the vCPU thread that rang the doorbell.
    std::thread::spawn(move || {
        let mut cores = notvm_core::cores::Follow::new(notvm_core::cores::Role::Worker);
        while let Ok(work) = doorbell.recv() {
            cores.keep_up();
            let Work::Queue(q) = work else {
                server.lock().unwrap().reset();
                continue;
            };
            let limit = shared.lock().unwrap().pass_limit(q);
            for taken in 1..=limit {
                // The queues' lock is not held while the host's disk is at work; the server's is, see `Persist`.
                let mut server = server.lock().unwrap();
                let Some(request) = shared.lock().unwrap().take(q) else { break };
                let room = request.reply.iter().map(|&(_, len)| len as usize).sum();
                let answer = server.handle(&request.bytes, room);
                shared.lock().unwrap().complete(q, &request, &answer);
                // A ring's worth is done: the doorbell is looked at, and the queue asked for again.
                if taken == limit {
                    doorbell.again(q);
                }
            }
        }
    });
    pci
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fuzz::Rng;
    use crate::pci::PciFunction;
    use crate::virtio::driver;

    #[test]
    fn stops_when_the_guest_clears_bus_master() {
        let ram = Rng::new(1).ram();
        let root = std::env::temp_dir().join(format!("notvm-virtiofs-bus-master-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let reply = ram.base + 0x8000;
        driver::stops_without_bus_master(
            || new(ram.clone(), &root, true, Box::new(|_| {})).unwrap(),
            &ram,
            1,
            |ring| ring.put(reply, 64, true),
        );
        std::fs::remove_dir_all(root).ok();
    }

    /// The notify register of queue 1.
    const NOTIFY_1: u64 = 0x3004;

    fn index_at(ram: &GuestRam, at: u64) -> u16 {
        let mut b = [0; 2];
        ram.read(at, &mut b);
        u16::from_le_bytes(b)
    }

    fn device(ram: &Arc<GuestRam>, avail_idx: u16, used_at: u64) -> VirtioPci {
        let root = std::env::temp_dir().join(format!("notvm-virtiofs-pass-{}-{used_at}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let mut pci = new(ram.clone(), &root, true, Box::new(|_| {})).unwrap();
        let base = ram.base;
        ram.write(base, &[0; 0x2000]);
        ram.write(base + 0x102, &avail_idx.to_le_bytes());
        // The request queue, of 4, with the registers of the device's common block.
        pci.bar_write(0, 0x16, 2, 1);
        pci.bar_write(0, 0x18, 2, 4);
        for (register, at) in [(0x20, base), (0x28, base + 0x100), (0x30, used_at)] {
            pci.bar_write(0, register, 8, at);
        }
        pci.bar_write(0, 0x1c, 2, 1);
        std::fs::remove_dir_all(root).ok();
        pci
    }

    /// 100 requests announced on a ring of 4 are all served, a ring's worth at a time.
    #[test]
    fn a_ring_that_says_it_holds_more_is_served_in_passes() {
        let ram = Rng::new(1).ram();
        let used = ram.base + 0x1000;
        let mut pci = device(&ram, 100, used);
        pci.bar_write(0, NOTIFY_1, 2, 1);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while index_at(&ram, used + 2) != 100 && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(index_at(&ram, used + 2), 100);
    }

    /// A used ring over the available index is left alone: nothing is served, and nothing spins.
    #[test]
    fn a_used_ring_over_the_available_index_is_not_served() {
        let ram = Rng::new(1).ram();
        let used = ram.base + 0x100;
        let mut pci = device(&ram, 100, used);
        pci.bar_write(0, NOTIFY_1, 2, 1);
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(index_at(&ram, used + 2), 100);
    }
}
