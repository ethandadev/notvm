//! Both sides of a shared folder at once: threads that ask as a guest does, through the device's own ring, and threads
//! that do to the folder what programs on the Mac do. What must hold whatever the order: the guest is shown nothing
//! that was never in the folder, nothing outside is changed, and no line of a log that both write is lost.
//!
//! `NOTVM_SHARE_STRESS_SEED` and `NOTVM_SHARE_STRESS_SECONDS` choose another run, and `NOTVM_SHARE_STRESS_STEPS=1` one
//! that goes each way step by step, as on a macOS that cannot do it in one call. The seed gives each thread the same things
//! to do; which comes first is up to the Mac.
use super::server::{le32, le64, Bytes, Server, ROOT};
use crate::fuzz::Rng;
use crate::pci::PciFunction;
use crate::virtio::VirtioPci;
use notvm_core::mem::GuestRam;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::{symlink, FileExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

const BASE: u64 = 0x4000_0000;
/// What one request or answer may hold.
const ROOM: u64 = 256 << 10;
const GUESTS: usize = 4;
/// No file gets longer, so no write begins further past an end: see `image::reach` for why that matters.
const LONGEST: u64 = 8 << 20;
/// The first half of every word (of eight bytes) in a file that is shared, and in one that is not.
const SHARED: u32 = 0x5348_4152;
const PRIVATE: u32 = 0x5052_4956;
/// How far down the farthest folder is.
const DEEP: usize = 60;
/// The length of a private file in a folder that is moved out.
const SECRET: u64 = 8192 + 8;
/// How many writes that were under way may reach a file as its folder goes, however long the run. As a rule none does; without
/// the look before each write it is more in every other run of two seconds.
const MOST_LATE: u64 = 3;
const FILES: [&str; 6] = ["f0", "f1", "f2", "F0", "caf\u{e9}", "cafe\u{301}"];
const LINUX_ESTALE: i32 = 116;

/// The errors that a folder changing under the guest may give, as Linux numbers them.
const EXPECTED: [i32; 12] = [1, 2, 9, 13, 17, 20, 21, 22, 27, 39, 40, LINUX_ESTALE];

fn words(tag: u32, count: u64, rng: &mut Rng) -> Vec<u8> {
    (0..count).flat_map(|_| (u64::from(tag) << 32 | rng.next() >> 32).to_le_bytes()).collect()
}

struct Ring {
    pci: VirtioPci,
    sent: u16,
    seen: u16,
}

/// The guest's memory and the device, with a place in the ring for each thread.
struct Guest {
    ram: Arc<GuestRam>,
    server: Arc<Mutex<Server>>,
    ring: Mutex<Ring>,
    answered: [AtomicBool; GUESTS],
    asked: AtomicU64,
}

const RING: u16 = 16;

impl Guest {
    fn new(share: &Path, steps: bool) -> Guest {
        let ram = Arc::new(GuestRam::new(BASE, (0x1000 + ROOM * 2 * GUESTS as u64) as usize));
        let mut server = Server::new(share, false).unwrap();
        server.one_call &= !steps;
        let server = Arc::new(Mutex::new(server));
        let mut pci = super::device(ram.clone(), server.clone(), Box::new(|_| {}));
        crate::virtio::driver::bus_master(&mut pci, true);
        pci.bar_write(0, 0x16, 2, 1);
        pci.bar_write(0, 0x18, 2, RING.into());
        for (register, at) in [(0x20, BASE), (0x28, BASE + 0x400), (0x30, BASE + 0x800)] {
            pci.bar_write(0, register, 8, at);
        }
        pci.bar_write(0, 0x1c, 2, 1);
        let ring = Mutex::new(Ring { pci, sent: 0, seen: 0 });
        Guest { ram, server, ring, answered: Default::default(), asked: AtomicU64::new(0) }
    }

    fn descriptor(&self, n: u64, address: u64, len: u32, flags: u16, next: u16) {
        let at = BASE + n * 16;
        self.ram.write(at, &address.to_le_bytes());
        self.ram.write(at + 8, &len.to_le_bytes());
        self.ram.write(at + 12, &flags.to_le_bytes());
        self.ram.write(at + 14, &next.to_le_bytes());
    }

    /// Ask as thread `who`: the error, and the data of the answer.
    fn ask(&self, who: usize, opcode: u32, node: u64, body: &[u8]) -> (i32, Vec<u8>) {
        let unique = self.asked.fetch_add(1, SeqCst);
        let mut request = Bytes::default().u32(40 + body.len() as u32).u32(opcode).u64(unique).u64(node).0;
        request.resize(40, 0);
        request.extend_from_slice(body);
        let (from, to) = (BASE + 0x1000 + ROOM * 2 * who as u64, BASE + 0x1000 + ROOM * (2 * who as u64 + 1));
        self.ram.write(from, &request);
        let first = who as u16 * 2;
        self.descriptor(first.into(), from, request.len() as u32, 1, first + 1);
        self.descriptor(u64::from(first) + 1, to, ROOM as u32, 2, 0);
        self.answered[who].store(false, SeqCst);
        {
            let mut ring = self.ring.lock().unwrap();
            self.ram.write(BASE + 0x404 + u64::from(ring.sent % RING) * 2, &first.to_le_bytes());
            ring.sent = ring.sent.wrapping_add(1);
            self.ram.publish(BASE + 0x402, &ring.sent.to_le_bytes());
            ring.pci.bar_write(0, 0x3004, 2, 1);
        }
        let begun = Instant::now();
        while !self.answered[who].load(SeqCst) {
            self.collect();
            assert!(begun.elapsed() < Duration::from_secs(30), "request {opcode} was not answered in 30 seconds");
            std::thread::yield_now();
        }
        if opcode == 2 {
            return (0, Vec::new());
        }
        let mut head = [0; 16];
        self.ram.read(to, &mut head);
        assert_eq!(le64(&head, 8), unique, "the answer to another request");
        let mut data = vec![0; le32(&head, 0) as usize - 16];
        self.ram.read(to + 16, &mut data);
        (-(le32(&head, 4) as i32), data)
    }

    /// Look at which requests the device has handed back.
    fn collect(&self) {
        let mut ring = self.ring.lock().unwrap();
        let mut index = [0; 2];
        self.ram.read(BASE + 0x802, &mut index);
        std::sync::atomic::fence(SeqCst);
        while ring.seen != u16::from_le_bytes(index) {
            let mut head = [0; 4];
            self.ram.read(BASE + 0x804 + u64::from(ring.seen % RING) * 8, &mut head);
            self.answered[le32(&head, 0) as usize / 2].store(true, SeqCst);
            ring.seen = ring.seen.wrapping_add(1);
        }
    }
}

struct World {
    dir: PathBuf,
    guest: Guest,
    stop: AtomicBool,
    wrong: Mutex<Vec<String>>,
    /// Folders that were taken out of the share.
    moved: AtomicU64,
    /// Files that a change by the guest still reached there: it was under way as the folder went.
    late: AtomicU64,
    /// Files that the guest made there after that, and that were not taken away again.
    left: AtomicU64,
    suspended: AtomicU64,
    /// How often a request of each kind was carried out.
    done: Mutex<HashMap<u32, u64>>,
}

/// One thread of the guest: what it knows and has open.
struct Program<'a> {
    world: &'a World,
    who: usize,
    rng: Rng,
    open: Vec<(u64, u64)>,
    known: Vec<u64>,
    lines: u64,
    done: HashMap<u32, u64>,
}

