//! A shared folder: virtio-fs over modern virtio-pci. The guest's own virtiofs driver sends FUSE requests, which
//! `server` carries out inside one directory of the Mac.
//!
//! virtio is recognisably virtual hardware, so this device exists only when a folder is shared (`--share`).
mod server;

use crate::pci::{PciConfig, PciFunction};
use notvm_core::mem::GuestRam;
use server::Server;
use std::path::Path;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};

/// What the guest mounts: `mount -t virtiofs host /mnt`.
pub const TAG: &str = "host";

// BAR0 layout.
const COMMON: u64 = 0x0000;
const ISR: u64 = 0x1000;
const DEVICE_CFG: u64 = 0x2000;
const NOTIFY: u64 = 0x3000;
const BAR_SIZE: u64 = 0x4000;
const NOTIFY_MULTIPLIER: u32 = 4;

const QUEUES: usize = 2; // high priority, requests
const QUEUE_MAX: u16 = 1024;
const F_VERSION_1: u64 = 1 << 32;
const DESC_NEXT: u16 = 1;
const DESC_WRITE: u16 = 2;
/// The largest request we take: the biggest write and its headers.
const MAX_REQUEST: usize = server::MAX_WRITE + 4096;

#[derive(Clone, Copy)]
struct Queue {
    size: u16,
    ready: bool,
    desc: u64,
    avail: u64,
    used: u64,
    next_avail: u16,
    next_used: u16,
}

const EMPTY_QUEUE: Queue =
    Queue { size: QUEUE_MAX, ready: false, desc: 0, avail: 0, used: 0, next_avail: 0, next_used: 0 };

/// A request taken off a queue.
struct Request {
    head: u16,
    bytes: Vec<u8>,
    /// Guest buffers the reply goes into.
    reply: Vec<(u64, u32)>,
}

/// What the registers and the worker both see.
struct Shared {
    ram: Arc<GuestRam>,
    queues: [Queue; QUEUES],
    isr: u8,
    line: Box<dyn Fn(bool) + Send>,
}

impl Shared {
    fn u16_at(&self, addr: u64) -> u16 {
        let mut b = [0; 2];
        self.ram.read(addr, &mut b);
        u16::from_le_bytes(b)
    }

    /// The next request the guest has put on queue `q`.
    fn take(&mut self, q: usize) -> Option<Request> {
        let queue = self.queues[q];
        if !queue.ready || queue.size == 0 || !self.ram.contains(queue.avail, 4 + queue.size as usize * 2) {
            return None;
        }
        if self.u16_at(queue.avail + 2) == queue.next_avail {
            return None;
        }
        let head = self.u16_at(queue.avail + 4 + (queue.next_avail % queue.size) as u64 * 2);
        self.queues[q].next_avail = queue.next_avail.wrapping_add(1);
        let (mut bytes, mut reply) = (Vec::new(), Vec::new());
        let mut i = head;
        for _ in 0..queue.size {
            let at = queue.desc.wrapping_add((i % queue.size) as u64 * 16);
            if !self.ram.contains(at, 16) {
                break;
            }
            let mut d = [0; 16];
            self.ram.read(at, &mut d);
            let address = u64::from_le_bytes(d[..8].try_into().unwrap());
            let len = u32::from_le_bytes(d[8..12].try_into().unwrap());
            let flags = u16::from_le_bytes([d[12], d[13]]);
            if flags & DESC_WRITE != 0 {
                reply.push((address, len));
            } else if self.ram.contains(address, len as usize) && bytes.len() + len as usize <= MAX_REQUEST {
                let start = bytes.len();
                bytes.resize(start + len as usize, 0);
                self.ram.read(address, &mut bytes[start..]);
            }
            if flags & DESC_NEXT == 0 {
                break;
            }
            i = u16::from_le_bytes([d[14], d[15]]);
        }
        Some(Request { head, bytes, reply })
    }

