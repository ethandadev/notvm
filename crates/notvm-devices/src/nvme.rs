//! NVMe 1.4 controller backed by a disk image (see `image`).
//!
//! Single namespace, 512-byte LBAs, PRP transfers, admin + I/O queues, legacy INTx interrupts.
use crate::image::Image;
use crate::irqline::Line;
use crate::msix::Msix;
use crate::pci::{PciConfig, PciFunction};
use notvm_core::mem::GuestRam;
use notvm_core::state::{damaged, Reader, Writer};
use notvm_hv::Gic;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const PAGE: u64 = 4096;
const LBA: u64 = 512;
const MAX_QUEUES: usize = 16; // including the admin queue (id 0)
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

pub struct Nvme {
    cfg: PciConfig,
    ram: Arc<GuestRam>,
    disk: Image,
    blocks: u64,
    serial: String,
    model: String,
    // registers
    cc: u32,
    csts: u32,
    aqa: u32,
    asq: u64,
    acq: u64,
    intms: u32,
    sqs: [Sq; MAX_QUEUES],
    cqs: [Cq; MAX_QUEUES],
    line: Line,
    msix: Msix,
    /// Completion queues (a bit each) that have new entries to announce.
    posted: u16,
}

impl Nvme {
    /// Dataset management: only deallocation does anything, the other hints may be ignored.
    fn manage_dataset(&mut self, cmd: &[u8; 64]) -> (u16, u16, u32) {
        if Self::dw(cmd, 1) != 1 {
            return (0, SC_INVALID_FIELD, 0);
        }
        let ranges = (Self::dw(cmd, 10) & 0xff) as usize + 1;
        if Self::dw(cmd, 11) & 1 << 2 == 0 {
            return (0, SC_OK, 0);
        }
        let Some(list) = self.copy_from_guest(Self::qw(cmd, 6), Self::qw(cmd, 8), ranges * 16) else {
            return (0, 0x04, 0);
        };
        for range in list.as_chunks::<16>().0 {
            let nlb = u32::from_le_bytes(range[4..8].try_into().unwrap()) as u64;
            let slba = u64::from_le_bytes(range[8..16].try_into().unwrap());
            if slba.checked_add(nlb).is_none_or(|end| end > self.blocks) {
                return (0, SC_LBA_RANGE, 0);
            }
            // A host file system that cannot free space is no reason to fail the guest.
            self.disk.discard(slba * LBA, nlb * LBA);
        }
        (0, SC_OK, 0)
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
        Ok(Nvme {
            cfg,
            ram,
            disk,
            blocks,
            serial: serial.into(),
            model: model.into(),
            cc: 0,
            csts: 0,
            aqa: 0,
            asq: 0,
            acq: 0,
            intms: 0,
            sqs: [Sq::default(); MAX_QUEUES],
            cqs: [Cq::default(); MAX_QUEUES],
            line: Line::new(move |level| Gic::set_spi(intid, level)),
            msix: Msix::new(MAX_QUEUES, send_message),
            posted: 0,
        })
    }

    fn reset(&mut self) {
        self.sqs = [Sq::default(); MAX_QUEUES];
        self.cqs = [Cq::default(); MAX_QUEUES];
        self.csts = 0;
        self.posted = 0;
        self.msix.clear();
        self.update_irq();
    }

    fn enable(&mut self) {
        let asqs = (self.aqa & 0xfff) + 1;
        let acqs = ((self.aqa >> 16) & 0xfff) + 1;
        self.sqs[0] = Sq { base: self.asq, size: asqs, head: 0, tail: 0, cqid: 0, active: true };
        self.cqs[0] =
            Cq { base: self.acq, size: acqs, head: 0, tail: 0, phase: true, ien: true, vector: 0, active: true };
        self.csts = 1;
    }

    /// Tell the driver about completions: by message if it has turned MSI-X on, else by holding the line.
    fn update_irq(&mut self) {
        let msix = self.cfg.msix_state();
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

    // ---- PRP helpers ----

    /// Resolve a PRP pair into (address, length) segments covering `len` bytes.
    fn prp_segments(&self, prp1: u64, prp2: u64, len: u64) -> Option<Vec<(u64, u64)>> {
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
            if !self.ram.contains(list.wrapping_add(idx * 8), 8) {
                return None;
            }
            let mut entry = self.ram.read_u64(list.wrapping_add(idx * 8));
            // Last entry of a list page chains to the next list when more data remains.
            if idx == PAGE / 8 - 1 && remaining > PAGE {
                list = entry;
                idx = 0;
                if !self.ram.contains(list, 8) {
                    return None;
                }
                entry = self.ram.read_u64(list);
            }
            let n = remaining.min(PAGE);
            segs.push((entry, n));
            remaining -= n;
            idx += 1;
        }
        Some(segs)
    }

