//! CFI NOR flash (Intel P30 command set, two x16 chips side by side), which holds the UEFI variables.
//!
//! Like the real part it has two faces. In read-array mode it is plain memory and the guest reads it with any
//! instruction it likes; a command write puts it into a mode where every access has to be seen. So the owner
//! maps it into the guest for the first and unmaps it for the second ([`Flash::new`]'s `map` callback). Writes
//! always trap. Programming can only clear bits; erasing a block sets them again.
//!
//! Beside an encrypted disk the file is sealed (see [`crate::sealed`]): the whole flash, twice, written in turn
//! when the guest goes back to reading the array after changing it. Sealing it after each command would write a
//! megabyte for every 128 bytes of a block being rewritten.
use crate::sealed::{self, Sealer};
use notvm_core::bus::Device;
use notvm_core::mem::GuestRam;
use notvm_core::state::{damaged, Reader, Writer};
use std::fs::File;
use std::os::unix::fs::FileExt;

extern "C" {
    fn sys_dcache_flush(start: *mut libc::c_void, len: usize);
}

pub const BLOCK_SIZE: u64 = 0x1_0000;
/// The most words one buffered write holds: its count is the low half of a command, and one more.
const MOST_BUFFERED: usize = 1 << 16;

const STATUS_READY: u32 = 0x0080_0080;
const STATUS_PROGRAM_ERROR: u32 = 0x0010_0010;
const STATUS_ERASE_ERROR: u32 = 0x0020_0020;
/// Manufacturer code answered by "read device id" (Intel/Micron).
const MANUFACTURER: u32 = 0x0089_0089;

#[derive(Debug, PartialEq)]
enum Mode {
    Array,
    Status,
    Id,
    LockSetup,
    EraseSetup,
    WordSetup,
    /// Buffered program: waiting for the word count.
    BufferCount,
    BufferData(usize),
    BufferConfirm,
}

pub struct Flash {
    mem: GuestRam,
    base: u64,
    file: Option<File>,
    mode: Mode,
    status: u32,
    buffer: Vec<(u64, u32)>,
    /// What the file is sealed with, and how often it has been written.
    sealed: Option<(&'static Sealer, u64)>,
    /// The sealed file is behind.
    dirty: bool,
    /// Called with `true` to make the array directly readable by the guest, `false` to trap its reads.
    map: Box<dyn FnMut(bool) + Send>,
}

impl Flash {
    /// A flash of `mem.size` bytes at `mem`'s address, kept in `file` (nothing is saved without one).
    /// An empty or short file reads as erased.
    pub fn new(mem: GuestRam, file: Option<File>, map: Box<dyn FnMut(bool) + Send>) -> std::io::Result<Flash> {
        let key = match &file {
            Some(f) => sealed::for_contents(&sealed::flash_start(f, mem.size)?)?,
            None => None,
        };
        Flash::with_key(mem, file, key, map)
    }

    fn with_key(
        mem: GuestRam,
        file: Option<File>,
        key: Option<&'static Sealer>,
        map: Box<dyn FnMut(bool) + Send>,
    ) -> std::io::Result<Flash> {
        let mut image = vec![0xffu8; mem.size];
        let mut kept = None;
        if let (Some(f), Some(key)) = (&file, key) {
            let (held, written) = sealed::load_flash(f, key, mem.size)?;
            (image, kept) = (held, Some((key, written)));
        } else if let Some(f) = &file {
            let have = (f.metadata()?.len() as usize).min(mem.size);
            f.read_exact_at(&mut image[..have], 0)?;
            if have < mem.size {
                f.write_all_at(&image[have..], have as u64)?;
            }
        }
        mem.write(mem.base, &image);
        let mut flash = Flash {
            base: mem.base,
            mem,
            file,
            mode: Mode::Array,
            status: STATUS_READY,
            buffer: Vec::new(),
            sealed: kept,
            dirty: false,
            map,
        };
        (flash.map)(true);
        Ok(flash)
    }

    fn enter(&mut self, mode: Mode) {
        if (self.mode == Mode::Array) != (mode == Mode::Array) {
            (self.map)(mode == Mode::Array);
        }
        self.mode = mode;
        if self.mode == Mode::Array {
            self.commit();
        }
    }

    /// Replace `data.len()` bytes at `off` and save them.
    fn store(&mut self, off: u64, data: &[u8], error: u32) {
        self.mem.write(self.base + off, data);
        // The guest maps the flash uncached, so what we wrote has to leave the host's caches.
        unsafe { sys_dcache_flush(self.mem.host_ptr().add(off as usize).cast(), data.len()) };
        if self.sealed.is_some() {
            self.dirty = true;
        } else if let Some(f) = &self.file {
            if let Err(e) = f.write_all_at(data, off) {
                eprintln!("flash: cannot save: {e}");
                self.status |= error;
            }
        }
    }