    /// Give request `head` of queue `q` back to the guest, with its reply, and interrupt it.
    fn complete(&mut self, q: usize, head: u16, buffers: &[(u64, u32)], mut data: &[u8]) {
        let queue = self.queues[q];
        let total = data.len();
        for &(address, len) in buffers {
            let n = data.len().min(len as usize);
            if n > 0 && self.ram.contains(address, n) {
                self.ram.write(address, &data[..n]);
            }
            data = &data[n..];
        }
        let written = (total - data.len()) as u32;
        let slot = queue.used.wrapping_add(4 + (queue.next_used % queue.size) as u64 * 8);
        if self.ram.contains(slot, 8) && self.ram.contains(queue.used, 4) {
            self.ram.write(slot, &(head as u32).to_le_bytes());
            self.ram.write(slot.wrapping_add(4), &written.to_le_bytes());
            // The entry must be visible before the index that publishes it.
            std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
            self.ram.write(queue.used.wrapping_add(2), &queue.next_used.wrapping_add(1).to_le_bytes());
        }
        self.queues[q].next_used = queue.next_used.wrapping_add(1);
        self.isr |= 1;
        (self.line)(true);
    }
}

enum Work {
    Queue(usize),
    Reset,
}

#[derive(Default)]
struct Regs {
    device_feature_select: u32,
    status: u8,
    queue_select: u16,
}

pub struct VirtioFs {
    cfg: PciConfig,
    regs: Regs,
    shared: Arc<Mutex<Shared>>,
    kick: Sender<Work>,
}

impl VirtioFs {
    /// Share the directory `root` with the guest. `line` drives the device's interrupt.
    pub fn new(
        ram: Arc<GuestRam>,
        root: &Path,
        read_only: bool,
        line: Box<dyn Fn(bool) + Send>,
    ) -> std::io::Result<VirtioFs> {
        let mut server = Server::new(root, read_only)?;
        let mut cfg = PciConfig::new(0x1af4, 0x105a, 0x018000, 0x1af4, 0x1100, 1);
        cfg.add_bar64(0, BAR_SIZE);
        // Vendor capabilities locate the virtio register blocks: (type, offset, length).
        for (kind, offset, length) in [(1, COMMON, 0x38), (3, ISR, 1), (4, DEVICE_CFG, 40), (2, NOTIFY, 0x1000)] {
            let mut cap = vec![kind, 0, 0, 0, 0]; // type, BAR, id, padding
            cap.extend_from_slice(&(offset as u32).to_le_bytes());
            cap.extend_from_slice(&(length as u32).to_le_bytes());
            if kind == 2 {
                cap.extend_from_slice(&NOTIFY_MULTIPLIER.to_le_bytes());
            }
            cfg.add_vendor_capability(&cap);
        }
        let shared = Arc::new(Mutex::new(Shared { ram, queues: [EMPTY_QUEUE; QUEUES], isr: 0, line }));
        // File access can take long, so it runs off the vCPU thread that rang the doorbell.
        let (kick, doorbell) = channel::<Work>();
        let worker = shared.clone();
        std::thread::spawn(move || {
            while let Ok(work) = doorbell.recv() {
                let Work::Queue(q) = work else {
                    server.reset();
                    continue;
                };
                loop {
                    // The lock is not held while the host's disk is at work.
                    let Some(request) = worker.lock().unwrap().take(q) else { break };
                    let room = request.reply.iter().map(|&(_, len)| len as usize).sum();
                    let answer = server.handle(&request.bytes, room);
                    worker.lock().unwrap().complete(q, request.head, &request.reply, &answer);
                }
            }
        });
        Ok(VirtioFs { cfg, regs: Regs::default(), shared, kick })
    }

    fn reset(&mut self) {
        let mut shared = self.shared.lock().unwrap();
        shared.queues = [EMPTY_QUEUE; QUEUES];
        shared.isr = 0;
        (shared.line)(false);
        drop(shared);
        self.regs = Regs::default();
        let _ = self.kick.send(Work::Reset);
    }