impl World {
    fn wrong(&self, what: String) {
        self.wrong.lock().unwrap().push(what);
        self.stop.store(true, SeqCst);
    }

    fn at(&self, path: &str) -> PathBuf {
        self.dir.join(path)
    }

    fn runs(&self) -> bool {
        !self.stop.load(SeqCst)
    }

    /// What was read may be zeros, and words that were written to a shared file.
    fn look(&self, data: &[u8], from: &str) {
        for (i, word) in data.as_chunks::<8>().0.iter().enumerate() {
            let word = u64::from_le_bytes(*word);
            if word == 0 || (word >> 32) as u32 == SHARED {
                continue;
            }
            let what = if (word >> 32) as u32 == PRIVATE { "WHAT IS PRIVATE" } else { "what nobody wrote" };
            return self.wrong(format!("{from}: {what} at {} of {}: {word:016x}", i * 8, data.len()));
        }
    }
}

impl Program<'_> {
    fn ask(&mut self, opcode: u32, node: u64, body: Bytes, name: &str) -> Option<Vec<u8>> {
        let mut body = body.0;
        body.extend_from_slice(name.as_bytes());
        body.push(0);
        self.ask_raw(opcode, node, &body)
    }

    fn ask_raw(&mut self, opcode: u32, node: u64, body: &[u8]) -> Option<Vec<u8>> {
        let (error, data) = self.world.guest.ask(self.who, opcode, node, body);
        if error == 0 {
            *self.done.entry(opcode).or_default() += 1;
            return Some(data);
        }
        if !EXPECTED.contains(&error) {
            self.world
                .wrong(format!("request {opcode} of {name:?} failed with {error}", name = &body[..body.len().min(60)]));
        }
        None
    }

    fn lookup(&mut self, parent: u64, name: &str) -> Option<u64> {
        let node = le64(&self.ask(1, parent, Bytes::default(), name)?, 0);
        self.known.push(node);
        Some(node)
    }

    fn open(&mut self, node: u64, flags: u32) {
        if let Some(opened) = self.ask_raw(14, node, &Bytes::default().u32(flags).u32(0).0) {
            self.open.push((node, le64(&opened, 0)));
        }
    }

    fn write(&mut self, (node, handle): (u64, u64), offset: u64, data: &[u8], flags: u32) -> bool {
        let body = Bytes::default().u64(handle).u64(offset).u32(data.len() as u32).u32(0).u64(0).u32(flags).u32(0);
        let mut body = body.0;
        body.extend_from_slice(data);
        self.ask_raw(16, node, &body).is_some()
    }

    fn place(&mut self) -> u64 {
        self.rng.below(LONGEST / 8 - 8192) * 8
    }

    /// Something with one of the files it has open.
    fn use_open(&mut self) {
        if self.open.is_empty() {
            return;
        }
        let i = self.rng.below(self.open.len() as u64) as usize;
        let (file, offset) = (self.open[i], self.place());
        let offset = if self.rng.below(2) == 0 { offset % 0x4000 } else { offset };
        match self.rng.below(10) {
            0..=4 => {
                let size = 8 << self.rng.below(14);
                if let Some(data) =
                    self.ask_raw(15, file.0, &Bytes::default().u64(file.1).u64(offset).u32(size).u32(0).u64(0).u64(0).0)
                {
                    self.world.look(&data, "read by the guest");
                }
            }
            5 | 6 => {
                let count = 1 << self.rng.below(13);
                let data = words(SHARED, count, &mut self.rng);
                self.write(file, offset, &data, 0);
            }
            7 => {
                let valid = 8 | 64 | (self.rng.below(2) as u32) << 5;
                self.ask_raw(4, file.0, &Bytes::default().u32(valid).u32(0).u64(file.1).u64(offset).0);
            }
            8 => {
                self.ask_raw(43, file.0, &Bytes::default().u64(file.1).u64(offset).u64(4096).u64(0).0);
            }
            _ => {
                let by_handle = self.rng.below(2) as u32;
                self.ask_raw(3, file.0, &Bytes::default().u32(by_handle).u32(0).u64(file.1).0);
            }
        }
        if self.open.len() > 12 || self.rng.below(20) == 0 {
            let (node, handle) = self.open.swap_remove(i);
            self.ask_raw(18, node, &Bytes::default().u64(handle).0);
        }
    }

    fn step(&mut self) {
        let kind = self.rng.below(100);
        let name = FILES[self.rng.below(FILES.len() as u64) as usize];
        let other = FILES[self.rng.below(FILES.len() as u64) as usize];
        match kind {
            0..=44 => self.use_open(),
            45..=54 => {
                // The folder that is taken out of the share, over and over. What is put in there afterwards is private.
                let Some(folder) = self.lookup(ROOT, "box") else { return };
                if let Some(known) = self.lookup(folder, "known") {
                    let flags = 2 * self.rng.below(2) as u32;
                    self.open(known, flags);
                }
                for _ in 0..4 {
                    match self.rng.below(12) {
                        0 | 1 => {
                            if self.lookup(folder, "secret").is_some() {
                                self.world.wrong("the guest found the PRIVATE file of a folder moved out".into());
                            }
                        }
                        2 => drop(self.ask(10, folder, Bytes::default(), "secret")),
                        3 => self.list(folder),
                        // To a place that takes long to go to, and from there.
                        4 | 5 => {
                            let mut deep = ROOT;
                            for _ in 0..DEEP {
                                let Some(next) = self.lookup(deep, "deep") else { return };
                                deep = next;
                            }
                            let body = |to: u64| Bytes::default().u64(to).u32(0).u32(0);
                            if self.rng.below(4) == 0 {
                                self.ask(45, deep, body(folder), "taken\0made");
                            } else if self.ask(45, folder, body(deep), "secret\0taken").is_some() {
                                self.world.wrong("the guest took the PRIVATE file of a folder moved out".into());
                            }
                        }
                        6..=8 => {
                            let flags = 2 | (0o1000 * self.rng.below(2) as u32);
                            let name = if self.rng.below(2) == 0 { "known" } else { "made" };
                            if let Some(made) =
                                self.ask(35, folder, Bytes::default().u32(flags).u32(0o644).u64(0), name)
                            {
                                self.known.push(le64(&made, 0));
                                self.open.push((le64(&made, 0), le64(&made, 128)));
                            }
                        }
                        // The one it opened last, as a rule this folder's.
                        9 | 10 => {
                            let data = words(SHARED, 8, &mut self.rng);
                            if let Some(&file) = self.open.last() {
                                self.write(file, 0, &data, 0);
                            }
                        }
                        _ => self.use_open(),
                    }
                }
            }
            55..=64 => {
                // A folder and a file that turn into links to private ones, and back.
                let Some(door) = self.lookup(ROOT, "door") else { return };
                if self.lookup(door, "secret").is_some() {
                    self.world.wrong("the guest went through a link to a PRIVATE folder".into());
                }
                if let Some(made) = self.ask(35, door, Bytes::default().u32(2).u32(0o644).u64(0), "made") {
                    self.known.push(le64(&made, 0));
                    self.open.push((le64(&made, 0), le64(&made, 128)));
                }
                if let Some(made) = self.ask(9, door, Bytes::default().u32(0o755).u32(0), "folder") {
                    self.known.push(le64(&made, 0));
                }
                self.ask(10, door, Bytes::default(), "secret");
                self.list(door);
            }
            65..=74 => {
                let truncate = 0o1000 * self.rng.below(2) as u32;
                if self.rng.below(2) == 0 {
                    if let Some(made) = self.ask(35, ROOT, Bytes::default().u32(2 | truncate).u32(0o644).u64(0), "leaf")
                    {
                        self.known.push(le64(&made, 0));
                        self.open.push((le64(&made, 0), le64(&made, 128)));
                    }
                }
                let Some(leaf) = self.lookup(ROOT, "leaf") else { return };
                self.open(leaf, 2 | truncate);
                // By the name: a length, permissions and times.
                let body = Bytes::default().u32(8).u32(0).u64(0).u64(64).0;
                self.ask_raw(4, leaf, &body);
                let body = Bytes::default().u32(1 | 32).u32(0).u64(0).u64(0).u64(0).u64(0).u64(1).u64(0);
                self.ask_raw(4, leaf, &body.u32(0).u32(0).u32(0).u32(0o777).0);
            }
            75..=79 => {
                let Some(log) = self.lookup(ROOT, "log") else { return self.world.wrong("the log is gone".into()) };
                let Some(opened) = self.ask_raw(14, log, &Bytes::default().u32(1 | 0o2000).u32(0).0) else {
                    return self.world.wrong("the log cannot be opened".into());
                };
                let handle = le64(&opened, 0);
                for _ in 0..4 {
                    let line = format!("guest{} {}\n", self.who, self.lines);
                    let believed = self.rng.below(1000);
                    if !self.write((log, handle), believed, line.as_bytes(), 1 | 0o2000) {
                        return self.world.wrong("a line could not be added to the log".into());
                    }
                    self.lines += 1;
                }
                self.ask_raw(18, log, &Bytes::default().u64(handle).0);
            }
            _ => {
                let Some(data) = self.lookup(ROOT, "data") else { return };
                match kind % 10 {
                    0 | 1 => {
                        if let Some(node) = self.lookup(data, name) {
                            let flags = [0, 1, 2, 2 | 0o1000][self.rng.below(4) as usize];
                            self.open(node, flags);
                        }
                    }
                    2..=4 => {
                        let made = self.ask(35, data, Bytes::default().u32(2).u32(0o644).u64(0), name);
                        if let Some(made) = made {
                            self.known.push(le64(&made, 0));
                            self.open.push((le64(&made, 0), le64(&made, 128)));
                        }
                    }
                    5 => drop(self.ask(10, data, Bytes::default(), name)),
                    6 => {
                        // Not RENAME_EXCHANGE, for the reason `exchange` gives.
                        let flags = self.rng.below(2) as u32;
                        self.ask(45, data, Bytes::default().u64(data).u32(flags).u32(0), &format!("{name}\0{other}"));
                    }
                    7 => {
                        if let Some(node) = self.lookup(data, name) {
                            self.ask(13, data, Bytes::default().u64(node), other);
                        }
                    }
                    8 => {
                        // The answer names it, which counts as a lookup.
                        if let Some(made) = self.ask(6, data, Bytes::default(), &format!("{name}\0{other}")) {
                            self.known.push(le64(&made, 0));
                        }
                        if let Some(node) = self.lookup(data, name) {
                            self.ask_raw(5, node, &[]);
                        }
                    }
                    _ => self.list(data),
                }
            }
        }
        // Linux forgets, too.
        while self.known.len() > 64 {
            let i = self.rng.below(self.known.len() as u64) as usize;
            let node = self.known.swap_remove(i);
            self.world.guest.ask(self.who, 2, node, &Bytes::default().u64(1).0);
        }
    }

    fn list(&mut self, node: u64) {
        let Some(opened) = self.ask_raw(27, node, &[0; 8]) else { return };
        let handle = le64(&opened, 0);
        if let Some(entries) = self.ask_raw(28, node, &Bytes::default().u64(handle).u64(0).u32(65536).u32(0).0) {
            if entries.windows(6).any(|w| w == b"secret") {
                self.world.wrong("the guest was shown the entries of a PRIVATE folder".into());
            }
        }
        self.ask_raw(29, node, &Bytes::default().u64(handle).0);
    }

    fn run(mut self) -> u64 {
        while self.world.runs() {
            self.step();
        }
        for (node, handle) in std::mem::take(&mut self.open) {
            self.ask_raw(18, node, &Bytes::default().u64(handle).0);
        }
        for node in std::mem::take(&mut self.known) {
            self.world.guest.ask(self.who, 2, node, &Bytes::default().u64(1).0);
        }
        let mut all = self.world.done.lock().unwrap();
        self.done.iter().for_each(|(&opcode, n)| *all.entry(opcode).or_default() += n);
        self.lines
    }
}

