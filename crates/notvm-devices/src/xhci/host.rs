//! Devices that live outside the emulation (a real one on the host), and the threads that carry the guest's
//! transfers to them. A real transfer can take for ever (an interrupt endpoint waits for something to happen), so
//! each endpoint in use has its own thread, and the controller's lock is not held while it waits.
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::Weak;

/// The most one transfer descriptor may move.
const MAX_TRANSFER: usize = 16 << 20;
/// How many TRBs one transfer descriptor may be made of.
const MAX_TRBS: usize = 1024;

/// The most threads at once, twice what 16 slots of 31 endpoints need: one whose endpoint was taken from it may have to
/// wait for its device before it can end.
const MOST_THREADS: usize = 2 * NSLOTS * 31;
/// The most that all transfers being made may move together. One always may, whatever its size.
const MOST_IN_HAND: usize = 256 << 20;

const TRB_NOOP: u32 = 8;
const CHAIN: u32 = 1 << 4;
const INTERRUPT_ON_SHORT: u32 = 1 << 2;
const INTERRUPT_ON_COMPLETION: u32 = 1 << 5;
const IMMEDIATE: u32 = 1 << 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speed {
    Low,
    Full,
    High,
    Super,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// This many bytes moved.
    Done(usize),
    Stall,
    /// The device is gone or the transfer failed.
    Failed,
}

pub trait HostDevice: Send + Sync {
    fn speed(&self) -> Speed;

    /// A control request. For an IN request `data` is the buffer to fill (`wLength` long), otherwise what to send.
    fn control(&self, setup: [u8; 8], data: &mut [u8]) -> Outcome;

    /// Move data on a bulk or interrupt endpoint, whose address has bit 7 set for IN. Blocks until done, or until
    /// `cancelled` says to give up.
    fn transfer(&self, endpoint: u8, interrupt: bool, data: &mut [u8], cancelled: &dyn Fn() -> bool) -> Outcome;

    /// What the guest has set, for a device that is wholly ours. A real one cannot be put back in the middle of what
    /// it was doing: with `None`, the default, the guest sees it unplugged and plugged in again after a suspend, as
    /// it also does if [`HostDevice::restore`] fails.
    fn save(&self) -> Option<Vec<u8>> {
        None
    }
    /// The image file a drive is made from, by its volume and number, and whether the guest can write to it. Nothing
    /// for a device that is not a file.
    fn image(&self) -> Option<(u64, u64, bool)> {
        None
    }

    /// Carry on from what [`HostDevice::save`] returned.
    fn restore(&self, _state: &[u8]) -> Result<(), String> {
        Err("this USB device cannot be suspended".into())
    }
}

/// What stands for a device that was pulled out, for as long as the guest still has a slot for it: every transfer
/// fails, as it does on a real controller.
struct Gone;

impl HostDevice for Gone {
    fn speed(&self) -> Speed {
        Speed::High
    }
    fn control(&self, _: [u8; 8], _: &mut [u8]) -> Outcome {
        Outcome::Failed
    }
    fn transfer(&self, _: u8, _: bool, _: &mut [u8], _: &dyn Fn() -> bool) -> Outcome {
        Outcome::Failed
    }
}

/// The thread of one endpoint.
pub(super) struct Worker {
    /// Holds one ring: the thread takes every job there is when it hears one, and the guest may ring without end
    /// while it waits on the device.
    doorbell: SyncSender<()>,
    /// Moves when the endpoint is stopped or reset: what the thread is doing then no longer counts.
    epoch: Arc<AtomicU64>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.epoch.fetch_add(1, Ordering::SeqCst);
    }
}

#[derive(Clone, Copy)]
struct Trb {
    addr: u64,
    d: [u32; 4],
}

impl Trb {
    fn kind(&self) -> u32 {
        (self.d[3] >> 10) & 63
    }

    fn len(&self) -> usize {
        if self.kind() == TRB_NOOP {
            0
        } else {
            (self.d[2] & 0x1ffff) as usize
        }
    }