    fn copy_to_guest(&self, prp1: u64, prp2: u64, data: &[u8]) -> bool {
        let Some(segs) = self.prp_segments(prp1, prp2, data.len() as u64) else { return false };
        let mut off = 0usize;
        for (addr, n) in segs {
            if !self.ram.contains(addr, n as usize) {
                return false;
            }
            self.ram.write(addr, &data[off..off + n as usize]);
            off += n as usize;
        }
        true
    }

    fn copy_from_guest(&self, prp1: u64, prp2: u64, len: usize) -> Option<Vec<u8>> {
        let segs = self.prp_segments(prp1, prp2, len as u64)?;
        let mut out = vec![0u8; len];
        let mut off = 0usize;
        for (addr, n) in segs {
            if !self.ram.contains(addr, n as usize) {
                return None;
            }
            self.ram.read(addr, &mut out[off..off + n as usize]);
            off += n as usize;
        }
        Some(out)
    }

    // ---- completion ----

    fn complete(&mut self, sqid: usize, cid: u16, dw0: u32, sct: u16, sc: u16) {
        let cqid = self.sqs[sqid].cqid as usize;
        let sq_head = self.sqs[sqid].head;
        let cq = &mut self.cqs[cqid];
        if !cq.active {
            return;
        }
        let dw2 = (sq_head & 0xffff) | ((sqid as u32) << 16);
        let dw3 = cid as u32 | ((cq.phase as u32) << 16) | ((sc as u32) << 17) | ((sct as u32) << 25);
        let mut entry = [0u8; 16];
        entry[0..4].copy_from_slice(&dw0.to_le_bytes());
        entry[8..12].copy_from_slice(&dw2.to_le_bytes());
        entry[12..16].copy_from_slice(&dw3.to_le_bytes());
        let addr = cq.base.wrapping_add(cq.tail as u64 * 16);
        if self.ram.contains(addr, 16) {
            self.ram.write(addr, &entry[..12]);
            // The word with the phase bit last: the guest takes the entry for new by it.
            self.ram.publish(addr + 12, &entry[12..]);
        }
        self.posted |= 1 << cqid;
        cq.tail += 1;
        if cq.tail == cq.size {
            cq.tail = 0;
            cq.phase = !cq.phase;
        }
    }

    // ---- command processing ----