/// Exchange the two by renaming one after the other. Not by `RENAME_SWAP`: done to a folder and a link over and over
/// while others look the names up, it leaves macOS taking the one for the other for a while (seen on 26.6).
fn exchange(a: &Path, b: &Path) {
    let aside = b.with_extension("aside");
    for (from, to) in [(a, aside.as_path()), (b, a), (&aside, b)] {
        fs::rename(from, to).unwrap_or_else(|e| panic!("{from:?} to {to:?}: {e}"));
    }
}

fn pause(rng: &mut Rng) {
    if rng.below(3) > 0 {
        std::thread::sleep(Duration::from_micros(rng.below(400)));
    }
}

/// The Mac puts a folder in the share, takes it out again, and keeps private things there from then on.
fn moves_folders_out(world: &World, mut rng: Rng) {
    let private = |folder: &Path| {
        let mut entries: Vec<_> = fs::read_dir(folder).unwrap().map(|e| e.unwrap().file_name()).collect();
        entries.sort();
        // What the guest makes at that moment is there and gone again: looked at by itself.
        entries.retain(|e| e != "made");
        entries
    };
    // Of the file "known", which the guest may have open: any change shows.
    let state = |folder: &Path| fs::metadata(folder.join("known")).map(|m| (m.len(), m.mtime(), m.mtime_nsec())).ok();
    // The file "made" that went along with the folder, or was put there as it went.
    let made = |folder: &Path| fs::symlink_metadata(folder.join("made")).ok().map(|m| (m.ino(), m.created().unwrap()));
    let mut kept = Vec::new();
    let settle = |(folder, entries, contents, changed_last, went, along): (PathBuf, Vec<_>, Vec<u8>, _, _, _)| {
        let secret = fs::read(folder.join("secret"));
        if private(&folder) != entries || !secret.is_ok_and(|s| s == contents) {
            world.wrong(format!("the guest changed what is PRIVATE in a folder that was moved out: {folder:?}"));
        }
        // Only a write to an open file, already under way, may still come after the folder has gone.
        let changed = state(&folder) != changed_last;
        world.late.fetch_add(changed.into(), SeqCst);
        // By now all that was under way is done.
        if made(&folder).is_some_and(|now| Some(now) != along || now.1 > went) {
            world.left.fetch_add(1, SeqCst);
        }
        fs::remove_dir_all(&folder).unwrap();
    };
    for n in 0.. {
        let (new, out) = (world.at(&format!("mac/box{n}")), world.at(&format!("out/box{n}")));
        fs::create_dir(&new).unwrap();
        fs::write(new.join("known"), words(SHARED, 1024, &mut rng)).unwrap();
        fs::rename(&new, world.at("share/box")).unwrap();
        pause(&mut rng);
        fs::rename(world.at("share/box"), &out).unwrap();
        let (went, along) = (SystemTime::now(), made(&out));
        let contents = words(PRIVATE, SECRET / 8, &mut rng);
        fs::write(out.join("secret"), &contents).unwrap();
        File::options().write(true).open(out.join("known")).unwrap().write_all_at(&contents[..8192], 0).unwrap();
        world.moved.fetch_add(1, SeqCst);
        kept.push((out.clone(), private(&out), contents, state(&out), went, along));
        if kept.len() > 20 {
            settle(kept.remove(0));
        }
        if !world.runs() {
            break;
        }
    }
    std::thread::sleep(Duration::from_millis(50));
    kept.into_iter().for_each(settle);
}