    fn pointer(&self) -> u64 {
        self.d[0] as u64 | (self.d[1] as u64) << 32
    }
}

/// One transfer descriptor (for the control endpoint: all the stages of one request) taken off a ring.
struct Job {
    device: Arc<dyn HostDevice>,
    setup: Option<Trb>,
    data: Vec<Trb>,
    status: Option<Trb>,
    /// All of them, in ring order, with the Event Data TRBs among them.
    all: Vec<Trb>,
    /// What the ring looks like after this.
    after: Ring,
    /// OUT: what to send. IN: room for what comes.
    buffer: Vec<u8>,
    endpoint: u8,
    interrupt: bool,
}

impl Inner {
    /// Ring the doorbell of an endpoint of a host device, starting its thread if it has none.
    pub(super) fn wake(&mut self, slot: usize, dci: usize) {
        if !self.workers.contains_key(&(slot, dci)) {
            let Some(worker) = self.hire(slot, dci) else {
                self.owed.insert((slot, dci));
                return;
            };
            self.workers.insert((slot, dci), worker);
        }
        // Full is as good as rung.
        let _ = self.workers[&(slot, dci)].doorbell.try_send(());
    }

    /// Start the thread of an endpoint, if there can be another.
    fn hire(&mut self, slot: usize, dci: usize) -> Option<Worker> {
        if self.threads >= MOST_THREADS {
            return None;
        }
        let me = self.me.clone();
        let (doorbell, rung) = sync_channel(1);
        let epoch = Arc::new(AtomicU64::new(0));
        let mine = epoch.clone();
        let started = std::thread::Builder::new().name("usb".into()).spawn(move || {
            run(&me, rung, mine, slot, dci);
            if let Some(inner) = me.upgrade() {
                let mut s = inner.lock().unwrap();
                s.threads -= 1;
                s.pay();
            }
        });
        started.ok()?;
        self.threads += 1;
        Some(Worker { doorbell, epoch })
    }

    /// Ring the endpoints that had to wait for a thread or for room, now that there may be some.
    fn pay(&mut self) {
        std::mem::take(&mut self.owed).into_iter().for_each(|(slot, dci)| self.wake(slot, dci));
    }

    /// Whether this is the thread the endpoint has now. A slot may be taken away and enabled again while the thread
    /// that served it waits for the device.
    fn serves(&self, slot: usize, dci: usize, epoch: &Arc<AtomicU64>) -> bool {
        self.workers.get(&(slot, dci)).is_some_and(|worker| Arc::ptr_eq(&worker.epoch, epoch))
    }

    /// Ring every endpoint of a host device: after a suspend nothing remembers that the guest is waiting on one, and
    /// it will not ring again for what it has already queued.
    pub(super) fn rouse(&mut self) {
        let waiting: Vec<(usize, usize)> = (1..self.slots.len())
            .filter(|&s| self.slots[s].enabled && matches!(self.devs[self.slots[s].port], Some(Attached::Host(_))))
            .filter(|&s| !self.replugged.contains(&self.slots[s].port))
            .flat_map(|s| (1..self.slots[s].eps.len()).map(move |dci| (s, dci)))
            .filter(|&(s, dci)| self.slots[s].eps[dci].valid)
            .collect();
        waiting.into_iter().for_each(|(slot, dci)| self.wake(slot, dci));
    }