    fn process_sq(&mut self, sqid: usize) {
        while self.sqs[sqid].active && self.sqs[sqid].head != self.sqs[sqid].tail {
            let sq = self.sqs[sqid];
            let mut cmd = [0u8; 64];
            let at = sq.base.wrapping_add(sq.head as u64 * 64);
            // A queue outside memory yields nothing.
            if !self.ram.contains(at, 64) {
                break;
            }
            self.ram.read(at, &mut cmd);
            self.sqs[sqid].head = (sq.head + 1) % sq.size;
            // An asynchronous event request completes when something happens to the drive, which here is never.
            // Answering it anyway makes the driver ask again, endlessly.
            if sqid == 0 && cmd[0] == 0x0c {
                continue;
            }
            let (sct, sc, dw0) = if sqid == 0 { self.admin(&cmd) } else { self.io(&cmd) };
            let cid = u16::from_le_bytes([cmd[2], cmd[3]]);
            self.complete(sqid, cid, dw0, sct, sc);
        }
        self.update_irq();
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
                if cqid == 0 || cqid >= MAX_QUEUES || !self.cqs[cqid].active {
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
                if q == 0 || q >= MAX_QUEUES || !self.cqs[q].active {
                    return (SC_INVALID_QID.0, SC_INVALID_QID.1, 0);
                }
                self.cqs[q] = Cq::default();
                (0, SC_OK, 0)
            }
            0x05 => {
                // create I/O CQ
                let (q, qsize) = ((cdw10 & 0xffff) as usize, (cdw10 >> 16) + 1);
                if q == 0 || q >= MAX_QUEUES || self.cqs[q].active {
                    return (SC_INVALID_QID.0, SC_INVALID_QID.1, 0);
                }
                if !(2..=1024).contains(&qsize) {
                    return (SC_INVALID_QSIZE.0, SC_INVALID_QSIZE.1, 0);
                }
                let (ien, vector) = (cdw11 & 2 != 0, (cdw11 >> 16) as u16);
                if vector as usize >= MAX_QUEUES {
                    return (1, 0x08, 0); // invalid interrupt vector
                }
                self.cqs[q] = Cq { base: prp1, size: qsize, head: 0, tail: 0, phase: true, ien, vector, active: true };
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

    fn io(&mut self, cmd: &[u8; 64]) -> (u16, u16, u32) {
        match cmd[0] {
            0x00 => (0, if self.disk.flush().is_ok() { SC_OK } else { SC_INTERNAL }, 0), // flush
            op @ (0x01 | 0x02) => {
                let slba = Self::qw(cmd, 10);
                let nlb = (Self::dw(cmd, 12) & 0xffff) as u64 + 1;
                if Self::dw(cmd, 1) != 1 || slba.checked_add(nlb).is_none_or(|end| end > self.blocks) {
                    return (0, SC_LBA_RANGE, 0);
                }
                let len = (nlb * LBA) as usize;
                // The most the controller said it would take in one command, which is all that is made room for.
                if len > MAX_TRANSFER {
                    return (0, SC_INVALID_FIELD, 0);
                }
                let (prp1, prp2) = (Self::qw(cmd, 6), Self::qw(cmd, 8));
                if op == 0x02 {
                    let mut buf = vec![0u8; len];
                    if self.disk.read(&mut buf, slba * LBA).is_err() || !self.copy_to_guest(prp1, prp2, &buf) {
                        return (0, 0x04, 0); // data transfer error
                    }
                } else {
                    let Some(buf) = self.copy_from_guest(prp1, prp2, len) else { return (0, 0x04, 0) };
                    if self.disk.write(&buf, slba * LBA).is_err() {
                        return (0, 0x04, 0);
                    }
                    // Force Unit Access: this write itself is to be on the drive, as a journal's commit record is.
                    if Self::dw(cmd, 12) & FUA != 0 && self.disk.flush().is_err() {
                        return (0, SC_INTERNAL, 0);
                    }
                }
                (0, SC_OK, 0)
            }
            0x09 => self.manage_dataset(cmd),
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
        d[80..84].copy_from_slice(&0x0001_0400u32.to_le_bytes()); // NVMe 1.4
        d[259] = 3; // AERL
        d[262] = 63; // ELPE
        d[263] = 0; // NPSS
        d[512] = 0x66; // SQES 64 bytes
        d[513] = 0x44; // CQES 16 bytes
        d[516..520].copy_from_slice(&1u32.to_le_bytes()); // NN
        d[520] = 1 << 2; // ONCS: dataset management
        d[525] = 1; // VWC: there is a volatile write cache, so the guest flushes
        let nqn = format!("nqn.2014-08.org.nvmexpress:uuid:{}", self.serial);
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
        d[130] = 9; // LBAF0.LBADS = 2^9 = 512
        d
    }
}

impl PciFunction for Nvme {
    fn power_down(&mut self) {
        if let Err(e) = self.disk.flush() {
            eprintln!("nvme: cannot write the disk out: {e}");
        }
    }

    fn config(&mut self) -> &mut PciConfig {
        &mut self.cfg
    }

    fn bar_read(&mut self, _bar: usize, off: u64, size: usize) -> u64 {
        if (MSIX_TABLE..MSIX_TABLE + self.msix.table_size()).contains(&off) {
            return self.msix.read(off - MSIX_TABLE, size);
        }
        if off == MSIX_PENDING {
            return self.msix.pending();
        }
        let cap: u64 = 1023 // MQES
            | 1 << 16 // CQR
            | 20 << 24 // TO: 10 s
            | 1 << 37; // CSS: NVM command set
        let (reg, base): (u64, u64) = match off {
            0x00..=0x07 => (cap, 0x00),
            0x08..=0x0b => (0x0001_0400, 0x08),
            0x0c..=0x13 => (self.intms as u64, off & !3),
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

    // Commands are carried out as their doorbells are written, so none is ever half done.
    fn save(&mut self, w: &mut Writer) -> Result<(), String> {
        self.disk.flush().map_err(|e| format!("cannot write the disk out: {e}"))?;
        w.u64(self.blocks);
        for v in [self.cc, self.csts, self.aqa, self.intms] {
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
        for cq in &self.cqs {
            w.u64(cq.base);
            [cq.size, cq.head, cq.tail].iter().for_each(|&v| w.u32(v));
            w.bool(cq.phase);
            w.bool(cq.ien);
            w.u16(cq.vector);
            w.bool(cq.active);
        }
        w.u16(self.posted);
        w.bool(self.line.level());
        self.msix.save(w);
        Ok(())
    }

    fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        if r.u64()? != self.blocks {
            return Err("the machine was suspended with another disk".into());
        }
        for v in [&mut self.cc, &mut self.csts, &mut self.aqa, &mut self.intms] {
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
        for cq in &mut self.cqs {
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
            || self.cqs.iter().any(|q| !sound(q.active, q.size, q.head, q.tail))
        {
            return Err(damaged());
        }
        self.posted = r.u16()?;
        self.line.restore(r.bool()?);
        self.msix.restore(r)
    }

    fn config_written(&mut self) {
        self.msix.flush(self.cfg.msix_state());
        self.update_irq();
    }

    fn bar_write(&mut self, _bar: usize, off: u64, size: usize, val: u64) {
        if (MSIX_TABLE..MSIX_TABLE + self.msix.table_size()).contains(&off) {
            return self.msix.write(off - MSIX_TABLE, size, val, self.cfg.msix_state());
        }
        match off {
            0x0c => {
                self.intms |= val as u32;
                self.update_irq(); // a masked interrupt must drop the line, or its handler is re-entered forever
            }
            0x10 => {
                self.intms &= !(val as u32);
                self.line.unmasked();
                self.update_irq();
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
                    if let Err(e) = self.disk.flush() {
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
                    if self.cqs[q].active && v < self.cqs[q].size {
                        self.cqs[q].head = v;
                        self.update_irq();
                    }
                } else if self.sqs[q].active && v < self.sqs[q].size {
                    self.sqs[q].tail = v;
                    self.process_sq(q);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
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
    use std::fs::File;
    use std::os::unix::fs::FileExt;

    fn sync(n: &Nvme) {
        let Image::Raw(file) = &n.disk else { unreachable!() };
        file.sync_all().unwrap();
    }

    #[test]
    fn deallocated_blocks_are_given_back_to_the_host() {
        use std::os::unix::fs::MetadataExt;
        let path = std::env::temp_dir().join(format!("notvm-nvme-trim-{}", std::process::id()));
        let disk = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        disk.write_all_at(&vec![0xab; 1 << 20], 0).unwrap();
        disk.sync_all().unwrap();
        let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 20));
        let mut n = Nvme::new(ram.clone(), disk, 40, |_, _| (), "model", "serial", 1 << 20).unwrap();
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
        n.disk.read(&mut back, 0).unwrap();
        assert!(back[..256 << 10].iter().all(|&b| b == 0xab));
        assert!(back[256 << 10..768 << 10].iter().all(|&b| b == 0));
        assert!(back[768 << 10..].iter().all(|&b| b == 0xab));
        std::fs::remove_file(&path).unwrap();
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
        assert!(saved(&|n| n.cqs[1] = cq(4, 4, 0)).is_err());
        assert!(saved(&|n| n.cqs[1] = cq(0, 0, 1)).is_err());
        // A queue not in use may hold anything: it is made again before it is.
        assert!(saved(&|n| n.sqs[2] = Sq { size: 0, head: 9, tail: 9, ..Sq::default() }).is_ok());
    }

    #[test]
    fn says_it_caches_writes_and_flushes_them() {
        let path = std::env::temp_dir().join(format!("notvm-nvme-flush-{}", std::process::id()));
        let disk = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 20));
        let mut n = Nvme::new(ram, disk, 40, |_, _| (), "model", "serial", 1 << 20).unwrap();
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
        n.disk.write(&[7; 512], 0).unwrap();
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
        assert_eq!(n.cqs[0].tail, 0);
        assert!(!n.line.level());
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
        assert!(n.line.level());
        n.bar_write(0, 0x0c, 4, 1); // an interrupt handler masks before it deals with the queue
        assert!(!n.line.level());
        n.bar_write(0, 0x10, 4, 1);
        assert!(n.line.level());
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
        assert!(!n.line.level());
        n.bar_write(0, 0x1004, 4, 1); // the driver takes the completion: nothing more to say
        assert_eq!(sent.lock().unwrap().len(), 1);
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
                let some_cq = active(&n.cqs.map(|q| q.active));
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
            }
        }
        std::fs::remove_file(&path).unwrap();
    }
}
