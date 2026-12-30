//! A USB drive made from an image file on the host: the bulk-only mass storage protocol and the SCSI commands that
//! systems use on it. An `.iso` file is a read-only CD drive; anything else is a disk. Both are standard classes that
//! firmware, Linux and Windows drive without help.
use crate::xhci::host::{HostDevice, Outcome, Speed};
use notvm_core::state::{damaged, Reader, Writer};
use std::fs::File;
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

const CBW_LEN: usize = 31;
const CSW_LEN: usize = 13;
/// Bulk endpoints, as the descriptors name them.
const EP_IN: u8 = 0x81;
const EP_OUT: u8 = 0x02;

// Sense: (key, additional sense code).
const NO_SENSE: (u8, u8) = (0, 0);
const MEDIUM_ERROR: (u8, u8) = (3, 0x11);
const INVALID_COMMAND: (u8, u8) = (5, 0x20);
const OUT_OF_RANGE: (u8, u8) = (5, 0x21);
const WRITE_PROTECTED: (u8, u8) = (7, 0x27);

/// What the data of the command being carried out comes from or goes to.
enum Data {
    Bytes(Vec<u8>),
    /// Of the image, from this byte on.
    Image(u64),
    Nowhere,
}

enum Phase {
    Command,
    /// Waiting for the host to take `left` bytes.
    In {
        data: Data,
        left: u64,
    },
    /// Waiting for the host to send `left` bytes.
    Out {
        data: Data,
        left: u64,
    },
    Status,
}

struct State {
    phase: Phase,
    tag: u32,
    /// Bytes the host expected that will not move.
    residue: u32,
    failed: bool,
    sense: (u8, u8),
}

pub struct UsbDisk {
    image: File,
    blocks: u64,
    block_size: u64,
    cdrom: bool,
    read_only: bool,
    serial: String,
    state: Mutex<State>,
    /// Signalled when the phase changes.
    changed: Condvar,
}

fn be16(b: &[u8], at: usize) -> u64 {
    u16::from_be_bytes([b[at], b[at + 1]]) as u64
}

fn be32(b: &[u8], at: usize) -> u64 {
    u32::from_be_bytes(b[at..at + 4].try_into().unwrap()) as u64
}

fn be64(b: &[u8], at: usize) -> u64 {
    u64::from_be_bytes(b[at..at + 8].try_into().unwrap())
}

impl UsbDisk {
    /// A drive holding the image at `path`. A writable image is locked, so that nothing else writes to it meanwhile.
    pub fn open(path: &Path) -> io::Result<UsbDisk> {
        UsbDisk::open_checked(path, crate::import::refuse_packed)
    }

    /// The same for the image a machine is started with, whose first disk is `main`, with its variables in
    /// `nvram` if not beside it: see
    /// [`crate::import::refuse_at_start`].
    pub fn open_at_start(
        path: &Path,
        main: Option<&Path>,
        nvram: Option<&Path>,
        keeps_nothing: bool,
    ) -> io::Result<UsbDisk> {
        UsbDisk::open_checked(path, |path| {
            if let Some(line) = crate::import::refuse_at_start(path, main, nvram, keeps_nothing)? {
                eprintln!("{line}");
            }
            Ok(())
        })
    }