    /// Seal what has changed.
    fn commit(&mut self) {
        let (Some((key, written)), Some(f), true) = (&mut self.sealed, &self.file, self.dirty) else { return };
        let mut image = vec![0; self.mem.size];
        self.mem.read(self.base, &mut image);
        match sealed::store_flash(f, key, &image, *written + 1) {
            Ok(()) => (*written, self.dirty) = (*written + 1, false),
            Err(e) => {
                eprintln!("flash: cannot save: {e}");
                self.status |= STATUS_PROGRAM_ERROR;
            }
        }
    }

    fn program(&mut self, off: u64, value: u32) {
        if off.checked_add(4).is_none_or(|end| end > self.mem.size as u64) {
            self.status |= STATUS_PROGRAM_ERROR;
            return;
        }
        let mut old = [0u8; 4];
        self.mem.read(self.base + off, &mut old);
        let new = u32::from_le_bytes(old) & value;
        self.store(off, &new.to_le_bytes(), STATUS_PROGRAM_ERROR);
    }

    fn erase(&mut self, off: u64) {
        let start = off & !(BLOCK_SIZE - 1);
        if start + BLOCK_SIZE > self.mem.size as u64 {
            self.status |= STATUS_ERASE_ERROR;
            return;
        }
        self.store(start, &vec![0xff; BLOCK_SIZE as usize], STATUS_ERASE_ERROR);
    }

    fn command(&mut self, cmd: u32) {
        match cmd {
            0xff => self.enter(Mode::Array),
            0x70 => self.enter(Mode::Status),
            0x50 => {
                self.status = STATUS_READY;
                self.enter(Mode::Status);
            }
            0x90 | 0x98 => self.enter(Mode::Id),
            0x60 => self.enter(Mode::LockSetup),
            0x20 => self.enter(Mode::EraseSetup),
            0x40 | 0x10 => self.enter(Mode::WordSetup),
            0xe8 => self.enter(Mode::BufferCount),
            _ => {}
        }
    }
}

impl Device for Flash {
    fn read(&mut self, off: u64, size: usize) -> u64 {
        match self.mode {
            Mode::Array => {
                // Only the part of the access inside the flash: one at its last bytes may run past the end.
                let mut b = [0u8; 8];
                let inside = (self.mem.size as u64).saturating_sub(off).min(size.min(8) as u64) as usize;
                if inside > 0 {
                    self.mem.read(self.base + off, &mut b[..inside]);
                }
                u64::from_le_bytes(b)
            }
            // Offset 8 in a block is its lock status: never locked.
            Mode::Id if off % BLOCK_SIZE == 8 => 0,
            Mode::Id => MANUFACTURER as u64,
            _ => self.status as u64,
        }
    }

    // The contents are in the file, written as the guest writes them: only where a command stood is kept here.
    fn save(&mut self, w: &mut Writer) -> Result<(), String> {
        self.commit();
        if self.dirty {
            return Err("the UEFI variables could not be saved".into());
        }
        let (mode, words) = match self.mode {
            Mode::Array => (0, 0),
            Mode::Status => (1, 0),
            Mode::Id => (2, 0),
            Mode::LockSetup => (3, 0),
            Mode::EraseSetup => (4, 0),
            Mode::WordSetup => (5, 0),
            Mode::BufferCount => (6, 0),
            Mode::BufferData(left) => (7, left as u64),
            Mode::BufferConfirm => (8, 0),
        };
        w.u8(mode);
        w.u64(words);
        w.u32(self.status);
        w.u32(self.buffer.len() as u32);
        for &(at, value) in &self.buffer {
            w.u64(at);
            w.u32(value);
        }
        Ok(())
    }

    fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        let (mode, words) = (r.u8()?, r.u64()? as usize);
        let mode = match mode {
            0 => Mode::Array,
            1 => Mode::Status,
            2 => Mode::Id,
            3 => Mode::LockSetup,
            4 => Mode::EraseSetup,
            5 => Mode::WordSetup,
            6 => Mode::BufferCount,
            7 => Mode::BufferData(words),
            8 => Mode::BufferConfirm,
            _ => return Err(damaged()),
        };
        self.status = r.u32()?;
        self.buffer = (0..r.u32()?).map(|_| Ok((r.u64()?, r.u32()?))).collect::<Result<_, String>>()?;
        // Each was written inside the flash, and the buffered ones with those still to come are no more than one
        // command takes.
        let coming = if let Mode::BufferData(left) = mode { left } else { 0 };
        if self.buffer.iter().any(|&(at, _)| at >= self.mem.size as u64)
            || mode == Mode::BufferData(0)
            || self.buffer.len().saturating_add(coming) > MOST_BUFFERED
        {
            return Err(damaged());
        }
        // Maps or unmaps the array, as the mode asks.
        self.enter(mode);
        Ok(())
    }

