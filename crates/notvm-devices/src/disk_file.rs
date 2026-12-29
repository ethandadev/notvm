//! The open file of a disk, and a lock on its pages.
//!
//! macOS shows a read what the drive had there before, even another file's data, while a write fills a hole at the same
//! place (seen on 26.6 and 27.3, with a C program too). So nothing reads a page of a disk's file while it is being
//! written or punched. Reads go on together, and what touches other pages does not wait.
//!
//! On macOS 27 a read that begins once the hole is punched can show the same. So where this program punched a hole, and
//! nothing has been written since, reads are answered with zeros without asking the file.
use crate::image::{identity, read_zero_filled, Identity};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, ErrorKind};
use std::ops::Deref;
use std::os::unix::fs::FileExt;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};

/// What macOS has in memory of a file, it has in pages of this size.
const PAGE: u64 = 16 << 10;

/// A disk's file. Its own methods hold the pages they touch; what goes around them, by the descriptor or as a [`File`],
/// asks [`DiskFile::shared`] or [`DiskFile::alone`] first.
pub struct DiskFile {
    file: File,
    pages: Arc<Pages>,
}

/// Who touches a file's pages, or waits to.
#[derive(Default)]
struct Pages {
    line: Mutex<Line>,
    /// Someone who had pages that others wait for has let go of them.
    freed: Condvar,
}

#[derive(Default)]
struct Line {
    /// In the order they came. Each waits only for those before it, so none waits for ever, and no two for each other.
    all: Vec<Place>,
    next: u64,
    waiting: usize,
    /// The holes that were punched and not written to since, from where to where, until a barrier has settled them.
    holes: BTreeMap<u64, u64>,
}

/// So many holes are remembered of a file, in some 4 MB. Until a barrier has settled them no more are punched.
const HOLES: usize = 1 << 16;

impl Line {
    /// Those in `[from, to)`, cut to it.
    fn holes_in(&self, from: u64, to: u64) -> Vec<(u64, u64)> {
        let before = self.holes.range(..from).next_back();
        let holes = before.into_iter().chain(self.holes.range(from..to));
        holes.map(|(&a, &b)| (a.max(from), b.min(to))).filter(|(a, b)| a < b).collect()
    }

    /// `[from, to)` was written to.
    fn fill(&mut self, from: u64, to: u64) {
        for (a, _) in self.holes_in(from, to) {
            let (begin, end) = self.holes.range(..=a).next_back().map(|(&a, &b)| (a, b)).expect("it was found");
            self.holes.remove(&begin);
            if begin < from {
                self.holes.insert(begin, from);
            }
            if end > to {
                self.holes.insert(to, end);
            }
        }
    }

    /// `[from, to)` was punched. Holes that touch are one.
    fn punched(&mut self, mut from: u64, mut to: u64) {
        self.fill(from, to);
        if let Some((&begin, _)) = self.holes.range(..from).next_back().filter(|(_, &end)| end == from) {
            self.holes.remove(&begin);
            from = begin;
        }
        if let Some(end) = self.holes.remove(&to) {
            to = end;
        }
        self.holes.insert(from, to);
    }
}

struct Place {
    id: u64,
    from: u64,
    to: u64,
    alone: bool,
}

impl Place {
    fn bars(&self, other: &Place) -> bool {
        (self.alone || other.alone) && self.from < other.to && other.from < self.to
    }
}

impl Pages {
    fn line(&self) -> MutexGuard<'_, Line> {
        self.line.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Some pages of a file, until this is dropped. Whoever has it does one call to the system and waits for nothing else.
#[must_use]
pub(crate) struct Held<'a>(&'a Pages, u64);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let mut line = self.0.line();
        line.all.retain(|place| place.id != self.1);
        let waiting = line.waiting > 0;
        drop(line);
        if waiting {
            self.0.freed.notify_all();
        }
    }
}