    fn open_checked(path: &Path, check: impl Fn(&Path) -> io::Result<()>) -> io::Result<UsbDisk> {
        if crate::image::is_cow(path) {
            return Err(io::Error::other(format!(
                "{} is a notvm disk, not a plain image; make one with `notvm img convert`",
                path.display()
            )));
        }
        if crate::encrypted::is_encrypted(path) {
            return Err(io::Error::other(format!("{} is encrypted, which a USB drive cannot be", path.display())));
        }
        // A folder reads as a small file, and a pipe would be waited on for ever.
        if !std::fs::metadata(path)?.is_file() {
            return Err(io::Error::other(format!("{} is not a file", path.display())));
        }
        check(path)?;
        let cdrom = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("iso"));
        let writable = if cdrom { None } else { File::options().read(true).write(true).open(path).ok() };
        let read_only = writable.is_none();
        let image = match writable {
            Some(file) => {
                file.try_lock()
                    .map_err(|_| io::Error::other(format!("{} is in use by another notvm", path.display())))?;
                file
            }
            // Read by several at once, but not while something writes to it.
            None => {
                let file = File::open(path)?;
                file.try_lock_shared()
                    .map_err(|_| io::Error::other(format!("{} is in use by another notvm", path.display())))?;
                file
            }
        };
        let block_size = if cdrom { 2048 } else { 512 };
        let blocks = image.metadata()?.len() / block_size;
        if blocks == 0 {
            return Err(io::Error::other(format!("{} is empty", path.display())));
        }
        // The same image gets the same serial number every time.
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for b in path.as_os_str().as_encoded_bytes() {
            hash = (hash ^ *b as u64).wrapping_mul(0x0100_0000_01b3);
        }
        let state = State { phase: Phase::Command, tag: 0, residue: 0, failed: false, sense: NO_SENSE };
        Ok(UsbDisk {
            image,
            blocks,
            block_size,
            cdrom,
            read_only,
            serial: format!("4C53{hash:016X}"),
            state: Mutex::new(state),
            changed: Condvar::new(),
        })
    }

    /// Start on the command in a command block wrapper.
    fn command(&self, state: &mut State, cbw: &[u8]) {
        state.tag = u32::from_le_bytes(cbw[4..8].try_into().unwrap());
        let expected = u32::from_le_bytes(cbw[8..12].try_into().unwrap()) as u64;
        let input = cbw[12] & 0x80 != 0;
        let command: [u8; 16] = cbw[15..31].try_into().unwrap();
        let (data, length) = match self.execute(&command) {
            Ok(answer) => {
                if command[0] != 0x03 {
                    state.sense = NO_SENSE;
                }
                state.failed = false;
                match answer {
                    Answer::Bytes(b) => {
                        let n = b.len() as u64;
                        (Data::Bytes(b), n)
                    }
                    Answer::Sense => {
                        let mut b = vec![0; 18];
                        (b[0], b[2], b[7], b[12]) = (0x70, state.sense.0, 10, state.sense.1);
                        state.sense = NO_SENSE;
                        (Data::Bytes(b), 18)
                    }
                    Answer::Read(at, n) | Answer::Write(at, n) => (Data::Image(at), n),
                    Answer::Nothing => (Data::Nowhere, 0),
                }
            }
            Err(sense) => {
                (state.sense, state.failed) = (sense, true);
                (Data::Nowhere, 0)
            }
        };
        let moving = length.min(expected);
        state.residue = (expected - moving) as u32;
        state.phase = match () {
            _ if expected == 0 => Phase::Status,
            _ if input => Phase::In { data, left: moving },
            // What the host sends beyond what we want is taken and dropped.
            _ => Phase::Out { data, left: expected },
        };
    }

    fn execute(&self, c: &[u8; 16]) -> Result<Answer, (u8, u8)> {
        let size = self.block_size;
        let range = |first: u64, count: u64| {
            let end = first.checked_add(count).filter(|&e| e <= self.blocks).ok_or(OUT_OF_RANGE)?;
            Ok::<_, (u8, u8)>((first * size, (end - first) * size))
        };
        let write = |(at, n): (u64, u64)| if self.read_only { Err(WRITE_PROTECTED) } else { Ok(Answer::Write(at, n)) };
        let read = |(at, n)| Ok(Answer::Read(at, n));
        let short = |mut data: Vec<u8>, most: u64| {
            data.truncate(most as usize);
            Ok(Answer::Bytes(data))
        };
        match c[0] {
            // TEST UNIT READY, START STOP UNIT, PREVENT ALLOW MEDIUM REMOVAL, VERIFY: nothing to do.
            0x00 | 0x1b | 0x1e | 0x2f => Ok(Answer::Nothing),
            0x03 => Ok(Answer::Sense),
            // INQUIRY: no pages of vital product data.
            0x12 if c[1] & 1 != 0 => Err(INVALID_COMMAND),
            0x12 => {
                let mut d = vec![0; 36];
                d[..4].copy_from_slice(&[if self.cdrom { 5 } else { 0 }, 0x80, 4, 2]);
                d[4] = 31;
                d[8..16].copy_from_slice(b"SanDisk ");
                d[16..32].copy_from_slice(b"Cruzer Blade    ");
                d[32..36].copy_from_slice(b"1.00");
                short(d, be16(c, 3))
            }
            // MODE SENSE (6) and (10): only whether the drive may be written.
            0x1a => short(vec![3, 0, if self.read_only { 0x80 } else { 0 }, 0], c[4] as u64),
            0x5a => short(vec![0, 6, 0, if self.read_only { 0x80 } else { 0 }, 0, 0, 0, 0], be16(c, 7)),
            // READ FORMAT CAPACITIES.
            0x23 => {
                let mut d = vec![0, 0, 0, 8];
                d.extend_from_slice(&(self.blocks.min(u32::MAX as u64) as u32).to_be_bytes());
                d.extend_from_slice(&(2 << 24 | size as u32).to_be_bytes());
                short(d, be16(c, 7))
            }
            // READ CAPACITY (10): the last block, or all ones to have the long form asked.
            0x25 => {
                let mut d = ((self.blocks - 1).min(u32::MAX as u64) as u32).to_be_bytes().to_vec();
                d.extend_from_slice(&(size as u32).to_be_bytes());
                Ok(Answer::Bytes(d))
            }
            0x9e if c[1] & 0x1f == 0x10 => {
                let mut d = vec![0; 32];
                d[..8].copy_from_slice(&(self.blocks - 1).to_be_bytes());
                d[8..12].copy_from_slice(&(size as u32).to_be_bytes());
                short(d, be32(c, 10))
            }
            0x28 => read(range(be32(c, 2), be16(c, 7))?),
            0x2a => write(range(be32(c, 2), be16(c, 7))?),
            0xa8 => read(range(be32(c, 2), be32(c, 6))?),
            0x88 => read(range(be64(c, 2), be32(c, 10))?),
            0x8a => write(range(be64(c, 2), be32(c, 10))?),
            // SYNCHRONIZE CACHE.
            0x35 | 0x91 => {
                self.image.sync_data().map_err(|_| MEDIUM_ERROR)?;
                Ok(Answer::Nothing)
            }
            // READ TOC: one data track.
            0x43 if self.cdrom => {
                let mut d = vec![0, 18, 1, 1, 0, 0x14, 1, 0, 0, 0, 0, 0, 0, 0x14, 0xaa, 0];
                let end = self.blocks.min(u32::MAX as u64) as u32;
                // With the MSF bit, minutes, seconds and frames, 75 a second, from two seconds in.
                if c[1] & 2 != 0 {
                    d[8..12].copy_from_slice(&[0, 0, 2, 0]);
                    let at = end.saturating_add(150);
                    d.extend_from_slice(&[0, (at / 4500).min(255) as u8, (at / 75 % 60) as u8, (at % 75) as u8]);
                } else {
                    d.extend_from_slice(&end.to_be_bytes());
                }
                short(d, be16(c, 7))
            }
            // GET CONFIGURATION: the CD-ROM profile.
            0x46 if self.cdrom => short(vec![0, 0, 0, 4, 0, 0, 0, 8], be16(c, 7)),
            // GET EVENT STATUS NOTIFICATION: the disc is in, and nothing has happened.
            0x4a if self.cdrom => short(vec![0, 6, 4, 0x10, 0, 2, 0, 0], be16(c, 7)),
            _ => Err(INVALID_COMMAND),
        }
    }

    fn bulk_out(&self, data: &[u8]) -> Outcome {
        let mut state = self.state.lock().unwrap();
        let beyond = state.residue as u64;
        match &mut state.phase {
            Phase::Command | Phase::Status => {
                if data.len() != CBW_LEN || &data[..4] != b"USBC" {
                    return Outcome::Stall;
                }
                self.command(&mut state, data);
            }
            Phase::Out { data: to, left } => {
                let n = (data.len() as u64).min(*left);
                if let Data::Image(at) = to {
                    // Only as far as the command's own blocks reach, however much more the host sends.
                    let keep = n.min(left.saturating_sub(beyond));
                    let written = self.image.write_all_at(&data[..keep as usize], *at);
                    *at += keep;
                    if written.is_err() {
                        (state.sense, state.failed) = (MEDIUM_ERROR, true);
                    }
                }
                if let Phase::Out { left, .. } = &mut state.phase {
                    *left -= n;
                    if *left == 0 {
                        state.phase = Phase::Status;
                    }
                }
            }
            Phase::In { .. } => return Outcome::Stall,
        }
        self.changed.notify_all();
        Outcome::Done(data.len())
    }

    fn bulk_in(&self, buffer: &mut [u8], cancelled: &dyn Fn() -> bool) -> Outcome {
        let mut state = self.state.lock().unwrap();
        loop {
            match &mut state.phase {
                Phase::In { data, left } => {
                    let n = (buffer.len() as u64).min(*left) as usize;
                    let ok = match data {
                        Data::Bytes(b) => {
                            buffer[..n].copy_from_slice(&b[..n]);
                            b.drain(..n);
                            true
                        }
                        Data::Image(at) => {
                            let ok = self.image.read_exact_at(&mut buffer[..n], *at).is_ok();
                            *at += n as u64;
                            ok
                        }
                        Data::Nowhere => true,
                    };
                    *left -= n as u64;
                    if *left == 0 {
                        state.phase = Phase::Status;
                    }
                    if !ok {
                        (state.sense, state.failed) = (MEDIUM_ERROR, true);
                    }
                    return Outcome::Done(n);
                }
                Phase::Status => {
                    let mut csw = [0; CSW_LEN];
                    csw[..4].copy_from_slice(b"USBS");
                    csw[4..8].copy_from_slice(&state.tag.to_le_bytes());
                    csw[8..12].copy_from_slice(&state.residue.to_le_bytes());
                    csw[12] = state.failed as u8;
                    let n = buffer.len().min(CSW_LEN);
                    buffer[..n].copy_from_slice(&csw[..n]);
                    state.phase = Phase::Command;
                    return Outcome::Done(n);
                }
                // Asked before there is anything to answer: wait for the command.
                Phase::Command | Phase::Out { .. } => {
                    if cancelled() {
                        return Outcome::Failed;
                    }
                    state = self.changed.wait_timeout(state, Duration::from_millis(20)).unwrap().0;
                }
            }
        }
    }

    fn descriptor(&self, kind: u8, index: u8) -> Option<Vec<u8>> {
        match kind {
            // The device: a SanDisk Cruzer Blade, a common memory stick.
            1 => Some(vec![18, 1, 0, 2, 0, 0, 0, 64, 0x81, 0x07, 0x67, 0x55, 0, 1, 1, 2, 3, 1]),
            // A high speed device says what it would be at full speed too.
            6 => Some(vec![10, 6, 0, 2, 0, 0, 0, 64, 1, 0]),
            // One configuration with one mass storage interface (SCSI, bulk only) and its two endpoints.
            2 => Some(vec![
                9, 2, 32, 0, 1, 1, 0, 0x80, 100, //
                9, 4, 0, 0, 2, 8, 6, 0x50, 0, //
                7, 5, EP_IN, 2, 0, 2, 0, //
                7, 5, EP_OUT, 2, 0, 2, 0,
            ]),
            3 => {
                let text = match index {
                    0 => return Some(vec![4, 3, 9, 4]),
                    1 => "SanDisk",
                    2 => "Cruzer Blade",
                    3 => &self.serial,
                    _ => return None,
                };
                let mut d = vec![0, 3];
                d.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
                d[0] = d.len() as u8;
                Some(d)
            }
            _ => None,
        }
    }
}

