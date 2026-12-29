//! The open file of a disk, and a lock on its pages.
//!
//! macOS shows a read what the drive had there before, even another file's data, while a write fills a hole at the same
//! place (seen on 26.6 and 27.3, with a C program too). So nothing reads a page of a disk's file while it is being
//! written or punched. Reads go on together, and what touches other pages does not wait.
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
        let _held = self.shared(off, buf.len() as u64)?;
        read_zero_filled(&self.file, buf, off)
    }

    pub fn write_all_at(&self, buf: &[u8], off: u64) -> io::Result<()> {
        let _held = self.alone(off, buf.len() as u64)?;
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