impl Held<'_> {
    /// Where in `[off, off+len)`, which this has, there are holes that the file is not to be asked about.
    pub(crate) fn holes(&self, off: u64, len: u64) -> Vec<(u64, u64)> {
        let line = self.0.line();
        if line.holes.is_empty() {
            return Vec::new();
        }
        line.holes_in(off, off.saturating_add(len))
    }

    /// `[off, off+len)`, which this has alone, is written to from now on.
    pub(crate) fn writes(&self, off: u64, len: u64) {
        let mut line = self.0.line();
        if !line.holes.is_empty() {
            line.fill(off, off.saturating_add(len));
        }
    }

    /// Punch `[off, off+len)`, which this has alone, by `punch`, which says whether it did.
    pub(crate) fn punches(&self, off: u64, len: u64, punch: impl FnOnce() -> bool) -> bool {
        if self.0.line().holes.len() >= HOLES {
            return false;
        }
        let done = punch();
        if done {
            self.0.line().punched(off, off + len);
        }
        done
    }
}

/// A barrier has put all of the file on the drive, and no hole was punched for a while: what is read of its holes now is
/// zeros.
pub(crate) fn settled(id: Identity) {
    let pages = OPEN.lock().unwrap_or_else(|e| e.into_inner()).get(&id).and_then(Weak::upgrade);
    if let Some(pages) = pages {
        pages.line().holes.clear();
    }
}

/// The pages of every file that is open as a disk: one that is opened twice has them once.
static OPEN: Mutex<BTreeMap<Identity, Weak<Pages>>> = Mutex::new(BTreeMap::new());

#[derive(Clone, Copy, PartialEq)]
enum Haste {
    None,
    /// This thread is not to wait for pages.
    Hurry,
    /// It would have had to.
    Refused,
}

thread_local! {
    static HASTE: Cell<Haste> = const { Cell::new(Haste::None) };
}

/// Do `work` without waiting for pages that others have: `None` if it met some. A part of it may then be done, so it
/// is to be something that can be done again from the start.
pub(crate) fn without_waiting<T>(work: impl FnOnce() -> T) -> Option<T> {
    struct Until(Haste);
    impl Drop for Until {
        fn drop(&mut self) {
            HASTE.set(self.0);
        }
    }
    let _until = Until(HASTE.replace(Haste::Hurry));
    let done = work();
    (HASTE.get() != Haste::Refused).then_some(done)
}

impl From<File> for DiskFile {
    fn from(file: File) -> DiskFile {
        let pages = match identity(&file) {
            Err(_) => Arc::default(),
            Ok(id) => {
                let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
                open.retain(|_, pages| pages.strong_count() > 0);
                let known = open.get(&id).and_then(Weak::upgrade);
                known.unwrap_or_else(|| {
                    let pages = Arc::default();
                    open.insert(id, Arc::downgrade(&pages));
                    pages
                })
            }
        };
        DiskFile { file, pages }
    }
}

impl Deref for DiskFile {
    type Target = File;

    fn deref(&self) -> &File {
        &self.file
    }
}

impl DiskFile {
    pub fn try_clone(&self) -> io::Result<DiskFile> {
        Ok(DiskFile { file: self.file.try_clone()?, pages: self.pages.clone() })
    }