/// What a command moves.
enum Answer {
    Bytes(Vec<u8>),
    Sense,
    /// Bytes of the image: from where, and how many.
    Read(u64, u64),
    Write(u64, u64),
    Nothing,
}

impl UsbDisk {
    /// What tells whether the image has been written to by others: its length and when it last changed.
    fn stamp(&self) -> io::Result<[u64; 3]> {
        let m = self.image.metadata()?;
        Ok([m.len(), m.mtime() as u64, m.mtime_nsec() as u64])
    }
}

impl HostDevice for UsbDisk {
    fn speed(&self) -> Speed {
        Speed::High
    }

    fn image(&self) -> Option<(u64, u64, bool)> {
        let m = self.image.metadata().ok()?;
        Some((m.dev(), m.ino(), !self.read_only))
    }

    // The command in hand. An image changed while the machine was suspended makes the drive come back as a new one.
    fn save(&self) -> Option<Vec<u8>> {
        let state = self.state.lock().unwrap();
        if !self.read_only {
            if let Err(e) = self.image.sync_data() {
                eprintln!("notvm: cannot write the USB drive's image out: {e}");
                return None;
            }
        }
        let mut w = Writer::default();
        w.bytes(b"disk");
        self.stamp().ok()?.iter().for_each(|&v| w.u64(v));
        w.u32(state.tag);
        w.u32(state.residue);
        w.bool(state.failed);
        w.u8(state.sense.0);
        w.u8(state.sense.1);
        let data = match &state.phase {
            Phase::Command => {
                w.u8(0);
                None
            }
            Phase::Status => {
                w.u8(1);
                None
            }
            Phase::In { data, left } => {
                w.u8(2);
                Some((data, *left))
            }
            Phase::Out { data, left } => {
                w.u8(3);
                Some((data, *left))
            }
        };
        if let Some((data, left)) = data {
            w.u64(left);
            match data {
                Data::Bytes(b) => {
                    w.u8(0);
                    w.bytes(b);
                }
                Data::Image(at) => {
                    w.u8(1);
                    w.u64(*at);
                }
                Data::Nowhere => w.u8(2),
            }
        }
        Some(w.0)
    }