/// The machine is suspended and goes on, with all that is open.
fn suspends(world: &World, mut rng: Rng) {
    while world.runs() {
        std::thread::sleep(Duration::from_millis(20 + rng.below(100)));
        let mut ring = world.guest.ring.lock().unwrap();
        ring.pci.freeze();
        let mut w = notvm_core::state::Writer::default();
        ring.pci.save(&mut w).unwrap();
        if w.0.as_chunks::<8>().0.iter().any(|word| (u64::from_le_bytes(*word) >> 32) as u32 == PRIVATE) {
            world.wrong("the saved state has something that is PRIVATE".into());
        }
        ring.pci.restore(&mut notvm_core::state::Reader::new(&w.0)).unwrap();
        ring.pci.thaw();
        world.suspended.fetch_add(1, SeqCst);
    }
}

/// A folder and a file of the share are exchanged for links to private ones, and back.
fn exchanges_for_links(world: &World, mut rng: Rng) {
    while world.runs() {
        exchange(&world.at("share/door"), &world.at("mac/door"));
        pause(&mut rng);
        exchange(&world.at("share/leaf"), &world.at("mac/leaf"));
        pause(&mut rng);
    }
}

fn adds_to_the_log(world: &World, mut rng: Rng) -> u64 {
    let mut log = File::options().append(true).open(world.at("share/log")).unwrap();
    let mut lines = 0;
    while world.runs() {
        log.write_all(format!("mac {lines}\n").as_bytes()).unwrap();
        lines += 1;
        pause(&mut rng);
    }
    lines
}

