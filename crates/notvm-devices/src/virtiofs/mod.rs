//! A shared folder: virtio-fs over modern virtio-pci. The guest's own virtiofs driver sends FUSE requests, which
//! `server` carries out inside one directory of the Mac.
//!
//! virtio is recognisably virtual hardware, so this device exists only when a folder is shared (`--share`).
mod server;
mod state;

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
    let server = Arc::new(Mutex::new(Server::new(root, read_only)?));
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
            loop {
                // The queues' lock is not held while the host's disk is at work; the server's is, see `Persist`.
                let mut server = server.lock().unwrap();
                let Some(request) = shared.lock().unwrap().take(q) else { break };
                let room = request.reply.iter().map(|&(_, len)| len as usize).sum();
                let answer = server.handle(&request.bytes, room);
                shared.lock().unwrap().complete(q, &request, &answer);
            }
        }
    });
    Ok(pci)
}