    /// The pages of `[off, off+len)`, to read them. An error is only for who is not to wait ([`without_waiting`]).
    pub(crate) fn shared(&self, off: u64, len: u64) -> io::Result<Held<'_>> {
        self.hold(off, len, false)
    }

    /// As [`DiskFile::shared`], to write or punch them.
    pub(crate) fn alone(&self, off: u64, len: u64) -> io::Result<Held<'_>> {
        self.hold(off, len, true)
    }

    fn hold(&self, off: u64, len: u64, alone: bool) -> io::Result<Held<'_>> {
        // What was refused once is given up: no part of it goes on.
        if HASTE.get() == Haste::Refused {
            return Err(ErrorKind::WouldBlock.into());
        }
        let to = off.saturating_add(len).div_ceil(PAGE).saturating_mul(PAGE);
        let pages = &*self.pages;
        let mut line = pages.line();
        let id = line.next;
        let mine = Place { id, from: off / PAGE * PAGE, to, alone };
        let free = !line.all.iter().any(|other| other.bars(&mine));
        if !free && HASTE.get() == Haste::Hurry {
            HASTE.set(Haste::Refused);
            return Err(ErrorKind::WouldBlock.into());
        }
        line.next += 1;
        line.all.push(mine);
        if !free {
            line.waiting += 1;
            let barred = |line: &mut Line| {
                let at =
                    line.all.iter().position(|place| place.id == id).expect("it is in the line until it is dropped");
                let (before, mine) = line.all.split_at(at);
                before.iter().any(|other| other.bars(&mine[0]))
            };
            line = pages.freed.wait_while(line, barred).unwrap_or_else(|e| e.into_inner());
            line.waiting -= 1;
        }
        drop(line);
        Ok(Held(pages, id))
    }

    /// As [`read_zero_filled`].
    pub(crate) fn read_zero_filled(&self, buf: &mut [u8], off: u64) -> io::Result<()> {
        let held = self.shared(off, buf.len() as u64)?;
        let mut done = 0;
        for (from, to) in held.holes(off, buf.len() as u64) {
            let (from, to) = ((from - off) as usize, (to - off) as usize);
            read_zero_filled(&self.file, &mut buf[done..from], off + done as u64)?;
            buf[from..to].fill(0);
            done = to;
        }
        read_zero_filled(&self.file, &mut buf[done..], off + done as u64)
    }

    pub fn write_all_at(&self, buf: &[u8], off: u64) -> io::Result<()> {
        let held = self.alone(off, buf.len() as u64)?;
        held.writes(off, buf.len() as u64);
        self.file.write_all_at(buf, off)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicI64, Ordering::SeqCst};
    use std::sync::mpsc::channel;
    use std::time::Duration;

    /// A file of 16 pages.
    fn file(name: &str) -> (DiskFile, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!("notvm-pages-{name}-{}", std::process::id()));
        let file = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        file.set_len(16 * PAGE).unwrap();
        (file.into(), path)
    }

    #[test]
    fn pages_are_shared_by_reads_and_had_alone_by_writes() {
        let (file, path) = file("overlap");
        let free = |off, len, alone| without_waiting(|| drop(file.hold(off, len, alone))).is_some();
        let read = file.shared(PAGE + 5, 10).unwrap();
        assert!(free(0, 3 * PAGE, false), "reads go on together");
        assert!(!free(2 * PAGE - 1, 1, true), "the same page, other bytes");
        assert!(free(0, PAGE, true) && free(2 * PAGE, PAGE, true), "its neighbours");
        drop(read);
        let write = file.alone(PAGE - 1, 2).unwrap();
        assert!(!free(0, 1, false) && !free(PAGE, 1, false) && !free(0, u64::MAX, true), "both pages it touches");
        assert!(free(2 * PAGE, u64::MAX, true));
        // However the file was opened.
        let again = DiskFile::from(File::open(&path).unwrap());
        assert!(without_waiting(|| drop(again.shared(0, 1))).is_none());
        assert!(without_waiting(|| drop(file.try_clone().unwrap().shared(0, 1))).is_none());
        drop(write);
        assert!(free(0, u64::MAX, true));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn the_file_is_not_asked_about_a_hole_until_it_is_written_to_or_settled() {
        let (file, path) = file("holes");
        // As if macOS showed what was there: what the holes are known to be is not what the file has.
        File::options().write(true).open(&path).unwrap().write_all_at(&[9; 16 * PAGE as usize], 0).unwrap();
        let punch = |off: u64, len: u64| assert!(file.alone(off, len).unwrap().punches(off, len, || true));
        let read = |off: u64, len: usize| {
            let mut buf = vec![1; len];
            file.read_zero_filled(&mut buf, off).unwrap();
            let mut places = vec![1; len];
            let (one, two) = places.split_at_mut(len / 3);
            let place = |b: &mut [u8]| libc::iovec { iov_base: b.as_mut_ptr().cast(), iov_len: b.len() };
            // SAFETY: two buffers that are had alone.
            unsafe { crate::image::read_file_places(&file, &[place(one), place(two)], off).unwrap() };
            assert_eq!(buf, places);
            buf
        };
        punch(4096, 4096);
        punch(12288, 4096);
        assert_eq!(read(0, 20480), [[9; 4096], [0; 4096], [9; 4096], [0; 4096], [9; 4096]].concat());
        assert_eq!(read(5000, 100), [0; 100]);
        punch(8192, 4096);
        assert_eq!(file.pages.line().holes, BTreeMap::from([(4096, 16384)]));
        file.write_all_at(&[5; 512], 8192).unwrap();
        assert_eq!(read(4096, 12288), [&[0; 4096][..], &[5; 512], &[0; 7680]].concat());
        assert_eq!(file.pages.line().holes, BTreeMap::from([(4096, 8192), (8704, 16384)]));
        punch(0, 16 * PAGE);
        assert_eq!(file.pages.line().holes, BTreeMap::from([(0, 16 * PAGE)]));
        settled(identity(&file).unwrap());
        assert_eq!(read(0, 4096), [9; 4096]);
        // As many as are kept.
        file.pages.line().holes = (0..HOLES as u64).map(|i| (i * 8192, i * 8192 + 4096)).collect();
        assert!(!file.alone(0, 4096).unwrap().punches(0, 4096, || panic!("no more are punched")));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn what_is_refused_is_given_up_as_a_whole() {
        let (file, path) = file("refused");
        let write = file.alone(0, 1).unwrap();
        let done = without_waiting(|| {
            assert_eq!(file.write_all_at(&[1], 0).unwrap_err().kind(), ErrorKind::WouldBlock);
            assert!(file.write_all_at(&[1], 8 * PAGE).is_err(), "nor what is free");
        });
        assert!(done.is_none());
        drop(write);
        assert!(file.write_all_at(&[1], 0).is_ok(), "and then it may wait again");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn who_waits_is_let_in_in_turn() {
        let (file, path) = file("turn");
        let (tell, told) = channel();
        let waiting = |n| {
            while file.pages.line().waiting < n {
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        std::thread::scope(|threads| {
            let read = file.shared(0, 1).unwrap();
            let (file, for_write, for_read) = (&file, tell.clone(), tell.clone());
            threads.spawn(move || {
                let _write = file.alone(0, 1).unwrap();
                for_write.send("write").unwrap();
            });
            waiting(1);
            // One that comes later does not go before the write, though it could read beside the first.
            threads.spawn(move || {
                let _read = file.shared(0, 1).unwrap();
                for_read.send("read").unwrap();
            });
            waiting(2);
            assert!(told.try_recv().is_err());
            assert!(without_waiting(|| drop(file.alone(PAGE, 1))).is_some(), "other pages are free meanwhile");
            drop(read);
            assert_eq!([told.recv().unwrap(), told.recv().unwrap()], ["write", "read"]);
        });
        assert!(file.pages.line().all.is_empty());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn many_threads_never_meet_a_write() {
        let (file, path) = file("many");
        // Of each page: how many read it, or -1 for one that writes.
        let users: [AtomicI64; 16] = Default::default();
        std::thread::scope(|threads| {
            for t in 0..8u64 {
                let (file, users) = (&file, &users);
                threads.spawn(move || {
                    let mut rng = crate::fuzz::Rng::new(t + 1);
                    for _ in 0..20_000 {
                        let (from, alone) = (rng.below(16), rng.below(3) == 0);
                        let n = 1 + rng.below(4).min(15 - from);
                        let _held = file.hold(from * PAGE, n * PAGE, alone).unwrap();
                        let mine = &users[from as usize..(from + n) as usize];
                        for page in mine {
                            let before = if alone { page.swap(-1, SeqCst) } else { page.fetch_add(1, SeqCst) };
                            assert!(if alone { before == 0 } else { before >= 0 });
                        }
                        for page in mine {
                            page.fetch_add(if alone { 1 } else { -1 }, SeqCst);
                        }
                    }
                });
            }
        });
        std::fs::remove_file(path).unwrap();
    }
}
