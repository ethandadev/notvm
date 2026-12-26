//! Modern virtio over PCI, for the devices that need nothing unusual of it: the registers, the split queues and the
//! interrupt. A device supplies its features, its configuration block and a thread that serves the queues.
use crate::msix::{self, Msix};
use crate::pci::{PciConfig, PciFunction};
use notvm_core::mem::GuestRam;
use notvm_core::state::{Reader, Writer};
use std::collections::VecDeque;
use std::sync::mpsc::{sync_channel, Receiver, RecvError, SyncSender};
use std::sync::{Arc, Mutex};

// BAR0 layout.
const COMMON: u64 = 0x0000;
const ISR: u64 = 0x1000;
const DEVICE_CFG: u64 = 0x2000;
const NOTIFY: u64 = 0x3000;
const BAR_SIZE: u64 = 0x4000;
const NOTIFY_MULTIPLIER: u32 = 4;
/// A BAR of its own for a device with message interrupts: the table, and the pending bits halfway up.
const MSIX_BAR: usize = 2;
const MSIX_PENDING: u64 = 0x800;
/// The driver's word for "no message for this".
const NO_VECTOR: u16 = 0xffff;
/// In the available ring's flags: the driver does not want to be interrupted.
const AVAIL_NO_INTERRUPT: u16 = 1;
/// In the used ring's flags: the device does not need to be told of new requests.
const USED_NO_NOTIFY: u16 = 1;

const QUEUE_MAX: u16 = 1024;
const F_VERSION_1: u64 = 1 << 32;
const DESC_NEXT: u16 = 1;
const DESC_WRITE: u16 = 2;

#[derive(Clone, Copy)]
pub struct Queue {
    size: u16,
    ready: bool,
    desc: u64,
    avail: u64,
    used: u64,
    next_avail: u16,
    next_used: u16,
}

/// True if the available ring and the used ring of a queue of `size` entries share any byte. The device writes
/// the used ring's index and reads the available ring's, so a guest that lays one over the other makes the device
/// chase an index it keeps changing itself, and a loop that runs until the ring is empty never ends.
pub(crate) fn rings_overlap(size: u16, avail: u64, used: u64) -> bool {
    // Each ring with its trailing event field.
    let avail_end = avail as u128 + 6 + size as u128 * 2;
    let used_end = used as u128 + 6 + size as u128 * 8;
    (avail as u128) < used_end && (used as u128) < avail_end
}

const EMPTY_QUEUE: Queue =
    Queue { size: QUEUE_MAX, ready: false, desc: 0, avail: 0, used: 0, next_avail: 0, next_used: 0 };

/// A request taken off a queue.
pub struct Request {
    pub head: u16,
    /// How many times the device had been reset when this was taken.
    generation: u32,
    pub bytes: Vec<u8>,
    /// Guest buffers the reply goes into.
    pub reply: Vec<(u64, u32)>,
}

/// What the registers and the worker both see.
pub struct Shared {
    pub ram: Arc<GuestRam>,
    queues: Vec<Queue>,
    /// The longest request a queue is read for.
    max_request: usize,
    isr: u8,
    line: Box<dyn Fn(bool) + Send>,
    /// The machine is being saved: nothing more is taken, and nothing is handed back.
    frozen: bool,
    /// Counts resets, so that an answer to a request from before one is not written into the queues set up after.
    generation: u32,
    /// The device-specific configuration block, which the guest only reads.
    config: Vec<u8>,
    config_generation: u8,
    driver_feature_select: u32,
    /// What the driver took of what was offered.
    accepted: u64,
    /// Message interrupts, for a device that was given them (see [`VirtioPci::with_msix`]).
    messages: Option<Messages>,
}

/// The table of messages, and which of them the driver chose for what.
struct Messages {
    table: Msix,
    state: msix::State,
    config_vector: u16,
    queue_vectors: Vec<u16>,
}

impl Messages {
    fn forget(&mut self) {
        self.table.clear();
        self.config_vector = NO_VECTOR;
        self.queue_vectors.fill(NO_VECTOR);
    }

    /// The driver's choice, if the table has such a message.
    fn vector(&self, value: u64) -> u16 {
        if value < self.table.table_size() / 16 {
            value as u16
        } else {
            NO_VECTOR
        }
    }
}