    /// The common configuration block as bytes, so any access width reads correctly.
    fn common(&self) -> [u8; 0x38] {
        let mut b = [0u8; 0x38];
        let mut put = |at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
        let r = &self.regs;
        let features = match r.device_feature_select {
            1 => (F_VERSION_1 >> 32) as u32,
            _ => 0,
        };
        put(0x00, &r.device_feature_select.to_le_bytes());
        put(0x04, &features.to_le_bytes());
        put(0x10, &0xffffu16.to_le_bytes()); // no MSI-X
        put(0x12, &(QUEUES as u16).to_le_bytes());
        put(0x14, &[r.status]);
        put(0x16, &r.queue_select.to_le_bytes());
        put(0x1a, &0xffffu16.to_le_bytes());
        if let Some(q) = self.shared.lock().unwrap().queues.get(r.queue_select as usize) {
            put(0x18, &q.size.to_le_bytes());
            put(0x1c, &(q.ready as u16).to_le_bytes());
            put(0x1e, &r.queue_select.to_le_bytes()); // notify offset
            put(0x20, &q.desc.to_le_bytes());
            put(0x28, &q.avail.to_le_bytes());
            put(0x30, &q.used.to_le_bytes());
        }
        b
    }

    fn write_common(&mut self, off: u64, size: usize, val: u64) {
        match off {
            0x00 => self.regs.device_feature_select = val as u32,
            0x14 if val == 0 => self.reset(),
            0x14 => self.regs.status = val as u8,
            0x16 => self.regs.queue_select = val as u16,
            0x18..=0x37 => {
                let mut shared = self.shared.lock().unwrap();
                let Some(q) = shared.queues.get_mut(self.regs.queue_select as usize) else { return };
                // The 64-bit addresses may be written whole or as two halves.
                let set = |field: &mut u64, base: u64| {
                    let shift = (off - base) * 8;
                    let mask = if size >= 8 { u64::MAX } else { 0xffff_ffff << shift };
                    *field = (*field & !mask) | (val << shift) & mask;
                };
                match off {
                    0x18 if val <= QUEUE_MAX as u64 && (val as u16).is_power_of_two() => q.size = val as u16,
                    0x1c => q.ready = val & 1 != 0,
                    0x20..=0x27 => set(&mut q.desc, 0x20),
                    0x28..=0x2f => set(&mut q.avail, 0x28),
                    0x30..=0x37 => set(&mut q.used, 0x30),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

fn extract(block: &[u8], off: u64, size: usize) -> u64 {
    (0..size.min(8)).fold(0, |v, i| v | (block.get(off as usize + i).copied().unwrap_or(0) as u64) << (8 * i))
}

impl PciFunction for VirtioFs {
    fn config(&mut self) -> &mut PciConfig {
        &mut self.cfg
    }

    fn bar_read(&mut self, _bar: usize, off: u64, size: usize) -> u64 {
        match off {
            COMMON..ISR => extract(&self.common(), off, size),
            ISR => {
                // Reading acknowledges the interrupt.
                let mut shared = self.shared.lock().unwrap();
                let v = std::mem::take(&mut shared.isr);
                (shared.line)(false);
                v as u64
            }
            DEVICE_CFG..NOTIFY => {
                // The mount tag, and one request queue.
                let mut c = [0u8; 40];
                c[..TAG.len()].copy_from_slice(TAG.as_bytes());
                c[36] = 1;
                extract(&c, off - DEVICE_CFG, size)
            }
            _ => 0,
        }
    }

    fn bar_write(&mut self, _bar: usize, off: u64, size: usize, val: u64) {
        match off {
            COMMON..ISR => self.write_common(off, size, val),
            NOTIFY..BAR_SIZE => {
                let q = ((off - NOTIFY) / NOTIFY_MULTIPLIER as u64) as usize;
                if q < QUEUES {
                    let _ = self.kick.send(Work::Queue(q));
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fuzz::Rng;

    #[test]
    fn survives_any_queue() {
        for seed in 0..500 {
            let mut rng = Rng::new(seed);
            let mut shared = Shared { ram: rng.ram(), queues: [EMPTY_QUEUE; QUEUES], isr: 0, line: Box::new(|_| {}) };
            let size = 1 << rng.below(11);
            let (desc, avail, used) = (rng.value(), rng.value(), rng.value());
            shared.queues[1] = Queue { size, ready: true, desc, avail, used, ..EMPTY_QUEUE };
            for _ in 0..64 {
                let Some(request) = shared.take(1) else { break };
                let length = rng.below(4096) as usize;
                let reply = rng.bytes(length);
                shared.complete(1, request.head, &request.reply, &reply);
            }
        }
    }
}