/// Saves, cuts, fills, renames and deletes the files that the guest is at work on.
fn works_on_the_files(world: &World, mut rng: Rng) {
    while world.runs() {
        let file = world.at("share/data").join(FILES[rng.below(FILES.len() as u64) as usize]);
        let length = rng.below(LONGEST / 8) * 8;
        let open =
            || File::options().read(true).write(true).open(&file).ok().filter(|f| f.metadata().unwrap().is_file());
        // The guest and the other thread of the Mac may have taken the file away: that is no fault.
        match rng.below(8) {
            0 => {
                fs::write(world.at("mac/save"), words(SHARED, 1 << rng.below(14), &mut rng)).unwrap();
                let _ = fs::rename(world.at("mac/save"), &file);
            }
            1 => drop(fs::remove_file(&file)),
            2 => drop(open().map(|f| f.set_len(length).unwrap())),
            3 => {
                let _ = fs::rename(&file, file.with_file_name(FILES[rng.below(FILES.len() as u64) as usize]));
            }
            4 => {
                // The whole folder, within the share.
                if fs::rename(world.at("share/data"), world.at("share/elsewhere")).is_err() {
                    continue;
                }
                pause(&mut rng);
                fs::rename(world.at("share/elsewhere"), world.at("share/data")).unwrap();
            }
            _ => {
                // A file that is one hole, and is filled piece by piece: what the guest reads meanwhile are zeros or
                // the new data, never what was on the disk before.
                let Some(f) = open() else { continue };
                f.set_len(0).unwrap();
                f.set_len(LONGEST).unwrap();
                for _ in 0..rng.below(40) {
                    let at = rng.below(LONGEST / 8 - 8192) * 8;
                    f.write_all_at(&words(SHARED, 1 << rng.below(13), &mut rng), at).unwrap();
                }
                let mut back = vec![0; 1 << 20];
                let n = f.read_at(&mut back, rng.below(7) << 20).unwrap();
                world.look(&back[..n], "read by the Mac");
            }
        }
        pause(&mut rng);
    }
}