    fn restore(&self, state: &[u8]) -> Result<(), String> {
        let mut r = Reader::new(state);
        let same =
            r.bytes()? == b"disk" && [r.u64()?, r.u64()?, r.u64()?] == self.stamp().map_err(|e| e.to_string())?;
        if !same {
            return Err("this is not the image that was suspended".into());
        }
        let (tag, residue, failed, sense) = (r.u32()?, r.u32()?, r.bool()?, (r.u8()?, r.u8()?));
        let data = |r: &mut Reader| {
            let left = r.u64()?;
            let data = match r.u8()? {
                0 => Data::Bytes(r.bytes()?.to_vec()),
                1 => Data::Image(r.u64()?),
                2 => Data::Nowhere,
                _ => return Err(damaged()),
            };
            Ok((data, left))
        };
        let phase = match r.u8()? {
            0 => Phase::Command,
            1 => Phase::Status,
            2 => data(&mut r).map(|(data, left)| Phase::In { data, left })?,
            3 => data(&mut r).map(|(data, left)| Phase::Out { data, left })?,
            _ => return Err(damaged()),
        };
        r.finish()?;
        // Bytes of ours that the host is still to be given are all there. What it sends instead is never read from
        // them, and may be longer.
        if matches!(&phase, Phase::In { data: Data::Bytes(b), left } if (b.len() as u64) < *left) {
            return Err(damaged());
        }
        // What is still to be read or written of the image lies inside it. Of what the host sends, the residue is
        // beyond the command's blocks.
        let span = match &phase {
            Phase::In { data: Data::Image(at), left } => Some((*at, *left)),
            Phase::Out { data: Data::Image(at), left } => Some((*at, left.saturating_sub(residue as u64))),
            _ => None,
        };
        let size = self.blocks * self.block_size;
        if span.is_some_and(|(at, length)| at.checked_add(length).is_none_or(|end| end > size)) {
            return Err(damaged());
        }
        *self.state.lock().unwrap() = State { phase, tag, residue, failed, sense };
        Ok(())
    }