impl Shared {
    fn u16_at(&self, addr: u64) -> u16 {
        let mut b = [0; 2];
        self.ram.read(addr, &mut b);
        u16::from_le_bytes(b)
    }

    /// How many requests one pass over queue `q` may take: a ring's worth, which is all an honest guest can have
    /// waiting. A guest that keeps feeding the ring (or points a reply buffer at its available index) is
    /// served by the next pass, after the doorbell has been looked at, not by one that never ends.
    pub fn pass_limit(&self, q: usize) -> usize {
        self.queues.get(q).map_or(0, |q| q.size as usize).max(1)
    }

    /// The next request the guest has put on queue `q`.
    pub fn take(&mut self, q: usize) -> Option<Request> {
        let queue = *self.queues.get(q)?;
        if self.frozen
            || !queue.ready
            || queue.size == 0
            || !self.ram.contains(queue.avail, 4 + queue.size as usize * 2)
            || rings_overlap(queue.size, queue.avail, queue.used)
        {
            return None;
        }
        if self.u16_at(queue.avail + 2) == queue.next_avail {
            return None;
        }
        // Not before the index has been read may the entry it announces be: the guest wrote that one first.
        std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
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
            } else if self.ram.contains(address, len as usize) && bytes.len() + len as usize <= self.max_request {
                let start = bytes.len();
                bytes.resize(start + len as usize, 0);
                self.ram.read(address, &mut bytes[start..]);
            }
            if flags & DESC_NEXT == 0 {
                break;
            }
            i = u16::from_le_bytes([d[14], d[15]]);
        }
        Some(Request { head, generation: self.generation, bytes, reply })
    }

    /// Give a request of queue `q` back to the guest, with its reply, and interrupt it.
    pub fn complete(&mut self, q: usize, request: &Request, mut data: &[u8]) {
        if self.frozen || request.generation != self.generation {
            return;
        }
        let queue = self.queues[q];
        let total = data.len();
        for &(address, len) in &request.reply {
            let n = data.len().min(len as usize);
            if n > 0 && self.ram.contains(address, n) {
                self.ram.write(address, &data[..n]);
            }
            data = &data[n..];
        }
        let written = (total - data.len()) as u32;
        let slot = queue.used.wrapping_add(4 + (queue.next_used % queue.size) as u64 * 8);
        if self.ram.contains(slot, 8) && self.ram.contains(queue.used, 4) {
            self.ram.write(slot, &(request.head as u32).to_le_bytes());
            self.ram.write(slot.wrapping_add(4), &written.to_le_bytes());
            // The entry must be visible before the index that publishes it.
            std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
            self.ram.write(queue.used.wrapping_add(2), &queue.next_used.wrapping_add(1).to_le_bytes());
        }
        self.queues[q].next_used = queue.next_used.wrapping_add(1);
        self.interrupt(Some(q));
    }

    /// Tell the driver of something: of queue `queue`, or with none that the configuration block changed.
    fn interrupt(&mut self, queue: Option<usize>) {
        match &mut self.messages {
            Some(m) if m.state.enabled => {
                let vector = queue.map_or(m.config_vector, |q| m.queue_vectors[q]);
                if vector != NO_VECTOR {
                    m.table.raise(vector.into(), m.state);
                }
            }
            _ => {
                self.isr |= if queue.is_some() { 1 } else { 2 };
                (self.line)(true);
            }
        }
    }

    /// Whether the driver has set up queue `q` and says it is ready.
    pub fn serving(&self, q: usize) -> bool {
        !self.frozen && self.queues.get(q).is_some_and(|q| q.ready && q.size != 0)
    }

    /// The features the driver took.
    pub fn accepted(&self) -> u64 {
        self.accepted
    }

    /// Put back the last `count` requests taken from queue `q`, none of which has been handed back.
    pub fn untake(&mut self, q: usize, count: usize) {
        if let Some(queue) = self.queues.get_mut(q) {
            queue.next_avail = queue.next_avail.wrapping_sub(count as u16);
        }
    }

    /// Give several requests of queue `q` back at once, each with how many bytes were written into its buffers,
    /// which the caller has done. The driver sees all of them or none. No interrupt: see [`Shared::signal`].
    pub fn publish(&mut self, q: usize, done: &[(Request, u32)]) {
        if self.frozen || done.iter().any(|(r, _)| r.generation != self.generation) {
            return;
        }
        let Some(queue) = self.queues.get(q).copied().filter(|q| q.size != 0) else { return };
        if !self.ram.contains(queue.used, 4) {
            return;
        }
        for (i, (request, written)) in done.iter().enumerate() {
            let at = (queue.next_used.wrapping_add(i as u16) % queue.size) as u64;
            let slot = queue.used.wrapping_add(4 + at * 8);
            if self.ram.contains(slot, 8) {
                self.ram.write(slot, &(request.head as u32).to_le_bytes());
                self.ram.write(slot.wrapping_add(4), &written.to_le_bytes());
            }
        }
        let next = queue.next_used.wrapping_add(done.len() as u16);
        std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
        self.ram.write(queue.used.wrapping_add(2), &next.to_le_bytes());
        self.queues[q].next_used = next;
    }

    /// Interrupt for what [`Shared::publish`] handed back on queue `q`, unless the driver says it is looking anyway.
    pub fn signal(&mut self, q: usize) {
        let Some(queue) = self.queues.get(q).copied() else { return };
        // The index must be out before the flag is read, or a driver that has just asked again is not heard.
        std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
        if !self.frozen && self.ram.contains(queue.avail, 2) && self.u16_at(queue.avail) & AVAIL_NO_INTERRUPT == 0 {
            self.interrupt(Some(q));
        }
    }

    /// Ask the driver to ring for new requests on queue `q`, or not to bother. After asking again, look once more.
    pub fn wants_kicks(&mut self, q: usize, wanted: bool) {
        let Some(queue) = self.queues.get(q).copied().filter(|q| q.ready) else { return };
        if !self.frozen && self.ram.contains(queue.used, 2) && !rings_overlap(queue.size, queue.avail, queue.used) {
            let flags = if wanted { 0 } else { USED_NO_NOTIFY };
            self.ram.write(queue.used, &flags.to_le_bytes());
            std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// Write `bytes` into the configuration block at `at` and tell the driver.
    pub fn set_config(&mut self, at: usize, bytes: &[u8]) {
        let Some(field) = self.config.get_mut(at..at + bytes.len()) else { return };
        field.copy_from_slice(bytes);
        self.config_generation = self.config_generation.wrapping_add(1);
        self.interrupt(None);
    }

    /// Forget that requests not handed back were ever taken, so that they are taken again. This holds for a
    /// device that hands back in the order it takes.
    fn rewind(&mut self) {
        self.queues.iter_mut().for_each(|q| q.next_avail = q.next_used);
    }
}

/// What a device's thread is told.
#[derive(Debug, PartialEq, Eq)]
pub enum Work {
    /// The guest has put something on this queue.
    Queue(usize),
    Reset,
}

/// The news a device's thread has yet to hear. The guest may ring without end while the thread is busy, so each
/// thing waits once: there are never more than the queues and a reset.
type Pending = Arc<Mutex<VecDeque<Work>>>;

struct Kick {
    pending: Pending,
    wake: SyncSender<()>,
}

impl Kick {
    fn send(&self, work: Work) {
        let mut pending = self.pending.lock().unwrap();
        match work {
            // The queues are empty after it: rings from before have nothing to say.
            Work::Reset => pending.clear(),
            Work::Queue(_) if pending.contains(&work) => return,
            Work::Queue(_) => {}
        }
        pending.push_back(work);
        drop(pending);
        // Full is as good as woken.
        let _ = self.wake.try_send(());
    }
}

/// What a device's thread waits on.
pub struct Doorbell {
    pending: Pending,
    rung: Receiver<()>,
}

impl Doorbell {
    /// Ask for another pass over queue `q`, as a pass that was cut short does.
    pub fn again(&self, q: usize) {
        let mut pending = self.pending.lock().unwrap();
        if !pending.contains(&Work::Queue(q)) {
            pending.push_back(Work::Queue(q));
        }
    }

    /// The next thing to do, waiting for one. An error once the device is gone.
    pub fn recv(&self) -> Result<Work, RecvError> {
        loop {
            if let Some(work) = self.pending.lock().unwrap().pop_front() {
                return Ok(work);
            }
            self.rung.recv()?;
        }
    }
}

#[derive(Default)]
struct Regs {
    device_feature_select: u32,
    status: u8,
    queue_select: u16,
}

/// What makes one device different from another.
pub struct Device {
    /// The virtio device number is `pci_device - 0x1040`.
    pub pci_device: u16,
    pub class: u32,
    /// Features offered, besides the version.
    pub features: u64,
    pub queues: usize,
    pub max_request: usize,
    /// The device-specific configuration block, which the guest only reads.
    pub config: Vec<u8>,
    /// What the device holds beyond its registers and queues, for suspending. Its thread must have this locked from
    /// taking a request until answering it, and hand requests back in the order it takes them.
    pub extra: Option<Arc<Mutex<dyn Persist>>>,
}

/// State of a device's own that a suspended machine keeps.
pub trait Persist: Send {
    fn save(&self, w: &mut Writer) -> Result<(), String>;
    fn restore(&mut self, r: &mut Reader) -> Result<(), String>;
}

pub struct VirtioPci {
    cfg: PciConfig,
    regs: Regs,
    features: u64,
    queues: usize,
    shared: Arc<Mutex<Shared>>,
    kick: Kick,
    extra: Option<Arc<Mutex<dyn Persist>>>,
}

impl VirtioPci {
    /// The registers of `device`, and what its thread needs: the queues and the news of them. `line` drives the
    /// interrupt.
    pub fn new(
        device: Device,
        ram: Arc<GuestRam>,
        line: Box<dyn Fn(bool) + Send>,
    ) -> (VirtioPci, Arc<Mutex<Shared>>, Doorbell) {
        let mut cfg = PciConfig::new(0x1af4, device.pci_device, device.class, 0x17aa, 0x2315, 1);
        cfg.add_bar64(0, BAR_SIZE);
        // Vendor capabilities locate the virtio register blocks: (type, offset, length).
        let config_length = device.config.len() as u64;
        for (kind, offset, length) in
            [(1, COMMON, 0x38), (3, ISR, 1), (4, DEVICE_CFG, config_length), (2, NOTIFY, 0x1000)]
        {
            let mut cap = vec![kind, 0, 0, 0, 0]; // type, BAR, id, padding
            cap.extend_from_slice(&(offset as u32).to_le_bytes());
            cap.extend_from_slice(&(length as u32).to_le_bytes());
            if kind == 2 {
                cap.extend_from_slice(&NOTIFY_MULTIPLIER.to_le_bytes());
            }
            cfg.add_vendor_capability(&cap);
        }
        let shared = Arc::new(Mutex::new(Shared {
            ram,
            queues: vec![EMPTY_QUEUE; device.queues],
            max_request: device.max_request,
            isr: 0,
            line,
            frozen: false,
            generation: 0,
            config: device.config,
            config_generation: 0,
            driver_feature_select: 0,
            accepted: 0,
            messages: None,
        }));
        let (wake, rung) = sync_channel(1);
        let pending = Pending::default();
        let doorbell = Doorbell { pending: pending.clone(), rung };
        let kick = Kick { pending, wake };
        let pci = VirtioPci {
            cfg,
            regs: Regs::default(),
            features: F_VERSION_1 | device.features,
            queues: device.queues,
            shared: shared.clone(),
            kick,
            extra: device.extra,
        };
        (pci, shared, doorbell)
    }

    /// Give the device a message interrupt for each queue and one for its configuration, besides the line. `send`
    /// delivers a message's write. Before the guest has looked.
    pub fn with_msix(&mut self, send: impl Fn(u64, u32) + Send + 'static) {
        let vectors = self.queues + 1;
        self.cfg.add_bar32(MSIX_BAR, 0x1000);
        self.cfg.add_msix(vectors as u16, MSIX_BAR as u8, 0, MSIX_PENDING as u32);
        self.shared.lock().unwrap().messages = Some(Messages {
            table: Msix::new(vectors, send),
            state: msix::State::default(),
            config_vector: NO_VECTOR,
            queue_vectors: vec![NO_VECTOR; self.queues],
        });
    }

    /// Have the thread look at every queue.
    fn kick_all(&self) {
        (0..self.queues).for_each(|q| {
            self.kick.send(Work::Queue(q));
        });
    }

    fn reset(&mut self) {
        let mut shared = self.shared.lock().unwrap();
        shared.queues.fill(EMPTY_QUEUE);
        shared.generation = shared.generation.wrapping_add(1);
        shared.isr = 0;
        shared.driver_feature_select = 0;
        shared.accepted = 0;
        if let Some(m) = &mut shared.messages {
            m.forget();
        }
        (shared.line)(false);
        drop(shared);
        self.regs = Regs::default();
        self.kick.send(Work::Reset);
    }

    /// The common configuration block as bytes, so any access width reads correctly.
    fn common(&self) -> [u8; 0x38] {
        let mut b = [0u8; 0x38];
        let mut put = |at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
        let r = &self.regs;
        let features = match r.device_feature_select {
            0 => self.features as u32,
            1 => (self.features >> 32) as u32,
            _ => 0,
        };
        put(0x00, &r.device_feature_select.to_le_bytes());
        put(0x04, &features.to_le_bytes());
        let shared = self.shared.lock().unwrap();
        let messages = shared.messages.as_ref();
        put(0x08, &shared.driver_feature_select.to_le_bytes());
        put(0x10, &messages.map_or(NO_VECTOR, |m| m.config_vector).to_le_bytes());
        put(0x12, &(self.queues as u16).to_le_bytes());
        put(0x14, &[r.status, shared.config_generation]);
        put(0x16, &r.queue_select.to_le_bytes());
        let vector = messages.and_then(|m| m.queue_vectors.get(r.queue_select as usize));
        put(0x1a, &vector.copied().unwrap_or(NO_VECTOR).to_le_bytes());
        if let Some(q) = shared.queues.get(r.queue_select as usize) {
            put(0x18, &q.size.to_le_bytes());
            put(0x1c, &(q.ready as u16).to_le_bytes());
            put(0x1e, &r.queue_select.to_le_bytes()); // notify offset
            put(0x20, &q.desc.to_le_bytes());
            put(0x28, &q.avail.to_le_bytes());
            put(0x30, &q.used.to_le_bytes());
        }
        drop(shared);
        b
    }

    fn write_common(&mut self, off: u64, size: usize, val: u64) {
        match off {
            0x00 => self.regs.device_feature_select = val as u32,
            0x08 => self.shared.lock().unwrap().driver_feature_select = val as u32,
            0x0c => {
                let mut shared = self.shared.lock().unwrap();
                if let shift @ (0 | 1) = shared.driver_feature_select {
                    let shift = shift * 32;
                    let taken = shared.accepted & !(0xffff_ffff << shift) | (val & 0xffff_ffff) << shift;
                    shared.accepted = taken & self.features;
                }
            }
            0x10 => {
                if let Some(m) = &mut self.shared.lock().unwrap().messages {
                    m.config_vector = m.vector(val);
                }
            }
            0x1a => {
                if let Some(m) = &mut self.shared.lock().unwrap().messages {
                    let vector = m.vector(val);
                    if let Some(of_queue) = m.queue_vectors.get_mut(self.regs.queue_select as usize) {
                        *of_queue = vector;
                    }
                }
            }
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

impl PciFunction for VirtioPci {
    fn config(&mut self) -> &mut PciConfig {
        &mut self.cfg
    }

    fn freeze(&mut self) {
        // Taking the lock waits for the request in hand to be answered.
        let _idle = self.extra.as_ref().map(|extra| extra.lock().unwrap());
        self.shared.lock().unwrap().frozen = true;
    }

    fn thaw(&mut self) {
        let mut shared = self.shared.lock().unwrap();
        shared.frozen = false;
        shared.rewind();
        drop(shared);
        self.kick_all();
    }

    fn save(&mut self, w: &mut Writer) -> Result<(), String> {
        if let Some(extra) = &self.extra {
            extra.lock().unwrap().save(w)?;
        }
        w.u32(self.regs.device_feature_select);
        w.u8(self.regs.status);
        w.u16(self.regs.queue_select);
        let shared = self.shared.lock().unwrap();
        w.u8(shared.isr);
        for q in &shared.queues {
            w.u16(q.size);
            w.bool(q.ready);
            [q.desc, q.avail, q.used].iter().for_each(|&v| w.u64(v));
            w.u16(q.next_used);
        }
        // Only for a device with messages: the others' saved state stays as it always was.
        if let Some(m) = &shared.messages {
            w.u64(shared.accepted);
            w.u32(shared.driver_feature_select);
            w.u16(m.config_vector);
            m.queue_vectors.iter().for_each(|&v| w.u16(v));
            m.table.save(w);
        }
        Ok(())
    }

    fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        if let Some(extra) = &self.extra {
            extra.lock().unwrap().restore(r)?;
        }
        (self.regs.device_feature_select, self.regs.status, self.regs.queue_select) = (r.u32()?, r.u8()?, r.u16()?);
        let mut guard = self.shared.lock().unwrap();
        let shared = &mut *guard;
        shared.isr = r.u8()?;
        for q in &mut shared.queues {
            (q.size, q.ready) = (r.u16()?, r.bool()?);
            (q.desc, q.avail, q.used) = (r.u64()?, r.u64()?, r.u64()?);
            q.next_used = r.u16()?;
        }
        if let Some(m) = &mut shared.messages {
            shared.accepted = r.u64()?;
            shared.driver_feature_select = r.u32()?;
            m.config_vector = r.u16()?;
            for v in &mut m.queue_vectors {
                *v = r.u16()?;
            }
            m.table.restore(r)?;
        }
        Ok(())
    }

    fn config_written(&mut self) {
        let state = self.cfg.msix_state();
        if let Some(m) = &mut self.shared.lock().unwrap().messages {
            m.state = state;
            m.table.flush(state);
        }
    }

    fn bar_read(&mut self, bar: usize, off: u64, size: usize) -> u64 {
        if bar == MSIX_BAR {
            let shared = self.shared.lock().unwrap();
            return match &shared.messages {
                Some(m) if off >= MSIX_PENDING => extract(&m.table.pending().to_le_bytes(), off - MSIX_PENDING, size),
                Some(m) => m.table.read(off, size),
                None => 0,
            };
        }
        match off {
            COMMON..ISR => extract(&self.common(), off, size),
            ISR => {
                // Reading acknowledges the interrupt.
                let mut shared = self.shared.lock().unwrap();
                let v = std::mem::take(&mut shared.isr);
                (shared.line)(false);
                v as u64
            }
            DEVICE_CFG..NOTIFY => extract(&self.shared.lock().unwrap().config, off - DEVICE_CFG, size),
            _ => 0,
        }
    }

    fn bar_write(&mut self, bar: usize, off: u64, size: usize, val: u64) {
        if bar == MSIX_BAR {
            if let Some(m) = &mut self.shared.lock().unwrap().messages {
                if off < MSIX_PENDING {
                    m.table.write(off, size, val, m.state);
                }
            }
            return;
        }
        match off {
            COMMON..ISR => self.write_common(off, size, val),
            NOTIFY..BAR_SIZE => {
                let q = ((off - NOTIFY) / NOTIFY_MULTIPLIER as u64) as usize;
                if q < self.queues {
                    self.kick.send(Work::Queue(q));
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
        for seed in crate::fuzz::seeds("virtio queues", 500) {
            let mut rng = Rng::new(seed);
            let mut shared = Shared {
                ram: rng.ram(),
                queues: vec![EMPTY_QUEUE; 2],
                max_request: 1 << 16,
                isr: 0,
                line: Box::new(|_| {}),
                frozen: false,
                generation: 0,
                config: Vec::new(),
                config_generation: 0,
                driver_feature_select: 0,
                accepted: 0,
                messages: None,
            };
            let size = 1 << rng.below(11);
            let (desc, avail, used) = (rng.value(), rng.value(), rng.value());
            shared.queues[1] = Queue { size, ready: true, desc, avail, used, ..EMPTY_QUEUE };
            for _ in 0..64 {
                let Some(request) = shared.take(1) else { break };
                let length = rng.below(4096) as usize;
                let reply = rng.bytes(length);
                shared.complete(1, &request, &reply);
            }
        }
    }

    /// The registers, with the queues they set up served as they change.
    #[test]
    fn survives_any_register() {
        for seed in crate::fuzz::seeds("virtio registers", 200) {
            let mut rng = Rng::new(seed);
            let length = rng.below(64) as usize;
            let device = Device {
                pci_device: 0x1045,
                class: 0,
                features: rng.next(),
                queues: 1 + rng.below(3) as usize,
                max_request: 1 << 12,
                config: rng.bytes(length),
                extra: None,
            };
            let (mut pci, shared, _doorbell) = VirtioPci::new(device, rng.ram(), Box::new(|_| {}));
            for _ in 0..300 {
                let size = 1 << rng.below(4);
                match rng.below(6) {
                    0 => {
                        pci.bar_read(0, rng.below(BAR_SIZE + 16), size);
                    }
                    1 => pci.bar_write(0, NOTIFY + rng.below(0x1000), size, rng.value()),
                    2 => {
                        // Serve a queue as a device's thread would.
                        let q = rng.below(4) as usize;
                        let mut shared = shared.lock().unwrap();
                        if let Some(request) = shared.take(q) {
                            let n = rng.below(256) as usize;
                            shared.complete(q, &request, &rng.bytes(n));
                        }
                    }
                    _ => {
                        // Mostly the queue's own registers, set to places in memory or sizes it takes.
                        let at = if rng.below(4) == 0 { rng.below(0x40) } else { 0x16 + (rng.below(16) & !1) };
                        let value = if rng.below(2) == 0 { 1 << rng.below(12) } else { rng.value() };
                        pci.bar_write(0, at, size, value);
                    }
                }
            }
        }
    }

    /// A used ring laid over the available index: serving it would chase an index the device itself moves.
    #[test]
    fn rings_that_overlap_are_not_served() {
        let device = Device {
            pci_device: 0x1045,
            class: 0,
            features: 0,
            queues: 1,
            max_request: 64,
            config: Vec::new(),
            extra: None,
        };
        let (_pci, shared, _doorbell) = VirtioPci::new(device, Rng::new(1).ram(), Box::new(|_| {}));
        let mut shared = shared.lock().unwrap();
        let base = shared.ram.base;
        shared.ram.write(base, &[0; 0x1000]);
        // One request waiting; the used ring starts 2 bytes before the available index, so that its index is it.
        shared.ram.write(base + 0x102, &1u16.to_le_bytes());
        shared.queues[0] =
            Queue { size: 4, ready: true, desc: base, avail: base + 0x100, used: base + 0x100 - 2, ..EMPTY_QUEUE };
        assert!(shared.take(0).is_none());
        // Apart, the same request is taken.
        shared.queues[0].used = base + 0x200;
        assert!(shared.take(0).is_some());
        // The available ring of 4 entries and its event field end at 0x10e.
        assert!(rings_overlap(4, 0x100, 0x10d));
        assert!(!rings_overlap(4, 0x100, 0x10e));
        assert!(!rings_overlap(u16::MAX, u64::MAX, 0));
    }

    #[test]
    fn rings_do_not_pile_up_while_a_thread_is_busy() {
        let device = Device {
            pci_device: 0x1045,
            class: 0,
            features: 0,
            queues: 2,
            max_request: 64,
            config: Vec::new(),
            extra: None,
        };
        let (mut pci, _shared, doorbell) = VirtioPci::new(device, Rng::new(1).ram(), Box::new(|_| {}));
        for i in 0..1000 {
            pci.bar_write(0, NOTIFY + (i % 3) * NOTIFY_MULTIPLIER as u64, 2, 0);
        }
        assert_eq!(*doorbell.pending.lock().unwrap(), [Work::Queue(0), Work::Queue(1)]);
        for _ in 0..1000 {
            pci.reset();
            pci.bar_write(0, NOTIFY, 2, 0);
        }
        drop(pci);
        assert_eq!(doorbell.recv(), Ok(Work::Reset));
        assert_eq!(doorbell.recv(), Ok(Work::Queue(0)));
        assert!(doorbell.recv().is_err());
    }

    #[test]
    fn an_answer_from_before_a_reset_goes_nowhere() {
        let (mut pci, shared, _doorbell) = VirtioPci::new(
            Device {
                pci_device: 0x1045,
                class: 0,
                features: 0,
                queues: 1,
                max_request: 64,
                config: Vec::new(),
                extra: None,
            },
            Rng::new(1).ram(),
            Box::new(|_| {}),
        );
        let ring = |shared: &mut Shared| {
            let base = shared.ram.base;
            shared.ram.write(base, &[0; 0x1000]);
            // One request waiting, in descriptor 0.
            shared.ram.write(base + 0x102, &1u16.to_le_bytes());
            shared.queues[0] =
                Queue { size: 4, ready: true, desc: base, avail: base + 0x100, used: base + 0x200, ..EMPTY_QUEUE };
        };
        ring(&mut shared.lock().unwrap());
        let old = shared.lock().unwrap().take(0).unwrap();
        pci.reset();
        ring(&mut shared.lock().unwrap());
        let mut shared = shared.lock().unwrap();
        shared.complete(0, &old, &[]);
        assert_eq!(shared.u16_at(shared.ram.base + 0x202), 0);
        let new = shared.take(0).unwrap();
        shared.complete(0, &new, &[]);
        assert_eq!(shared.u16_at(shared.ram.base + 0x202), 1);
    }

    #[test]
    fn a_device_with_messages_sends_them_where_the_driver_says() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let log = sent.clone();
        let device = || Device {
            pci_device: 0x1041,
            class: 0x020000,
            features: 1 << 5,
            queues: 2,
            max_request: 64,
            config: vec![0; 2],
            extra: None,
        };
        let line = Arc::new(Mutex::new(false));
        let level = line.clone();
        let (mut pci, shared, _doorbell) =
            VirtioPci::new(device(), Rng::new(1).ram(), Box::new(move |up| *level.lock().unwrap() = up));
        pci.with_msix(move |address, data| log.lock().unwrap().push((address, data)));
        // Message 1 for the configuration, message 2 for queue 1; a message there is not is refused.
        pci.bar_write(0, 0x10, 2, 1);
        assert_eq!(pci.bar_read(0, 0x10, 2), 1);
        pci.bar_write(0, 0x16, 2, 1);
        pci.bar_write(0, 0x1a, 2, 3);
        assert_eq!(pci.bar_read(0, 0x1a, 2), 0xffff);
        pci.bar_write(0, 0x1a, 2, 2);
        for vector in [1, 2] {
            pci.bar_write(MSIX_BAR, vector * 16, 8, 0x40);
            pci.bar_write(MSIX_BAR, vector * 16 + 8, 4, 128 + vector);
            pci.bar_write(MSIX_BAR, vector * 16 + 12, 4, 0);
        }
        // Switch messages on in configuration space, where the capability is the last in the list.
        let mut at = pci.cfg.read(0x34, 1) as usize;
        while pci.cfg.read(at, 1) != 0x11 {
            at = pci.cfg.read(at + 1, 1) as usize;
        }
        pci.cfg.write(at + 2, 2, 0x8000);
        pci.config_written();
        shared.lock().unwrap().set_config(0, &[7]);
        let base = shared.lock().unwrap().ram.base;
        shared.lock().unwrap().ram.write(base, &[0; 0x1000]);
        shared.lock().unwrap().queues[1] =
            Queue { size: 4, ready: true, desc: base, avail: base + 0x100, used: base + 0x200, ..EMPTY_QUEUE };
        shared.lock().unwrap().ram.write(base + 0x102, &2u16.to_le_bytes());
        let first = shared.lock().unwrap().take(1).unwrap();
        shared.lock().unwrap().complete(1, &first, &[]);
        assert_eq!(*sent.lock().unwrap(), [(0x40, 129), (0x40, 130)]);
        assert!(!*line.lock().unwrap());
        // A driver that says it is looking is left alone.
        let second = shared.lock().unwrap().take(1).unwrap();
        shared.lock().unwrap().ram.write(base + 0x100, &AVAIL_NO_INTERRUPT.to_le_bytes());
        shared.lock().unwrap().publish(1, &[(second, 0)]);
        shared.lock().unwrap().signal(1);
        assert_eq!(sent.lock().unwrap().len(), 2);
        // What was chosen comes back with the machine.
        let mut w = Writer::default();
        pci.save(&mut w).unwrap();
        let (mut other, _shared, _doorbell) = VirtioPci::new(device(), Rng::new(1).ram(), Box::new(|_| {}));
        other.with_msix(|_, _| {});
        let mut r = Reader::new(&w.0);
        other.restore(&mut r).unwrap();
        r.finish().unwrap();
        assert_eq!(other.bar_read(0, 0x10, 2), 1);
        assert_eq!(other.bar_read(MSIX_BAR, 2 * 16 + 8, 4), 130);
    }
}