fn round(seed: u64, lasts: Duration, steps: bool) -> Result<String, String> {
    let dir = std::env::temp_dir().join(format!("notvm-share-stress-{}-{seed:x}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    for folder in ["share/data", "share/door", "mac", "out/vault"] {
        fs::create_dir_all(dir.join(folder)).unwrap();
    }
    fs::create_dir_all(dir.join("share").join("deep/".repeat(DEEP))).unwrap();
    let mut rng = Rng::new(seed);
    let vault = words(PRIVATE, 512, &mut rng);
    fs::write(dir.join("out/vault/secret"), &vault).unwrap();
    fs::set_permissions(dir.join("out/vault/secret"), fs::Permissions::from_mode(0o600)).unwrap();
    let before = fs::metadata(dir.join("out/vault/secret")).unwrap();
    symlink("../out/vault", dir.join("mac/door")).unwrap();
    symlink("../out/vault/secret", dir.join("mac/leaf")).unwrap();
    fs::write(dir.join("share/leaf"), words(SHARED, 512, &mut rng)).unwrap();
    fs::write(dir.join("share/log"), "").unwrap();

    let world = World {
        guest: Guest::new(&dir.join("share"), steps),
        dir: dir.clone(),
        stop: AtomicBool::new(false),
        wrong: Mutex::default(),
        moved: AtomicU64::new(0),
        late: AtomicU64::new(0),
        left: AtomicU64::new(0),
        suspended: AtomicU64::new(0),
        done: Mutex::default(),
    };
    /// Has the others stop when one thread ends too soon.
    struct Stops<'a>(&'a AtomicBool);
    impl Drop for Stops<'_> {
        fn drop(&mut self) {
            self.0.store(true, SeqCst);
        }
    }
    let world = &world;
    let mut lines = HashMap::new();
    std::thread::scope(|threads| {
        let mut next = || Rng::new(rng.next());
        let mut guests = Vec::new();
        for who in 0..GUESTS {
            let rng = next();
            guests.push(threads.spawn(move || {
                let _stops = Stops(&world.stop);
                let (open, known, done) = (Vec::new(), Vec::new(), HashMap::new());
                Program { world, who, rng, open, known, lines: 0, done }.run()
            }));
        }
        for work in [moves_folders_out, exchanges_for_links, works_on_the_files, works_on_the_files_again, suspends] {
            let rng = next();
            threads.spawn(move || {
                let _stops = Stops(&world.stop);
                work(world, rng);
            });
        }
        let rng = next();
        let mac = threads.spawn(move || adds_to_the_log(world, rng));
        let end = Instant::now() + lasts;
        while world.runs() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
        world.stop.store(true, SeqCst);
        lines.insert("mac".to_string(), mac.join().unwrap());
        for (who, guest) in guests.into_iter().enumerate() {
            lines.insert(format!("guest{who}"), guest.join().unwrap());
        }
    });

    // Everything is closed and forgotten: what the device still knows would pile up in a long run.
    let known = world.guest.server.lock().unwrap().nodes.len();
    if known > 0 {
        world.wrong(format!("the device still knows {known} files that the guest has forgotten"));
    }
    // What lies outside is as it was.
    let after = fs::metadata(dir.join("out/vault/secret")).unwrap();
    let told = |m: &fs::Metadata| (m.ino(), m.mode(), m.nlink(), m.len(), m.mtime(), m.mtime_nsec());
    if told(&after) != told(&before) || fs::read(dir.join("out/vault/secret")).unwrap() != vault {
        world.wrong("the guest changed a PRIVATE file".into());
    }
    if fs::read_dir(dir.join("out/vault")).unwrap().count() != 1 {
        world.wrong("the guest made something in a PRIVATE folder".into());
    }
    // Every line is in the log once, and those of each writer in their order.
    let mut seen: HashMap<String, u64> = HashMap::new();
    for line in fs::read_to_string(dir.join("share/log")).unwrap().lines() {
        let (who, n) = line.split_once(' ').unwrap_or((line, ""));
        let count = seen.entry(who.into()).or_default();
        if n.parse() != Ok(*count) {
            world.wrong(format!("in the log, {line:?} where line {count} of {who} belongs"));
            break;
        }
        *count += 1;
    }
    lines.retain(|_, n| *n > 0);
    if seen != lines {
        world.wrong(format!("the log has {seen:?} lines, and {lines:?} were written"));
    }
    let (moved, late) = (world.moved.load(SeqCst), world.late.load(SeqCst));
    if late > MOST_LATE {
        world.wrong(format!("of {moved} folders moved out, {late} were changed there by the guest"));
    }
    let left = world.left.load(SeqCst);
    if left > 0 {
        world.wrong(format!("{left} files that the guest made were left in folders that had been moved out"));
    }
    let mut done: Vec<_> = world.done.lock().unwrap().iter().map(|(&opcode, &n)| (opcode, n)).collect();
    done.sort_unstable();
    let told = format!(
        "{} requests, {} suspends, {} folders taken out, {} of them reached by a write under way; carried out: {done:?}",
        world.guest.asked.load(SeqCst),
        world.suspended.load(SeqCst),
        world.moved.load(SeqCst),
        world.late.load(SeqCst),
    );
    let wrong = world.wrong.lock().unwrap().join("\n  ");
    fs::remove_dir_all(&dir).unwrap();
    if wrong.is_empty() {
        Ok(told)
    } else {
        Err(format!("{wrong}\n  ({told})"))
    }
}

fn works_on_the_files_again(world: &World, rng: Rng) {
    works_on_the_files(world, rng);
}

#[test]
fn a_folder_used_from_both_sides_at_once() {
    let number = |name: &str| std::env::var(name).ok().map(|v| v.parse::<u64>().unwrap());
    let clock = || SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos().into();
    let seed = number("NOTVM_SHARE_STRESS_SEED").unwrap_or_else(clock);
    let seconds = number("NOTVM_SHARE_STRESS_SECONDS").unwrap_or(2);
    let steps = number("NOTVM_SHARE_STRESS_STEPS").is_some_and(|n| n != 0);
    match round(seed, Duration::from_secs(seconds), steps) {
        Ok(told) => println!("NOTVM_SHARE_STRESS_SEED={seed}: {told}"),
        Err(wrong) => panic!("NOTVM_SHARE_STRESS_SEED={seed}: {wrong}"),
    }
}