    fn control(&self, setup: [u8; 8], data: &mut [u8]) -> Outcome {
        let reply = |bytes: &[u8], data: &mut [u8]| {
            let n = bytes.len().min(data.len());
            data[..n].copy_from_slice(&bytes[..n]);
            Outcome::Done(n)
        };
        match (setup[0], setup[1]) {
            // GET_DESCRIPTOR.
            (0x80, 6) => match self.descriptor(setup[3], setup[2]) {
                Some(d) => reply(&d, data),
                None => Outcome::Stall,
            },
            // GET_STATUS, of the device or an endpoint.
            (0x80..=0x82, 0) => reply(&[0, 0], data),
            // GET_CONFIGURATION.
            (0x80, 8) => reply(&[1], data),
            // GET_MAX_LUN: there is one logical unit, number 0.
            (0xa1, 0xfe) => reply(&[0], data),
            // Bulk-only reset.
            (0x21, 0xff) => {
                self.state.lock().unwrap().phase = Phase::Command;
                self.changed.notify_all();
                Outcome::Done(0)
            }
            // SET_ADDRESS, SET_CONFIGURATION, SET_INTERFACE, CLEAR_FEATURE.
            (0x00, 5) | (0x00, 9) | (0x01, 11) | (0x00..=0x02, 1) => Outcome::Done(0),
            _ => Outcome::Stall,
        }
    }