    fn write(&mut self, off: u64, _size: usize, value: u64) {
        let value = value as u32;
        let cmd = value & 0xffff;
        match self.mode {
            Mode::WordSetup => {
                self.program(off, value);
                self.mode = Mode::Status;
            }
            Mode::EraseSetup if cmd == 0xd0 => {
                self.erase(off);
                self.mode = Mode::Status;
            }
            Mode::EraseSetup => {
                self.status |= STATUS_ERASE_ERROR;
                self.mode = Mode::Status;
            }
            // Lock or unlock: nothing is ever locked.
            Mode::LockSetup => self.mode = Mode::Status,
            Mode::BufferCount => {
                self.buffer.clear();
                self.mode = Mode::BufferData(cmd as usize + 1);
            }
            Mode::BufferData(left) => {
                self.buffer.push((off, value));
                self.mode = if left > 1 { Mode::BufferData(left - 1) } else { Mode::BufferConfirm };
            }
            Mode::BufferConfirm => {
                let words = std::mem::take(&mut self.buffer);
                if cmd == 0xd0 {
                    words.into_iter().for_each(|(at, v)| self.program(at, v));
                } else {
                    self.status |= STATUS_PROGRAM_ERROR;
                }
                self.mode = Mode::Status;
            }
            Mode::Array | Mode::Status | Mode::Id => self.command(cmd),
        }
    }

