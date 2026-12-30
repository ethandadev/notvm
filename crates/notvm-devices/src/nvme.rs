//! NVMe 1.3 controller (1.4 for a machine with the hardware of v0.9.0) backed by a disk image (see `image`).
//!
//! Single namespace, 512-byte LBAs, PRP transfers, admin + I/O queues, legacy INTx interrupts.
use crate::disk_file::{self, without_waiting, DiskFile};
use crate::group_commit::GroupCommit;
use crate::image::{self, Image};
use crate::irqline::Line;
use crate::msix::{self, Msix};
use crate::pci::{BusMaster, PciConfig, PciFunction, Turn};
use notvm_core::bus;
use notvm_core::cores::{Follow, Role};
use notvm_core::mem::GuestRam;
use notvm_core::state::{damaged, Reader, Writer};
use notvm_hv::Gic;
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::time::Instant;
use std::time::{SystemTime, UNIX_EPOCH};

const PAGE: u64 = 4096;
const LBA: u64 = 512;
const MAX_QUEUES: usize = 16; // including the admin queue (id 0)
/// A command this small, and the disk answering such commands this quickly, is carried out by the processor that rang
/// the doorbell: handing it to a thread and waking that costs more than it saves (8 us more on a read of 8 us, which
/// the Mac has in memory). Anything slower goes to the threads, so that the processor can take the next command and
/// the ones that wait for the drive wait side by side.
const INLINE_BYTES: u64 = 16 << 10;
const INLINE_NS: u64 = 20_000;
/// The most threads that carry out the commands of I/O queues at once. A solid-state drive of the Mac keeps taking
/// reads up to a queue depth of about sixteen, so this many keep it busy, and no more cost anything but memory.
const IO_THREADS: usize = 8;
/// The most entries a queue has: the admin queues' size is a twelve-bit number, and one more.
const MAX_QUEUE_ENTRIES: u32 = 4096;
const MDTS: u8 = 8; // max transfer 2^8 * 4 KiB = 1 MiB: fewer commands for big transfers
const MAX_TRANSFER: usize = (PAGE as usize) << MDTS;
// Where the MSI-X table and its pending bits sit in BAR 0, clear of the doorbells; one vector per queue.
const MSIX_TABLE: u64 = 0x2000;
const MSIX_PENDING: u64 = 0x3000;

// Status codes (SCT 0 generic unless noted)
const SC_OK: u16 = 0x00;
const SC_INVALID_OPCODE: u16 = 0x01;
const SC_INVALID_FIELD: u16 = 0x02;
const SC_INTERNAL: u16 = 0x06;
const FUA: u32 = 1 << 30;
/// Write Zeroes: the blocks may be deallocated.
const DEAC: u32 = 1 << 25;
const SC_LBA_RANGE: u16 = 0x80;
const SC_INVALID_QID: (u16, u16) = (1, 0x01); // command-specific
const SC_INVALID_QSIZE: (u16, u16) = (1, 0x02);

#[derive(Clone, Copy, Default)]
struct Sq {
    base: u64,
    size: u32,
    head: u32,
    tail: u32,
    cqid: u16,
    active: bool,
}

#[derive(Clone, Copy, Default)]
struct Cq {
    base: u64,
    size: u32,
    head: u32,
    tail: u32,
    phase: bool,
    ien: bool,
    /// Which MSI-X message announces this queue.
    vector: u16,
    active: bool,
}

const CC_SHN: u32 = 3 << 14;
const CSTS_SHST_COMPLETE: u32 = 2 << 2;