    fn transfer(&self, endpoint: u8, _interrupt: bool, data: &mut [u8], cancelled: &dyn Fn() -> bool) -> Outcome {
        match endpoint {
            EP_IN => self.bulk_in(data, cancelled),
            EP_OUT => self.bulk_out(data),
            _ => Outcome::Stall,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_is_pinned() {
        let path = std::env::temp_dir().join(format!("notvm-usb-disk-pinned-{}", std::process::id()));
        std::fs::write(&path, [0; 4096]).unwrap();
        let disk = UsbDisk::open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let mut all = Vec::new();
        for phase in [
            Phase::Command,
            Phase::Status,
            Phase::In { data: Data::Bytes(vec![1, 2]), left: 2 },
            Phase::In { data: Data::Image(3), left: 4 },
            Phase::Out { data: Data::Nowhere, left: 5 },
        ] {
            *disk.state.lock().unwrap() = State { phase, tag: 6, residue: 7, failed: true, sense: (8, 9) };
            let mut bytes = disk.save().unwrap();
            // The image's length, and when it was written to, which is now.
            assert_eq!(bytes[12..20], 4096u64.to_le_bytes());
            bytes[20..36].fill(0);
            all.extend(bytes);
        }
        crate::pci::saved::pinned("a USB drive", &all, (285, 0x1f85_1f70_6771_31d7));
    }

    #[test]
    fn a_saved_state_that_reaches_past_the_image_is_refused() {
        let path = std::env::temp_dir().join(format!("notvm-usb-disk-past-{}", std::process::id()));
        std::fs::write(&path, [0; 4096]).unwrap();
        let disk = UsbDisk::open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        // Only the state is restored: nothing is read or written.
        let restored = |phase, residue| {
            *disk.state.lock().unwrap() = State { phase, tag: 0, residue, failed: false, sense: NO_SENSE };
            let bytes = disk.save().unwrap();
            disk.restore(&bytes)
        };
        assert!(restored(Phase::In { data: Data::Image(3584), left: 512 }, 0).is_ok());
        assert!(restored(Phase::Out { data: Data::Image(3584), left: 1024 }, 512).is_ok());
        assert!(restored(Phase::Out { data: Data::Image(3584), left: 1024 }, 0).is_err());
        assert!(restored(Phase::In { data: Data::Image(4096), left: 1 }, 0).is_err());
        assert!(restored(Phase::Out { data: Data::Image(u64::MAX), left: 512 }, 0).is_err());
    }

    #[test]
    fn resumes_in_a_command_that_sends_where_it_is_answered() {
        let path = std::env::temp_dir().join(format!("notvm-usb-disk-resume-{}", std::process::id()));
        std::fs::write(&path, [0; 4096]).unwrap();
        let before = UsbDisk::open(&path).unwrap();
        // INQUIRY answers 36 bytes; the host says it will send 100, and has sent 40 of them.
        let mut cbw = b"USBC".to_vec();
        cbw.extend_from_slice(&7u32.to_le_bytes());
        cbw.extend_from_slice(&100u32.to_le_bytes());
        cbw.extend_from_slice(&[0, 0, 6, 0x12, 0, 0, 0, 36, 0]);
        cbw.resize(CBW_LEN, 0);
        let never = || false;
        assert_eq!(before.transfer(EP_OUT, false, &mut cbw, &never), Outcome::Done(CBW_LEN));
        assert_eq!(before.transfer(EP_OUT, false, &mut [0; 40], &never), Outcome::Done(40));
        let saved = before.save().unwrap();
        drop(before);
        let after = UsbDisk::open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        after.restore(&saved).unwrap();
        assert_eq!(after.transfer(EP_OUT, false, &mut [0; 60], &never), Outcome::Done(60));
        let mut status = [0; CSW_LEN];
        assert_eq!(after.transfer(EP_IN, false, &mut status, &never), Outcome::Done(CSW_LEN));
        assert_eq!(&status[..8], b"USBS\x07\0\0\0");
    }

    /// Send a command and run its phases: what came in, and the status byte.
    fn run(disk: &UsbDisk, command: &[u8], expected: u32, out: Option<&[u8]>) -> (Vec<u8>, u8) {
        let mut cbw = b"USBC".to_vec();
        cbw.extend_from_slice(&7u32.to_le_bytes());
        cbw.extend_from_slice(&expected.to_le_bytes());
        cbw.extend_from_slice(&[if out.is_none() { 0x80 } else { 0 }, 0, command.len() as u8]);
        cbw.extend_from_slice(command);
        cbw.resize(CBW_LEN, 0);
        let never = || false;
        assert_eq!(disk.transfer(EP_OUT, false, &mut cbw, &never), Outcome::Done(CBW_LEN));
        let mut data = vec![0; expected as usize];
        if let Some(out) = out {
            data = out.to_vec();
            assert_eq!(disk.transfer(EP_OUT, false, &mut data, &never), Outcome::Done(out.len()));
            data.clear();
        } else if expected > 0 {
            let Outcome::Done(n) = disk.transfer(EP_IN, false, &mut data, &never) else { panic!("no data") };
            data.truncate(n);
        }
        let mut csw = [0; CSW_LEN];
        assert_eq!(disk.transfer(EP_IN, false, &mut csw, &never), Outcome::Done(CSW_LEN));
        assert_eq!(&csw[..8], b"USBS\x07\0\0\0");
        (data, csw[12])
    }

    #[test]
    fn a_qcow2_or_vmdk_file_is_not_given_as_a_drive_to_write_to() {
        for (name, magic) in [("q.img", &b"QFI\xfb"[..]), ("v.vmdk", b"KDMV")] {
            let path = image(name, 4096);
            let mut bytes = std::fs::read(&path).unwrap();
            bytes[..4].copy_from_slice(magic);
            std::fs::write(&path, &bytes).unwrap();
            let said = UsbDisk::open(&path).err().expect(name).to_string();
            assert!(said.contains("notvm img import"), "{said}");
            std::fs::remove_file(path).unwrap();
        }
    }

    fn image(name: &str, bytes: usize) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("notvm-usb-{}-{name}", std::process::id()));
        std::fs::write(&path, vec![0xabu8; bytes]).unwrap();
        path
    }