    /// Make an endpoint's thread forget what it is doing.
    pub(super) fn cancel(&mut self, slot: usize, dci: usize) {
        if let Some(w) = self.workers.get(&(slot, dci)) {
            w.epoch.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Give up on every transfer in hand.
    pub(super) fn cancel_all(&mut self) {
        self.workers.values().for_each(|w| {
            w.epoch.fetch_add(1, Ordering::SeqCst);
        });
    }

    /// End the threads of a slot's endpoints.
    pub(super) fn retire(&mut self, slot: usize) {
        self.owed.retain(|&(s, _)| s != slot);
        self.workers.retain(|&(s, _), _| s != slot);
    }

    fn endpoint_state(&self, slot: usize, dci: usize) -> u32 {
        let out = self.out_ctx(slot);
        if out == 0 {
            0
        } else {
            self.mread32(out + 0x20 * dci as u64) & 7
        }
    }

    fn halt(&mut self, slot: usize, dci: usize) {
        let out = self.out_ctx(slot);
        if out != 0 {
            let w = self.mread32(out + 0x20 * dci as u64);
            self.mwrite32(out + 0x20 * dci as u64, (w & !7) | 2);
        } else {
            // With no context to keep the halt in, the endpoint would make the same request again at once, for ever:
            // it does nothing until the guest says where its ring is.
            self.slots[slot].eps[dci].valid = false;
        }
    }

    /// Take the next complete transfer off an endpoint's ring, if there is one.
    fn next_job(&mut self, slot: usize, dci: usize) -> Option<Job> {
        let s = &self.slots[slot];
        if !s.enabled || self.usbcmd & 1 == 0 || self.frozen || self.halted {
            return None;
        }
        let mut ring = s.eps[dci];
        let device: Arc<dyn HostDevice> = match &self.devs[s.port] {
            _ if s.gone => Arc::new(Gone),
            Some(Attached::Host(device)) => device.clone(),
            _ => return None,
        };
        if !ring.valid || self.endpoint_state(slot, dci) == 2 {
            return None;
        }
        let control = dci == 1;
        let (mut setup, mut data, mut status, mut all) = (None, Vec::new(), None, Vec::new());
        loop {
            let Some((addr, d)) = self.fetch(&mut ring) else {
                // Each stage of a control request is a transfer of its own, and some guests (FreeBSD) queue the next one
                // only once it has completed. A request can be made as soon as all it moves is here.
                let nothing_to_move = setup.is_some_and(|t: Trb| t.d[1] >> 16 == 0);
                let last = all.last().map(|t: &Trb| (t.kind(), t.d[3] & CHAIN != 0));
                if control
                    && match last {
                        Some((TRB_DATA | TRB_NORMAL, false)) => true,
                        Some((TRB_SETUP, false)) => nothing_to_move,
                        _ => false,
                    }
                {
                    break;
                }
                // Not all written yet: the guest will ring again.
                return None;
            };
            ring.deq += 16;
            let trb = Trb { addr, d };
            let chained = d[3] & CHAIN != 0;
            if all.len() >= MAX_TRBS {
                return None;
            }
            all.push(trb);
            match trb.kind() {
                TRB_SETUP if control => setup = Some(trb),
                TRB_STATUS if control => status = Some(trb),
                TRB_NORMAL | TRB_DATA | TRB_NOOP => data.push(trb),
                _ => {}
            }
            // A transfer ends where the chain does; a control transfer, only after its status stage.
            if !chained && (!control || status.is_some()) {
                break;
            }
        }
        let input = match &setup {
            Some(t) => t.d[0] & 0x80 != 0,
            None => dci & 1 == 1,
        };
        let total: usize = data.iter().map(Trb::len).sum();
        if total > MAX_TRANSFER {
            return None;
        }
        let wanted = setup.as_ref().map_or(total, |t| (t.d[1] >> 16) as usize);
        let size = if input { wanted.min(total) } else { total };
        if self.in_hand > 0 && self.in_hand + size > MOST_IN_HAND {
            self.owed.insert((slot, dci));
            return None;
        }
        let mut buffer = vec![0; size];
        if !input {
            let mut at = 0;
            for trb in &data {
                let n = trb.len();
                if trb.d[3] & IMMEDIATE != 0 {
                    let bytes = trb.pointer().to_le_bytes();
                    let n = n.min(8);
                    buffer[at..at + n].copy_from_slice(&bytes[..n]);
                } else {
                    self.mread(trb.pointer(), &mut buffer[at..at + n]);
                }
                at += n;
            }
        }
        let interrupt = {
            let out = self.out_ctx(slot);
            let kind = if out == 0 { 0 } else { (self.mread32(out + 0x20 * dci as u64 + 4) >> 3) & 7 };
            kind == 3 || kind == 7
        };
        let endpoint = (dci / 2) as u8 | if dci & 1 == 1 { 0x80 } else { 0 };
        Some(Job { device, setup, data, status, all, after: ring, buffer, endpoint, interrupt })
    }

    /// Report what became of a job to the guest.
    fn finish(&mut self, slot: usize, dci: usize, job: Job, outcome: Outcome) {
        let moved = match outcome {
            Outcome::Done(n) => n,
            Outcome::Stall | Outcome::Failed => {
                let code = if outcome == Outcome::Stall { CC_STALL } else { CC_USB_TRANSACTION };
                // The ring stays here; the guest resets the endpoint and says where to go on. A setup stage queued on
                // its own has nothing after it to carry the failure.
                let failed = job.data.first().or(job.status.as_ref());
                if let Some(t) = job.setup.filter(|t| failed.is_some() && t.d[3] & INTERRUPT_ON_COMPLETION != 0) {
                    self.xfer_event(t.addr, CC_SUCCESS, 0, dci, slot, false);
                }
                if let Some(t) = failed {
                    self.xfer_event(t.addr, code, t.len() as u32, dci, slot, false);
                } else if let Some(t) = &job.setup {
                    self.xfer_event(t.addr, code, 0, dci, slot, false);
                }
                self.halt(slot, dci);
                return;
            }
        };
        let input = match &job.setup {
            Some(t) => t.d[0] & 0x80 != 0,
            None => dci & 1 == 1,
        };
        // `at` bytes of the buffer are used up, `since` of them after the last Event Data TRB; `stage` counts the
        // data TRBs seen.
        let (mut at, mut since, mut stage, mut short) = (0, 0, 0, false);
        for t in &job.all {
            let flags = t.d[3];
            let on_completion = flags & INTERRUPT_ON_COMPLETION != 0;
            match t.kind() {
                TRB_NORMAL | TRB_DATA | TRB_NOOP => {
                    stage += 1;
                    let used = t.len().min(moved - at);
                    if input && used != 0 {
                        self.mwrite(t.pointer(), &job.buffer[at..at + used]);
                    }
                    at += used;
                    since += used as u32;
                    let residual = (t.len() - used) as u32;
                    if !short && used < t.len() {
                        short = true;
                        if flags & (INTERRUPT_ON_SHORT | INTERRUPT_ON_COMPLETION) != 0 {
                            self.xfer_event(t.addr, CC_SHORT, residual, dci, slot, false);
                        }
                    } else if on_completion && (!short || stage == job.data.len()) {
                        let code = if short { CC_SHORT } else { CC_SUCCESS };
                        self.xfer_event(t.addr, code, residual, dci, slot, false);
                    }
                }
                TRB_EVDATA => {
                    if on_completion {
                        let code = if short { CC_SHORT } else { CC_SUCCESS };
                        // The length field has 24 bits, one too few for the largest transfer.
                        self.xfer_event(t.pointer(), code, since.min(0xff_ffff), dci, slot, true);
                    }
                    since = 0;
                }
                kind => {
                    if kind == TRB_STATUS {
                        (since, short) = (0, false);
                    }
                    if on_completion {
                        self.xfer_event(t.addr, CC_SUCCESS, 0, dci, slot, false);
                    }
                }
            }
        }
        self.slots[slot].eps[dci] = job.after;
    }
}

/// Run one job on the device. No lock is held.
fn perform(job: &mut Job, dci: usize, cancelled: &dyn Fn() -> bool) -> Outcome {
    if let Some(t) = &job.setup {
        let mut setup = [0; 8];
        setup[..4].copy_from_slice(&t.d[0].to_le_bytes());
        setup[4..].copy_from_slice(&t.d[1].to_le_bytes());
        job.device.control(setup, &mut job.buffer)
    } else if dci == 1 || job.data.iter().all(|t| t.kind() == TRB_NOOP) {
        // Cancelled transfers the guest turned into no-ops.
        Outcome::Done(0)
    } else {
        job.device.transfer(job.endpoint, job.interrupt, &mut job.buffer, cancelled)
    }
}

fn run(inner: &Weak<Mutex<Inner>>, rung: Receiver<()>, epoch: Arc<AtomicU64>, slot: usize, dci: usize) {
    let mut cores = notvm_core::cores::Follow::new(notvm_core::cores::Role::Worker);
    while rung.recv().is_ok() {
        cores.keep_up();
        loop {
            // The controller is not held on to while the device works, which may take for ever: when it is dropped, the
            // transfer is given up.
            let Some(controller) = inner.upgrade() else { return };
            let (began, job) = {
                let mut s = controller.lock().unwrap();
                if !s.serves(slot, dci, &epoch) {
                    return;
                }
                let job = s.next_job(slot, dci);
                if let Some(job) = &job {
                    s.busy += 1;
                    s.in_hand += job.buffer.len();
                }
                (epoch.load(Ordering::SeqCst), job)
            };
            drop(controller);
            let Some(mut job) = job else { break };
            let size = job.buffer.len();
            let outcome = perform(&mut job, dci, &|| epoch.load(Ordering::SeqCst) != began);
            let Some(controller) = inner.upgrade() else { return };
            let mut s = controller.lock().unwrap();
            s.busy -= 1;
            s.in_hand -= size;
            // A cancelled transfer is told to nobody: its ring stays as it was, and it is made again if the guest
            // still wants it.
            if epoch.load(Ordering::SeqCst) == began {
                let outcome = match outcome {
                    Outcome::Done(n) => Outcome::Done(n.min(size)),
                    other => other,
                };
                s.finish(slot, dci, job, outcome);
            }
            s.pay();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use std::sync::mpsc::TrySendError;

    /// The thread of an endpoint may wait on its device for ever: rings meanwhile must not pile up.
    #[test]
    fn rings_do_not_pile_up_while_a_thread_is_busy() {
        let inner = Arc::new(Mutex::new(Inner::new(Arc::new(GuestRam::new(0x4000_0000, 1 << 16)), Box::new(|_| {}))));
        let mut s = inner.lock().unwrap();
        s.me = Arc::downgrade(&inner);
        // The controller is locked, so the thread gets no further than its first ring.
        (0..1000).for_each(|_| s.wake(1, 2));
        std::thread::sleep(std::time::Duration::from_millis(100));
        s.wake(1, 2);
        assert!(matches!(s.workers[&(1, 2)].doorbell.try_send(()), Err(TrySendError::Full(()))));
    }

    /// A device that keeps every transfer until it is let go, as one that has nothing to say does. It gives a
    /// cancelled one up after a while, or never, as a real device in the middle of a control request.
    #[derive(Default)]
    struct Keeps {
        heeds: bool,
        go: AtomicBool,
        started: AtomicUsize,
        inside: AtomicUsize,
        most_bytes: AtomicUsize,
        bytes: AtomicUsize,
    }

    impl HostDevice for Keeps {
        fn speed(&self) -> Speed {
            Speed::High
        }
        fn control(&self, _: [u8; 8], _: &mut [u8]) -> Outcome {
            Outcome::Stall
        }
        fn transfer(&self, _: u8, _: bool, data: &mut [u8], cancelled: &dyn Fn() -> bool) -> Outcome {
            let bytes = self.bytes.fetch_add(data.len(), Ordering::SeqCst) + data.len();
            self.most_bytes.fetch_max(bytes, Ordering::SeqCst);
            self.inside.fetch_add(1, Ordering::SeqCst);
            self.started.fetch_add(1, Ordering::SeqCst);
            while !self.go.load(Ordering::SeqCst) {
                if self.heeds && cancelled() {
                    std::thread::sleep(MOMENT * 50);
                    break;
                }
                std::thread::sleep(MOMENT);
            }
            self.inside.fetch_sub(1, Ordering::SeqCst);
            self.bytes.fetch_sub(data.len(), Ordering::SeqCst);
            Outcome::Done(0)
        }
    }

    const MOMENT: std::time::Duration = std::time::Duration::from_millis(1);

    /// Whether `what` comes true within so many milliseconds.
    fn soon(within: u32, what: impl Fn() -> bool) -> bool {
        (0..within).any(|_| {
            let so = what();
            if !so {
                std::thread::sleep(MOMENT);
            }
            so
        })
    }

    const RAM: u64 = 0x4000_0000;
    const RING: u64 = RAM + 0x4000;

    /// A running controller with `device` in its third port, and at `RING` one transfer of `pieces` pieces of 128 KiB.
    fn running(ram: &Arc<GuestRam>, device: Arc<dyn HostDevice>, pieces: u64) -> (Xhci, XhciInput) {
        let (mut x, input) = Xhci::with_irq(ram.clone(), Box::new(|_| {}));
        assert!(x.attach(device));
        x.bar_write(0, OP, 4, 1);
        for n in 0..pieces {
            let flags = TRB_NORMAL << 10 | 1 | if n + 1 < pieces { CHAIN } else { 0 };
            let trb = [(RAM + 0x8000) as u32, 0, 0x1ffff, flags];
            trb.iter().enumerate().for_each(|(i, w)| ram.write(RING + 16 * n + 4 * i as u64, &w.to_le_bytes()));
        }
        (x, input)
    }

    /// Enable the slot anew with that transfer on the endpoint, as a guest that resets the device does, and ring.
    fn ring_anew(x: &Xhci, slot: usize, endpoints: std::ops::Range<usize>) {
        let mut s = x.inner.lock().unwrap();
        s.retire(slot);
        s.slots[slot] = Slot { enabled: true, port: 2, ..Default::default() };
        for dci in endpoints {
            s.slots[slot].eps[dci] = Ring { deq: RING, cycle: true, valid: true };
            s.wake(slot, dci);
        }
    }

    /// A guest that takes a slot away and back while the device is busy leaves a thread waiting each time.
    #[test]
    fn threads_left_waiting_on_a_device_do_not_pile_up() {
        let ram = Arc::new(GuestRam::new(RAM, 1 << 20));
        let device = Arc::new(Keeps::default());
        let (x, _input) = running(&ram, device.clone(), 1);
        for n in 1..MOST_THREADS + 20 {
            ring_anew(&x, 1, 3..4);
            soon(if n > MOST_THREADS { 5 } else { 2000 }, || device.inside.load(Ordering::SeqCst) == n);
        }
        assert_eq!(device.inside.load(Ordering::SeqCst), MOST_THREADS);
        // The last ring is answered once one of them ends.
        device.go.store(true, Ordering::SeqCst);
        assert!(soon(5000, || device.started.load(Ordering::SeqCst) == MOST_THREADS + 1));
        x.inner.lock().unwrap().retire(1);
        assert!(soon(5000, || x.inner.lock().unwrap().threads == 0));
    }

    /// A thread whose endpoint was taken from it must not go on with the ring of the one that has it now.
    #[test]
    fn a_thread_that_was_let_go_takes_no_more_transfers() {
        let ram = Arc::new(GuestRam::new(RAM, 1 << 20));
        let device = Arc::new(Keeps { heeds: true, ..Default::default() });
        let (x, _input) = running(&ram, device.clone(), 1);
        ring_anew(&x, 1, 3..4);
        assert!(soon(2000, || device.inside.load(Ordering::SeqCst) == 1));
        ring_anew(&x, 1, 3..4);
        assert!(soon(2000, || device.inside.load(Ordering::SeqCst) == 2));
        assert!(soon(2000, || device.inside.load(Ordering::SeqCst) == 1), "both are at it");
        std::thread::sleep(MOMENT * 100);
        assert_eq!(device.started.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn what_all_transfers_together_hold_is_bounded_and_each_gets_its_turn() {
        let ram = Arc::new(GuestRam::new(RAM, 1 << 20));
        let device = Arc::new(Keeps::default());
        let (x, _input) = running(&ram, device.clone(), 128);
        // 16 slots for one device, each with four endpoints that take the most there is.
        (1..=NSLOTS).for_each(|slot| ring_anew(&x, slot, 3..7));
        std::thread::sleep(MOMENT * 300);
        assert!(device.inside.load(Ordering::SeqCst) > 1);
        device.go.store(true, Ordering::SeqCst);
        assert!(soon(10_000, || device.started.load(Ordering::SeqCst) == NSLOTS * 4));
        assert!(device.most_bytes.load(Ordering::SeqCst) <= MOST_IN_HAND);
        assert!(soon(2000, || x.inner.lock().unwrap().in_hand == 0));
    }

    /// Finding 14 of the review: a controller dropped while a device keeps a transfer stayed for ever, thread and all.
    #[test]
    fn ten_thousand_controllers_are_made_and_dropped_and_none_is_left() {
        let ram = Arc::new(GuestRam::new(RAM, 1 << 20));
        let device = Arc::new(Keeps { heeds: true, ..Default::default() });
        let mut left = Vec::new();
        for n in 0..10_000 {
            let (x, _input) = running(&ram, device.clone(), 1);
            if n % 100 == 0 {
                ring_anew(&x, 1, 3..4);
                assert!(soon(2000, || x.inner.lock().unwrap().busy == 1));
            }
            left.push(Arc::downgrade(&x.inner));
        }
        assert!(soon(5000, || left.iter().all(|inner| inner.strong_count() == 0)));
        assert!(soon(5000, || Arc::strong_count(&device) == 1), "a thread still has the device");
    }

    struct Idle;

    impl HostDevice for Idle {
        fn speed(&self) -> Speed {
            Speed::High
        }
        fn control(&self, _: [u8; 8], _: &mut [u8]) -> Outcome {
            Outcome::Stall
        }
        fn transfer(&self, _: u8, _: bool, _: &mut [u8], _: &dyn Fn() -> bool) -> Outcome {
            Outcome::Stall
        }
    }

    /// The most a transfer may move does not fit the event's length field: it must not spill into the completion code.
    #[test]
    fn the_largest_transfer_keeps_its_completion_code() {
        let base = 0x4000_0000;
        let ram = Arc::new(GuestRam::new(base, 1 << 20));
        let (mut x, _input) = Xhci::with_irq(ram.clone(), Box::new(|_| {}));
        let [erst, events, data] = [base + 0x1000, base + 0x2000, base + 0x4000];
        ram.write(erst, &events.to_le_bytes());
        ram.write(erst + 8, &16u32.to_le_bytes());
        x.bar_write(0, 0x2028, 4, 1);
        x.bar_write(0, 0x2038, 8, events);
        x.bar_write(0, 0x2030, 8, erst);
        x.bar_write(0, OP, 4, 1);
        let trb = |kind: u32, len: u32, flags: u32| Trb { addr: data, d: [data as u32, 0, len, kind << 10 | flags] };
        let mut all = vec![trb(TRB_NORMAL, 0x1ffff, CHAIN); 128];
        all.push(trb(TRB_NORMAL, 128, CHAIN));
        all.push(trb(TRB_EVDATA, 0, INTERRUPT_ON_COMPLETION));
        let job = Job {
            device: Arc::new(Idle),
            setup: None,
            data: all[..129].to_vec(),
            status: None,
            all,
            after: Ring::default(),
            buffer: vec![0; MAX_TRANSFER],
            endpoint: 0x81,
            interrupt: false,
        };
        x.inner.lock().unwrap().finish(1, 3, job, Outcome::Done(MAX_TRANSFER));
        let word = |a| {
            let mut b = [0; 4];
            ram.read(a, &mut b);
            u32::from_le_bytes(b)
        };
        // Past the events of the ports.
        let event = (0..16).map(|i| events + 16 * i).find(|&a| word(a + 12) >> 10 & 63 == EV_TRANSFER);
        assert_eq!(word(event.expect("an event") + 8), CC_SUCCESS << 24 | 0xff_ffff);
    }
}