/// The SMART / health page of a drive that has been in use: a new one with no hours, no writes and a temperature
/// of absolute zero is no drive at all. The numbers are this drive's own, and only ever grow.
fn health_log(serial: &str, now: u64) -> Vec<u8> {
    let own = serial.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    // A few hours of use a day, from before notvm first ran.
    let since = now.saturating_sub(1_750_000_000) / 3600 / 5;
    let hours = 300 + own % 1500 + since;
    let cycles = 120 + (own >> 16) % 600 + since / 6;
    let mut page = vec![0u8; 512];
    let celsius = 34 + ((now / 90 + own) % 7) as u16;
    page[1..3].copy_from_slice(&(273 + celsius).to_le_bytes());
    page[3] = 100; // spare left
    page[4] = 10; // and where to warn
    page[5] = (hours / 900).min(100) as u8; // worn
    for (at, value) in [
        (32, hours * 41_000 + (own >> 8) % 90_000),  // thousands of sectors read
        (48, hours * 27_000 + (own >> 24) % 90_000), // and written
        (64, hours * 610_000),                       // read commands
        (80, hours * 430_000),                       // write commands
        (96, hours * 4),                             // minutes busy
        (112, cycles),
        (128, hours),
        (144, 3 + own % 20), // power lost without warning
    ] {
        page[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    page
}

/// A command taken from an I/O queue, to be carried out and answered: by one of the threads, or by the processor that
/// rang the doorbell once it has let the controller go.
struct Job {
    /// Counts the commands taken, so that a flush can tell which were taken before it.
    seq: u64,
    sqid: usize,
    /// The completion queue that gets the answer.
    cqid: usize,
    /// How far the submission queue had been read once this command was out of it.
    sq_head: u32,
    cmd: [u8; 64],
    /// The processor does it.
    here: bool,
}

thread_local! {
    /// Room for the data of a command carried out by a processor.
    static SCRATCH: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// What goes into one completion queue entry.
struct Answer {
    cqid: usize,
    sqid: usize,
    sq_head: u32,
    cid: u16,
    dw0: u32,
    sct: u16,
    sc: u16,
}

/// The completion side of the controller, which the processor and the threads that carry commands out both touch:
/// the completion queues, and the interrupts that announce them.
struct Comp {
    cqs: [Cq; MAX_QUEUES],
    intms: u32,
    /// Completion queues (a bit each) that have new entries to announce.
    posted: u16,
    line: Line,
    msix: Msix,
    /// As the driver last left the function's capability (see `Nvme::config_written`).
    msix_state: msix::State,
    /// Bus Master has been cleared (see [`BusMaster`]). A message is a write to memory, so it waits too.
    halted: bool,
}

impl Comp {
    /// How messages may be sent now.
    fn deliverable(&self, state: msix::State) -> msix::State {
        msix::State { masked: state.masked || self.halted, ..state }
    }

    /// Tell the driver about completions: by message if it has turned MSI-X on, else by holding the line.
    fn update_irq(&mut self) {
        let msix = self.deliverable(self.msix_state);
        let posted = std::mem::take(&mut self.posted);
        if msix.enabled {
            for (i, cq) in self.cqs.iter().enumerate() {
                if posted & (1 << i) != 0 && cq.ien {
                    self.msix.raise(cq.vector as usize, msix);
                }
            }
        }
        let pending = self.cqs.iter().any(|c| c.active && c.ien && c.head != c.tail);
        let level = pending && self.intms == 0 && !msix.enabled;
        self.line.set(level);
    }

    fn complete(&mut self, ram: &GuestRam, a: &Answer) {
        let cq = &mut self.cqs[a.cqid];
        if !cq.active {
            return;
        }
        let dw2 = (a.sq_head & 0xffff) | ((a.sqid as u32) << 16);
        let dw3 = a.cid as u32 | ((cq.phase as u32) << 16) | ((a.sc as u32) << 17) | ((a.sct as u32) << 25);
        let mut entry = [0u8; 16];
        entry[0..4].copy_from_slice(&a.dw0.to_le_bytes());
        entry[8..12].copy_from_slice(&dw2.to_le_bytes());
        entry[12..16].copy_from_slice(&dw3.to_le_bytes());
        let addr = cq.base.wrapping_add(cq.tail as u64 * 16);
        if ram.contains(addr, 16) {
            ram.write(addr, &entry[..12]);
            // The word with the phase bit last: the guest takes the entry for new by it.
            ram.publish(addr + 12, &entry[12..]);
        }
        self.posted |= 1 << a.cqid;
        cq.tail += 1;
        if cq.tail == cq.size {
            cq.tail = 0;
            cq.phase = !cq.phase;
        }
    }
}

#[derive(Default)]
struct Work {
    waiting: VecDeque<Job>,
    /// The commands taken and not yet answered, by number: those waiting and those being carried out. Each says
    /// whether it is a flush.
    open: BTreeMap<u64, bool>,
    /// How many of those processors are carrying out.
    here: usize,
    /// How many flushes there are among them.
    flushes: usize,
    next: u64,
    threads: usize,
    /// How many of the threads have a flush, which may be waiting for commands before it.
    flushing: usize,
    closed: bool,
}

/// Something to be done once. Whoever needs it waits for whoever does it, and if it fails the next one tries again.
#[derive(Default)]
struct Once {
    done: OnceLock<()>,
    doing: Mutex<()>,
}

impl Once {
    fn run(&self, work: impl FnOnce() -> std::io::Result<()>) -> std::io::Result<()> {
        if self.done.get().is_some() {
            return Ok(());
        }
        let _doing = self.doing.lock().unwrap_or_else(|e| e.into_inner());
        if self.done.get().is_none() {
            work()?;
            let _ = self.done.set(());
        }
        Ok(())
    }
}

/// What the controller shares with the threads that carry out its commands.
struct Shared {
    ram: Arc<GuestRam>,
    /// The disk. A raw one is also had as `raw`, which threads use at the same time. The other kinds are read by any
    /// number of threads at once, and so is written what an `.ndisk` has room for; what changes a table waits for all.
    disk: RwLock<Image>,
    raw: Option<DiskFile>,
    /// The file of an `.ndisk`, for the part of a flush that the disk is not held for.
    table: Option<File>,
    /// Whether the file is as long as the drive, which is seen to once, before the first write (`Shared::lengthen`).
    lengthened: Once,
    blocks: u64,
    /// Whether the drive takes Write Zeroes, which the revision of its hardware says (`Nvme::set_hardware`).
    write_zeroes: AtomicBool,
    /// How long the disk has lately taken over a small read or write (a moving average, in nanoseconds).
    recent: AtomicU64,
    comp: Mutex<Comp>,
    work: Mutex<Work>,
    /// A command is waiting, or the controller has been closed.
    wake: Condvar,
    /// A command has been answered.
    answered: Condvar,
    /// The flushes of the disk, one barrier for all that arrive while the one before runs.
    commits: GroupCommit,
}

impl Shared {
    /// Hand a command of an I/O queue to a thread. If no thread can be had, the command comes back to be carried out
    /// by whoever asked.
    fn submit(self: &Arc<Self>, mut job: Job) -> Result<(), Job> {
        let mut work = self.work.lock().unwrap();
        job.seq = work.next;
        work.next += 1;
        // A thread for each command taken, up to the most. One that has just answered counts as free.
        let more = work.open.len() - work.here >= work.threads && work.threads < IO_THREADS;
        if more && !self.add_thread(&mut work) && work.threads == 0 {
            return Err(job);
        }
        let flush = job.cmd[0] == 0x00;
        work.flushes += usize::from(flush);
        work.open.insert(job.seq, flush);
        work.waiting.push_back(job);
        drop(work);
        self.wake.notify_one();
        Ok(())
    }

    fn add_thread(self: &Arc<Self>, work: &mut Work) -> bool {
        let me = self.clone();
        let begun = std::thread::Builder::new().name("nvme-io".into()).spawn(move || me.thread()).is_ok();
        work.threads += usize::from(begun);
        begun
    }

    /// Give a command that [`Shared::take_here`] took to a thread after all. It keeps its place among those under way,
    /// so flushes may be waiting for it already: if all threads have one, there has to be one more. As with `submit`,
    /// it comes back if there is none to be had.
    fn hand_over(self: &Arc<Self>, mut job: Job) -> Result<(), Job> {
        let mut work = self.work.lock().unwrap();
        if work.threads == work.flushing && !self.add_thread(&mut work) {
            return Err(job);
        }
        job.here = false;
        work.here -= 1;
        work.waiting.push_front(job);
        drop(work);
        self.wake.notify_one();
        Ok(())
    }

    /// Take this command for the processor that rang the doorbell, if it is small enough, and the disk quick enough, to
    /// be carried out here and now. No thread may have one under way, so that this cannot overtake what the guest sent
    /// before it. Two kinds do not count: a flush, which is only about what came before itself and may take
    /// milliseconds, and what other processors are doing in this way, which is as short as this. Like any other, the
    /// command counts as under way until it is answered.
    ///
    /// Never for an encrypted disk: a flush has it alone until its barriers are over, which this would wait for.
    fn take_here(&self, job: &mut Job) -> bool {
        if self.raw.is_none() && self.table.is_none() {
            return false;
        }
        let cmd = &job.cmd;
        let len = ((Nvme::dw(cmd, 12) & 0xffff) as u64 + 1) * LBA;
        let small = matches!(cmd[0], 0x01 | 0x02) && Nvme::dw(cmd, 12) & FUA == 0 && len <= INLINE_BYTES;
        // Zeros for a raw disk may wait for a barrier, to leave a hole one (`image::write_at`).
        let may_wait = cmd[0] == 0x01 && self.raw.is_some() && len >= image::HOLE_WORTH as u64;
        if !small || may_wait || self.recent.load(Ordering::Relaxed) > INLINE_NS {
            return false;
        }
        let mut work = self.work.lock().unwrap();
        if work.open.len() > work.here + work.flushes {
            return false;
        }
        (job.seq, job.here) = (work.next, true);
        work.next += 1;
        work.here += 1;
        work.open.insert(job.seq, false);
        true
    }

    /// Wait until every command taken so far has been answered.
    fn drain(&self) {
        let mut work = self.work.lock().unwrap();
        while !work.open.is_empty() {
            work = self.answered.wait(work).unwrap();
        }
    }

    fn thread(self: Arc<Self>) {
        // The class of a processor, not of a device's helper: this is what the processor did in the doorbell trap, so
        // `--cores` and the battery saver treat it alike.
        let mut cores = Follow::new(Role::Processor);
        let mut buffer = Vec::new();
        loop {
            let job = {
                let mut work = self.work.lock().unwrap();
                loop {
                    if let Some(job) = work.waiting.pop_front() {
                        work.flushing += usize::from(job.cmd[0] == 0x00);
                        break job;
                    }
                    if work.closed {
                        work.threads -= 1;
                        return;
                    }
                    work = self.wake.wait(work).unwrap();
                }
            };
            cores.keep_up();
            let flush = job.cmd[0] == 0x00;
            self.carry_out(job, &mut buffer);
            if flush {
                self.work.lock().unwrap().flushing -= 1;
            }
        }
    }

    /// Do what the command says, answer it, and say so to whoever waits for the answer.
    fn carry_out(self: &Arc<Self>, mut job: Job, buffer: &mut Vec<u8>) {
        if job.cmd[0] == 0x00 {
            // Flush: the commands taken before it are done first, as a guest that sent a write and then this
            // without waiting would take for granted. Those are all in hand, being before it in the line. Flushes
            // before it are not waited for: what they cover was written before this one too, and the barrier this
            // one waits for (see `GroupCommit`) starts after all of it, so flushes sent together share one.
            let mut work = self.work.lock().unwrap();
            while work.open.range(..job.seq).any(|(_, &flush)| !flush) {
                work = self.answered.wait(work).unwrap();
            }
        }
        // A processor of the guest does not wait for what others do to the same pages of the file, or to the table.
        let mut done = None;
        if job.here {
            done = without_waiting(|| self.execute(&job.cmd, buffer));
            if done.is_none() {
                match self.hand_over(job) {
                    Ok(()) => return,
                    Err(back) => job = back,
                }
            }
        }
        let (sct, sc, dw0) = done.unwrap_or_else(|| self.execute(&job.cmd, buffer));
        let cid = u16::from_le_bytes([job.cmd[2], job.cmd[3]]);
        let answer = Answer { cqid: job.cqid, sqid: job.sqid, sq_head: job.sq_head, cid, dw0, sct, sc };
        {
            let mut comp = self.comp.lock().unwrap();
            comp.complete(&self.ram, &answer);
            comp.update_irq();
        }
        {
            let mut work = self.work.lock().unwrap();
            let flush = work.open.remove(&job.seq);
            work.flushes -= usize::from(flush == Some(true));
            work.here -= usize::from(job.here);
        }
        self.answered.notify_all();
    }

    fn read_disk(&self, buf: &mut [u8], off: u64) -> std::io::Result<()> {
        match &self.raw {
            Some(file) => file.read_zero_filled(buf, off),
            None => disk_file::read(&self.disk)?.read(buf, off),
        }
    }

    /// Read straight into guest memory, or say that it takes a buffer (`None`, with nothing done).
    fn read_places(&self, places: &image::Places, off: u64) -> Option<std::io::Result<()>> {
        // SAFETY: the places are guest memory (`host_places`), which is mapped for as long as `ram` is there.
        unsafe {
            match &self.raw {
                Some(file) => Some(image::read_file_places(file, places, off)),
                None => match disk_file::read(&self.disk) {
                    Ok(disk) => disk.read_places(places, off),
                    Err(e) => Some(Err(e)),
                },
            }
        }
    }

    /// Before anything is written, by whatever way: the file is as long as the drive. Every write waits for this one, as
    /// making the file longer must not meet a write that does so too. And only once the guest writes: a suspended
    /// machine knows its disk by its file's length and time, and has to be able to try again if it could not be resumed.
    fn lengthen(&self) -> std::io::Result<()> {
        self.lengthened.run(|| disk_file::read(&self.disk)?.lengthen(self.blocks * LBA))
    }

    /// Write straight from guest memory, as `read_places`.
    fn write_places(&self, places: &image::Places, off: u64) -> Option<std::io::Result<()>> {
        if let Err(e) = self.lengthen() {
            return Some(Err(e));
        }
        // SAFETY: as above.
        unsafe {
            match &self.raw {
                Some(file) => image::write_file_places(file, places, off),
                None => match disk_file::read(&self.disk) {
                    Ok(disk) => disk.write_places(places, off),
                    Err(e) => Some(Err(e)),
                },
            }
        }
    }

    /// Write new clusters of an `.ndisk`, all that lie whole in what is written, with the disk held for the table alone
    /// and not for the data. What is before and after them goes the ordinary way. `None`, with nothing done, if it is
    /// not such a write.
    fn write_new(&self, places: &image::Places, off: u64) -> Option<std::io::Result<()>> {
        if self.raw.is_some() {
            return None;
        }
        // SAFETY: the places are guest memory, as in `read_places`.
        let (start, n) = match disk_file::read(&self.disk) {
            Ok(disk) => unsafe { disk.new_clusters(places, off)? },
            Err(e) => return Some(Err(e)),
        };
        let room = self.disk.write().unwrap().set_aside(start, n)?;
        let before = (start - off) as usize;
        // SAFETY: as above.
        let written = unsafe { self.disk.read().unwrap().fill(&room, &image::cut(places, before, n)) };
        self.disk.write().unwrap().settle(room, written.is_ok());
        Some(written.and_then(|()| {
            let after = before + n;
            for (from, len) in [(0, before), (after, image::places_len(places) - after)] {
                if len > 0 {
                    // SAFETY: as above.
                    let buf = unsafe { image::gather(&image::cut(places, from, len)) };
                    self.write_disk(&buf, off + from as u64)?;
                }
            }
            Ok(())
        }))
    }

    fn write_disk(&self, buf: &[u8], off: u64) -> std::io::Result<()> {
        self.lengthen()?;
        match &self.raw {
            Some(file) => image::write_at(file, buf, off),
            None => {
                // The shared lock is let go at the end of this line, before the other is asked for.
                let written = disk_file::read(&self.disk)?.write_shared(buf, off);
                written.unwrap_or_else(|| disk_file::write(&self.disk)?.write(buf, off))
            }
        }
    }

    /// What was written before this is on the drive once it returns. Flushes asked for at the same time share one
    /// barrier, which for an `.ndisk` or an encrypted disk also writes out its table, after the data.
    fn flush_disk(&self) -> std::io::Result<()> {
        self.commits.flush(|| {
            if let Some(file) = &self.raw {
                return image::barrier(file);
            }
            // The barriers take milliseconds, and reads and writes go on meanwhile. One flush runs at a time, which
            // `commits` sees to.
            let begun = self.table.as_ref().and_then(|file| Some((file, self.disk.write().unwrap().begin_flush()?)));
            let Some((file, flush)) = begun else { return self.disk.write().unwrap().flush() };
            let done = flush.write_out(file);
            self.disk.write().unwrap().end_flush(flush, done.is_ok());
            done
        })
    }

    fn discard_disk(&self, off: u64, len: u64) {
        match &self.raw {
            Some(file) => {
                image::punch(file, off, len);
            }
            None => self.disk.write().unwrap().discard(off, len),
        }
    }

    fn zero_disk(&self, off: u64, len: u64, deallocate: bool) -> std::io::Result<()> {
        match &self.raw {
            Some(file) => image::zero_range(file, off, len, deallocate),
            None => self.disk.write().unwrap().write_zeroes(off, len, deallocate),
        }
    }

    /// Write Zeroes: as a write of that many zeros, with no data to be had from the guest.
    fn write_zeroes(&self, cmd: &[u8; 64]) -> (u16, u16, u32) {
        let slba = Nvme::qw(cmd, 10);
        let flags = Nvme::dw(cmd, 12);
        let nlb = (flags & 0xffff) as u64 + 1;
        if Nvme::dw(cmd, 1) != 1 || slba.checked_add(nlb).is_none_or(|end| end > self.blocks) {
            return (0, SC_LBA_RANGE, 0);
        }
        if self.zero_disk(slba * LBA, nlb * LBA, flags & DEAC != 0).is_err()
            || flags & FUA != 0 && self.flush_disk().is_err()
        {
            return (0, SC_INTERNAL, 0);
        }
        (0, SC_OK, 0)
    }

    /// Dataset management: only deallocation does anything, the other hints may be ignored.
    fn manage_dataset(&self, cmd: &[u8; 64]) -> (u16, u16, u32) {
        if Nvme::dw(cmd, 1) != 1 {
            return (0, SC_INVALID_FIELD, 0);
        }
        let ranges = (Nvme::dw(cmd, 10) & 0xff) as usize + 1;
        if Nvme::dw(cmd, 11) & 1 << 2 == 0 {
            return (0, SC_OK, 0);
        }
        let Some(list) = copy_from_guest(&self.ram, Nvme::qw(cmd, 6), Nvme::qw(cmd, 8), ranges * 16) else {
            return (0, 0x04, 0);
        };
        for range in list.as_chunks::<16>().0 {
            let nlb = u32::from_le_bytes(range[4..8].try_into().unwrap()) as u64;
            let slba = u64::from_le_bytes(range[8..16].try_into().unwrap());
            if slba.checked_add(nlb).is_none_or(|end| end > self.blocks) {
                return (0, SC_LBA_RANGE, 0);
            }
            // A host file system that cannot free space is no reason to fail the guest.
            self.discard_disk(slba * LBA, nlb * LBA);
        }
        (0, SC_OK, 0)
    }

    /// Returns (status code type, status code, completion dword 0).
    fn execute(&self, cmd: &[u8; 64], buffer: &mut Vec<u8>) -> (u16, u16, u32) {
        let small = matches!(cmd[0], 0x01 | 0x02) && ((Nvme::dw(cmd, 12) & 0xffff) as u64 + 1) * LBA <= INLINE_BYTES;
        let begun = small.then(Instant::now);
        let done = self.execute_untimed(cmd, buffer);
        if let Some(begun) = begun {
            let ns = begun.elapsed().as_nanos().min(1 << 40) as u64;
            let before = self.recent.load(Ordering::Relaxed);
            self.recent.store(before - before / 8 + ns / 8, Ordering::Relaxed);
        }
        done
    }

    fn execute_untimed(&self, cmd: &[u8; 64], buffer: &mut Vec<u8>) -> (u16, u16, u32) {
        match cmd[0] {
            0x00 => (0, if self.flush_disk().is_ok() { SC_OK } else { SC_INTERNAL }, 0), // flush
            op @ (0x01 | 0x02) => {
                let slba = Nvme::qw(cmd, 10);
                let nlb = (Nvme::dw(cmd, 12) & 0xffff) as u64 + 1;
                if Nvme::dw(cmd, 1) != 1 || slba.checked_add(nlb).is_none_or(|end| end > self.blocks) {
                    return (0, SC_LBA_RANGE, 0);
                }
                let len = (nlb * LBA) as usize;
                // The most the controller said it would take in one command, which is all that is made room for.
                if len > MAX_TRANSFER {
                    return (0, SC_INVALID_FIELD, 0);
                }
                let (prp1, prp2) = (Nvme::qw(cmd, 6), Nvme::qw(cmd, 8));
                let Some(places) = host_places(&self.ram, prp1, prp2, len) else { return (0, 0x04, 0) };
                if op == 0x02 {
                    match self.read_places(&places, slba * LBA) {
                        Some(Ok(())) => return (0, SC_OK, 0),
                        Some(Err(_)) => return (0, 0x04, 0),
                        None => {}
                    }
                    buffer.clear();
                    buffer.resize(len, 0);
                    if self.read_disk(buffer, slba * LBA).is_err() || !copy_to_guest(&self.ram, prp1, prp2, buffer) {
                        return (0, 0x04, 0); // data transfer error
                    }
                } else {
                    let short = self.write_places(&places, slba * LBA).or_else(|| self.write_new(&places, slba * LBA));
                    let written = short.unwrap_or_else(|| {
                        let data =
                            copy_from_guest(&self.ram, prp1, prp2, len).ok_or(std::io::ErrorKind::InvalidInput)?;
                        self.write_disk(&data, slba * LBA)
                    });
                    if written.is_err() {
                        return (0, 0x04, 0);
                    }
                    // Force Unit Access: this write itself is to be on the drive, as a journal's commit record is.
                    if Nvme::dw(cmd, 12) & FUA != 0 && self.flush_disk().is_err() {
                        return (0, SC_INTERNAL, 0);
                    }
                }
                (0, SC_OK, 0)
            }
            0x08 if self.write_zeroes.load(Ordering::Relaxed) => self.write_zeroes(cmd),
            0x09 => self.manage_dataset(cmd),
            _ => (0, SC_INVALID_OPCODE, 0),
        }
    }
}

// ---- PRP helpers ----

/// Resolve a PRP pair into (address, length) segments covering `len` bytes.
fn prp_segments(ram: &GuestRam, prp1: u64, prp2: u64, len: u64) -> Option<Vec<(u64, u64)>> {
    let mut segs = Vec::new();
    let first = (PAGE - (prp1 & (PAGE - 1))).min(len);
    segs.push((prp1, first));
    let mut remaining = len - first;
    if remaining == 0 {
        return Some(segs);
    }
    if remaining <= PAGE {
        segs.push((prp2, remaining));
        return Some(segs);
    }
    let mut list = prp2;
    let mut idx = 0u64;
    while remaining > 0 {
        if !ram.contains(list.wrapping_add(idx * 8), 8) {
            return None;
        }
        let mut entry = ram.read_u64(list.wrapping_add(idx * 8));
        // Last entry of a list page chains to the next list when more data remains.
        if idx == PAGE / 8 - 1 && remaining > PAGE {
            list = entry;
            idx = 0;
            if !ram.contains(list, 8) {
                return None;
            }
            entry = ram.read_u64(list);
        }
        let n = remaining.min(PAGE);
        segs.push((entry, n));
        remaining -= n;
        idx += 1;
    }
    Some(segs)
}

/// Where on the Mac the `len` bytes that a PRP pair names are, with pages that follow each other as one piece. `None`
/// if any of it is not guest memory.
fn host_places(ram: &GuestRam, prp1: u64, prp2: u64, len: usize) -> Option<Vec<libc::iovec>> {
    // Most commands are of one page.
    if len as u64 <= PAGE - (prp1 & (PAGE - 1)) {
        return Some(vec![libc::iovec { iov_base: ram.host_at(prp1, len)?.cast(), iov_len: len }]);
    }
    let mut places: Vec<libc::iovec> = Vec::new();
    for (addr, n) in prp_segments(ram, prp1, prp2, len as u64)? {
        let (at, n) = (ram.host_at(addr, n as usize)?, n as usize);
        match places.last_mut() {
            Some(last) if last.iov_base.wrapping_byte_add(last.iov_len) == at.cast() => last.iov_len += n,
            _ => places.push(libc::iovec { iov_base: at.cast(), iov_len: n }),
        }
    }
    Some(places)
}

fn copy_to_guest(ram: &GuestRam, prp1: u64, prp2: u64, data: &[u8]) -> bool {
    let Some(segs) = prp_segments(ram, prp1, prp2, data.len() as u64) else { return false };
    let mut off = 0usize;
    for (addr, n) in segs {
        if !ram.contains(addr, n as usize) {
            return false;
        }
        ram.write(addr, &data[off..off + n as usize]);
        off += n as usize;
    }
    true
}

fn copy_from_guest(ram: &GuestRam, prp1: u64, prp2: u64, len: usize) -> Option<Vec<u8>> {
    let segs = prp_segments(ram, prp1, prp2, len as u64)?;
    let mut out = vec![0u8; len];
    let mut off = 0usize;
    for (addr, n) in segs {
        if !ram.contains(addr, n as usize) {
            return None;
        }
        ram.read(addr, &mut out[off..off + n as usize]);
        off += n as usize;
    }
    Some(out)
}

pub struct Nvme {
    cfg: PciConfig,
    shared: Arc<Shared>,
    blocks: u64,
    serial: String,
    model: String,
    // registers
    cc: u32,
    csts: u32,
    aqa: u32,
    asq: u64,
    acq: u64,
    sqs: [Sq; MAX_QUEUES],
    bus: BusMaster,
    /// The hardware revision shown (`notvm_core::hardware`).
    hardware: u32,
}

impl Drop for Nvme {
    fn drop(&mut self) {
        // The threads finish what they hold and go.
        self.shared.work.lock().unwrap().closed = true;
        self.shared.wake.notify_all();
    }
}

impl Nvme {
    /// Show the hardware of this revision (`notvm_core::hardware`). From [`notvm_core::hardware::V1_0`] the drive has
    /// a PCI Express capability, says NVMe 1.3, lists the optional admin commands a 970 EVO Plus does and has
    /// Samsung's subsystem NQN. Before it, it is exactly what v0.9.0 was: no PCI Express capability, NVMe 1.4, no
    /// optional admin commands and the generic NQN. From [`notvm_core::hardware::V1_1`] it also takes Write Zeroes and
    /// says that deallocated blocks read as zeros. From [`notvm_core::hardware::V1_2`] a drive with a PM9B1's model
    /// name has that drive's controller and NQN; an older machine that was given the name keeps what it had.
    pub fn set_hardware(&mut self, revision: u32) {
        if revision >= notvm_core::hardware::V1_0 && self.hardware < notvm_core::hardware::V1_0 {
            self.cfg.add_pcie_integrated_endpoint();
        }
        self.hardware = revision;
        if is_pm9b1(&self.model, revision) {
            self.cfg.set_ids(0x144d, 0xa80b, 0x144d, 0xa801);
        }
        self.shared.write_zeroes.store(revision >= notvm_core::hardware::V1_1, Ordering::Relaxed);
    }

    /// The version identify and the VS register report.
    fn version(&self) -> u32 {
        if self.hardware >= notvm_core::hardware::V1_0 {
            0x0001_0300 // NVMe 1.3, the 970 EVO Plus's
        } else {
            0x0001_0400
        }
    }

    /// `nominal_bytes` is the capacity reported to the guest. It may exceed the backing file: the file stays sparse,
    /// unwritten blocks read as zeros and writes extend it.
    pub fn new(
        ram: Arc<GuestRam>,
        disk: impl Into<Image>,
        intid: u32,
        send_message: impl Fn(u64, u32) + Send + 'static,
        model: &str,
        serial: &str,
        nominal_bytes: u64,
    ) -> std::io::Result<Nvme> {
        let disk = disk.into();
        // A raw file grows as it is written to, so it can pass for a larger disk than it is yet.
        let size = disk.size()?;
        let blocks = if disk.grows() { size.max(nominal_bytes) } else { size } / LBA;
        let mut cfg = PciConfig::new(0x144d, 0xa808, 0x010802, 0x144d, 0xa801, 1);
        cfg.add_bar64(0, 0x4000);
        cfg.add_msix(MAX_QUEUES as u16, 0, MSIX_TABLE as u32, MSIX_PENDING as u32);
        let comp = Comp {
            cqs: [Cq::default(); MAX_QUEUES],
            intms: 0,
            posted: 0,
            line: Line::new(move |level| Gic::set_spi(intid, level)),
            msix: Msix::new(MAX_QUEUES, send_message),
            msix_state: msix::State::default(),
            halted: false,
        };
        let raw = disk.raw_file().and_then(|file| file.try_clone().ok());
        let table = disk.table_file().and_then(|file| file.try_clone().ok());
        let shared = Arc::new(Shared {
            ram,
            raw,
            table,
            lengthened: Once::default(),
            disk: RwLock::new(disk),
            blocks,
            write_zeroes: AtomicBool::new(false),
            recent: AtomicU64::new(0),
            comp: Mutex::new(comp),
            work: Mutex::default(),
            wake: Condvar::new(),
            answered: Condvar::new(),
            commits: GroupCommit::new(),
        });
        Ok(Nvme {
            cfg,
            shared,
            blocks,
            serial: serial.into(),
            model: model.into(),
            cc: 0,
            csts: 0,
            aqa: 0,
            asq: 0,
            acq: 0,
            sqs: [Sq::default(); MAX_QUEUES],
            bus: BusMaster::default(),
            hardware: notvm_core::hardware::V0_9,
        })
    }

    fn reset(&mut self) {
        // What is under way finishes, and is then forgotten with the rest.
        self.shared.drain();
        self.sqs = [Sq::default(); MAX_QUEUES];
        self.csts = 0;
        let mut comp = self.shared.comp.lock().unwrap();
        comp.cqs = [Cq::default(); MAX_QUEUES];
        comp.posted = 0;
        comp.msix.clear();
        comp.halted = self.bus.reset(&self.cfg);
        comp.update_irq();
    }

    /// Take up the queues again, which were left as they were.
    fn go_on(&mut self) {
        {
            let mut comp = self.shared.comp.lock().unwrap();
            comp.halted = false;
            let state = comp.msix_state;
            comp.msix.flush(state);
            comp.update_irq();
        }
        for q in 0..MAX_QUEUES {
            self.process_sq(q);
        }
    }

    fn enable(&mut self) {
        let asqs = (self.aqa & 0xfff) + 1;
        let acqs = ((self.aqa >> 16) & 0xfff) + 1;
        self.sqs[0] = Sq { base: self.asq, size: asqs, head: 0, tail: 0, cqid: 0, active: true };
        self.shared.comp.lock().unwrap().cqs[0] =
            Cq { base: self.acq, size: acqs, head: 0, tail: 0, phase: true, ien: true, vector: 0, active: true };
        self.csts = 1;
    }

    fn copy_to_guest(&self, prp1: u64, prp2: u64, data: &[u8]) -> bool {
        copy_to_guest(&self.shared.ram, prp1, prp2, data)
    }

    /// Run a command of an I/O queue here and now, as the unit tests do.
    #[cfg(test)]
    fn io(&self, cmd: &[u8; 64]) -> (u16, u16, u32) {
        self.shared.execute(cmd, &mut Vec::new())
    }

    // ---- command processing ----

    fn process_sq(&mut self, sqid: usize) {
        while self.sqs[sqid].active && self.sqs[sqid].head != self.sqs[sqid].tail {
            let sq = self.sqs[sqid];
            let mut cmd = [0u8; 64];
            let at = sq.base.wrapping_add(sq.head as u64 * 64);
            // A queue outside memory yields nothing.
            if !self.shared.ram.contains(at, 64) {
                break;
            }
            self.shared.ram.read(at, &mut cmd);
            self.sqs[sqid].head = (sq.head + 1) % sq.size;
            // An asynchronous event request completes when something happens to the drive, which here is never.
            // Answering it anyway makes the driver ask again, endlessly.
            if sqid == 0 && cmd[0] == 0x0c {
                continue;
            }
            let cid = u16::from_le_bytes([cmd[2], cmd[3]]);
            if sqid == 0 {
                // The queues are the controller's own, so its commands are carried out on the spot.
                let (sct, sc, dw0) = self.admin(&cmd);
                let answer = Answer { cqid: sq.cqid as usize, sqid, sq_head: self.sqs[sqid].head, cid, dw0, sct, sc };
                self.shared.comp.lock().unwrap().complete(&self.shared.ram, &answer);
                continue;
            }
            let (cqid, sq_head) = (sq.cqid as usize, self.sqs[sqid].head);
            let mut job = Job { seq: 0, sqid, cqid, sq_head, cmd, here: false };
            // The last of what the doorbell announced, and an easy one: this processor does it, but only once it has
            // let go of the lock all PCI devices share, so that the others can ring their own doorbells meanwhile.
            if self.sqs[sqid].head == self.sqs[sqid].tail && self.shared.take_here(&mut job) {
                let shared = self.shared.clone();
                let work = Box::new(move || SCRATCH.with_borrow_mut(|buffer| shared.carry_out(job, buffer)));
                if let Err(work) = bus::afterwards(work) {
                    work();
                }
                continue;
            }
            if let Err(job) = self.shared.submit(job) {
                // Not a thread to be had: it is done here.
                self.shared.carry_out(job, &mut Vec::new());
            }
        }
        // The answers to the others announce themselves.
        if sqid == 0 {
            self.shared.comp.lock().unwrap().update_irq();
        }
    }

    fn dw(cmd: &[u8; 64], i: usize) -> u32 {
        u32::from_le_bytes(cmd[i * 4..i * 4 + 4].try_into().unwrap())
    }

    fn qw(cmd: &[u8; 64], i: usize) -> u64 {
        Self::dw(cmd, i) as u64 | (Self::dw(cmd, i + 1) as u64) << 32
    }

    /// Returns (status code type, status code, completion dword 0).
    fn admin(&mut self, cmd: &[u8; 64]) -> (u16, u16, u32) {
        let (prp1, prp2) = (Self::qw(cmd, 6), Self::qw(cmd, 8));
        let (cdw10, cdw11) = (Self::dw(cmd, 10), Self::dw(cmd, 11));
        match cmd[0] {
            0x00 => {
                // delete I/O SQ
                let q = (cdw10 & 0xffff) as usize;
                if q == 0 || q >= MAX_QUEUES || !self.sqs[q].active {
                    return (SC_INVALID_QID.0, SC_INVALID_QID.1, 0);
                }
                // What it was given is carried out first, so that no answer is left for a queue made again.
                self.shared.drain();
                self.sqs[q] = Sq::default();
                (0, SC_OK, 0)
            }
            0x01 => {
                // create I/O SQ
                let (q, qsize) = ((cdw10 & 0xffff) as usize, (cdw10 >> 16) + 1);
                let cqid = (cdw11 >> 16) as usize;
                if q == 0 || q >= MAX_QUEUES || self.sqs[q].active {
                    return (SC_INVALID_QID.0, SC_INVALID_QID.1, 0);
                }
                if cqid == 0 || cqid >= MAX_QUEUES || !self.shared.comp.lock().unwrap().cqs[cqid].active {
                    return (1, 0x00, 0); // completion queue invalid
                }
                if !(2..=1024).contains(&qsize) {
                    return (SC_INVALID_QSIZE.0, SC_INVALID_QSIZE.1, 0);
                }
                self.sqs[q] = Sq { base: prp1, size: qsize, head: 0, tail: 0, cqid: cqid as u16, active: true };
                (0, SC_OK, 0)
            }
            0x04 => {
                let q = (cdw10 & 0xffff) as usize;
                let mut comp = self.shared.comp.lock().unwrap();
                if q == 0 || q >= MAX_QUEUES || !comp.cqs[q].active {
                    return (SC_INVALID_QID.0, SC_INVALID_QID.1, 0);
                }
                comp.cqs[q] = Cq::default();
                (0, SC_OK, 0)
            }
            0x05 => {
                // create I/O CQ
                let (q, qsize) = ((cdw10 & 0xffff) as usize, (cdw10 >> 16) + 1);
                let mut comp = self.shared.comp.lock().unwrap();
                if q == 0 || q >= MAX_QUEUES || comp.cqs[q].active {
                    return (SC_INVALID_QID.0, SC_INVALID_QID.1, 0);
                }
                if !(2..=1024).contains(&qsize) {
                    return (SC_INVALID_QSIZE.0, SC_INVALID_QSIZE.1, 0);
                }
                let (ien, vector) = (cdw11 & 2 != 0, (cdw11 >> 16) as u16);
                if vector as usize >= MAX_QUEUES {
                    return (1, 0x08, 0); // invalid interrupt vector
                }
                comp.cqs[q] = Cq { base: prp1, size: qsize, head: 0, tail: 0, phase: true, ien, vector, active: true };
                (0, SC_OK, 0)
            }
            0x06 => {
                // identify
                let data = match cdw10 & 0xff {
                    0 => {
                        if Self::dw(cmd, 1) != 1 {
                            vec![0u8; 4096]
                        } else {
                            self.identify_ns()
                        }
                    }
                    1 => self.identify_ctrl(),
                    2 => {
                        let mut v = vec![0u8; 4096];
                        v[0..4].copy_from_slice(&1u32.to_le_bytes());
                        v
                    }
                    3 => vec![0u8; 4096],
                    _ => return (0, SC_INVALID_FIELD, 0),
                };
                if self.copy_to_guest(prp1, prp2, &data) {
                    (0, SC_OK, 0)
                } else {
                    (0, SC_INVALID_FIELD, 0)
                }
            }
            0x08 => (0, SC_OK, 1), // abort: nothing to abort
            0x09 | 0x0a => {
                let fid = cdw10 & 0xff;
                if fid == 0x07 {
                    // number of queues: grant what fits
                    let n = (MAX_QUEUES as u32 - 1).min((cdw11 & 0xffff) + 1) - 1;
                    (0, SC_OK, n | (n << 16))
                } else {
                    (0, SC_OK, 0)
                }
            }
            0x02 => {
                // get log page: health is page 2, the others are empty
                let numd = ((cdw10 >> 16) & 0xfff) as usize + 1;
                let len = (numd * 4).min(4096);
                let mut page = if cdw10 & 0xff == 2 {
                    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
                    health_log(&self.serial, now.as_secs())
                } else {
                    Vec::new()
                };
                page.resize(len, 0);
                self.copy_to_guest(prp1, prp2, &page);
                (0, SC_OK, 0)
            }
            0x18 => (0, SC_OK, 0), // keep alive
            _ => (0, SC_INVALID_OPCODE, 0),
        }
    }

    fn pad(s: &str, n: usize) -> Vec<u8> {
        let mut v = s.as_bytes().to_vec();
        v.resize(n, b' ');
        v
    }

    fn identify_ctrl(&self) -> Vec<u8> {
        let mut d = vec![0u8; 4096];
        d[0..2].copy_from_slice(&0x144du16.to_le_bytes());
        d[2..4].copy_from_slice(&0x144du16.to_le_bytes());
        d[4..24].copy_from_slice(&Self::pad(&self.serial, 20));
        d[24..64].copy_from_slice(&Self::pad(&self.model, 40));
        d[64..72].copy_from_slice(&Self::pad("4B2QEXM7", 8));
        d[73..76].copy_from_slice(&[0x38, 0x25, 0x00]); // Samsung's number with the IEEE
        d[77] = MDTS;
        d[78..80].copy_from_slice(&1u16.to_le_bytes()); // controller id
        d[80..84].copy_from_slice(&self.version().to_le_bytes());
        if self.hardware >= notvm_core::hardware::V1_0 {
            // OACS: security, format, firmware, self-test, as the 970 EVO Plus says.
            d[256..258].copy_from_slice(&0x0017u16.to_le_bytes());
        }
        d[259] = 3; // AERL
        d[262] = 63; // ELPE
        d[263] = 0; // NPSS
        d[512] = 0x66; // SQES 64 bytes
        d[513] = 0x44; // CQES 16 bytes
        d[516..520].copy_from_slice(&1u32.to_le_bytes()); // NN
        d[520] = 1 << 2; // ONCS: dataset management
        if self.hardware >= notvm_core::hardware::V1_1 {
            d[520] |= 1 << 3; // and Write Zeroes
        }
        d[525] = 1; // VWC: there is a volatile write cache, so the guest flushes
        let nqn = if self.hardware >= notvm_core::hardware::V1_0 {
            subsystem_nqn(&self.model, &self.serial, self.hardware)
        } else {
            format!("nqn.2014-08.org.nvmexpress:uuid:{}", self.serial)
        };
        let nqn = nqn.as_bytes();
        d[768..768 + nqn.len()].copy_from_slice(nqn);
        d
    }

    fn identify_ns(&self) -> Vec<u8> {
        let mut d = vec![0u8; 4096];
        d[0..8].copy_from_slice(&self.blocks.to_le_bytes()); // NSZE
        d[8..16].copy_from_slice(&self.blocks.to_le_bytes()); // NCAP
        d[16..24].copy_from_slice(&self.blocks.to_le_bytes()); // NUSE
        d[25] = 0; // NLBAF: one format
        d[26] = 0; // FLBAS
        if self.hardware >= notvm_core::hardware::V1_1 {
            // DLFEAT: a deallocated block reads as zeros, and Write Zeroes takes the Deallocate bit.
            d[33] = 0b1001;
        }
        d[130] = 9; // LBAF0.LBADS = 2^9 = 512
        d
    }
}

/// Whether the drive is shown as a PM9B1, which the profile of an Arm laptop names.
fn is_pm9b1(model: &str, hardware: u32) -> bool {
    hardware >= notvm_core::hardware::V1_2 && model.starts_with("SAMSUNG MZVL4")
}

/// The subsystem NQN. Samsung's drives name theirs `nqn.1994-11.com.samsung:nvme:<model>:M.2:<serial>`, and the
/// generic `nqn.2014-08.org.nvmexpress:uuid:` form is what the host's tools make for a drive that has none.
fn subsystem_nqn(model: &str, serial: &str, hardware: u32) -> String {
    if is_pm9b1(model, hardware) {
        return format!("nqn.1994-11.com.samsung:nvme:PM9B1:M.2:{serial}");
    }
    match model.strip_prefix("Samsung SSD ") {
        Some(name) => {
            // "970 EVO Plus 500GB" is the 970EVOPlus: the capacity is not part of it.
            let words: Vec<&str> =
                name.split_whitespace().filter(|w| !w.ends_with("GB") && !w.ends_with("TB")).collect();
            format!("nqn.1994-11.com.samsung:nvme:{}:M.2:{}", words.concat(), serial)
        }
        None => format!("nqn.2014-08.org.nvmexpress:uuid:{serial}"),
    }
}

impl PciFunction for Nvme {
    fn power_down(&mut self) {
        self.shared.drain();
        if let Err(e) = self.shared.flush_disk() {
            eprintln!("nvme: cannot write the disk out: {e}");
        }
    }

    fn config(&mut self) -> &mut PciConfig {
        &mut self.cfg
    }

    fn bar_read(&mut self, _bar: usize, off: u64, size: usize) -> u64 {
        if (MSIX_TABLE..MSIX_TABLE + MAX_QUEUES as u64 * 16).contains(&off) {
            return self.shared.comp.lock().unwrap().msix.read(off - MSIX_TABLE, size);
        }
        if off == MSIX_PENDING {
            return self.shared.comp.lock().unwrap().msix.pending();
        }
        let cap: u64 = 1023 // MQES
            | 1 << 16 // CQR
            | 20 << 24 // TO: 10 s
            | 1 << 37; // CSS: NVM command set
        let (reg, base): (u64, u64) = match off {
            0x00..=0x07 => (cap, 0x00),
            0x08..=0x0b => (self.version() as u64, 0x08), // the version identify reports
            0x0c..=0x13 => (self.shared.comp.lock().unwrap().intms as u64, off & !3),
            0x14..=0x17 => (self.cc as u64, 0x14),
            0x1c..=0x1f => (self.csts as u64, 0x1c),
            0x24..=0x27 => (self.aqa as u64, 0x24),
            0x28..=0x2f => (self.asq, 0x28),
            0x30..=0x37 => (self.acq, 0x30),
            _ => return 0,
        };
        let shifted = reg >> ((off - base) * 8);
        if size >= 8 {
            shifted
        } else {
            shifted & ((1u64 << (size * 8)) - 1)
        }
    }

    // The threads that carry commands out are stopped, once they have answered what they hold: nothing writes to
    // guest memory or raises an interrupt after this.
    fn freeze(&mut self) {
        self.shared.drain();
    }

    // Commands are answered before the machine is saved, so none is ever half done.
    fn save(&mut self, w: &mut Writer) -> Result<(), String> {
        self.shared.drain();
        self.shared.flush_disk().map_err(|e| format!("cannot write the disk out: {e}"))?;
        let comp = self.shared.comp.lock().unwrap();
        w.u64(self.blocks);
        for v in [self.cc, self.csts, self.aqa, comp.intms] {
            w.u32(v);
        }
        w.u64(self.asq);
        w.u64(self.acq);
        for sq in &self.sqs {
            w.u64(sq.base);
            [sq.size, sq.head, sq.tail].iter().for_each(|&v| w.u32(v));
            w.u16(sq.cqid);
            w.bool(sq.active);
        }
        for cq in &comp.cqs {
            w.u64(cq.base);
            [cq.size, cq.head, cq.tail].iter().for_each(|&v| w.u32(v));
            w.bool(cq.phase);
            w.bool(cq.ien);
            w.u16(cq.vector);
            w.bool(cq.active);
        }
        w.u16(comp.posted);
        w.bool(comp.line.level());
        comp.msix.save(w);
        self.bus.save(w);
        Ok(())
    }

    fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        if r.u64()? != self.blocks {
            return Err("the machine was suspended with another disk".into());
        }
        let mut comp = self.shared.comp.lock().unwrap();
        for v in [&mut self.cc, &mut self.csts, &mut self.aqa, &mut comp.intms] {
            *v = r.u32()?;
        }
        self.asq = r.u64()?;
        self.acq = r.u64()?;
        for sq in &mut self.sqs {
            sq.base = r.u64()?;
            (sq.size, sq.head, sq.tail) = (r.u32()?, r.u32()?, r.u32()?);
            sq.cqid = r.u16()?;
            sq.active = r.bool()?;
        }
        for cq in &mut comp.cqs {
            cq.base = r.u64()?;
            (cq.size, cq.head, cq.tail) = (r.u32()?, r.u32()?, r.u32()?);
            (cq.phase, cq.ien) = (r.bool()?, r.bool()?);
            cq.vector = r.u16()?;
            cq.active = r.bool()?;
        }
        // Queue numbers index the arrays.
        if self.sqs.iter().any(|sq| sq.cqid as usize >= MAX_QUEUES) {
            return Err(damaged());
        }
        // A queue that is in use has a size, and its places lie inside it: the commands are taken by them, and a
        // queue of no size, or with its head past the end, would never stop or divide by nothing.
        let sound = |active: bool, size: u32, head: u32, tail: u32| {
            !active || ((1..=MAX_QUEUE_ENTRIES).contains(&size) && head < size && tail < size)
        };
        if self.sqs.iter().any(|q| !sound(q.active, q.size, q.head, q.tail))
            || comp.cqs.iter().any(|q| !sound(q.active, q.size, q.head, q.tail))
        {
            return Err(damaged());
        }
        comp.posted = r.u16()?;
        comp.line.restore(r.bool()?);
        comp.msix.restore(r)?;
        comp.halted = self.bus.restore(r, &self.cfg)?;
        Ok(())
    }

    fn config_written(&mut self) {
        let turn = self.bus.written(&self.cfg);
        {
            let state = self.cfg.msix_state();
            let mut comp = self.shared.comp.lock().unwrap();
            comp.halted |= turn == Turn::Halt;
            comp.msix_state = state;
            let state = comp.deliverable(state);
            comp.msix.flush(state);
            comp.update_irq();
        }
        match turn {
            // What is in hand is finished before the write returns.
            Turn::Halt => self.shared.drain(),
            Turn::GoOn => self.go_on(),
            Turn::Same => {}
        }
    }

    fn bar_write(&mut self, _bar: usize, off: u64, size: usize, val: u64) {
        if (MSIX_TABLE..MSIX_TABLE + MAX_QUEUES as u64 * 16).contains(&off) {
            let state = self.cfg.msix_state();
            let mut comp = self.shared.comp.lock().unwrap();
            let state = comp.deliverable(state);
            return comp.msix.write(off - MSIX_TABLE, size, val, state);
        }
        match off {
            0x0c => {
                let mut comp = self.shared.comp.lock().unwrap();
                comp.intms |= val as u32;
                comp.update_irq(); // a masked interrupt must drop the line, or its handler is re-entered forever
            }
            0x10 => {
                let mut comp = self.shared.comp.lock().unwrap();
                comp.intms &= !(val as u32);
                comp.line.unmasked();
                comp.update_irq();
            }
            0x14 => {
                let was_en = self.cc & 1 != 0;
                self.cc = val as u32;
                match (was_en, self.cc & 1 != 0) {
                    (false, true) => self.enable(),
                    (true, false) => self.reset(),
                    _ => {}
                }
                // CC.SHN: shutdown notification. Make the data durable, then report CSTS.SHST = complete.
                if self.cc & CC_SHN != 0 {
                    self.shared.drain();
                    if let Err(e) = self.shared.flush_disk() {
                        eprintln!("notvm: cannot write the disk out: {e}");
                    }
                    self.csts |= CSTS_SHST_COMPLETE;
                }
            }
            0x24 => self.aqa = val as u32,
            0x28 => {
                if size == 8 {
                    self.asq = val
                } else {
                    self.asq = self.asq & !0xffff_ffff | val & 0xffff_ffff
                }
            }
            0x2c => self.asq = self.asq & 0xffff_ffff | val << 32,
            0x30 => {
                if size == 8 {
                    self.acq = val
                } else {
                    self.acq = self.acq & !0xffff_ffff | val & 0xffff_ffff
                }
            }
            0x34 => self.acq = self.acq & 0xffff_ffff | val << 32,
            0x1000.. if self.csts & 1 != 0 => {
                let idx = ((off - 0x1000) / 4) as usize;
                let (q, is_cq) = (idx / 2, idx % 2 == 1);
                if q >= MAX_QUEUES {
                    return;
                }
                let v = val as u32 & 0xffff;
                if is_cq {
                    let mut comp = self.shared.comp.lock().unwrap();
                    if comp.cqs[q].active && v < comp.cqs[q].size {
                        comp.cqs[q].head = v;
                        comp.update_irq();
                    }
                } else if self.sqs[q].active && v < self.sqs[q].size {
                    self.sqs[q].tail = v;
                    if self.bus.rung() {
                        self.go_on();
                    } else if !self.bus.halted() {
                        self.process_sq(q);
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod stress;

#[cfg(test)]
mod tests {

    #[test]
    fn what_is_saved_is_pinned() {
        use crate::pci::saved::{halted, pinned};
        let ram = Arc::new(GuestRam::new(BASE, 1 << 20));
        let mut nvme = Nvme::new(ram, tempfile(), 40, |_, _| {}, "m", "s", 4 << 20).unwrap();
        (nvme.cc, nvme.csts, nvme.aqa, nvme.asq, nvme.acq) = (1, 2, 3, 4, 5);
        for (sq, n) in nvme.sqs.iter_mut().zip(1..) {
            *sq = Sq { base: n, size: 6, head: 7, tail: 8, cqid: 9, active: n % 2 == 0 };
        }
        {
            let mut comp = nvme.shared.comp.lock().unwrap();
            (comp.intms, comp.posted) = (10, 11);
            comp.line.restore(true);
            for (cq, n) in comp.cqs.iter_mut().zip(20..) {
                let even = n % 2 == 0;
                *cq = Cq { base: n, size: 12, head: 13, tail: 14, phase: even, ien: !even, vector: 15, active: even };
            }
        }
        let mut save = |pin| {
            let mut w = Writer::default();
            nvme.save(&mut w).unwrap();
            pinned("the NVMe drive", &w.0, pin);
            nvme.bus = halted();
        };
        save((1079, 0x3706_f2ad_caab_35c4));
        save((1080, 0x2c04_224f_60ec_5dbf));
    }
    #[test]
    fn a_samsung_drive_has_samsungs_subsystem_nqn() {
        assert_eq!(
            subsystem_nqn("Samsung SSD 970 EVO Plus 500GB", "S4EVNM0R603821J", V1_0),
            "nqn.1994-11.com.samsung:nvme:970EVOPlus:M.2:S4EVNM0R603821J"
        );
        assert_eq!(subsystem_nqn("Some Disk", "X1", V1_0), "nqn.2014-08.org.nvmexpress:uuid:X1");
    }

    #[test]
    fn a_pm9b1_is_one_only_from_the_revision_that_brought_it() {
        let model = "SAMSUNG MZVL4512HBLU-00B07";
        for old in [V0_9, V1_0, V1_1] {
            assert!(!is_pm9b1(model, old), "{old}");
            assert_eq!(subsystem_nqn(model, "X1", old), "nqn.2014-08.org.nvmexpress:uuid:X1");
        }
        assert_eq!(subsystem_nqn(model, "X1", V1_2), "nqn.1994-11.com.samsung:nvme:PM9B1:M.2:X1");
        for (revision, device) in [(V0_9, 0xa808), (V1_0, 0xa808), (V1_1, 0xa808), (V1_2, 0xa80b)] {
            let ram = Arc::new(GuestRam::new(BASE, 1 << 20));
            let mut nvme = Nvme::new(ram, tempfile(), 40, |_, _| {}, model, "s", 1 << 20).unwrap();
            nvme.set_hardware(revision);
            assert_eq!(nvme.cfg.read(2, 2), device, "{revision}");
        }
    }

    #[test]
    fn the_health_page_is_that_of_a_used_drive() {
        let read = |page: &[u8], at: usize| u64::from_le_bytes(page[at..at + 8].try_into().unwrap());
        let (then, later) =
            (health_log("S4EVNM0R603821J", 1_800_000_000), health_log("S4EVNM0R603821J", 1_830_000_000));
        let celsius = u16::from_le_bytes([then[1], then[2]]) - 273;
        assert!((34..=40).contains(&celsius), "{celsius}");
        assert!(read(&then, 128) > 300 && read(&then, 112) > 100);
        for at in [32, 48, 112, 128] {
            assert!(read(&later, at) > read(&then, at), "{at}");
        }
        assert_ne!(read(&then, 128), read(&health_log("S4EVNM0R000001J", 1_800_000_000), 128));
    }

    use super::*;
    use notvm_core::hardware::{V0_9, V1_0, V1_1, V1_2};
    use std::os::unix::fs::FileExt;

    fn sync(n: &Nvme) {
        n.shared.raw.as_ref().unwrap().sync_all().unwrap();
    }

    #[test]
    fn deallocated_blocks_are_given_back_to_the_host() {
        use std::os::unix::fs::MetadataExt;
        let path = std::env::temp_dir().join(format!("notvm-nvme-trim-{}", std::process::id()));
        let disk = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        disk.write_all_at(&vec![0xab; 1 << 20], 0).unwrap();
        disk.sync_all().unwrap();
        let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 20));
        let n = Nvme::new(ram.clone(), disk, 40, |_, _| (), "model", "serial", 1 << 20).unwrap();
        let used = || std::fs::metadata(&path).unwrap().blocks();
        let before = used();
        // One range: 1024 blocks from block 512, listed at the start of guest memory.
        let mut range = [0u8; 16];
        range[4..8].copy_from_slice(&1024u32.to_le_bytes());
        range[8..16].copy_from_slice(&512u64.to_le_bytes());
        ram.write(0x4000_0000, &range);
        let mut cmd = [0u8; 64];
        cmd[0] = 0x09;
        cmd[4] = 1; // namespace
        cmd[24..32].copy_from_slice(&0x4000_0000u64.to_le_bytes());
        cmd[44] = 1 << 2; // deallocate
        assert_eq!(n.io(&cmd), (0, SC_OK, 0));
        sync(&n);
        assert!(used() < before);
        let mut back = vec![0u8; 1 << 20];
        n.shared.read_disk(&mut back, 0).unwrap();
        assert!(back[..256 << 10].iter().all(|&b| b == 0xab));
        assert!(back[256 << 10..768 << 10].iter().all(|&b| b == 0));
        assert!(back[768 << 10..].iter().all(|&b| b == 0xab));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_write_of_zeros_over_a_hole_of_a_raw_disk_takes_no_room() {
        use std::os::unix::fs::MetadataExt;
        let file = tempfile();
        file.set_len(4 << 20).unwrap();
        let watch = file.try_clone().unwrap();
        let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 20));
        let n = Nvme::new(ram, file, 40, |_, _| (), "model", "serial", 4 << 20).unwrap();
        n.shared.write_disk(&vec![0; 1 << 20], 1 << 20).unwrap();
        watch.sync_all().unwrap();
        assert_eq!(watch.metadata().unwrap().blocks(), 0);
    }

    /// A raw disk whose file is shorter than the drive the guest sees.
    #[test]
    fn a_write_far_past_the_end_of_a_raw_disks_file_does_not_fill_the_gap() {
        let path = std::env::temp_dir().join(format!("notvm-nvme-gap-{}", std::process::id()));
        let file = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        file.set_len(image::TRUNCATED).unwrap();
        let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 20));
        // Well past the second write: APFS fills a hole of a few megabytes that is left beside one.
        let n = Nvme::new(ram, file, 40, |_, _| (), "model", "serial", 128 << 20).unwrap();
        // Which also sees that a machine that has not written anything leaves its disk's file as it is.
        image::fills_no_gap(&path, |off| n.shared.write_disk(&[3; 64 << 10], image::TRUNCATED + off).unwrap());
        for (off, byte) in [(0, 0), (8 << 20, 3), (30 << 20, 0), (56 << 20, 3), (60 << 20, 0)] {
            let mut back = [0xee; 16];
            n.shared.read_disk(&mut back, off).unwrap();
            assert_eq!(back, [byte; 16], "at {off}");
        }
        std::fs::remove_file(&path).unwrap();
    }

    const GAP_RAM: u64 = 0x4000_0000;

    /// The guest's command to write 64 KiB of threes at `off`, and what it takes in guest memory.
    fn threes(ram: &GuestRam, off: u64) -> [u8; 64] {
        let data = GAP_RAM + 0x1_0000;
        ram.write(data, &[3; 64 << 10]);
        for page in 1..16 {
            ram.write(GAP_RAM + (page - 1) * 8, &(data + page * PAGE).to_le_bytes());
        }
        let mut cmd = [0u8; 64];
        cmd[0] = 0x01;
        cmd[4] = 1;
        cmd[24..32].copy_from_slice(&data.to_le_bytes());
        cmd[32..40].copy_from_slice(&GAP_RAM.to_le_bytes());
        cmd[40..48].copy_from_slice(&(off / LBA).to_le_bytes());
        cmd[48..52].copy_from_slice(&((64u64 << 10) / LBA - 1).to_le_bytes()[..4]);
        cmd
    }

    /// Commands of the guest, whose data goes to the file straight from its memory where the kind of disk lets it. The
    /// file is [`image::TRUNCATED`] long; the disk's byte 0 is at `start` in it.
    fn commands_fill_no_gap(path: &std::path::Path, disk: Image, start: u64) {
        let ram = Arc::new(GuestRam::new(GAP_RAM, 1 << 20));
        let n = Nvme::new(ram.clone(), disk, 40, |_, _| (), "model", "serial", 128 << 20).unwrap();
        let at = image::TRUNCATED - start;
        image::fills_no_gap(path, |off| assert_eq!(n.io(&threes(&ram, at + off)), (0, SC_OK, 0)));
        for (off, byte) in [(0, 3), (22 << 20, 0), (48 << 20, 3), (52 << 20, 0)] {
            let mut back = [0xee; 16];
            n.shared.read_disk(&mut back, at + off).unwrap();
            assert_eq!(back, [byte; 16], "at {off}");
        }
    }

    #[test]
    fn a_command_far_past_the_end_of_a_raw_disks_file_does_not_fill_the_gap() {
        let path = std::env::temp_dir().join(format!("notvm-nvme-gap-command-{}", std::process::id()));
        let file = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        file.set_len(image::TRUNCATED).unwrap();
        commands_fill_no_gap(&path, file.into(), 0);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_command_far_past_the_end_of_an_encrypted_disks_file_does_not_fill_the_gap() {
        use crate::encrypted;
        let path = std::env::temp_dir().join(format!("notvm-nvme-gap-command-{}.nenc", std::process::id()));
        let _ = std::fs::remove_file(&path);
        encrypted::create(&path, 128 << 20, b"password", encrypted::tests::ROUNDS).unwrap();
        let file = File::options().read(true).write(true).open(&path).unwrap();
        // As notvm 1.1 left a new one: its data begins there.
        file.set_len(image::TRUNCATED).unwrap();
        let key = encrypted::unlock(&file, b"password").unwrap();
        let disk = Image::open_with(file, &path, Some(&key)).unwrap();
        commands_fill_no_gap(&path, disk, image::TRUNCATED);
        std::fs::remove_file(&path).unwrap();
    }

    /// The writes of new clusters that are under way together, the last of them done first: what lies between is room
    /// that was set aside for others.
    #[test]
    fn new_clusters_written_before_those_in_front_of_them_do_not_fill_the_gap() {
        let path = std::env::temp_dir().join(format!("notvm-nvme-gap-command-{}.ndisk", std::process::id()));
        let _ = std::fs::remove_file(&path);
        image::create(&path, 128 << 20, None).unwrap();
        let file = File::options().read(true).write(true).open(&path).unwrap();
        let used = file.metadata().unwrap().len();
        file.set_len(image::TRUNCATED).unwrap();
        let ram = Arc::new(GuestRam::new(GAP_RAM, 1 << 20));
        let disk = Image::open(file, &path).unwrap();
        let n = Nvme::new(ram.clone(), disk, 40, |_, _| (), "model", "serial", 128 << 20).unwrap();
        // All that is free in the file at first, and then all but the last 64 KiB in front of the second write.
        let mut others = vec![image::TRUNCATED - used, (48 << 20) - (64 << 10)].into_iter();
        let mut rooms = Vec::new();
        image::fills_no_gap(&path, |off| {
            let room = n.shared.disk.write().unwrap().set_aside(64 << 20, others.next().unwrap() as usize);
            rooms.push(room.unwrap());
            assert_eq!(n.io(&threes(&ram, off)), (0, SC_OK, 0));
        });
        for (off, byte) in [(0, 3), (22 << 20, 0), (48 << 20, 3), (52 << 20, 0), (64 << 20, 0)] {
            let mut back = [0xee; 16];
            n.shared.read_disk(&mut back, off).unwrap();
            assert_eq!(back, [byte; 16], "at {off}");
        }
        for room in rooms {
            n.shared.disk.write().unwrap().settle(room, false);
        }
        drop(n);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn first_writes_sent_at_once_all_arrive_and_the_file_is_never_cut() {
        for round in 0..20 {
            let file = tempfile();
            file.write_all_at(&[9; 4096], 0).unwrap();
            let watch = file.try_clone().unwrap();
            let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 20));
            let n = Nvme::new(ram, file, 40, |_, _| (), "model", "serial", 16 << 20).unwrap();
            let start = std::sync::Barrier::new(8);
            std::thread::scope(|threads| {
                for t in 1..=8u8 {
                    let (n, start) = (&n, &start);
                    threads.spawn(move || {
                        let (mut data, off) = ([t; 4096], u64::from(t) << 20);
                        let place = [libc::iovec { iov_base: data.as_mut_ptr().cast(), iov_len: data.len() }];
                        start.wait();
                        if t % 2 == 0 {
                            n.shared.write_disk(&data, off).unwrap();
                        } else {
                            n.shared.write_places(&place, off).unwrap().unwrap();
                        }
                    });
                }
            });
            assert_eq!(watch.metadata().unwrap().len(), 16 << 20, "round {round}");
            for (off, byte) in (1..=8u8).map(|t| (u64::from(t) << 20, t)).chain([(0, 9)]) {
                let mut back = [0xee; 4096];
                n.shared.read_disk(&mut back, off).unwrap();
                assert_eq!(back, [byte; 4096], "round {round}, at {off}");
            }
        }
    }

    fn zeroes(lba: u64, blocks: u32, flags: u32) -> [u8; 64] {
        let mut cmd = [0u8; 64];
        cmd[0] = 0x08;
        cmd[4] = 1; // namespace
        cmd[40..48].copy_from_slice(&lba.to_le_bytes());
        cmd[48..52].copy_from_slice(&((blocks - 1) | flags).to_le_bytes());
        cmd
    }

    #[test]
    fn write_zeroes_is_offered_and_taken_from_the_hardware_of_1_1() {
        use notvm_core::hardware::{V0_9, V1_0, V1_1};
        for revision in [V0_9, V1_0, V1_1] {
            let mut n = small_nvme(&format!("zeroes-{revision}"));
            n.set_hardware(revision);
            let offered = revision == V1_1;
            assert_eq!(n.identify_ctrl()[520], if offered { 0x0c } else { 0x04 });
            assert_eq!(n.identify_ns()[33], if offered { 9 } else { 0 });
            let status = if offered { SC_OK } else { SC_INVALID_OPCODE };
            assert_eq!(n.io(&zeroes(0, 8, DEAC)), (0, status, 0), "revision {revision}");
        }
    }

    #[test]
    fn write_zeroes_zeroes_what_it_names_and_nothing_else() {
        for (name, flags) in [("kept", 0), ("deallocated", DEAC), ("forced", DEAC | FUA)] {
            let file = tempfile();
            file.write_all_at(&vec![0xab; 1 << 20], 0).unwrap();
            let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 20));
            let mut n = Nvme::new(ram, file, 40, |_, _| (), "model", "serial", 64 << 20).unwrap();
            n.set_hardware(notvm_core::hardware::V1_1);
            // From a block in the middle of a host block to another.
            assert_eq!(n.io(&zeroes(3, 600, flags)), (0, SC_OK, 0), "{name}");
            let mut back = vec![0u8; 1 << 20];
            n.shared.read_disk(&mut back, 0).unwrap();
            assert!(back[..3 * 512].iter().all(|&b| b == 0xab), "{name}");
            assert!(back[3 * 512..603 * 512].iter().all(|&b| b == 0), "{name}");
            assert!(back[603 * 512..].iter().all(|&b| b == 0xab), "{name}");
            // The last blocks of the drive, past the end of the file; and past the end of the drive.
            let end = (64 << 20) / LBA;
            assert_eq!(n.io(&zeroes(end - 65536, 65536, flags)), (0, SC_OK, 0));
            for over in [zeroes(end - 7, 8, flags), zeroes(end, 1, flags), zeroes(u64::MAX - 1, 8, flags)] {
                assert_eq!(n.io(&over), (0, SC_LBA_RANGE, 0));
            }
        }
    }

    #[test]
    fn write_zeroes_through_the_queues_is_done_before_the_flush_behind_it() {
        let dir = std::env::temp_dir().join(format!("notvm-nvme-zero-queues-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.ndisk");
        image::create(&path, 4 << 20, None).unwrap();
        let open = || Image::open(File::options().read(true).write(true).open(&path).unwrap(), &path).unwrap();
        let mut disk = open();
        disk.write(&[7; 1 << 20], 0).unwrap();
        disk.flush().unwrap();
        let mut rig = Rig::on(disk);
        rig.n.set_hardware(notvm_core::hardware::V1_1);
        rig.put(1, 0x08, 1, 0, 1024, DEAC, 0);
        rig.put(1, 0x00, 2, 0, 1, 0, 0);
        rig.ring(1);
        assert_eq!(rig.answered(1), [(1, 0), (2, 0)]);
        // The machine stops here.
        std::mem::forget(rig);
        let mut back = vec![0xee; 1 << 20];
        // What a second opening finds is what the flush had put in the file.
        open().read(&mut back, 0).unwrap();
        assert!(back[..512 << 10].iter().all(|&b| b == 0));
        assert!(back[512 << 10..].iter().all(|&b| b == 7));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The blocks identify reports for a raw file of `length` bytes and a profile that says `nominal`.
    fn reported(name: &str, length: u64, nominal: u64) -> u64 {
        let path = std::env::temp_dir().join(format!("notvm-nvme-size-{name}-{}", std::process::id()));
        let disk = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        disk.set_len(length).unwrap();
        let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 20));
        let n = Nvme::new(ram, disk, 40, |_, _| (), "model", "serial", nominal).unwrap();
        std::fs::remove_file(&path).unwrap();
        u64::from_le_bytes(n.identify_ns()[..8].try_into().unwrap())
    }

    #[test]
    fn a_drive_is_the_size_given_and_never_less_than_its_file_holds() {
        const G: u64 = 1 << 30;
        // A machine that records its size: the guest sees it, not the 500 GB a profile says by itself.
        assert_eq!(reported("picked", 64 * G, 64 * G), 64 * G / LBA);
        // Made bigger since: the file is what counts, and it is never cut to what was recorded.
        assert_eq!(reported("grown", 128 * G, 64 * G), 128 * G / LBA);
        // A machine that records none.
        assert_eq!(reported("old", 64 * G, 500_107_862_016), 500_107_862_016 / LBA);
    }

    fn small_nvme(name: &str) -> Nvme {
        let path = std::env::temp_dir().join(format!("notvm-nvme-{name}-{}", std::process::id()));
        let disk = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 20));
        let n = Nvme::new(ram, disk, 40, |_, _| (), "model", "serial", 64 << 20).unwrap();
        std::fs::remove_file(&path).unwrap();
        n
    }

    #[test]
    fn a_transfer_of_more_than_the_controller_said_it_takes_is_refused() {
        let mut n = small_nvme("mdts");
        let transfer = |n: &mut Nvme, blocks: u32| {
            let mut cmd = [0u8; 64];
            cmd[0] = 0x02;
            cmd[4] = 1; // namespace
            cmd[48..52].copy_from_slice(&(blocks - 1).to_le_bytes());
            n.io(&cmd)
        };
        let most = (MAX_TRANSFER as u64 / LBA) as u32;
        assert_eq!(transfer(&mut n, most + 1), (0, SC_INVALID_FIELD, 0));
        assert_eq!(transfer(&mut n, 65536), (0, SC_INVALID_FIELD, 0));
        // As much as it said it takes is gone into: here the places for the data are not in memory.
        assert_eq!(transfer(&mut n, most), (0, 0x04, 0));
    }

    #[test]
    fn a_saved_state_with_queues_that_do_not_add_up_is_refused() {
        let saved = |change: &dyn Fn(&mut Nvme)| {
            let mut n = small_nvme("restore-from");
            change(&mut n);
            let mut w = Writer::default();
            PciFunction::save(&mut n, &mut w).unwrap();
            let mut to = small_nvme("restore-to");
            PciFunction::restore(&mut to, &mut Reader::new(&w.0))
        };
        let queue = |size, head, tail| Sq { base: 0x4000_0000, size, head, tail, cqid: 0, active: true };
        assert!(saved(&|_| {}).is_ok());
        assert!(saved(&|n| n.sqs[1] = queue(8, 1, 2)).is_ok());
        // No size, with places that differ: the next command would divide by nothing.
        assert!(saved(&|n| n.sqs[1] = queue(0, 0, 5)).is_err());
        assert!(saved(&|n| n.sqs[1] = queue(8, 8, 0)).is_err());
        assert!(saved(&|n| n.sqs[1] = queue(8, 0, u32::MAX)).is_err());
        assert!(saved(&|n| n.sqs[1] = queue(MAX_QUEUE_ENTRIES + 1, 0, 0)).is_err());
        let cq = |size, head, tail| Cq { size, head, tail, active: true, ..Cq::default() };
        assert!(saved(&|n| n.shared.comp.lock().unwrap().cqs[1] = cq(4, 4, 0)).is_err());
        assert!(saved(&|n| n.shared.comp.lock().unwrap().cqs[1] = cq(0, 0, 1)).is_err());
        // A queue not in use may hold anything: it is made again before it is.
        assert!(saved(&|n| n.sqs[2] = Sq { size: 0, head: 9, tail: 9, ..Sq::default() }).is_ok());
    }

    #[test]
    fn says_it_caches_writes_and_flushes_them() {
        let path = std::env::temp_dir().join(format!("notvm-nvme-flush-{}", std::process::id()));
        let disk = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 20));
        let n = Nvme::new(ram, disk, 40, |_, _| (), "model", "serial", 1 << 20).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(n.identify_ctrl()[525], 1);
        let mut cmd = [0u8; 64];
        cmd[4] = 1; // namespace
        assert_eq!(n.io(&cmd), (0, SC_OK, 0));
    }

    #[test]
    fn what_was_written_is_on_the_disk_after_power_down() {
        use crate::image;
        let path = std::env::temp_dir().join(format!("notvm-nvme-off-{}.ndisk", std::process::id()));
        let _ = std::fs::remove_file(&path);
        image::create(&path, 1 << 20, None).unwrap();
        let open = || Image::open(File::options().read(true).write(true).open(&path).unwrap(), &path).unwrap();
        let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 20));
        let mut n = Nvme::new(ram, open(), 40, |_, _| (), "model", "serial", 1 << 20).unwrap();
        // Written and not flushed by the guest: where it lies is known only in memory.
        n.shared.write_disk(&[7; 512], 0).unwrap();
        PciFunction::power_down(&mut n);
        let mut back = [0; 512];
        // Read by another, while this one is still open: as after the process has been ended.
        open().read(&mut back, 0).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(back, [7; 512]);
    }

    #[test]
    fn shutdown_notification_completes() {
        let path = std::env::temp_dir().join(format!("notvm-nvme-shn-{}", std::process::id()));
        let disk = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 20));
        let mut n = Nvme::new(ram, disk, 40, |_, _| (), "model", "serial", 1 << 20).unwrap();
        std::fs::remove_file(&path).unwrap();
        n.bar_write(0, 0x14, 4, 1);
        n.bar_write(0, 0x14, 4, 1 | 1 << 14);
        assert_eq!(n.bar_read(0, 0x1c, 4), 1 | u64::from(CSTS_SHST_COMPLETE));
        n.bar_write(0, 0x14, 4, 0); // reset clears the shutdown status
        assert_eq!(n.bar_read(0, 0x1c, 4), 0);
    }

    #[test]
    fn an_event_request_waits_for_an_event() {
        let path = std::env::temp_dir().join(format!("notvm-nvme-aer-{}", std::process::id()));
        let disk = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 20));
        let mut n = Nvme::new(ram.clone(), disk, 40, |_, _| (), "model", "serial", 1 << 20).unwrap();
        std::fs::remove_file(&path).unwrap();
        n.bar_write(0, 0x24, 4, 0x000f_000f);
        n.bar_write(0, 0x28, 8, 0x4000_0000);
        n.bar_write(0, 0x30, 8, 0x4000_1000);
        n.bar_write(0, 0x14, 4, 1);
        ram.write(0x4000_0000, &[0x0c]); // asynchronous event request; nothing ever happens to this drive
        n.bar_write(0, 0x1000, 4, 1);
        assert_eq!(n.shared.comp.lock().unwrap().cqs[0].tail, 0);
        assert!(!n.shared.comp.lock().unwrap().line.level());
    }

    #[test]
    fn masking_the_interrupt_drops_the_line() {
        let path = std::env::temp_dir().join(format!("notvm-nvme-mask-{}", std::process::id()));
        let disk = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 20));
        let mut n = Nvme::new(ram, disk, 40, |_, _| (), "model", "serial", 1 << 20).unwrap();
        std::fs::remove_file(&path).unwrap();
        n.bar_write(0, 0x24, 4, 0x000f_000f);
        n.bar_write(0, 0x28, 8, 0x4000_0000);
        n.bar_write(0, 0x30, 8, 0x4000_1000);
        n.bar_write(0, 0x14, 4, 1);
        n.bar_write(0, 0x1000, 4, 1); // one admin command, so one completion waits
        assert!(n.shared.comp.lock().unwrap().line.level());
        n.bar_write(0, 0x0c, 4, 1); // an interrupt handler masks before it deals with the queue
        assert!(!n.shared.comp.lock().unwrap().line.level());
        n.bar_write(0, 0x10, 4, 1);
        assert!(n.shared.comp.lock().unwrap().line.level());
    }

    #[test]
    fn with_msix_on_a_completion_is_a_message_and_the_line_stays_low() {
        let path = std::env::temp_dir().join(format!("notvm-nvme-msix-{}", std::process::id()));
        let disk = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 20));
        let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = sent.clone();
        let send = move |address, data| log.lock().unwrap().push((address, data));
        let mut n = Nvme::new(ram, disk, 40, send, "model", "serial", 1 << 20).unwrap();
        std::fs::remove_file(&path).unwrap();
        // The driver turns MSI-X on and gives vector 0 its message.
        let mut cap = n.cfg.read(0x34, 1) as usize;
        while n.cfg.read(cap, 1) != 0x11 {
            cap = n.cfg.read(cap + 1, 1) as usize;
        }
        n.cfg.write(cap + 2, 2, 0x8000);
        n.config_written();
        n.bar_write(0, MSIX_TABLE, 8, 0x2_0400_0040);
        n.bar_write(0, MSIX_TABLE + 8, 4, 128);
        n.bar_write(0, MSIX_TABLE + 12, 4, 0);
        n.bar_write(0, 0x24, 4, 0x000f_000f);
        n.bar_write(0, 0x28, 8, 0x4000_0000);
        n.bar_write(0, 0x30, 8, 0x4000_1000);
        n.bar_write(0, 0x14, 4, 1);
        n.bar_write(0, 0x1000, 4, 1);
        assert_eq!(*sent.lock().unwrap(), [(0x2_0400_0040, 128)]);
        assert!(!n.shared.comp.lock().unwrap().line.level());
        n.bar_write(0, 0x1004, 4, 1); // the driver takes the completion: nothing more to say
        assert_eq!(sent.lock().unwrap().len(), 1);
    }

    // ---- the threads that carry commands out ----

    const BASE: u64 = 0x4000_0000;
    /// Where a rig's queues are: 256 entries each, at these places in its memory.
    const IO_SQ: [u64; 3] = [0, BASE + 0x1_0000, BASE + 0x1_8000];
    const IO_CQ: [u64; 3] = [0, BASE + 0x1_4000, BASE + 0x1_c000];
    const DATA: u64 = BASE + 0x2_0000;

    /// A controller with a guest's memory, as a driver sets it up: the admin queues, and two I/O queue pairs.
    struct Rig {
        n: Nvme,
        ram: Arc<GuestRam>,
        sent: Arc<Mutex<Vec<(u64, u32)>>>,
        admin_tail: u32,
        tails: [u32; 3],
    }

    impl Rig {
        fn new() -> Rig {
            Rig::on(tempfile().into())
        }

        fn on(disk: Image) -> Rig {
            let ram = Arc::new(GuestRam::new(BASE, 2 << 20));
            let sent = Arc::new(Mutex::new(Vec::new()));
            let log = sent.clone();
            let n = Nvme::new(ram.clone(), disk, 40, move |a, d| log.lock().unwrap().push((a, d)), "m", "s", 4 << 20)
                .unwrap();
            let mut rig = Rig { n, ram, sent, admin_tail: 0, tails: [0; 3] };
            // MSI-X on, and a message for each of the three vectors.
            let mut cap = rig.n.cfg.read(0x34, 1) as usize;
            while rig.n.cfg.read(cap, 1) != 0x11 {
                cap = rig.n.cfg.read(cap + 1, 1) as usize;
            }
            rig.n.cfg.write(cap + 2, 2, 0x8000);
            rig.n.config_written();
            for v in 0..3u64 {
                rig.n.bar_write(0, MSIX_TABLE + v * 16, 8, 0x2_0400_0000 + v * 4);
                rig.n.bar_write(0, MSIX_TABLE + v * 16 + 8, 4, 100 + v);
                rig.n.bar_write(0, MSIX_TABLE + v * 16 + 12, 4, 0);
            }
            rig.n.bar_write(0, 0x24, 4, 0x000f_000f);
            rig.n.bar_write(0, 0x28, 8, BASE);
            rig.n.bar_write(0, 0x30, 8, BASE + 0x1000);
            rig.n.bar_write(0, 0x14, 4, 1);
            for q in 1..=2u32 {
                rig.admin(0x05, q | 255 << 16, 3 | q << 16, IO_CQ[q as usize]); // CQ: interrupts on, vector q
                rig.admin(0x01, q | 255 << 16, 1 | q << 16, IO_SQ[q as usize]); // SQ, answered by the CQ of its number
            }
            rig
        }

        fn admin(&mut self, op: u8, cdw10: u32, cdw11: u32, prp1: u64) {
            let mut cmd = [0u8; 64];
            cmd[0] = op;
            cmd[24..32].copy_from_slice(&prp1.to_le_bytes());
            cmd[40..44].copy_from_slice(&cdw10.to_le_bytes());
            cmd[44..48].copy_from_slice(&cdw11.to_le_bytes());
            self.ram.write(BASE + self.admin_tail as u64 * 64, &cmd);
            self.admin_tail = (self.admin_tail + 1) % 16;
            self.n.bar_write(0, 0x1000, 4, self.admin_tail as u64);
            let (sct_sc, _) = self.completion(0, 0);
            assert_eq!(sct_sc, 0, "admin command {op:#x}");
        }

        /// The command put into the next place of I/O queue `q`; its doorbell is for `ring`.
        #[allow(clippy::too_many_arguments)]
        fn put(&mut self, q: usize, op: u8, cid: u16, lba: u64, blocks: u32, flags: u32, data: u64) {
            let mut cmd = [0u8; 64];
            cmd[0] = op;
            cmd[2..4].copy_from_slice(&cid.to_le_bytes());
            cmd[4] = 1;
            cmd[24..32].copy_from_slice(&data.to_le_bytes());
            cmd[40..48].copy_from_slice(&lba.to_le_bytes());
            cmd[48..52].copy_from_slice(&((blocks - 1) | flags).to_le_bytes());
            self.ram.write(IO_SQ[q] + self.tails[q] as u64 * 64, &cmd);
            self.tails[q] = (self.tails[q] + 1) % 256;
        }

        /// Where in memory the next command of queue `q` goes.
        fn ram_of_next(&self, q: usize) -> u64 {
            IO_SQ[q] + self.tails[q] as u64 * 64
        }

        fn ring(&mut self, q: usize) {
            self.n.bar_write(0, 0x1000 + q as u64 * 8, 4, self.tails[q] as u64);
        }

        /// Entry `i` of completion queue `q` (the admin queue is 0): its command's number and its status, and the
        /// submission queue head it carries. `None` while it has not been written.
        fn entry(&self, q: usize, i: u64) -> Option<(u16, u16, u32)> {
            let at = if q == 0 { BASE + 0x1000 } else { IO_CQ[q] } + i * 16;
            let mut e = [0u8; 16];
            self.ram.read(at, &mut e);
            let dw3 = u32::from_le_bytes(e[12..16].try_into().unwrap());
            // The first lap round the queue is told by a phase of one.
            (dw3 >> 16 & 1 == 1)
                .then(|| (dw3 as u16, (dw3 >> 17) as u16, u32::from_le_bytes(e[8..12].try_into().unwrap())))
        }

        fn completion(&mut self, q: usize, i: u64) -> (u16, u32) {
            let (_, status, dw2) = self.entry(q, i).expect("the admin command is answered on the spot");
            (status, dw2)
        }

        /// Wait for the threads, and give back the command numbers answered on `q`, in the order they were.
        fn answered(&mut self, q: usize) -> Vec<(u16, u16)> {
            self.n.shared.drain();
            (0..256).map_while(|i| self.entry(q, i)).map(|(cid, status, _)| (cid, status)).collect()
        }
    }

    fn tempfile() -> File {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "notvm-nvme-io-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let file = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        file
    }

    #[test]
    fn what_many_queues_ask_for_at_once_is_all_answered_and_all_done() {
        let mut rig = Rig::new();
        // 100 writes of one block each, half on each queue, a block of its own and its own pattern, in one batch each.
        for i in 0..100u64 {
            let q = 1 + (i % 2) as usize;
            rig.ram.write(DATA + i * 512, &[i as u8 + 1; 512]);
            rig.put(q, 0x01, i as u16, i, 1, 0, DATA + i * 512);
        }
        rig.ring(1);
        rig.ring(2);
        for q in 1..=2 {
            let mut cids: Vec<u16> = rig
                .answered(q)
                .iter()
                .map(|&(cid, status)| {
                    assert_eq!(status, 0);
                    cid
                })
                .collect();
            assert_eq!(cids.len(), 50);
            cids.sort();
            assert_eq!(cids, (0..100).filter(|c| c % 2 == q as u16 - 1).collect::<Vec<u16>>());
        }
        // Now all of it back, through the same queues, to other places.
        for i in 0..100u64 {
            let q = 1 + (i % 2) as usize;
            rig.put(q, 0x02, 1000 + i as u16, i, 1, 0, DATA + 0x2_0000 + i * 512);
        }
        rig.ring(1);
        rig.ring(2);
        for q in 1..=2 {
            let done = rig.answered(q);
            assert_eq!(done.len(), 100);
            assert!(done[50..].iter().all(|&(cid, status)| cid >= 1000 && status == 0));
        }
        for i in 0..100u64 {
            let mut block = [0u8; 512];
            rig.ram.read(DATA + 0x2_0000 + i * 512, &mut block);
            assert_eq!(block, [i as u8 + 1; 512], "block {i}");
        }
        // Each completion queue was announced to, by the message of its own vector.
        let sent = rig.sent.lock().unwrap();
        for v in 1..=2u64 {
            assert!(sent.contains(&(0x2_0400_0000 + v * 4, 100 + v as u32)), "vector {v}");
        }
    }

    #[test]
    fn many_queues_on_an_image_lose_nothing_to_each_other() {
        let path = std::env::temp_dir().join(format!("notvm-nvme-many-{}.ndisk", std::process::id()));
        let _ = std::fs::remove_file(&path);
        image::create(&path, 4 << 20, None).unwrap();
        let file = File::options().read(true).write(true).open(&path).unwrap();
        let mut rig = Rig::on(Image::open(file, &path).unwrap());
        // Three rounds: the first gives the clusters room, under the lock taken alone, while reads go on; the others
        // write in place, side by side.
        for round in 0..3u64 {
            for i in 0..100u64 {
                let q = 1 + (i % 2) as usize;
                rig.ram.write(DATA + i * 512, &[(round * 100 + i) as u8; 512]);
                // Eight to a cluster, so that both queues are in each.
                rig.put(q, 0x01, i as u16, i * 16, 1, 0, DATA + i * 512);
                rig.put(q, 0x02, 200 + i as u16, 8000, 1, 0, DATA + 0x4_0000);
            }
            rig.ring(1);
            rig.ring(2);
            for q in 1..=2 {
                assert!(rig.answered(q).iter().all(|&(_, status)| status == 0), "round {round}");
            }
            for i in 0..100u64 {
                let q = 1 + (i % 2) as usize;
                rig.put(q, 0x02, i as u16, i * 16, 1, 0, DATA + 0x2_0000 + i * 512);
            }
            rig.ring(1);
            rig.ring(2);
            for q in 1..=2 {
                assert!(rig.answered(q).iter().all(|&(_, status)| status == 0), "round {round}");
            }
            for i in 0..100u64 {
                let mut block = [0u8; 512];
                rig.ram.read(DATA + 0x2_0000 + i * 512, &mut block);
                assert_eq!(block, [(round * 100 + i) as u8; 512], "round {round}, block {i}");
            }
        }
        std::fs::remove_file(&path).unwrap();
    }

    /// Writes of 72 KiB that begin a page before a cluster, so that each has a whole one and parts of two others, with
    /// flushes among them: over nothing, over themselves, and over what was let go.
    #[test]
    fn large_writes_into_new_clusters_are_whole_whatever_goes_on_beside_them() {
        let path = std::env::temp_dir().join(format!("notvm-nvme-new-{}.ndisk", std::process::id()));
        let _ = std::fs::remove_file(&path);
        image::create(&path, 4 << 20, None).unwrap();
        let open = || {
            let file = File::options().read(true).write(true).open(&path).unwrap();
            Image::open(file, &path).unwrap()
        };
        let mut rig = Rig::on(open());
        const LEN: u64 = 72 << 10;
        // Seven places of 72 KiB to write from, seven to read into, and the lists of their pages.
        let (lists, from, into) = (DATA, DATA + 0x1_0000, DATA + 0x1_0000 + 7 * LEN);
        let lba = |i: u64| ((i + 1) * 0x2_0000 - 4096) / LBA;
        let content = |round: u64, i: u64| -> Vec<u8> {
            (0..LEN).map(|at| (at / 512 + at % 251 + round * 31 + i * 7) as u8 | 1).collect()
        };
        for (n, base) in [from, into].into_iter().enumerate() {
            for i in 0..7u64 {
                for page in 1..LEN / PAGE {
                    let at = lists + (n as u64 * 7 + i) * 256 + (page - 1) * 8;
                    rig.ram.write(at, &(base + i * LEN + page * PAGE).to_le_bytes());
                }
            }
        }
        let send = |rig: &mut Rig, q: usize, op: u8, i: u64| {
            let (n, base) = if op == 0x01 { (0, from) } else { (1, into) };
            let place = IO_SQ[q] + rig.tails[q] as u64 * 64;
            rig.put(q, op, i as u16, lba(i), (LEN / LBA) as u32, 0, base + i * LEN);
            rig.ram.write(place + 32, &(lists + (n * 7 + i) * 256).to_le_bytes());
        };
        for round in 0..12u64 {
            for i in 0..7 {
                rig.ram.write(from + i * LEN, &content(round, i));
                send(&mut rig, 1 + (i % 2) as usize, 0x01, i);
                rig.put(2 - (i % 2) as usize, 0x00, 100 + i as u16, 0, 1, 0, 0);
            }
            rig.ring(1);
            rig.ring(2);
            rig.n.shared.drain();
            for i in 0..7 {
                send(&mut rig, 1 + (i % 2) as usize, 0x02, i);
            }
            rig.ring(1);
            rig.ring(2);
            for q in 1..=2 {
                assert!(rig.answered(q).iter().all(|&(_, status)| status == 0), "round {round}");
            }
            for i in 0..7 {
                let mut read = vec![0u8; LEN as usize];
                rig.ram.read(into + i * LEN, &mut read);
                assert!(read == content(round, i), "round {round}, write {i}");
            }
            if round % 3 == 2 && round < 11 {
                rig.n.shared.discard_disk(0, 4 << 20);
            }
        }
        rig.n.power_down();
        let disk = open();
        for i in 0..7 {
            let mut read = vec![0u8; LEN as usize];
            disk.read(&mut read, lba(i) * LBA).unwrap();
            assert!(read == content(11, i), "write {i}, once opened again");
        }
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_flush_is_answered_after_what_was_sent_before_it() {
        let mut rig = Rig::new();
        for i in 0..40u64 {
            rig.ram.write(DATA + i * 512, &[7; 512]);
            rig.put(1, 0x01, i as u16, i, 1, 0, DATA + i * 512);
        }
        rig.put(1, 0x00, 777, 0, 1, 0, 0);
        // Writes after the flush, which it does not wait for.
        for i in 40..60u64 {
            rig.ram.write(DATA + i * 512, &[8; 512]);
            rig.put(1, 0x01, i as u16, i, 1, 0, DATA + i * 512);
        }
        rig.ring(1);
        let done = rig.answered(1);
        assert_eq!(done.len(), 61);
        let at = done.iter().position(|&(cid, _)| cid == 777).unwrap();
        assert!((0..40).all(|c| done[..at].iter().any(|&(cid, _)| cid == c)), "a write was answered after the flush");
        assert!(done.iter().all(|&(_, status)| status == 0));
    }

    /// Flushes sent together, between writes and from two queues: each is answered after the writes sent before it,
    /// all are answered well, what was written is there, and no flush needed a barrier of its own.
    #[test]
    fn flushes_sent_together_follow_their_writes_and_share_barriers() {
        let mut rig = Rig::new();
        let mut order = [Vec::new(), Vec::new(), Vec::new()];
        for i in 0..90u64 {
            let q = 1 + (i % 2) as usize;
            let cid = if i % 3 == 2 { 1000 + i as u16 } else { i as u16 };
            if cid >= 1000 {
                rig.put(q, 0x00, cid, 0, 1, 0, 0);
            } else {
                rig.ram.write(DATA + i * 512, &[i as u8; 512]);
                rig.put(q, 0x01, cid, i, 1, 0, DATA + i * 512);
            }
            order[q].push(cid);
        }
        rig.ring(1);
        rig.ring(2);
        let flushes = 30;
        for (q, sent) in order.iter().enumerate().skip(1) {
            let done = rig.answered(q);
            assert_eq!(done.len(), 45);
            assert!(done.iter().all(|&(_, status)| status == 0));
            for (at, &flush) in sent.iter().enumerate().filter(|(_, &c)| c >= 1000) {
                let answered = done.iter().position(|&(c, _)| c == flush).unwrap();
                for write in sent[..at].iter().filter(|&&c| c < 1000) {
                    assert!(done[..answered].iter().any(|&(c, _)| c == *write), "flush {flush} before write {write}");
                }
            }
        }
        assert!(rig.n.shared.commits.barriers() <= flushes);
        let mut block = [0u8; 512];
        rig.n.shared.read_disk(&mut block, 88 * 512).unwrap();
        assert_eq!(block, [88; 512]);
    }

    /// A processor of the guest does not wait for pages that another has: a thread does. Not even if every thread there
    /// may be has a flush that waits for this very command.
    #[test]
    fn a_command_that_would_wait_for_pages_goes_from_the_processor_to_a_thread() {
        let mut rig = Rig::new();
        let shared = rig.n.shared.clone();
        let file = shared.raw.as_ref().unwrap();
        file.write_all_at(&[7; 512], 0).unwrap();
        let held = file.alone(0, 1).unwrap();
        let mut cmd = [0u8; 64];
        cmd[0] = 0x02;
        cmd[4] = 1;
        cmd[24..32].copy_from_slice(&DATA.to_le_bytes());
        let mut job = Job { seq: 0, sqid: 1, cqid: 1, sq_head: 0, cmd, here: false };
        assert!(shared.take_here(&mut job));
        for cid in 0..IO_THREADS as u16 {
            rig.put(2, 0x00, 100 + cid, 0, 1, 0, 0);
        }
        rig.ring(2);
        let begun = Instant::now();
        while shared.work.lock().unwrap().flushing < IO_THREADS {
            assert!(begun.elapsed().as_secs() < 10, "the flushes are not taken");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        shared.carry_out(job, &mut Vec::new());
        {
            let work = shared.work.lock().unwrap();
            assert_eq!((work.here, work.threads, work.open.len()), (0, IO_THREADS + 1, IO_THREADS + 1));
        }
        assert!(rig.entry(1, 0).is_none() && rig.entry(2, 0).is_none());
        drop(held);
        shared.drain();
        assert_eq!(rig.entry(1, 0).map(|e| e.1), Some(0));
        assert!((0..IO_THREADS as u64).all(|i| rig.entry(2, i).is_some_and(|e| e.1 == 0)));
        let mut block = [0; 512];
        rig.ram.read(DATA, &mut block);
        assert_eq!(block, [7; 512]);
    }

    /// Nor does it wait for the table of an `.ndisk`, which a large discard has alone for a while.
    #[test]
    fn a_command_that_would_wait_for_the_table_goes_to_a_thread() {
        let path = std::env::temp_dir().join(format!("notvm-nvme-table-{}.ndisk", std::process::id()));
        let _ = std::fs::remove_file(&path);
        image::create(&path, 4 << 20, None).unwrap();
        let rig = Rig::on(Image::open(File::options().read(true).write(true).open(&path).unwrap(), &path).unwrap());
        let shared = rig.n.shared.clone();
        for op in [0x01, 0x02] {
            let mut cmd = [0u8; 64];
            (cmd[0], cmd[4]) = (op, 1);
            cmd[24..32].copy_from_slice(&DATA.to_le_bytes());
            let mut job = Job { seq: 0, sqid: 1, cqid: 1, sq_head: 0, cmd, here: false };
            shared.recent.store(0, Ordering::Relaxed);
            assert!(shared.take_here(&mut job));
            let held = shared.disk.write().unwrap();
            // It would never return if it waited: this very thread has the table.
            shared.carry_out(job, &mut Vec::new());
            assert_eq!(shared.work.lock().unwrap().open.len(), 1, "a thread has it");
            drop(held);
            shared.drain();
        }
        assert!([0, 1].iter().all(|&i| rig.entry(1, i).is_some_and(|e| e.1 == 0)));
        std::fs::remove_file(&path).unwrap();
    }

    /// Flushes of an `.ndisk` that arrive while its barrier is held up are all answered by the one barrier after it,
    /// which writes the table too: two in all, however many flushes.
    #[test]
    fn flushes_that_arrive_during_a_barrier_are_answered_by_the_next_one() {
        let path = std::env::temp_dir().join(format!("notvm-nvme-group-{}.ndisk", std::process::id()));
        let _ = std::fs::remove_file(&path);
        image::create(&path, 4 << 20, None).unwrap();
        let open = || Image::open(File::options().read(true).write(true).open(&path).unwrap(), &path).unwrap();
        let mut rig = Rig::on(open());
        rig.ram.write(DATA, &[5; 512]);
        rig.put(1, 0x01, 1, 3, 1, 0, DATA);
        rig.ring(1);
        assert_eq!(rig.answered(1).len(), 1);
        // The disk held, so the first flush's barrier cannot finish while the others arrive.
        let shared = rig.n.shared.clone();
        let held = shared.disk.write().unwrap();
        for cid in 0..IO_THREADS as u16 {
            rig.put(1, 0x00, 100 + cid, 0, 1, 0, 0);
        }
        rig.ring(1);
        let begun = Instant::now();
        while !rig.n.shared.work.lock().unwrap().waiting.is_empty() && begun.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(rig.n.shared.commits.barriers(), 0);
        drop(held);
        let done = rig.answered(1);
        assert_eq!(done.len(), 1 + IO_THREADS);
        assert!(done.iter().all(|&(_, status)| status == 0));
        assert_eq!(rig.n.shared.commits.barriers(), 2);
        // What was written before them is in the file and in its table, for whoever opens it next.
        let mut back = [0; 512];
        open().read(&mut back, 3 * 512).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(back, [5; 512]);
    }

    /// Reads, writes, deallocations and flushes at once, then one more flush: a clone of the disk's file has what is on
    /// the drive, and that is to be all that reads show (see `image::barrier`).
    #[test]
    fn what_was_flushed_is_on_the_drive_whatever_was_deallocated_beside_it() {
        const HOT: u64 = 192 << 10;
        /// Without the page that `image::barrier` maps, one round in sixty or so goes wrong.
        const ROUNDS: usize = 600;
        let path = std::env::temp_dir().join(format!("notvm-nvme-flushed-{}.img", std::process::id()));
        let copy = path.with_extension("copy");
        let file = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        file.set_len(1 << 20).unwrap();
        let mut rig = Rig::on(file.into());
        let mut rng = crate::fuzz::Rng::new(u64::from(std::process::id()));
        // The pages of 64 KiB of data, and after them the list of all but the first, and what is deallocated.
        let data = |i: u64| DATA + (i % 16) * (64 << 10);
        let (list, range) = (DATA + (1 << 20), DATA + (1 << 20) + 16 * PAGE);
        for i in 0..16 {
            (1..16).for_each(|p| rig.ram.write(list + i * PAGE + (p - 1) * 8, &(data(i) + p * PAGE).to_le_bytes()));
        }
        for round in 0..ROUNDS {
            for i in 0..120 {
                let q = 1 + (i % 2) as usize;
                let (at, len) = match rng.below(3) {
                    0 => (rng.below(3) << 16, 64 << 10),
                    _ => (rng.below(HOT / PAGE) * PAGE, (3 + rng.below(4)) * PAGE),
                };
                let (lba, blocks) = (at / LBA, (len.min(HOT - at) / LBA) as u32);
                let command = rig.ram_of_next(q);
                match rng.below(10) {
                    0..3 => {
                        rig.ram.write(range + i * 16, &(u64::from(blocks) << 32).to_le_bytes());
                        rig.ram.write(range + i * 16 + 8, &lba.to_le_bytes());
                        // One range, to be deallocated.
                        rig.put(q, 0x09, i as u16, 1 << 34, 1, 0, range + i * 16);
                    }
                    3 => rig.put(q, 0x00, i as u16, 0, 1, 0, 0),
                    n => {
                        let write = n >= 8;
                        if write {
                            rig.ram.write(data(i), &vec![1 + rng.below(255) as u8; 64 << 10]);
                        }
                        rig.put(q, if write { 0x01 } else { 0x02 }, i as u16, lba, blocks, 0, data(i));
                        let second = if blocks <= 16 { data(i) + PAGE } else { list + i % 16 * PAGE };
                        rig.ram.write(command + 32, &second.to_le_bytes());
                    }
                }
            }
            rig.ring(1);
            rig.ring(2);
            rig.put(1, 0x00, 200, 0, 1, 0, 0);
            rig.ring(1);
            rig.n.shared.drain();
            let _ = std::fs::remove_file(&copy);
            let name = |p: &std::path::Path| std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
            // SAFETY: two names that end in a zero.
            assert_eq!(unsafe { libc::clonefile(name(&path).as_ptr(), name(&copy).as_ptr(), 0) }, 0);
            let (shown, kept) = (std::fs::read(&path).unwrap(), std::fs::read(&copy).unwrap());
            let missing: Vec<usize> = (0..shown.len()).step_by(4096).filter(|&p| shown[p] != kept[p]).collect();
            assert!(missing.is_empty(), "round {round}: flushed, and not on the drive: {missing:x?}");
        }
        for q in 1..=2 {
            assert!((0..256).filter_map(|i| rig.entry(q, i)).all(|(_, status, _)| status == 0));
        }
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_file(&copy).unwrap();
    }

    #[test]
    fn forced_unit_access_writes_are_answered_and_on_the_disk() {
        let mut rig = Rig::new();
        for i in 0..20u64 {
            rig.ram.write(DATA + i * 512, &[9; 512]);
            rig.put(1, 0x01, i as u16, 100 + i, 1, FUA, DATA + i * 512);
        }
        rig.ring(1);
        assert_eq!(rig.answered(1).len(), 20);
        let mut block = [0u8; 512];
        rig.n.shared.read_disk(&mut block, 119 * 512).unwrap();
        assert_eq!(block, [9; 512]);
    }

    #[test]
    fn freezing_waits_for_what_is_under_way() {
        let mut rig = Rig::new();
        for i in 0..200u64 {
            rig.put(1, 0x01, i as u16, i, 8, 0, DATA);
        }
        rig.ring(1);
        PciFunction::freeze(&mut rig.n);
        // Without waiting for anything else: nothing is left to arrive.
        assert!((0..200).all(|i| rig.entry(1, i).is_some()));
        assert!(rig.n.shared.work.lock().unwrap().open.is_empty());
    }

    #[test]
    fn saving_waits_for_what_is_under_way_and_the_copy_carries_on() {
        let mut rig = Rig::new();
        for i in 0..100u64 {
            rig.put(2, 0x01, i as u16, i, 8, 0, DATA);
        }
        rig.ring(2);
        let mut w = Writer::default();
        PciFunction::save(&mut rig.n, &mut w).unwrap();
        assert!((0..100).all(|i| rig.entry(2, i).is_some()));
        // A copy of the controller on the same memory: the driver takes the completions, and asks for more.
        let mut copy = Nvme::new(rig.ram.clone(), tempfile(), 40, |_, _| (), "m", "s", 4 << 20).unwrap();
        PciFunction::restore(&mut copy, &mut Reader::new(&w.0)).unwrap();
        assert_eq!(copy.shared.comp.lock().unwrap().cqs[2].tail, 100);
        assert_eq!(copy.sqs[2].head, 100);
        copy.bar_write(0, 0x1000 + 2 * 8 + 4, 4, 100);
        rig.put(2, 0x02, 5000, 0, 8, 0, DATA + 0x4_0000);
        copy.bar_write(0, 0x1000 + 2 * 8, 4, 101);
        copy.shared.drain();
        assert_eq!(rig.entry(2, 100).map(|(cid, status, _)| (cid, status)), Some((5000, 0)));
    }

    #[test]
    fn a_reset_waits_for_what_is_under_way_and_leaves_nothing_to_arrive_later() {
        let mut rig = Rig::new();
        for i in 0..200u64 {
            rig.put(1, 0x02, i as u16, i, 16, 0, DATA);
        }
        rig.ring(1);
        rig.n.bar_write(0, 0x14, 4, 0);
        assert!(rig.n.shared.work.lock().unwrap().open.is_empty());
        assert!(rig.n.shared.comp.lock().unwrap().cqs.iter().all(|q| !q.active));
        assert!(rig.n.sqs.iter().all(|q| !q.active));
        // Enabled again, the controller starts afresh: the queues are the guest's to make.
        let at = (0..256).filter_map(|i| rig.entry(1, i)).count();
        rig.n.bar_write(0, 0x14, 4, 1);
        rig.n.shared.drain();
        assert_eq!((0..256).filter_map(|i| rig.entry(1, i)).count(), at);
    }

    #[test]
    fn deleting_a_queue_waits_for_the_commands_it_was_given() {
        let mut rig = Rig::new();
        for i in 0..100u64 {
            rig.put(2, 0x01, i as u16, i, 8, 0, DATA);
        }
        rig.ring(2);
        rig.admin(0x00, 2, 0, 0);
        assert!(rig.n.shared.work.lock().unwrap().open.is_empty());
        assert_eq!((0..256).filter_map(|i| rig.entry(2, i)).count(), 100);
    }

    #[test]
    fn the_threads_end_with_the_controller_once_what_they_hold_is_done() {
        let mut rig = Rig::new();
        for i in 0..100u64 {
            rig.put(1, 0x01, i as u16, i, 8, 0, DATA);
        }
        rig.ring(1);
        let shared = rig.n.shared.clone();
        let ram = rig.ram.clone();
        drop(rig);
        // Only this and the memory are left holding the controller once the last thread has gone.
        let end = Instant::now() + std::time::Duration::from_secs(10);
        while Arc::strong_count(&shared) > 1 && Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(Arc::strong_count(&shared), 1, "a thread is still there");
        assert!(shared.work.lock().unwrap().open.is_empty());
        drop(ram);
    }

    #[test]
    fn a_command_is_done_on_the_spot_only_if_it_is_small_and_the_disk_quick_and_nothing_is_ahead_of_it() {
        let rig = Rig::new();
        let shared = &rig.n.shared;
        let here = |op: u8, blocks: u32, flags: u32| {
            let mut cmd = [0u8; 64];
            cmd[0] = op;
            cmd[48..52].copy_from_slice(&((blocks - 1) | flags).to_le_bytes());
            let mut job = Job { seq: 0, sqid: 1, cqid: 1, sq_head: 0, cmd, here: false };
            let taken = shared.take_here(&mut job);
            let mut work = shared.work.lock().unwrap();
            assert_eq!((job.here, work.here), (taken, usize::from(taken)));
            if taken {
                assert_eq!(work.open.remove(&job.seq), Some(false), "under way, for a flush or a reset to wait for");
                work.here = 0;
            }
            taken
        };
        assert!(here(0x02, 8, 0));
        assert!(here(0x02, 32, 0));
        assert!(here(0x01, 31, 0));
        assert!(!here(0x01, 32, 0), "zeros may wait for a barrier");
        assert!(!here(0x02, 33, 0), "too large");
        assert!(!here(0x01, 8, FUA), "waits for the drive");
        assert!(!here(0x00, 1, 0), "a flush");
        assert!(!here(0x09, 1, 0));
        shared.recent.store(INLINE_NS + 1, Ordering::Relaxed);
        assert!(!here(0x02, 8, 0), "the disk has been slow");
        shared.recent.store(0, Ordering::Relaxed);
        shared.work.lock().unwrap().open.insert(1 << 40, false);
        assert!(!here(0x02, 8, 0), "a thread has something that is ahead of it");
        shared.work.lock().unwrap().open.clear();
        {
            let mut work = shared.work.lock().unwrap();
            work.open.insert(1 << 40, true);
            work.flushes = 1;
        }
        assert!(here(0x02, 8, 0), "a flush keeps nothing waiting");
        *shared.work.lock().unwrap() = Work::default();
    }

    #[test]
    fn what_is_done_once_is_tried_again_only_if_it_failed() {
        let once = Once::default();
        assert!(once.run(|| Err(std::io::ErrorKind::StorageFull.into())).is_err());
        let times = AtomicU64::new(0);
        let work = || {
            std::thread::sleep(std::time::Duration::from_millis(20));
            times.fetch_add(1, Ordering::Relaxed);
            Ok(())
        };
        std::thread::scope(|threads| {
            for _ in 0..4 {
                threads.spawn(|| {
                    once.run(work).unwrap();
                    assert_eq!(times.load(Ordering::Relaxed), 1, "gone on before it was done, or done twice");
                });
            }
        });
    }

    /// Its flush holds the disk through both barriers, and the processor would stand still for as long.
    #[test]
    fn no_command_of_an_encrypted_disk_is_done_on_the_spot() {
        use crate::encrypted;
        let path = std::env::temp_dir().join(format!("notvm-nvme-spot-{}.nenc", std::process::id()));
        let _ = std::fs::remove_file(&path);
        encrypted::create(&path, 4 << 20, b"password", encrypted::tests::ROUNDS).unwrap();
        let file = File::options().read(true).write(true).open(&path).unwrap();
        let key = encrypted::unlock(&file, b"password").unwrap();
        let mut rig = Rig::on(Image::open_with(file, &path, Some(&key)).unwrap());
        for op in [0x01, 0x02] {
            let mut cmd = [0u8; 64];
            cmd[0] = op;
            let mut job = Job { seq: 0, sqid: 1, cqid: 1, sq_head: 0, cmd, here: false };
            assert!(!rig.n.shared.take_here(&mut job), "command {op}");
        }
        rig.put(1, 0x02, 1, 0, 1, 0, DATA);
        rig.ring(1);
        assert_eq!(rig.answered(1), [(1, 0)], "a thread does it");
        drop(rig);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn survives_anything_the_guest_does() {
        use crate::fuzz::Rng;
        let path = std::env::temp_dir().join(format!("notvm-nvme-fuzz-{}", std::process::id()));
        for seed in crate::fuzz::seeds("nvme registers", 300) {
            let mut rng = Rng::new(seed);
            let disk = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
            let mut n = Nvme::new(rng.ram(), disk, 40, |_, _| (), "model", "serial", 1 << 20).unwrap();
            // Admin queues somewhere, and enabled.
            for (at, v) in [(0x24, rng.value()), (0x28, rng.value()), (0x30, rng.value()), (0x14, 0x0046_0001)] {
                n.bar_write(0, at, if at == 0x28 || at == 0x30 { 8 } else { 4 }, v);
            }
            for _ in 0..200 {
                let at = match rng.below(5) {
                    0 => rng.below(0x40) & !3,
                    1 => MSIX_TABLE + (rng.below(0x110) & !3),
                    _ => 0x1000 + rng.below(8) * 4,
                };
                let size = if rng.below(4) == 0 { 8 } else { 4 };
                n.bar_write(0, at, size, rng.value());
                n.bar_read(0, at, size);
            }
        }
        std::fs::remove_file(&path).unwrap();
    }

    /// Commands that make sense, mostly, with queues, block ranges and PRPs (lists included) that may not.
    #[test]
    fn survives_any_command() {
        use crate::fuzz::{Rng, BASE, SIZE};
        let path = std::env::temp_dir().join(format!("notvm-nvme-commands-{}", std::process::id()));
        // Admin queues at the start of memory, out of the way of the rest.
        let (asq, acq) = (BASE, BASE + 0x1000);
        for seed in crate::fuzz::seeds("nvme commands", 100) {
            let mut rng = Rng::new(seed);
            let ram = rng.ram();
            let disk = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
            let mut n = Nvme::new(ram.clone(), disk, 40, |_, _| (), "model", "serial", 8 << 20).unwrap();
            let blocks = n.blocks;
            n.bar_write(0, 0x24, 4, 0x003f_003f);
            n.bar_write(0, 0x28, 8, asq);
            n.bar_write(0, 0x30, 8, acq);
            n.bar_write(0, 0x14, 4, 0x0046_0001);
            // A queue's place: inside memory, mostly, clear of the admin queues, and now and then anywhere.
            let place = |rng: &mut Rng| {
                if rng.below(8) == 0 {
                    rng.value()
                } else {
                    BASE + 0x2000 + (rng.below(SIZE as u64 - 0x2000) & !0xfff)
                }
            };
            // A block number near either end of the disk, or anything at all.
            let lba = |rng: &mut Rng| match rng.below(4) {
                0 => rng.below(64),
                1 => blocks - rng.below(64),
                2 => rng.value(),
                _ => rng.below(blocks),
            };
            // Where data goes: in memory, mostly, at the start of a page or anywhere in one.
            let buffer = |rng: &mut Rng| {
                let at = BASE + rng.below(SIZE as u64);
                match rng.below(4) {
                    0 => rng.value(),
                    1 => at,
                    _ => at & !0xfff,
                }
            };
            for _ in 0..200 {
                let (mut prp1, mut prp2) = (buffer(&mut rng), buffer(&mut rng));
                if rng.below(4) == 0 {
                    // A PRP list of pages, the last entry of each list page leading on to another such list.
                    prp2 = place(&mut rng);
                    let mut list = prp2;
                    for _ in 0..rng.below(3) {
                        if !ram.contains(list, 4096) {
                            break;
                        }
                        for i in 0..512 {
                            ram.write(list + i * 8, &buffer(&mut rng).to_le_bytes());
                        }
                        let next = place(&mut rng);
                        ram.write(list + 511 * 8, &next.to_le_bytes());
                        list = next;
                    }
                }
                let active = |queues: &[bool]| {
                    let ids: Vec<usize> = (1..MAX_QUEUES).filter(|&i| queues[i]).collect();
                    move |rng: &mut Rng| match ids.len() {
                        0 => 1 + rng.below(MAX_QUEUES as u64 - 1) as usize,
                        n => ids[rng.below(n as u64) as usize],
                    }
                };
                let some_sq = active(&n.sqs.map(|q| q.active));
                let some_cq = active(&n.shared.comp.lock().unwrap().cqs.map(|q| q.active));
                let q = match rng.below(6) {
                    0 | 1 => 0,
                    2 => 1 + rng.below(MAX_QUEUES as u64) as usize,
                    _ => some_sq(&mut rng),
                };
                let mut cmd = [0u8; 64];
                let mut put = |dw: usize, v: u32| cmd[dw * 4..dw * 4 + 4].copy_from_slice(&v.to_le_bytes());
                put(1, if rng.below(8) == 0 { rng.value() as u32 } else { 1 });
                if q == 0 {
                    let ops = [0x00, 0x01, 0x02, 0x04, 0x05, 0x06, 0x08, 0x09, 0x0a, 0x0c, 0x18, 0x7f];
                    let op = ops[rng.below(ops.len() as u64) as usize];
                    let qid = rng.below(MAX_QUEUES as u64 + 2) as u32;
                    let qsize = if rng.below(4) == 0 { rng.value() as u32 } else { rng.below(64) as u32 };
                    match op {
                        0x01 | 0x05 => {
                            prp1 = place(&mut rng);
                            put(10, qid | qsize << 16);
                            let cq = if rng.below(4) == 0 {
                                rng.below(MAX_QUEUES as u64 + 2) as usize
                            } else {
                                some_cq(&mut rng)
                            };
                            put(11, (cq as u32) << 16 | rng.below(4) as u32);
                        }
                        _ => {
                            put(10, if rng.below(2) == 0 { qid } else { rng.value() as u32 });
                            put(11, rng.value() as u32);
                        }
                    }
                    put(0, op);
                } else {
                    let ops = [0x00, 0x01, 0x02, 0x01, 0x02, 0x09, 0x55];
                    let op = ops[rng.below(ops.len() as u64) as usize];
                    put(0, op);
                    let slba = lba(&mut rng);
                    put(10, slba as u32);
                    put(11, (slba >> 32) as u32);
                    // Mostly a few blocks, sometimes up to the largest count there is.
                    let nlb = if rng.below(8) == 0 { rng.below(1 << 16) } else { rng.below(20) } as u32;
                    put(12, nlb | if rng.below(16) == 0 { FUA } else { 0 });
                    if op == 0x09 {
                        put(10, rng.below(256) as u32);
                        put(11, rng.below(8) as u32);
                    }
                }
                put(6, prp1 as u32);
                put(7, (prp1 >> 32) as u32);
                put(8, prp2 as u32);
                put(9, (prp2 >> 32) as u32);
                cmd[2] = rng.below(256) as u8;
                // Into the queue's next slot, if that is anywhere, and ring its doorbell.
                let q = q.min(MAX_QUEUES - 1);
                let sq = n.sqs[q];
                let slot = sq.base.wrapping_add(sq.tail as u64 * 64);
                if sq.active && ram.contains(slot, 64) {
                    ram.write(slot, &cmd);
                }
                let tail = if rng.below(16) == 0 { rng.value() } else { (sq.tail as u64 + 1) % sq.size.max(1) as u64 };
                n.bar_write(0, 0x1000 + q as u64 * 8, 4, tail);
                // Take completions now and then, or not.
                if rng.below(4) == 0 {
                    let cq = rng.below(MAX_QUEUES as u64);
                    n.bar_write(0, 0x1000 + cq * 8 + 4, 4, rng.below(64));
                }
                if rng.below(64) == 0 {
                    n.bar_write(0, rng.below(0x40) & !3, 4, rng.value());
                }
                n.shared.drain();
            }
        }
        std::fs::remove_file(&path).unwrap();
    }

    /// With Bus Master cleared the drive takes no command and writes no answer, and what was put in its queues waits.
    #[test]
    fn stops_when_the_guest_clears_bus_master() {
        use crate::pci::driver::{bus_master, measure_bars};
        let moment = || std::thread::sleep(std::time::Duration::from_millis(100));
        // What the controller could write to: the queues and the data.
        let memory = |ram: &GuestRam| {
            let mut all = vec![0; 2 << 20];
            ram.read(BASE, &mut all);
            all
        };
        let mut rig = Rig::new();
        bus_master(&mut rig.n, true);
        let read = |rig: &mut Rig, cid: u16| {
            rig.put(1, 0x02, cid, cid as u64 * 8, 8, 0, DATA);
            rig.ring(1);
        };
        let served = |rig: &mut Rig, cids: u16| {
            let mut answered = rig.answered(1);
            answered.sort();
            assert_eq!(answered, (0..cids).map(|cid| (cid, SC_OK)).collect::<Vec<_>>());
        };

        // While its threads are at work, too: as soon as the write has returned, nothing changes any more.
        for cid in 0..20 {
            rig.put(1, 0x02, cid, cid as u64 * 8, 8, 0, DATA);
        }
        rig.ring(1);
        bus_master(&mut rig.n, false);
        let (then, messages) = (memory(&rig.ram), rig.sent.lock().unwrap().len());
        moment();
        assert!(memory(&rig.ram) == then, "memory was written after Bus Master was cleared");
        assert_eq!(rig.sent.lock().unwrap().len(), messages, "a message was sent with Bus Master cleared");
        bus_master(&mut rig.n, true);
        served(&mut rig, 20);

        // A command put in while the bit is off waits, an admin command too, and both are carried out once it is on.
        bus_master(&mut rig.n, false);
        read(&mut rig, 20);
        let mut identify = [0u8; 64];
        identify[0] = 0x06;
        identify[24..32].copy_from_slice(&DATA.to_le_bytes());
        identify[40] = 1;
        rig.ram.write(BASE + rig.admin_tail as u64 * 64, &identify);
        rig.admin_tail += 1;
        let then = memory(&rig.ram);
        rig.n.bar_write(0, 0x1000, 4, rig.admin_tail as u64);
        moment();
        assert!(memory(&rig.ram) == then, "a command was served with Bus Master cleared");

        // It is so in a machine that is suspended then, and in the one that wakes.
        rig.n.freeze();
        let mut w = Writer::default();
        rig.n.save(&mut w).unwrap();
        let mut woken = Nvme::new(rig.ram.clone(), tempfile(), 40, |_, _| {}, "m", "s", 4 << 20).unwrap();
        for at in 0..256 {
            let byte = rig.n.cfg.read(at, 1);
            woken.cfg.write(at, 1, byte);
        }
        woken.config_written();
        let mut r = Reader::new(&w.0);
        woken.restore(&mut r).unwrap();
        r.finish().unwrap();
        rig.n = woken;
        rig.n.thaw();
        moment();
        assert!(memory(&rig.ram) == then, "a command was served with Bus Master cleared, after waking");
        bus_master(&mut rig.n, true);
        served(&mut rig, 21);

        // Another system (kexec) sets the bit before it resets the drive: the queues of the one before are left alone,
        // until the reset or a doorbell.
        bus_master(&mut rig.n, false);
        read(&mut rig, 21);
        let then = memory(&rig.ram);
        measure_bars(&mut rig.n);
        bus_master(&mut rig.n, true);
        moment();
        assert!(memory(&rig.ram) == then, "the queues of the system before were taken up again");
        rig.ring(1);
        served(&mut rig, 22);

        // Reset with the bit off, it waits for the bit all the same.
        bus_master(&mut rig.n, false);
        rig.n.bar_write(0, 0x14, 4, 0);
        rig.ram.write(BASE, &vec![0; 2 << 20]);
        rig.n.bar_write(0, 0x14, 4, 1);
        rig.ram.write(BASE, &identify);
        rig.n.bar_write(0, 0x1000, 4, 1);
        moment();
        assert!(rig.entry(0, 0).is_none(), "a command was served with Bus Master cleared, after a reset");
        bus_master(&mut rig.n, true);
        assert!(rig.entry(0, 0).is_some());
    }
}

/// What the drive shows per hardware revision (`notvm_core::hardware`): `tests/fixtures/nvme_v0_9.txt` was made by
/// running this on a checkout of the v0.9.0 tag (the `set_hardware` line left out), `nvme_v1_0.txt` and `nvme_v1_1.txt`
/// are what a machine made by 1.0 and by 1.1 is shown. `NOTVM_DUMP_HARDWARE=1 cargo test -p notvm-devices revision -- --nocapture` makes the lines.
#[cfg(test)]
mod revision_tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Two 64-bit FNV hashes and the length.
    fn digest(bytes: &[u8]) -> String {
        let (mut a, mut b) = (0xcbf2_9ce4_8422_2325u64, 0x8422_2325_cbf2_9ce4u64);
        for &byte in bytes {
            a = (a ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
            b = b.wrapping_mul(0x0000_0100_0000_01b3) ^ u64::from(byte);
        }
        format!("{} {a:016x}{b:016x}", bytes.len())
    }

    fn lines(hardware: u32) -> String {
        // A name for each call: two tests make the same revision's lines side by side.
        static CALLS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("notvm-nvme-revision-{}-{call}", std::process::id()));
        let disk = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 20));
        let (model, serial) = ("Samsung SSD 970 EVO Plus 500GB", "S4EVNM0R603821J");
        let mut n = Nvme::new(ram, disk, 40, |_, _| (), model, serial, 500_107_862_016).unwrap();
        n.set_hardware(hardware);
        let mut out = String::new();
        let config: Vec<u8> = (0..256).map(|at| n.config().read(at, 1) as u8).collect();
        out += &format!("nvme config {}\n", hex(&config));
        let registers: Vec<u8> =
            (0..0x40).step_by(4).flat_map(|at| (n.bar_read(0, at, 4) as u32).to_le_bytes()).collect();
        out += &format!("nvme registers {}\n", hex(&registers));
        out += &format!("nvme identify-controller {}\n", digest(&n.identify_ctrl()));
        out += &format!("nvme identify-namespace {}\n", digest(&n.identify_ns()));
        let ctrl = n.identify_ctrl();
        out += &format!("nvme version {} oacs {}\n", hex(&ctrl[80..84]), hex(&ctrl[256..258]));
        out += &format!("nvme nqn {}\n", String::from_utf8_lossy(&ctrl[768..1024]).trim_end_matches('\0'));
        out
    }

    fn check(hardware: u32, fixture: &str) {
        let made = lines(hardware);
        if std::env::var_os("NOTVM_DUMP_HARDWARE").is_some() {
            made.lines().for_each(|line| println!("fixture {line}"));
        }
        assert_eq!(made, fixture, "revision {hardware}");
    }

    #[test]
    fn a_drive_without_a_revision_is_what_v0_9_0_was() {
        check(notvm_core::hardware::V0_9, include_str!("../tests/fixtures/nvme_v0_9.txt"));
    }

    #[test]
    fn a_drive_of_the_current_revision_has_the_new_identity_and_capability() {
        check(notvm_core::hardware::V1_0, include_str!("../tests/fixtures/nvme_v1_0.txt"));
    }

    #[test]
    fn a_drive_of_1_1_offers_write_zeroes() {
        check(notvm_core::hardware::V1_1, include_str!("../tests/fixtures/nvme_v1_1.txt"));
    }

    #[test]
    fn the_revision_is_the_default_and_can_be_set_once_more_without_a_second_capability() {
        let (old, new) = (lines(notvm_core::hardware::V0_9), lines(notvm_core::hardware::V1_0));
        assert_ne!(old, new);
        let path = std::env::temp_dir().join(format!("notvm-nvme-revision-twice-{}", std::process::id()));
        let disk = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 20));
        let mut n =
            Nvme::new(ram, disk, 40, |_, _| (), "Samsung SSD 970 EVO Plus 500GB", "S4EVNM0R603821J", 1 << 30).unwrap();
        n.set_hardware(notvm_core::hardware::V1_0);
        let once: Vec<u8> = (0..256).map(|at| n.config().read(at, 1) as u8).collect();
        n.set_hardware(notvm_core::hardware::V1_0);
        let twice: Vec<u8> = (0..256).map(|at| n.config().read(at, 1) as u8).collect();
        assert_eq!(once, twice);
    }
}