    #[test]
    fn a_disk_is_read_and_written_in_blocks() {
        let path = image("disk.img", 8 * 512);
        let disk = UsbDisk::open(&path).unwrap();
        let (capacity, status) = run(&disk, &[0x25], 8, None);
        assert_eq!((capacity, status), (vec![0, 0, 0, 7, 0, 0, 2, 0], 0));
        let block = [0x5a; 512];
        assert_eq!(run(&disk, &[0x2a, 0, 0, 0, 0, 2, 0, 0, 1], 512, Some(&block)).1, 0);
        let (data, status) = run(&disk, &[0x28, 0, 0, 0, 0, 1, 0, 0, 2], 1024, None);
        assert_eq!(status, 0);
        assert_eq!((data[0], data[512], data[1023]), (0xab, 0x5a, 0x5a));
        // Past the end: it fails, and says why when asked.
        assert_eq!(run(&disk, &[0x28, 0, 0, 0, 0, 8, 0, 0, 1], 512, None), (Vec::new(), 1));
        let (sense, _) = run(&disk, &[0x03, 0, 0, 0, 18], 18, None);
        assert_eq!((sense[2], sense[12]), OUT_OF_RANGE);
        drop(disk);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn nothing_is_written_beyond_the_blocks_a_command_names() {
        let path = image("over.img", 4 * 512);
        let disk = UsbDisk::open(&path).unwrap();
        // One block is named, and three are sent, the last of them past the end of the drive.
        run(&disk, &[0x2a, 0, 0, 0, 0, 2, 0, 0, 1], 1536, Some(&[0x5a; 1536]));
        drop(disk);
        let written = std::fs::read(&path).unwrap();
        assert_eq!(written.len(), 4 * 512);
        assert_eq!((written[2 * 512], written[3 * 512]), (0x5a, 0xab));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_notvm_image_is_not_handed_over_as_it_lies() {
        // Its bytes are tables and pieces, not a disk: a guest writing to them would ruin it.
        let path = image("cow.ndisk", 4096);
        assert!(UsbDisk::open(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn an_iso_is_a_read_only_cd() {
        let path = image("disc.iso", 4 * 2048);
        let disk = UsbDisk::open(&path).unwrap();
        assert_eq!(run(&disk, &[0x12, 0, 0, 0, 36], 36, None).0[..2], [5, 0x80]);
        assert_eq!(run(&disk, &[0x25], 8, None).0, [0, 0, 0, 3, 0, 0, 8, 0]);
        assert_eq!(run(&disk, &[0x2a, 0, 0, 0, 0, 0, 0, 0, 1], 2048, Some(&[0; 2048])).1, 1);
        assert_eq!(std::fs::read(&path).unwrap()[0], 0xab);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn survives_anything_the_guest_sends() {
        use crate::fuzz::Rng;
        for (name, bytes) in [("fuzz.img", 64 * 512), ("fuzz.iso", 8 * 2048)] {
            let path = image(name, bytes);
            let disk = UsbDisk::open(&path).unwrap();
            for seed in 0..20_000 {
                let mut rng = Rng::new(seed);
                match rng.below(4) {
                    0 => {
                        let mut setup = [0; 8];
                        setup.copy_from_slice(&rng.bytes(8));
                        disk.control(setup, &mut vec![0; rng.below(512) as usize]);
                    }
                    1 => {
                        disk.transfer(EP_IN, false, &mut vec![0; rng.below(4096) as usize], &|| true);
                    }
                    2 => {
                        let n = rng.below(1024) as usize;
                        disk.transfer(EP_OUT, false, &mut rng.bytes(n), &|| true);
                    }
                    _ => {
                        let mut cbw = b"USBC".to_vec();
                        cbw.extend(rng.bytes(CBW_LEN - 4));
                        // Mostly commands that exist.
                        cbw[15] = [0, 3, 0x12, 0x1a, 0x23, 0x25, 0x28, 0x2a, 0x43, 0x5a, 0x88, 0x8a, 0x9e, 0xa8]
                            [rng.below(14) as usize];
                        disk.transfer(EP_OUT, false, &mut cbw, &|| true);
                    }
                }
            }
            drop(disk);
            assert_eq!(std::fs::metadata(&path).unwrap().len(), bytes as u64);
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn a_read_half_done_goes_on_after_a_suspend() {
        let path = std::env::temp_dir().join(format!("notvm-usb-suspend-{}.img", std::process::id()));
        let image: Vec<u8> = (0..4096u32).map(|i| (i / 7) as u8).collect();
        std::fs::write(&path, &image).unwrap();
        let before = UsbDisk::open(&path).unwrap();
        // READ (10) of two blocks, of which the first is taken before the suspend.
        let mut cbw = [0; CBW_LEN];
        cbw[..4].copy_from_slice(b"USBC");
        cbw[8..12].copy_from_slice(&1024u32.to_le_bytes());
        cbw[12] = 0x80;
        cbw[15] = 0x28;
        cbw[23] = 2;
        assert_eq!(before.bulk_out(&cbw), Outcome::Done(CBW_LEN));
        let mut block = vec![0; 512];
        assert_eq!(before.bulk_in(&mut block, &|| false), Outcome::Done(512));
        let state = before.save().unwrap();
        drop(before);
        let after = UsbDisk::open(&path).unwrap();
        after.restore(&state).unwrap();
        assert_eq!(after.bulk_in(&mut block, &|| false), Outcome::Done(512));
        assert_eq!(block, image[512..1024]);
        // Another image in its place is another drive.
        std::fs::write(&path, &image[..2048]).unwrap();
        assert!(after.restore(&state).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn only_a_file_that_nothing_else_writes_to_becomes_a_drive() {
        use std::os::unix::fs::PermissionsExt;
        let path = image("locked", 4096);
        let first = UsbDisk::open(&path).unwrap();
        assert!(first.image().unwrap().2);
        assert!(UsbDisk::open(&path).err().unwrap().to_string().contains("in use"));
        // Nor read, while it is being written.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).unwrap();
        assert!(UsbDisk::open(&path).err().unwrap().to_string().contains("in use"));
        drop(first);
        assert!(!UsbDisk::open(&path).unwrap().image().unwrap().2);
        std::fs::remove_file(path).unwrap();
        assert!(UsbDisk::open(&std::env::temp_dir()).err().unwrap().to_string().contains("not a file"));
    }
}