    fn power_down(&mut self) {
        self.commit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn what_is_saved_is_pinned() {
        let (mut f, _) = flash(None);
        (f.mode, f.status, f.buffer) = (Mode::BufferData(3), 4, vec![(5, 6), (7, 8)]);
        let mut w = Writer::default();
        f.save(&mut w).unwrap();
        crate::pci::saved::pinned("the flash", &w.0, (41, 0x6a05_c981_6dd1_86bf));
    }

    const SIZE: usize = 4 * BLOCK_SIZE as usize;

    fn flash(file: Option<File>) -> (Flash, Arc<Mutex<Vec<bool>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        let l = log.clone();
        let f = Flash::new(GuestRam::new(0x400_0000, SIZE), file, Box::new(move |m| l.lock().unwrap().push(m)));
        (f.unwrap(), log)
    }

    fn cmd(f: &mut Flash, off: u64, c: u64) {
        f.write(off, 4, c << 16 | c);
    }

    fn array(f: &mut Flash, off: u64) -> u32 {
        cmd(f, 0, 0xff);
        f.read(off, 4) as u32
    }

    #[test]
    fn a_saved_state_with_writes_outside_is_refused() {
        let restored = |mode, buffer| {
            let (mut f, _) = flash(None);
            (f.mode, f.buffer) = (mode, buffer);
            let mut w = Writer::default();
            f.save(&mut w).unwrap();
            flash(None).0.restore(&mut Reader::new(&w.0))
        };
        assert!(restored(Mode::BufferConfirm, vec![(SIZE as u64 - 1, 0)]).is_ok());
        assert!(restored(Mode::BufferConfirm, vec![(SIZE as u64, 0)]).is_err());
        assert!(restored(Mode::BufferData(1), vec![(u64::MAX, 0)]).is_err());
        assert!(restored(Mode::BufferData(0), Vec::new()).is_err());
        assert!(restored(Mode::BufferData(MOST_BUFFERED + 1), Vec::new()).is_err());
    }

    #[test]
    fn is_mapped_only_in_array_mode() {
        let (mut f, log) = flash(None);
        cmd(&mut f, 0, 0x70);
        assert_eq!(f.read(0, 4), 0x0080_0080);
        cmd(&mut f, 0, 0x50);
        cmd(&mut f, 0, 0xff);
        assert_eq!(*log.lock().unwrap(), [true, false, true]);
    }

    #[test]
    fn programming_only_clears_bits_until_erased() {
        let (mut f, _) = flash(None);
        cmd(&mut f, 0x10004, 0x40);
        f.write(0x10004, 4, 0x1234_5678);
        assert_eq!(array(&mut f, 0x10004), 0x1234_5678);
        cmd(&mut f, 0x10004, 0x40);
        f.write(0x10004, 4, 0xffff_0000);
        assert_eq!(array(&mut f, 0x10004), 0x1234_0000);
        cmd(&mut f, 0x10000, 0x20);
        cmd(&mut f, 0x10000, 0xd0);
        assert_eq!(f.read(0, 4), 0x0080_0080);
        assert_eq!(array(&mut f, 0x10004), 0xffff_ffff);
    }

    #[test]
    fn buffered_data_that_looks_like_a_command_is_data() {
        let (mut f, _) = flash(None);
        cmd(&mut f, 0x80, 0xe8);
        assert_eq!(f.read(0x80, 4), 0x0080_0080);
        cmd(&mut f, 0x80, 1); // two words
        f.write(0x80, 4, 0x00ff_00ff);
        f.write(0x84, 4, 0x0020_0020);
        cmd(&mut f, 0, 0xd0);
        assert_eq!(f.read(0, 4), 0x0080_0080);
        assert_eq!(array(&mut f, 0x80), 0x00ff_00ff);
        assert_eq!(array(&mut f, 0x84), 0x0020_0020);
    }

    #[test]
    fn contents_survive_in_the_file() {
        let path = std::env::temp_dir().join(format!("notvm-flash-test-{}", std::process::id()));
        let open = || std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path);
        let (mut f, _) = flash(Some(open().unwrap()));
        cmd(&mut f, 0, 0x40);
        f.write(0, 4, 0xcafe_f00d);
        drop(f);
        let (mut f, _) = flash(Some(open().unwrap()));
        assert_eq!(array(&mut f, 0), 0xcafe_f00d);
        assert_eq!(array(&mut f, 4), 0xffff_ffff);
        assert_eq!(std::fs::metadata(&path).unwrap().len(), SIZE as u64);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_sealed_flash_holds_its_contents_and_shows_none_of_them() {
        let path = std::env::temp_dir().join(format!("notvm-flash-sealed-{}", std::process::id()));
        let key: &'static Sealer = Box::leak(Box::new(Sealer::new(&[5; 64])));
        let open = || {
            let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path);
            let mem = GuestRam::new(0x400_0000, SIZE);
            Flash::with_key(mem, Some(file.unwrap()), Some(key), Box::new(|_| {})).unwrap()
        };
        let mut f = open();
        for (at, value) in [(0, 0xcafe_f00d), (0x20000, 0x5ec2_e75e)] {
            cmd(&mut f, at, 0x40);
            f.write(at, 4, value);
        }
        cmd(&mut f, 0, 0xff);
        drop(f);
        let kept = std::fs::read(&path).unwrap();
        assert!(!kept.windows(4).any(|w| w == 0xcafe_f00du32.to_le_bytes()));
        let mut f = open();
        assert_eq!((array(&mut f, 0), array(&mut f, 0x20000)), (0xcafe_f00d, 0x5ec2_e75e));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_sealed_flash_is_written_when_the_array_is_read_again_and_at_power_down() {
        let path = std::env::temp_dir().join(format!("notvm-flash-commit-{}", std::process::id()));
        let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&path);
        let key: &'static Sealer = Box::leak(Box::new(Sealer::new(&[6; 64])));
        let mem = GuestRam::new(0x400_0000, SIZE);
        let mut f = Flash::with_key(mem, Some(file.unwrap()), Some(key), Box::new(|_| {})).unwrap();
        let kept = || std::fs::read(&path).unwrap();
        for at in [0, 4] {
            cmd(&mut f, at, 0x40);
            f.write(at, 4, 1);
        }
        assert!(kept().is_empty(), "not after each command");
        cmd(&mut f, 0, 0xff);
        let first = kept();
        assert!(!first.is_empty());
        cmd(&mut f, 8, 0x40);
        f.write(8, 4, 1);
        assert_eq!(kept(), first);
        f.power_down();
        assert_ne!(kept(), first);
        std::fs::remove_file(path).unwrap();
    }

    /// Commands and data of every kind, at every offset and width, in every mode.
    #[test]
    fn survives_anything_the_guest_does() {
        use crate::fuzz::Rng;
        for seed in 0..100 {
            let mut rng = Rng::new(seed);
            let (mut f, _) = flash(None);
            let commands = [0xff, 0x70, 0x50, 0x90, 0x98, 0x60, 0x20, 0x40, 0x10, 0xe8, 0xd0, 0x01];
            for _ in 0..500 {
                let size = 1 << rng.below(4);
                let off = match rng.below(4) {
                    0 => SIZE as u64 - rng.below(16),
                    1 => rng.below(SIZE as u64),
                    _ => rng.below(SIZE as u64) & !3,
                };
                if rng.below(2) == 0 {
                    f.read(off, size);
                } else if rng.below(2) == 0 {
                    // A count for a buffered write that is small, mostly.
                    let c = if rng.below(4) == 0 { rng.below(1 << 16) } else { commands[rng.below(12) as usize] };
                    f.write(off, size, c << 16 | c);
                } else {
                    f.write(off, size, rng.value());
                }
            }
        }
    }
}
