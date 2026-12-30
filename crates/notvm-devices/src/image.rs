//! Disk images: raw files, and notvm's own copy-on-write format (`.ndisk`), which holds only what was written and
//! may sit on top of another image that it never changes.
//!
//! The format, little-endian: a header in the first cluster, then a table with one 64-bit entry for each cluster of
//! the disk, then the clusters. An entry is the file offset of the cluster's data, or [`ABSENT`] (read from the image
//! underneath, or zeros), or [`ZEROS`] (discarded).
//!
//! Like a drive with a write cache, an image keeps its new table entries in memory until a flush, which puts the data
//! on the disk first and the entries after it. What a crash loses had not been flushed.
//!
//! The format is picked by the file's name, never by looking inside: a guest can write anything it likes to a raw
//! disk, including a header that names a file of the host's.
use crate::disk_file::{self, DiskFile};
use crate::encrypted::{self, Encrypted};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, Error, ErrorKind};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

pub const EXTENSION: &str = "ndisk";
const MAGIC: &[u8; 8] = b"NOTVMDSK";
const VERSION: u32 = 1;
const CLUSTER: u64 = 64 << 10;
const ABSENT: u64 = 0;
const ZEROS: u64 = 1;
/// The table starts after the header's cluster.
const TABLE: u64 = CLUSTER;
/// Entries written to the table together.
const PAGE_ENTRIES: usize = 512;
/// The largest disk. Its table takes 128 KiB for every GiB, in memory, as soon as the image is opened.
pub(crate) const MAX_SIZE: u64 = 2 << 40;
/// Images under images.
const MAX_DEPTH: usize = 8;
const HOST_PAGE: u64 = 4096;
/// A table (8 bytes for each cluster of the disk) that is read in without the file being as long as it: 16 MiB, of a
/// disk of 128 GiB.
const FREE_TABLE: u64 = 16 << 20;

pub enum Image {
    Raw(DiskFile),
    Cow(Box<Cow>),
    /// Its cipher takes one thread at a time, also to read.
    Encrypted(Box<Mutex<Encrypted>>),
}

impl From<File> for Image {
    fn from(file: File) -> Image {
        Image::Raw(file.into())
    }
}

pub struct Cow {
    file: DiskFile,
    size: u64,
    table: Vec<u64>,
    /// Pages of the table that differ from the file's.
    dirty: BTreeSet<usize>,
    /// Where the next cluster goes if none is free.
    end: u64,
    free: Vec<u64>,
    /// Freed, but the table on disk may still point at them until the next flush.
    freed: Vec<u64>,
    /// Whether the file can be made longer without that taking room ([`tells_holes`]).
    holes: bool,
    /// The places of clusters in use that were found with a hole inside when the image was opened: 1.4.0 left some, and
    /// so does a program that copies files. None is made any more, as macOS shows old data where a hole is filled (see
    /// `disk_file`), and these are not filled either: the next write to such a cluster moves it to a new place.
    torn: BTreeSet<u64>,
    under: Option<Box<Image>>,
}

/// A flush of an `.ndisk` under way: the pages of its table as they were when it began, and the clusters that nothing
/// points at once those are on the disk. Between [`Image::begin_flush`] and [`Image::end_flush`] the disk can be read
/// and written: what is written meanwhile is for the next flush.
pub struct Flush {
    pages: Vec<(usize, Vec<u8>)>,
    freed: Vec<u64>,
    /// Why the pages are not to be written: the file is shorter than its table and could not be made longer.
    short: Option<ErrorKind>,
}

impl Flush {
    /// The data first, and then the entries that point at it. `file` is the image's ([`Image::table_file`]).
    ///
    /// Why the disk may be read, written and deallocated meanwhile, and a flush still covers all that was answered
    /// before it was asked for:
    /// - A write is answered once its data is in the file and the table in memory points at it, a deallocation once its
    ///   holes are punched and the table changed. All of that was so before `begin_flush` copied the pages, for a flush
    ///   that is asked for waits for one that begins later ([`crate::group_commit::GroupCommit`]).
    /// - So the first barrier begins after the data of every entry in the copied pages was written, and after every hole
    ///   that belongs to them. Holes and writes beside it are what macOS loses count over, so it is [`barrier`]'s rule
    ///   that decides how it is done: with the file mapped until its holes are settled, and once more if one was punched
    ///   beside it.
    /// - What changes meanwhile marks its page again, for the next flush. The room it lets go was perhaps still pointed
    ///   at by the pages written here, and is not used again before that next flush is over.
    pub fn write_out(&self, file: &File) -> io::Result<()> {
        barrier(file)?;
        if self.pages.is_empty() {
            return Ok(());
        }
        if let Some(why) = self.short {
            return Err(why.into());
        }
        for (page, bytes) in &self.pages {
            file.write_all_at(bytes, TABLE + (page * PAGE_ENTRIES) as u64 * 8)?;
        }
        barrier(file)
    }
}

/// Room in an `.ndisk` for whole clusters that are about to be written. The table does not point at it yet: the disk
/// reads as before, and a crash leaves it free, until [`Image::settle`] says that the data is there.
pub struct Room {
    first: usize,
    /// Where in the file each cluster goes.
    places: Vec<u64>,
}

/// What an image says about itself.
pub struct Info {
    pub size: u64,
    pub backing: Option<PathBuf>,
}

pub fn is_cow(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

/// Read until `buf` is full; anything past the end of the file reads as zeros.
pub(crate) fn read_zero_filled(file: &File, buf: &mut [u8], off: u64) -> io::Result<()> {
    let mut done = 0;
    while done < buf.len() {
        match file.read_at(&mut buf[done..], off + done as u64) {
            Ok(0) => break,
            Ok(n) => done += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    buf[done..].fill(0);
    Ok(())
}

/// Memory that the kernel reads a file into, or writes one from, with no buffer of ours between: pieces, in order.
/// The guest may touch it at the same time, so it is never had as a slice.
pub(crate) type Places = [libc::iovec];

pub(crate) fn places_len(places: &Places) -> usize {
    places.iter().map(|p| p.iov_len).sum()
}

/// `len` bytes of `places`, from byte `from` on.
pub(crate) fn cut(places: &Places, mut from: usize, mut len: usize) -> Vec<libc::iovec> {
    let mut out = Vec::with_capacity(places.len());
    for place in places {
        if from >= place.iov_len {
            from -= place.iov_len;
            continue;
        }
        let n = (place.iov_len - from).min(len);
        if n == 0 {
            break;
        }
        out.push(libc::iovec { iov_base: place.iov_base.wrapping_byte_add(from), iov_len: n });
        (from, len) = (0, len - n);
    }
    out
}

/// A copy of what is in `places`.
///
/// # Safety
/// Every place is memory of this process that stays mapped.
pub(crate) unsafe fn gather(places: &Places) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(places_len(places));
    for place in places {
        let at = out.len();
        // SAFETY: the caller's promise, and there is room for all of them.
        unsafe {
            std::ptr::copy_nonoverlapping(place.iov_base.cast::<u8>(), out.as_mut_ptr().add(at), place.iov_len);
            out.set_len(at + place.iov_len);
        }
    }
    out
}

/// # Safety
/// Every place is memory of this process that stays mapped and may be written.
unsafe fn zero_places(places: &Places) {
    for place in places {
        // SAFETY: the caller's promise.
        unsafe { std::ptr::write_bytes(place.iov_base.cast::<u8>(), 0, place.iov_len) };
    }
}

/// Call `transfer` (`preadv` or `pwritev`, which return how much they did) until all of `places` is done or it does
/// nothing more; returns how much was done.
fn transfer(places: &Places, transfer: impl Fn(&Places, usize) -> isize) -> io::Result<usize> {
    let len = places_len(places);
    let mut done = 0;
    while done < len {
        let rest;
        let left = if done == 0 {
            places
        } else {
            rest = cut(places, done, len - done);
            &rest
        };
        // No more pieces in one call than the system takes.
        match transfer(&left[..left.len().min(libc::IOV_MAX as usize)], done) {
            0 => break,
            n if n > 0 => done += n as usize,
            _ => match Error::last_os_error() {
                e if e.kind() == ErrorKind::Interrupted => {}
                e => return Err(e),
            },
        }
    }
    Ok(done)
}

/// As [`read_zero_filled`], into `places`.
///
/// # Safety
/// Every place is memory of this process that stays mapped and may be written.
pub(crate) unsafe fn read_file_places(file: &DiskFile, places: &Places, off: u64) -> io::Result<()> {
    let held = file.shared(off, places_len(places) as u64)?;
    let mut done = 0;
    for (from, to) in held.holes(off, places_len(places) as u64) {
        let (from, to) = ((from - off) as usize, (to - off) as usize);
        // SAFETY: the caller's promise; `cut` stays inside the places.
        unsafe {
            if done < from {
                read_places(file, &cut(places, done, from - done), off + done as u64)?;
            }
            zero_places(&cut(places, from, to - from));
        }
        done = to;
    }
    // SAFETY: as above.
    unsafe {
        match done {
            0 => read_places(file, places, off),
            _ if done == places_len(places) => Ok(()),
            _ => read_places(file, &cut(places, done, places_len(places) - done), off + done as u64),
        }
    }
}

/// [`read_file_places`] for who has the pages.
///
/// # Safety
/// As there.
unsafe fn read_places(file: &File, places: &Places, off: u64) -> io::Result<()> {
    let done = transfer(places, |left, done| {
        let at = (off + done as u64) as libc::off_t;
        // SAFETY: an open descriptor; the places are the caller's promise.
        unsafe {
            match left {
                [one] => libc::pread(file.as_raw_fd(), one.iov_base, one.iov_len, at),
                _ => libc::preadv(file.as_raw_fd(), left.as_ptr(), left.len() as i32, at),
            }
        }
    })?;
    let len = places_len(places);
    if done < len {
        // SAFETY: a part of what the caller promised.
        unsafe { zero_places(&cut(places, done, len - done)) };
    }
    Ok(())
}

/// Write `places` at `off`, all of it.
///
/// # Safety
/// Every place is memory of this process that stays mapped.
pub(crate) unsafe fn write_places(file: &DiskFile, places: &Places, off: u64) -> io::Result<()> {
    let held = file.alone(off, places_len(places) as u64)?;
    // Known also if it fails half way.
    let reached = std::cell::Cell::new(0);
    let done = transfer(places, |left, done| {
        reached.set(done);
        let at = (off + done as u64) as libc::off_t;
        // SAFETY: an open descriptor; the places are the caller's promise.
        unsafe {
            match left {
                [one] => libc::pwrite(file.as_raw_fd(), one.iov_base, one.iov_len, at),
                _ => libc::pwritev(file.as_raw_fd(), left.as_ptr(), left.len() as i32, at),
            }
        }
    });
    held.wrote(off, done.as_ref().map_or(reached.get(), |&done| done) as u64);
    let done = done?;
    if done < places_len(places) {
        return Err(ErrorKind::WriteZero.into());
    }
    Ok(())
}

/// Whether [`write_at`] would do more with these than write them: they fill only a part of a block, or they begin
/// with zeros, which may lie over a hole.
///
/// # Safety
/// Every place is memory of this process that stays mapped.
unsafe fn needs_a_look(places: &Places, off: u64) -> bool {
    let len = places_len(places);
    if !off.is_multiple_of(HOST_PAGE) || !(len as u64).is_multiple_of(HOST_PAGE) {
        return true;
    }
    let mut start = [0u8; 128];
    if len < HOLE_WORTH {
        return false;
    }
    let mut at = 0;
    for piece in cut(places, 0, start.len()) {
        // SAFETY: the caller's promise; `cut` gives no more than there is room for.
        unsafe { std::ptr::copy_nonoverlapping(piece.iov_base.cast::<u8>(), start[at..].as_mut_ptr(), piece.iov_len) };
        at += piece.iov_len;
    }
    all_zeros(&start)
}

/// [`Image::write_places`] of a raw disk.
///
/// # Safety
/// Every place is memory of this process that stays mapped.
pub(crate) unsafe fn write_file_places(file: &DiskFile, places: &Places, off: u64) -> Option<io::Result<()>> {
    // SAFETY: the caller's promise, passed on.
    unsafe { (!needs_a_look(places, off)).then(|| write_places(file, places, off)) }
}

/// The next offset at or after `off` that is not in a hole of the file.
pub(crate) fn next_in_file(file: &File, off: u64) -> io::Result<Option<u64>> {
    let Ok(from) = libc::off_t::try_from(off) else { return Ok(None) };
    // SAFETY: an open descriptor. Every other access to the file is at an explicit offset, so moving it is harmless.
    let at = unsafe { libc::lseek(file.as_raw_fd(), from, libc::SEEK_DATA) };
    if at >= 0 {
        return Ok(Some(at as u64));
    }
    match Error::last_os_error() {
        e if e.raw_os_error() == Some(libc::ENXIO) => Ok(None),
        // A filesystem that cannot tell: everything up to the end may be data.
        e if e.raw_os_error() == Some(libc::EINVAL) => Ok((off < file.metadata()?.len()).then_some(off)),
        e => Err(e),
    }
}

/// Which of the clusters that begin at `used` in the file have a hole inside.
fn torn(file: &File, used: &BTreeSet<u64>) -> io::Result<BTreeSet<u64>> {
    let (mut torn, length) = (BTreeSet::new(), file.metadata()?.len());
    let mut at = used.first().copied().unwrap_or(length);
    while at < length {
        // SAFETY: an open descriptor. As in `next_in_file`, moving its offset is harmless.
        let hole = unsafe { libc::lseek(file.as_raw_fd(), at as libc::off_t, libc::SEEK_HOLE) };
        let Some(hole) = u64::try_from(hole).ok().filter(|&hole| hole < length) else { break };
        let data = next_in_file(file, hole)?.unwrap_or(length);
        torn.extend(used.range(hole / CLUSTER * CLUSTER..data));
        at = data.max(hole + 1);
    }
    Ok(torn)
}

/// Have what was written so far reach the drive before anything written later. Waiting for the drive's own cache too
/// (`F_FULLFSYNC`) takes tens of milliseconds each time; macOS offers the barrier for this.
///
/// Reads, writes and holes may go on beside it, of an `.ndisk` too ([`Flush::write_out`]). It covers every write and
/// every hole that was done when it began; what is done meanwhile is for the next one.
pub(crate) fn barrier(file: &File) -> io::Result<()> {
    #[cfg(test)]
    let watched = Watched::begins(file);
    let done = barrier_begun(file, Instant::now(), plain_barrier);
    #[cfg(test)]
    if let Some(watched) = watched.filter(|_| done.is_ok()) {
        watched.done();
    }
    done
}

/// `barrier` is [`plain_barrier`], but for a test that has something happen beside it.
fn barrier_begun(file: &File, begun: Instant, barrier: impl Fn(&File) -> io::Result<()>) -> io::Result<()> {
    let id = identity(file)?;
    let settled = || punched().get(&id) == Some(&Holes::default());
    if settled() {
        barrier(file)?;
        // A hole that was punched beside it may have made it leave something out that was written before both. What
        // begins now, with the file mapped, puts that on the drive.
        if settled() {
            return Ok(());
        }
    }
    {
        let untold = untold(id);
        let _untold = untold.read().unwrap_or_else(|e| e.into_inner());
        let mapped = Mapped::new(file);
        barrier(file)?;
        if let Err(e) = mapped {
            // On APFS it may have left something out, and `F_FULLFSYNC` would too (see `Mapped`). The holes stay
            // unsettled, so the next one maps the file again. Elsewhere a barrier is as good as it is.
            return if tells_holes(file) { Err(e) } else { Ok(()) };
        }
    }
    let mut punched = punched();
    let holes = punched.entry(id).or_default();
    // A hole punched since then, or shortly before, may have met something that ends only now.
    if holes.last.is_some_and(|last| last + SETTLED <= begun) {
        holes.last = None;
    }
    // Those that were punched as long ago. What was under way beside them is over, and with the file mapped all of it is
    // on the drive now, whatever was punched elsewhere since.
    if let Some(before) = begun.checked_sub(SETTLED) {
        disk_file::settled(id, before);
    }
    Ok(())
}

fn plain_barrier(file: &File) -> io::Result<()> {
    let barrier = || {
        // SAFETY: an open descriptor, and a command that takes no argument.
        match unsafe { libc::fcntl(file.as_raw_fd(), libc::F_BARRIERFSYNC) } {
            -1 => Err(Error::last_os_error()),
            _ => Ok(()),
        }
    };
    barrier_or(barrier, || file.sync_all())
}

/// Not every file system has barriers: only where there is none, `sync`. An error of the drive is returned, for it may
/// be told only once, and `sync` would then say that all is well.
fn barrier_or(barrier: impl Fn() -> io::Result<()>, sync: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    loop {
        match barrier() {
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e)
                if matches!(
                    e.raw_os_error(),
                    Some(libc::ENOTTY | libc::ENOTSUP | libc::EOPNOTSUPP | libc::EINVAL | libc::ENOSYS)
                ) =>
            {
                return sync()
            }
            done => return done,
        }
    }
}

/// For tests of what a loss of power leaves: told of every barrier of a file, before it begins and once it is over.
#[cfg(test)]
pub(crate) trait Watch: Send + Sync {
    /// The barrier's number, which is given to [`Watch::done`].
    fn begins(&self) -> u64;
    fn done(&self, number: u64);
}

#[cfg(test)]
type Watches = Vec<((u64, u64), std::sync::Arc<dyn Watch>)>;

#[cfg(test)]
static WATCHES: Mutex<Watches> = Mutex::new(Vec::new());

/// Have `watch` told of the barriers of `file`, however it is opened, until what this returns is dropped.
#[cfg(test)]
pub(crate) fn watch(file: &File, watch: std::sync::Arc<dyn Watch>) -> impl Drop {
    struct Until((u64, u64));
    impl Drop for Until {
        fn drop(&mut self) {
            WATCHES.lock().unwrap().retain(|w| w.0 != self.0);
        }
    }
    let of = file.metadata().map(|m| (m.dev(), m.ino())).unwrap();
    WATCHES.lock().unwrap().push((of, watch));
    Until(of)
}

/// A barrier that is watched.
#[cfg(test)]
struct Watched(std::sync::Arc<dyn Watch>, u64);

#[cfg(test)]
impl Watched {
    fn begins(file: &File) -> Option<Watched> {
        let of = file.metadata().map(|m| (m.dev(), m.ino())).ok()?;
        let watch = WATCHES.lock().unwrap().iter().find(|w| w.0 == of)?.1.clone();
        let number = watch.begins();
        Some(Watched(watch, number))
    }

    fn done(self) {
        self.0.done(self.1);
    }
}

/// A page of a file in this process's memory, which nobody looks at: with it a barrier puts all of the file on the
/// drive.
///
/// macOS (seen on 26.6) can lose count of what is still to be written of a file, when some threads read and write it
/// while others punch holes in it and wait for barriers. Reads show what was written, but the barrier, and even
/// `F_FULLFSYNC`, says that it is on the drive when it is not: a clone of the file is without it, and so is the file
/// itself after a loss of power. For a file that is mapped and may be written that way, it goes through all that is in
/// memory instead, and what was left out before is written too.
struct Mapped(*mut libc::c_void);

/// No longer than any page of the Mac's.
const MAPPED: usize = 4096;

/// How long after a hole was punched the barriers still map the file, which takes time when much of it is in memory:
/// longer than any read or write takes that was under way beside it.
const SETTLED: Duration = Duration::from_secs(1);

/// A file's device and number.
pub(crate) type Identity = (u64, u64);

/// The holes that are punched in a file. Without any, a barrier has put all of it on the drive.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Holes {
    /// How many are being punched now, which for a large one can take longer than [`SETTLED`].
    under_way: usize,
    /// When the last one was done or begun, or `None` if a barrier has since put all of the file on the drive.
    last: Option<Instant>,
}

/// The holes of each file. One that is not in here may have been left by a program that punched some.
static PUNCHED: Mutex<BTreeMap<Identity, Holes>> = Mutex::new(BTreeMap::new());

fn punched() -> std::sync::MutexGuard<'static, BTreeMap<Identity, Holes>> {
    PUNCHED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Know nothing of a file that is opened again: while it was closed another program may have punched holes in it, or its
/// number may have gone to another file.
fn forget_settled(file: &File) {
    if let Ok(id) = identity(file) {
        let mut punched = punched();
        if punched.get(&id) == Some(&Holes::default()) {
            punched.remove(&id);
        }
    }
}

/// Before the first read of a disk that is opened to be written to: whoever had it before may have been killed right
/// after it punched holes, and nobody remembers them (see `disk_file`). What it had under way ended with it.
fn settle_opened(file: &File) -> io::Result<()> {
    // SAFETY: an open descriptor, and a question that takes no argument.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) } & libc::O_ACCMODE != libc::O_RDWR {
        return Ok(());
    }
    match barrier(file) {
        // A machine can start with its volume full; the guest is told once it writes.
        Err(e) if e.kind() == ErrorKind::StorageFull => Ok(()),
        done => done,
    }
}

/// A hole that is being punched, from before it is until after (see [`Mapped`]).
struct Punching(Identity);

impl Punching {
    fn new(id: Identity) -> Punching {
        let mut punched = punched();
        let holes = punched.entry(id).or_default();
        holes.under_way += 1;
        holes.last = Some(Instant::now());
        Punching(id)
    }
}

impl Drop for Punching {
    fn drop(&mut self) {
        let mut punched = punched();
        let holes = punched.entry(self.0).or_default();
        holes.under_way = holes.under_way.saturating_sub(1);
        holes.last = Some(Instant::now());
    }
}

/// For each file, what is held while it is [`Mapped`], for then it says that it has no holes, and alone by who asks for
/// them. One for each, so that a slow drive's barrier holds up no write to another disk.
static UNTOLD: Locks = Mutex::new(BTreeMap::new());

/// A lock for each file.
type Locks = Mutex<BTreeMap<Identity, Arc<RwLock<()>>>>;

fn lock_of(id: Identity, locks: &Locks) -> Arc<RwLock<()>> {
    locks.lock().unwrap_or_else(|e| e.into_inner()).entry(id).or_default().clone()
}

fn untold(id: Identity) -> Arc<RwLock<()>> {
    lock_of(id, &UNTOLD)
}

pub(crate) fn identity(file: &File) -> io::Result<Identity> {
    file.metadata().map(|m| (m.dev(), m.ino()))
}

impl Mapped {
    fn new(file: &File) -> io::Result<Mapped> {
        // Only a shared mapping of a file open for writing counts, though it is only for reading.
        let (read, shared) = (libc::PROT_READ, libc::MAP_SHARED);
        // SAFETY: a new mapping of an open file, wherever there is room for it.
        let at = unsafe { libc::mmap(std::ptr::null_mut(), MAPPED, read, shared, file.as_raw_fd(), 0) };
        if at == libc::MAP_FAILED {
            return Err(Error::last_os_error());
        }
        Ok(Mapped(at))
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        // SAFETY: the mapping that `new` made, which nothing else knows of.
        unsafe { libc::munmap(self.0, MAPPED) };
    }
}

/// The furthest past a file's end that a write may begin with [`reach`] leaving the file as it is.
const SHORT_GAP: u64 = 1 << 20;

/// Before a write of `len` bytes at `off`: make the file reach to the end of it, if it begins far past the file's end.
///
/// Such a write leaves a hole in front of it only as long as APFS holds no room that it set aside behind the old end.
/// If it does, the one call fills everything in between with zeros. Nothing can stop that, not even ending the program,
/// and the hundreds of gigabytes in front of the end of a large disk took a whole Mac down. A file that was made longer
/// first has a hole there either way.
///
/// Nothing else may be making the file longer at the same time: what it wrote past `off + len` would be cut off.
pub(crate) fn reach(file: &File, off: u64, len: u64) -> io::Result<()> {
    if off.saturating_sub(file.metadata()?.len()) <= SHORT_GAP {
        return Ok(());
    }
    file.set_len(off.saturating_add(len))
}

/// Make `file` `length` bytes long if it is shorter, so that no write up to there is past its end (see [`reach`]). It
/// takes no room. Only on APFS: elsewhere a file has no holes, and all of it would be set aside.
pub(crate) fn lengthen(file: &File, length: u64) -> io::Result<()> {
    if file.metadata()?.len() < length && tells_holes(file) {
        file.set_len(length)?;
    }
    Ok(())
}

/// Give the whole host blocks inside `[off, off+len)` back to the host, where its filesystem can.
/// Whether there was such a block and the file system did.
pub(crate) fn punch(file: &DiskFile, off: u64, len: u64) -> bool {
    let Ok(meta) = file.metadata() else { return false };
    let (file_len, id) = (meta.len(), (meta.dev(), meta.ino()));
    let start = off.next_multiple_of(HOST_PAGE);
    let end = off.saturating_add(len).min(file_len) / HOST_PAGE * HOST_PAGE;
    // Before `Punching`: what is not punched puts off no settling.
    if start >= end || file.full_of_holes() {
        return false;
    }
    let hole = libc::fpunchhole_t {
        fp_flags: 0,
        reserved: 0,
        fp_offset: start as libc::off_t,
        fp_length: (end - start) as libc::off_t,
    };
    let Ok(held) = file.alone(start, end - start) else { return false };
    let _punching = Punching::new(id);
    // SAFETY: the structure is the one this request takes, and the descriptor is open.
    let done = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_PUNCHHOLE, &hole) == 0 };
    if done {
        held.punched(start, end - start);
    }
    done
}

/// Whether the file system of `file` says truly where the file has holes. Only of APFS is that taken for granted: a
/// hole that is not one would lose a write.
fn tells_holes(file: &File) -> bool {
    let mut volume = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: an open descriptor, and room for what is asked.
    if unsafe { libc::fstatfs(file.as_raw_fd(), volume.as_mut_ptr()) } != 0 {
        return false;
    }
    // SAFETY: filled by the call above, and all zeros before it.
    let volume = unsafe { volume.assume_init() };
    volume.f_fstypename.iter().map(|&c| c as u8).take_while(|&c| c != 0).eq(*b"apfs")
}

fn all_zeros(buf: &[u8]) -> bool {
    buf.chunks(128).all(|chunk| chunk.iter().fold(0, |any, &byte| any | byte) == 0)
}

/// Whether all of `[off, off+len)` is inside the file and in a hole of it.
///
/// This waits for a barrier that has the file mapped only where there is nothing but zeros that are not known to be a
/// hole. Most of what is asked about holds something else.
fn is_hole(file: &File, off: u64, len: u64) -> bool {
    is_hole_unless_untold(file, off, len).unwrap_or_else(|| {
        let Ok(id) = identity(file) else { return false };
        let untold = untold(id);
        let _told = untold.write().unwrap_or_else(|e| e.into_inner());
        says_hole(file, off, len)
    })
}

/// As [`is_hole`], without waiting: `None` for zeros that may be a hole, of which a barrier under way keeps the file from
/// telling.
fn is_hole_unless_untold(file: &File, off: u64, len: u64) -> Option<bool> {
    let (Some(end), Ok(id)) = (off.checked_add(len), identity(file)) else { return Some(false) };
    let untold = untold(id);
    if let Ok(_told) = untold.try_write() {
        return Some(says_hole(file, off, len));
    }
    // A mapped file says "data" of its holes, but never "hole" of its data.
    if says_hole(file, off, len) {
        return Some(true);
    }
    if reads_as_zeros(file, off, end) {
        None
    } else {
        Some(false)
    }
}

/// Whether the file says that it has a hole there.
fn says_hole(file: &File, off: u64, len: u64) -> bool {
    let end = off.saturating_add(len);
    // Data is the usual answer, so that is asked first.
    next_in_file(file, off).is_ok_and(|data| data.is_none_or(|data| data >= end))
        && tells_holes(file)
        && file.metadata().is_ok_and(|m| end <= m.len())
}

/// Whether there is nothing but zeros in `[off, end)`, read only up to the first piece that has something else. It does
/// not wait for a write that is under way there: what it may see of one is not zeros, and then they are written.
fn reads_as_zeros(file: &File, off: u64, end: u64) -> bool {
    let mut piece = [0; HOST_PAGE as usize];
    (off..end).step_by(piece.len()).all(|at| {
        let piece = &mut piece[..(end - at).min(HOST_PAGE) as usize];
        read_zero_filled(file, piece, at).is_ok() && all_zeros(piece)
    })
}

/// The shortest write that is worth asking the file system about: where the holes are is told to one thread at a time,
/// which for a small write takes as long as writing it, and beside a barrier it can take as long as that does (see
/// [`is_hole`]). What fills a new disk with zeros writes far more at once.
pub(crate) const HOLE_WORTH: usize = 16 << 10;

/// Write `buf` at `off`. Zeros over a hole are there already, and writing them would only take up room.
pub(crate) fn write_at(file: &DiskFile, buf: &[u8], off: u64) -> io::Result<()> {
    write_unless(is_hole, file, buf, off)
}

/// As [`write_at`], for who holds something that others wait for: it does not wait for a barrier under way. Zeros that
/// may lie over a hole, but are not known to, are written.
fn write_at_once(file: &DiskFile, buf: &[u8], off: u64) -> io::Result<()> {
    write_unless(|file, off, len| is_hole_unless_untold(file, off, len) == Some(true), file, buf, off)
}

fn write_unless(is_hole: impl Fn(&File, u64, u64) -> bool, file: &DiskFile, buf: &[u8], off: u64) -> io::Result<()> {
    // Its beginning tells most data from zeros. All of it is read before the question, which may have to wait.
    let blank = buf.len() >= HOLE_WORTH && all_zeros(buf);
    if blank && is_hole(file, off, buf.len() as u64) {
        return Ok(());
    }
    if off.is_multiple_of(HOST_PAGE) && (buf.len() as u64).is_multiple_of(HOST_PAGE) {
        return file.write_all_at(buf, off);
    }
    write_part_of_a_block(file, buf, off)
}

/// Held by writes that begin or end inside a host block. One into a hole has it alone: if it fails it punches blocks
/// it does not fill, which no other such write must be in. The others, which punch nothing, share it. One for each
/// file, so that no disk waits for another.
static PART_WRITES: Locks = Mutex::new(BTreeMap::new());

/// A write that fills only part of its first or last block. On APFS with the disk full, such a write into a hole can
/// fail and leave bytes nobody wrote in the rest of the block: the block is made a hole again, so that it reads as the
/// zeros it did.
fn write_part_of_a_block(file: &DiskFile, buf: &[u8], off: u64) -> io::Result<()> {
    let end = off.saturating_add(buf.len() as u64);
    let block = |at: u64| at / HOST_PAGE * HOST_PAGE;
    let holes = || {
        // A barrier takes long, and is not to be waited for. A block of zeros that may be a hole counts as one: it can be
        // made one without anybody seeing a difference.
        let hole = |at| is_hole_unless_untold(file, at, HOST_PAGE).unwrap_or(true);
        let was_hole = |part: bool, at: u64| (part && hole(at)).then_some(at);
        let first = was_hole(!off.is_multiple_of(HOST_PAGE) || end < off + HOST_PAGE, block(off));
        let last = block(end.saturating_sub(1));
        [first, was_hole(!end.is_multiple_of(HOST_PAGE) && last != block(off), last)]
    };
    let part_writes = lock_of(identity(file)?, &PART_WRITES);
    {
        let _shared = part_writes.read().unwrap_or_else(|e| e.into_inner());
        if holes() == [None, None] {
            return file.write_all_at(buf, off);
        }
    }
    let _alone = part_writes.write().unwrap_or_else(|e| e.into_inner());
    // Looked at again: another may have filled them meanwhile, and then they are not to be punched.
    let found = holes();
    let written = file.write_all_at(buf, off);
    // If it was not to wait (`disk_file::without_waiting`), nothing was written, and another may be filling them.
    if written.as_ref().is_err_and(|e| e.kind() != ErrorKind::WouldBlock) {
        for at in found.into_iter().flatten() {
            punch(file, at, HOST_PAGE);
        }
    }
    written
}

/// Write zeros over `[off, end)`, leaving alone what is a hole already. If this is not to `wait` for a barrier under
/// way, only what the file calls a hole meanwhile: a mapped one says "data" of its holes, and those are filled.
fn zero_data(file: &DiskFile, off: u64, end: u64, wait: bool) -> io::Result<()> {
    let mut zeros = Vec::new();
    let holes = tells_holes(file);
    let untold = untold(identity(file)?);
    let mut at = off;
    while at < end {
        let mut to = end;
        if holes {
            let _told = match wait {
                true => Some(untold.write().unwrap_or_else(|e| e.into_inner())),
                false => untold.try_write().ok(),
            };
            let Some(data) = next_in_file(file, at)?.filter(|&data| data < end) else { break };
            at = data;
            // SAFETY: an open descriptor. As in `next_in_file`, moving its offset is harmless.
            let hole = unsafe { libc::lseek(file.as_raw_fd(), at as libc::off_t, libc::SEEK_HOLE) };
            if hole > 0 && hole as u64 > at {
                to = end.min(hole as u64);
            }
        }
        while at < to {
            let n = (to - at).min(1 << 20);
            zeros.resize(zeros.len().max(n as usize), 0);
            file.write_all_at(&zeros[..n as usize], at)?;
            at += n;
        }
    }
    Ok(())
}

/// Make `len` bytes at `off` read as zeros. With `deallocate` their whole host blocks are given back where the file
/// system can; what is left is written over with zeros, and what was a hole stays one. The file does not get longer:
/// past its end everything reads as zeros already.
pub(crate) fn zero_range(file: &DiskFile, off: u64, len: u64, deallocate: bool) -> io::Result<()> {
    let end = off.saturating_add(len).min(file.metadata()?.len());
    let (start, stop) = (off.next_multiple_of(HOST_PAGE), end / HOST_PAGE * HOST_PAGE);
    if deallocate && start < stop && punch(file, start, stop - start) {
        zero_data(file, off, start, true)?;
        return zero_data(file, stop, end, true);
    }
    zero_data(file, off, end, true)
}

fn invalid(what: &str) -> Error {
    Error::new(ErrorKind::InvalidData, what.to_string())
}

/// The backing file's length and time of last change, to notice that it was written to since.
fn stamp(path: &Path) -> io::Result<(u64, i64)> {
    let meta = std::fs::metadata(path)?;
    Ok((meta.len(), meta.mtime()))
}

struct Header {
    size: u64,
    backing: Option<PathBuf>,
    backing_stamp: (u64, i64),
}

impl Header {
    fn read(file: &File) -> io::Result<Header> {
        let mut h = vec![0; HOST_PAGE as usize];
        read_zero_filled(file, &mut h, 0)?;
        let u32_at = |at: usize| u32::from_le_bytes(h[at..at + 4].try_into().unwrap());
        let u64_at = |at: usize| u64::from_le_bytes(h[at..at + 8].try_into().unwrap());
        if &h[..8] != MAGIC || u32_at(8) != VERSION || u32_at(12) as u64 != CLUSTER {
            return Err(invalid("not a notvm disk image of a version this notvm reads"));
        }
        let size = u64_at(16);
        if size == 0 || size > MAX_SIZE || !size.is_multiple_of(512) {
            return Err(invalid("the image's size is not believable"));
        }
        // The table of a disk this large is read whole into memory when it is opened. An image that `create` made has
        // a file as long as its table (sparse), so one that claims a large disk and is much shorter is a header of
        // nothing, which must not make a machine allocate hundreds of megabytes.
        let table = clusters(size) as u64 * 8;
        if table > FREE_TABLE && file.metadata()?.len() < TABLE + table {
            return Err(invalid("the image is shorter than the table of the disk it says it holds"));
        }
        let length = u32_at(40) as usize;
        let backing = match h.get(44..44 + length) {
            Some([]) => None,
            Some(name) => Some(PathBuf::from(std::str::from_utf8(name).map_err(|_| invalid("bad backing name"))?)),
            None => return Err(invalid("bad backing name")),
        };
        // A whole path is for `open` to judge, which knows where the image is.
        if backing.as_deref().is_some_and(|name| !name.is_absolute() && !keeps_to_bundle(name)) {
            return Err(refused_name());
        }
        Ok(Header { size, backing, backing_stamp: (u64_at(24), u64_at(32) as i64) })
    }

    fn write(&self, file: &File) -> io::Result<()> {
        let name = self.backing.as_ref().map_or("", |p| p.to_str().unwrap_or(""));
        if self.backing.is_some() && name.is_empty() || 44 + name.len() > HOST_PAGE as usize {
            return Err(invalid("the backing file's path is too long or not text"));
        }
        let mut h = Vec::with_capacity(44 + name.len());
        h.extend_from_slice(MAGIC);
        h.extend_from_slice(&VERSION.to_le_bytes());
        h.extend_from_slice(&(CLUSTER as u32).to_le_bytes());
        h.extend_from_slice(&self.size.to_le_bytes());
        h.extend_from_slice(&self.backing_stamp.0.to_le_bytes());
        h.extend_from_slice(&self.backing_stamp.1.to_le_bytes());
        h.extend_from_slice(&(name.len() as u32).to_le_bytes());
        h.extend_from_slice(name.as_bytes());
        file.write_all_at(&h, 0)
    }
}

/// Whether a backing file's name is a relative one this tool writes: a name beside the image, or inside a folder
/// beside it. Not one that climbs out of the folder of the image, and not a whole path (see [`may_name`]): an image
/// that came from someone else could have it read any file of the Mac as its lower layer.
fn keeps_to_bundle(name: &Path) -> bool {
    use std::path::Component;
    name.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// The folder where the Mac app keeps its machines' disks, as `HOME` says. Only a test chooses another.
fn library() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(chosen) = LIBRARY.with(|l| l.borrow().clone()) {
        return Some(chosen);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute())?;
    home.join("Library/Application Support/notvm").canonicalize().ok()
}

#[cfg(test)]
thread_local! {
    static LIBRARY: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Whether an image in the folder `dir` may name the file `name` by a whole path. The one place where it may is the
/// library of the app, which makes copies of its machines' disks with such names: both the image and the disk
/// underneath must be inside `library`, the file must be named like a disk, and the name must not climb or lead
/// through a link out of it. Everywhere else a name is relative (see [`keeps_to_bundle`]), so that an image someone
/// else made, which could have any name in its header, cannot make the guest read a file it was not given.
fn may_name(dir: &Path, name: &Path, library: Option<&Path>) -> bool {
    use std::path::Component;
    let Some(library) = library else { return false };
    let is_disk = name
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["img", "raw", "ndisk"].iter().any(|disk| e.eq_ignore_ascii_case(disk)));
    let plain = name.is_absolute() && name.components().all(|c| matches!(c, Component::RootDir | Component::Normal(_)));
    plain
        && is_disk
        && dir.canonicalize().is_ok_and(|dir| dir.starts_with(library))
        && name.canonicalize().is_ok_and(|real| real.starts_with(library) && real.is_file())
}

/// The error for a name that is not allowed.
fn refused_name() -> Error {
    invalid(
        "the image names a file underneath it that is not beside it (a whole path is only taken for images in notvm's \
         own library folder)",
    )
}

/// Whether the image at `path` may sit on `name`, as its header says.
fn backing_allowed(path: &Path, name: &Path) -> bool {
    keeps_to_bundle(name) || {
        let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        may_name(dir, name, library().as_deref())
    }
}

/// A backing file named in an image is found from the image's own directory.
fn beside(image: &Path, name: &Path) -> PathBuf {
    image.parent().map_or_else(|| name.to_path_buf(), |dir| dir.join(name))
}

pub fn info(path: &Path) -> io::Result<Info> {
    let file = File::open(path)?;
    if encrypted::is_encrypted(path) {
        return Ok(Info { size: encrypted::size_of(&file)?, backing: None });
    }
    if !is_cow(path) {
        return Ok(Info { size: file.metadata()?.len(), backing: None });
    }
    let header = Header::read(&file)?;
    if header.backing.as_deref().is_some_and(|name| !backing_allowed(path, name)) {
        return Err(refused_name());
    }
    Ok(Info { size: header.size, backing: header.backing })
}

/// Make a new, empty image of `size` bytes at `path`, on top of `backing` if one is given. `backing` is stored as it
/// is written, so a relative one is found from `path`'s directory.
pub fn create(path: &Path, size: u64, backing: Option<&Path>) -> io::Result<()> {
    if !is_cow(path) {
        return Err(invalid("the name of a notvm disk image ends in .ndisk"));
    }
    if size == 0 || size > MAX_SIZE {
        return Err(invalid("the size must be between 1 byte and 2 TiB"));
    }
    if backing.is_some_and(|name| !backing_allowed(path, name)) {
        return Err(invalid(
            "the image underneath is to be beside this one (or in a folder beside it), or both in notvm's library folder",
        ));
    }
    let backing_stamp = match backing {
        Some(b) => stamp(&beside(path, b))?,
        None => (0, 0),
    };
    let size = size.next_multiple_of(CLUSTER);
    // What the guest writes is the user's: nobody else's to read.
    let file = File::options().write(true).create_new(true).mode(0o600).open(path)?;
    let header = Header { size, backing: backing.map(Path::to_path_buf), backing_stamp };
    let written = header.write(&file).and_then(|()| file.set_len(data_start(size)));
    if written.is_err() {
        let _ = std::fs::remove_file(path);
    }
    written
}

/// Make the disk in the image at `path` hold `size` bytes, which must be more than it holds now. What the disk held
/// stays as it was; the new part reads as zeros, or as the image underneath has it. `file` is the image, open for
/// writing and held by nobody else.
///
/// The table grows into the clusters after it, so those move to the end of the file first. At every step the file on
/// the drive is a whole image: the old one until the header says the new size, the new one after.
pub fn grow(file: &File, size: u64) -> io::Result<()> {
    let header = Header::read(file)?;
    let size = size.next_multiple_of(CLUSTER);
    if size <= header.size {
        return Err(invalid("a disk can only be made bigger"));
    }
    if size > MAX_SIZE {
        return Err(invalid("the size must be at most 2 TiB"));
    }
    let mut bytes = vec![0; clusters(header.size) * 8];
    read_zero_filled(file, &mut bytes, TABLE)?;
    let mut table: Vec<u64> = bytes.as_chunks::<8>().0.iter().map(|&e| u64::from_le_bytes(e)).collect();
    let (old_start, new_start) = (data_start(header.size), data_start(size));
    let length = file.metadata()?.len();
    let mut end = length.max(new_start).next_multiple_of(CLUSTER);
    let mut cluster = vec![0; CLUSTER as usize];
    let mut moved = false;
    for entry in table.iter_mut().filter(|e| (old_start..new_start).contains(*e)) {
        read_zero_filled(file, &mut cluster, *entry)?;
        // The new table may be far longer than the file.
        reach(file, end, CLUSTER)?;
        file.write_all_at(&cluster, end)?;
        *entry = end;
        end += CLUSTER;
        moved = true;
    }
    if moved {
        barrier(file)?;
        let bytes: Vec<u8> = table.iter().flat_map(|e| e.to_le_bytes()).collect();
        file.write_all_at(&bytes, TABLE)?;
        barrier(file)?;
    }
    // The new entries say "nothing written here": what was in their place has moved, and past the old end of the
    // file there was nothing.
    let new_entries = TABLE + table.len() as u64 * 8;
    let used = length.clamp(new_entries, TABLE + clusters(size) as u64 * 8);
    let zeros = vec![0; CLUSTER as usize];
    for at in (new_entries..used).step_by(CLUSTER as usize) {
        file.write_all_at(&zeros[..(used - at).min(CLUSTER) as usize], at)?;
    }
    if file.metadata()?.len() < new_start {
        file.set_len(new_start)?;
    }
    barrier(file)?;
    Header { size, ..header }.write(file)?;
    file.sync_all()
}

fn clusters(size: u64) -> usize {
    size.div_ceil(CLUSTER) as usize
}

fn data_start(size: u64) -> u64 {
    (TABLE + clusters(size) as u64 * 8).next_multiple_of(CLUSTER)
}

/// An encrypted disk, this thread's until it lets go. One that panicked leaves nothing half done that the next
/// would trip over: the lock is taken all the same.
fn cipher(disk: &Mutex<Encrypted>) -> std::sync::MutexGuard<'_, Encrypted> {
    disk.lock().unwrap_or_else(|e| e.into_inner())
}

impl Image {
    /// Open `path` for reading and writing. `file` is the open (and locked) file, which may be a copy of the one at
    /// `path`; a backing file is looked for beside `path`.
    pub fn open(file: File, path: &Path) -> io::Result<Image> {
        Image::open_at_depth(file, path, 0)
    }

    /// As [`Image::open`], with the key of an encrypted disk (`.nenc`), which only the disk itself can have: one is
    /// never found underneath another image.
    pub fn open_with(file: File, path: &Path, key: Option<&encrypted::DataKey>) -> io::Result<Image> {
        match key {
            Some(key) if encrypted::is_encrypted(path) => {
                forget_settled(&file);
                settle_opened(&file)?;
                Ok(Image::Encrypted(Box::new(Mutex::new(Encrypted::open(file, key)?))))
            }
            _ => Image::open(file, path),
        }
    }

    fn open_at_depth(file: File, path: &Path, depth: usize) -> io::Result<Image> {
        if encrypted::is_encrypted(path) {
            return Err(invalid("the disk is encrypted: it can be a machine's disk or second disk, with its password"));
        }
        forget_settled(&file);
        if depth == 0 {
            settle_opened(&file)?;
        }
        if !is_cow(path) {
            return Ok(Image::Raw(file.into()));
        }
        let header = Header::read(&file)?;
        let under = match &header.backing {
            None => None,
            Some(_) if depth >= MAX_DEPTH => return Err(invalid("too many images on top of each other")),
            Some(name) if !backing_allowed(path, name) => return Err(refused_name()),
            Some(name) => {
                let at = beside(path, name);
                let fail = |e: Error| Error::new(e.kind(), format!("the image underneath, {}: {e}", at.display()));
                if stamp(&at).map_err(fail)? != header.backing_stamp {
                    return Err(invalid(&format!(
                        "{} was changed after {} was put on top of it, which no longer fits it",
                        at.display(),
                        path.display()
                    )));
                }
                let below = File::open(&at).map_err(fail)?;
                // Shared with other images on top of it, and not with a machine that would write to it.
                below.try_lock_shared().map_err(|_| invalid(&format!("{} is in use", at.display())))?;
                Some(Box::new(Image::open_at_depth(below, &at, depth + 1)?))
            }
        };
        let mut bytes = vec![0; clusters(header.size) * 8];
        read_zero_filled(&file, &mut bytes, TABLE)?;
        let table: Vec<u64> = bytes.as_chunks::<8>().0.iter().map(|&e| u64::from_le_bytes(e)).collect();
        let start = data_start(header.size);
        let end = file.metadata()?.len().max(start).next_multiple_of(CLUSTER);
        let mut used = BTreeSet::new();
        for &entry in table.iter().filter(|&&e| e != ABSENT && e != ZEROS) {
            if entry < start || entry >= end || !entry.is_multiple_of(CLUSTER) || !used.insert(entry) {
                return Err(invalid("the image's table is damaged"));
            }
        }
        // Whatever nothing points at is free, including what a crash left behind.
        let free = (start..end).step_by(CLUSTER as usize).filter(|at| !used.contains(at)).collect();
        let holes = tells_holes(&file);
        // Nothing is written to an image underneath.
        let torn = if holes && depth == 0 { torn(&file, &used)? } else { BTreeSet::new() };
        Ok(Image::Cow(Box::new(Cow {
            holes,
            torn,
            file: file.into(),
            size: header.size,
            table,
            dirty: BTreeSet::new(),
            end,
            free,
            freed: Vec::new(),
            under,
        })))
    }

    /// The size of the disk this holds.
    pub fn size(&self) -> io::Result<u64> {
        match self {
            Image::Raw(file) => Ok(file.metadata()?.len()),
            Image::Cow(cow) => Ok(cow.size),
            Image::Encrypted(disk) => Ok(cipher(disk).size()),
        }
    }

    /// The file of a raw disk, which several threads can read and write at once (`pread`, `pwrite`). The other kinds
    /// keep tables or cipher state, and take one thread at a time.
    pub fn raw_file(&self) -> Option<&DiskFile> {
        match self {
            Image::Raw(file) => Some(file),
            _ => None,
        }
    }

    /// Whether the disk can be larger than [`Image::size`] says: a raw file grows as it is written to.
    pub fn grows(&self) -> bool {
        matches!(self, Image::Raw(_))
    }

    /// Make the file of a raw or encrypted disk as long as the disk of `size` bytes that the guest sees takes at most, so
    /// that no write is ever past its end (see [`lengthen`]). Nothing else may write to the disk meanwhile.
    pub(crate) fn lengthen(&self, size: u64) -> io::Result<()> {
        match self {
            Image::Raw(file) => lengthen(file, size),
            Image::Cow(_) => Ok(()),
            Image::Encrypted(disk) => cipher(disk).lengthen(),
        }
    }

    /// Where the next byte at or after `off` is that may not be zero, if there is one: what lets a mostly empty disk
    /// be copied without reading all of it.
    pub fn next_data(&self, off: u64) -> io::Result<Option<u64>> {
        match self {
            Image::Raw(file) => next_in_file(file, off),
            Image::Cow(cow) => cow.next_data(off),
            Image::Encrypted(disk) => Ok(cipher(disk).next_data(off)),
        }
    }

    /// Read from the disk; anything never written reads as zeros.
    pub fn read(&self, buf: &mut [u8], off: u64) -> io::Result<()> {
        match self {
            Image::Raw(file) => file.read_zero_filled(buf, off),
            Image::Cow(cow) => cow.read(buf, off),
            Image::Encrypted(disk) => cipher(disk).read(buf, off),
        }
    }

    pub fn write(&mut self, buf: &[u8], off: u64) -> io::Result<()> {
        match self {
            Image::Raw(file) => write_at(file, buf, off),
            Image::Cow(cow) => cow.write(buf, off),
            Image::Encrypted(disk) => cipher(disk).write(buf, off),
        }
    }

    /// Write `buf` at `off` if that changes nothing but the disk's contents, so that any number of threads can do it,
    /// and read, at once: every raw disk, and an `.ndisk` where all of it has room already. `None` is for
    /// [`Image::write`].
    pub fn write_shared(&self, buf: &[u8], off: u64) -> Option<io::Result<()>> {
        match self {
            Image::Raw(file) => Some(write_at(file, buf, off)),
            Image::Cow(cow) => cow.write_in_place(buf, off),
            Image::Encrypted(_) => None,
        }
    }

    /// As [`Image::read`], straight into `places`. `None`, with nothing done, is for [`Image::read`]: an encrypted
    /// disk, or an `.ndisk` where some of it is in the image underneath.
    ///
    /// # Safety
    /// Every place is memory of this process that stays mapped and may be written.
    pub(crate) unsafe fn read_places(&self, places: &Places, off: u64) -> Option<io::Result<()>> {
        // SAFETY: the caller's promise, passed on.
        match self {
            Image::Raw(file) => Some(unsafe { read_file_places(file, places, off) }),
            Image::Cow(cow) => unsafe { cow.read_places(places, off) },
            Image::Encrypted(_) => None,
        }
    }

    /// As [`Image::write_shared`], straight from `places`. `None`, with nothing done, is for that: what needs more
    /// than being written.
    ///
    /// # Safety
    /// Every place is memory of this process that stays mapped.
    pub(crate) unsafe fn write_places(&self, places: &Places, off: u64) -> Option<io::Result<()>> {
        // SAFETY: the caller's promise, passed on.
        match self {
            Image::Raw(file) => unsafe { write_file_places(file, places, off) },
            Image::Cow(cow) => unsafe { cow.write_places(places, off) },
            Image::Encrypted(_) => None,
        }
    }

    /// Make `len` bytes at `off` read as zeros, and with `deallocate` give back the room they took where that can be.
    pub fn write_zeroes(&mut self, off: u64, len: u64, deallocate: bool) -> io::Result<()> {
        match self {
            Image::Raw(file) => zero_range(file, off, len, deallocate),
            Image::Cow(cow) => cow.write_zeroes(off, len, deallocate),
            Image::Encrypted(disk) => cipher(disk).write_zeroes(off, len, deallocate),
        }
    }

    /// Everything written so far reaches the drive before anything written from now on.
    pub fn flush(&mut self) -> io::Result<()> {
        match self {
            Image::Raw(file) => barrier(file),
            Image::Cow(cow) => cow.flush(),
            Image::Encrypted(disk) => cipher(disk).flush(),
        }
    }

    /// The file of an `.ndisk`, for [`Flush::write_out`].
    pub fn table_file(&self) -> Option<&File> {
        match self {
            Image::Cow(cow) => Some(&cow.file),
            _ => None,
        }
    }

    /// Begin what [`Image::flush`] does, so that the slow part of it, [`Flush::write_out`], needs no hold of the image.
    /// One at a time, each ended with [`Image::end_flush`]. `None` for what is not an `.ndisk`.
    pub fn begin_flush(&mut self) -> Option<Flush> {
        match self {
            Image::Cow(cow) => Some(cow.begin_flush()),
            _ => None,
        }
    }

    /// `written` says whether [`Flush::write_out`] did all of it. If not, the next flush has it to do again.
    pub fn end_flush(&mut self, flush: Flush, written: bool) {
        if let Image::Cow(cow) = self {
            cow.end_flush(flush, written);
        }
    }

    /// Set room aside for `len` bytes at `off`, which are whole clusters, for [`Image::fill`] to write while others use
    /// the disk. `None` for what is not an `.ndisk`, or not whole clusters.
    pub fn set_aside(&mut self, off: u64, len: usize) -> Option<Room> {
        match self {
            Image::Cow(cow) => cow.set_aside(off, len),
            _ => None,
        }
    }

    /// Write `places` where room was set aside for them.
    ///
    /// # Safety
    /// Every place is memory of this process that stays mapped.
    pub(crate) unsafe fn fill(&self, room: &Room, places: &Places) -> io::Result<()> {
        match self {
            // SAFETY: the caller's promise, passed on.
            Image::Cow(cow) => unsafe { cow.fill(room, places) },
            _ => Err(ErrorKind::Unsupported.into()),
        }
    }

    /// The room set aside is what the disk now holds there, if it was `written`; else it is free again.
    pub fn settle(&mut self, room: Room, written: bool) {
        if let Image::Cow(cow) = self {
            cow.settle(room, written);
        }
    }

    /// The whole clusters inside `[off, off+len)`, if new room for them is what a write of `places` there needs: not
    /// if they have room already, or if any of the data begins with zeros, which may be there without being written.
    ///
    /// # Safety
    /// Every place is memory of this process that stays mapped.
    pub(crate) unsafe fn new_clusters(&self, places: &Places, off: u64) -> Option<(u64, usize)> {
        let Image::Cow(cow) = self else { return None };
        let len = places_len(places);
        cow.check(off, len).ok()?;
        let start = off.next_multiple_of(CLUSTER);
        let end = (off + len as u64) / CLUSTER * CLUSTER;
        let n = end.checked_sub(start).filter(|&n| n > 0)? as usize;
        let mut whole = pieces(start, n);
        let new = whole.all(|(cluster, _, from, n)| {
            // SAFETY: the caller's promise, passed on.
            matches!(cow.table[cluster], ABSENT | ZEROS)
                && !unsafe { needs_a_look(&cut(places, (start - off) as usize + from, n), 0) }
        });
        new.then_some((start, n))
    }

    /// For a disk at rest that was just flushed: every place in the file of an `.ndisk` belongs to one cluster of the
    /// disk or is free, and none is lost or both.
    #[cfg(test)]
    pub(crate) fn accounted(&self) -> Result<(), String> {
        let Image::Cow(cow) = self else { return Ok(()) };
        let used = cow.table.iter().filter(|&&e| e != ABSENT && e != ZEROS);
        let mut places: Vec<u64> = used.chain(&cow.free).copied().collect();
        places.sort_unstable();
        if !cow.freed.is_empty()
            || !places.iter().copied().eq((data_start(cow.size)..cow.end).step_by(CLUSTER as usize))
        {
            return Err(format!("places up to {}: {places:?}, and freed: {:?}", cow.end, cow.freed));
        }
        Ok(())
    }

    /// The guest no longer needs `len` bytes at `off`: free what can be freed. It does not rely on what they read as.
    pub fn discard(&mut self, off: u64, len: u64) {
        match self {
            Image::Raw(file) => {
                punch(file, off, len);
            }
            Image::Cow(cow) => cow.discard(off, len),
            Image::Encrypted(disk) => cipher(disk).discard(off, len),
        }
    }
}

/// The parts of `[off, off+len)` in each cluster it touches: (cluster, offset within it, offset in the range, length).
fn pieces(off: u64, len: usize) -> impl Iterator<Item = (usize, u64, usize, usize)> {
    let mut done = 0;
    std::iter::from_fn(move || {
        if done >= len {
            return None;
        }
        let at = off + done as u64;
        let within = at % CLUSTER;
        let n = (len - done).min((CLUSTER - within) as usize);
        let piece = ((at / CLUSTER) as usize, within, done, n);
        done += n;
        Some(piece)
    })
}

/// Whether the cluster at `entry` begins in the file where a run ends that began at `first` and is `end` bytes long;
/// or both have nothing of their own, and read as zeros or from underneath.
fn follows(first: u64, end: u64, entry: u64) -> bool {
    match first {
        ABSENT | ZEROS => entry == first,
        _ => entry == first + end,
    }
}

impl Cow {
    fn next_data(&self, off: u64) -> io::Result<Option<u64>> {
        // What is underneath is only asked again once past the last answer.
        let mut below = None;
        for cluster in (off / CLUSTER) as usize..self.table.len() {
            let start = (cluster as u64 * CLUSTER).max(off);
            let end = (cluster as u64 + 1) * CLUSTER;
            match self.table[cluster] {
                ZEROS => {}
                ABSENT => {
                    let Some(under) = &self.under else { continue };
                    let next: u64 = match below {
                        Some(at) if at >= start => at,
                        _ => under.next_data(start)?.unwrap_or(u64::MAX),
                    };
                    below = Some(next);
                    if next < end {
                        return Ok(Some(next.max(start)));
                    }
                }
                _ => return Ok(Some(start)),
            }
        }
        Ok(None)
    }

    fn check(&self, off: u64, len: usize) -> io::Result<()> {
        match off.checked_add(len as u64) {
            Some(end) if end <= self.size => Ok(()),
            _ => Err(Error::new(ErrorKind::InvalidInput, "past the end of the disk")),
        }
    }

    fn read_under(&self, buf: &mut [u8], off: u64) -> io::Result<()> {
        let Some(under) = &self.under else {
            buf.fill(0);
            return Ok(());
        };
        // An image underneath may be a smaller disk.
        let have = under.size()?.saturating_sub(off).min(buf.len() as u64) as usize;
        // Past its end not even nothing can be read from it.
        if have > 0 {
            under.read(&mut buf[..have], off)?;
        }
        buf[have..].fill(0);
        Ok(())
    }

    fn read(&self, buf: &mut [u8], off: u64) -> io::Result<()> {
        self.check(off, buf.len())?;
        for (cluster, within, from, n) in pieces(off, buf.len()) {
            let into = &mut buf[from..from + n];
            match self.table[cluster] {
                ABSENT => self.read_under(into, off + from as u64)?,
                ZEROS => into.fill(0),
                at => self.file.read_zero_filled(into, at + within)?,
            }
        }
        Ok(())
    }

    fn set(&mut self, cluster: usize, entry: u64) {
        self.table[cluster] = entry;
        self.dirty.insert(cluster / PAGE_ENTRIES);
    }

    /// Whether what `entry` points at can be written to where it is.
    fn has_room(&self, entry: u64) -> bool {
        !matches!(entry, ABSENT | ZEROS) && !self.torn.contains(&entry)
    }

    fn write_in_place(&self, buf: &[u8], off: u64) -> Option<io::Result<()>> {
        let has_room = |(cluster, ..): (usize, u64, usize, usize)| {
            self.table.get(cluster).is_some_and(|&entry| self.has_room(entry))
        };
        (self.check(off, buf.len()).is_ok() && pieces(off, buf.len()).all(has_room)).then(|| {
            pieces(off, buf.len()).try_for_each(|(cluster, within, from, n)| {
                write_at_once(&self.file, &buf[from..from + n], self.table[cluster] + within)
            })
        })
    }

    /// The entries of the clusters that `[off, off+len)` touches, as runs: (entry, offset in the first cluster, offset
    /// in the range, length). Clusters that follow each other in the file are one run, and so one call.
    fn runs(&self, off: u64, len: usize) -> Vec<(u64, u64, usize, usize)> {
        let mut runs: Vec<(u64, u64, usize, usize)> = Vec::new();
        for (cluster, within, from, n) in pieces(off, len) {
            let entry = self.table[cluster];
            match runs.last_mut() {
                Some((first, start, _, long)) if within == 0 && follows(*first, *start + *long as u64, entry) => {
                    *long += n
                }
                _ => runs.push((entry, within, from, n)),
            }
        }
        runs
    }

    /// # Safety
    /// As [`Image::read_places`].
    unsafe fn read_places(&self, places: &Places, off: u64) -> Option<io::Result<()>> {
        let len = places_len(places);
        if let Err(e) = self.check(off, len) {
            return Some(Err(e));
        }
        let runs = self.runs(off, len);
        if self.under.is_some() && runs.iter().any(|run| run.0 == ABSENT) {
            return None;
        }
        Some(runs.into_iter().try_for_each(|(entry, within, from, n)| {
            let into = cut(places, from, n);
            // SAFETY: the caller's promise, passed on.
            unsafe {
                match entry {
                    ABSENT | ZEROS => {
                        zero_places(&into);
                        Ok(())
                    }
                    at => read_file_places(&self.file, &into, at + within),
                }
            }
        }))
    }

    /// # Safety
    /// As [`Image::write_places`].
    unsafe fn write_places(&self, places: &Places, off: u64) -> Option<io::Result<()>> {
        let len = places_len(places);
        self.check(off, len).ok()?;
        // SAFETY: the caller's promise, passed on; `cut` stays inside the places.
        let as_it_is = |(cluster, within, from, n): (usize, u64, usize, usize)| {
            self.has_room(self.table[cluster]) && !unsafe { needs_a_look(&cut(places, from, n), within) }
        };
        pieces(off, len).all(as_it_is).then(|| {
            self.runs(off, len).into_iter().try_for_each(|(entry, within, from, n)| {
                // SAFETY: as above.
                unsafe { write_places(&self.file, &cut(places, from, n), entry + within) }
            })
        })
    }

    fn write(&mut self, buf: &[u8], off: u64) -> io::Result<()> {
        self.check(off, buf.len())?;
        for (cluster, within, from, n) in pieces(off, buf.len()) {
            let data = &buf[from..from + n];
            let entry = self.table[cluster];
            if self.has_room(entry) {
                write_at_once(&self.file, data, entry + within)?;
                continue;
            }
            let torn = entry != ABSENT && entry != ZEROS;
            // Zeros where zeros are read already: nothing to keep.
            if !torn && all_zeros(data) && self.is_blank(off + from as u64, n)? {
                continue;
            }
            // A new cluster is written whole: what is around the new data comes from underneath, and nothing of a
            // reused cluster's old contents shows.
            let mut whole = vec![0; CLUSTER as usize];
            if entry == ABSENT && n < CLUSTER as usize {
                self.read_under(&mut whole, cluster as u64 * CLUSTER)?;
            } else if torn && n < CLUSTER as usize {
                self.file.read_zero_filled(&mut whole, entry)?;
            }
            whole[within as usize..within as usize + n].copy_from_slice(data);
            let at = self.place();
            // Nothing else writes meanwhile: `self` is had alone.
            let written = reach(&self.file, at, CLUSTER).and_then(|()| self.file.write_all_at(&whole, at));
            if let Err(e) = written {
                // The next one goes there: else each failure would leave the end further past the file's.
                self.free.push(at);
                return Err(e);
            }
            if torn {
                self.torn.remove(&entry);
                self.freed.push(entry);
            }
            self.set(cluster, at);
        }
        Ok(())
    }

    /// Room in the file for one more cluster.
    fn place(&mut self) -> u64 {
        self.free.pop().unwrap_or_else(|| {
            self.end += CLUSTER;
            self.end - CLUSTER
        })
    }

    fn set_aside(&mut self, off: u64, len: usize) -> Option<Room> {
        let whole = off.is_multiple_of(CLUSTER) && (len as u64).is_multiple_of(CLUSTER);
        if !self.holes || !whole || self.check(off, len).is_err() {
            return None;
        }
        let places: Vec<u64> = (0..len as u64 / CLUSTER).map(|_| self.place()).collect();
        // Several rooms are written at once, in any order, so the file reaches to the end of all of them first: none is
        // written past it (see `reach`). Nothing else makes the file longer meanwhile: `self` is had alone.
        if lengthen(&self.file, self.end).is_err() {
            self.free.extend(places);
            return None;
        }
        Some(Room { first: (off / CLUSTER) as usize, places })
    }

    /// # Safety
    /// As [`Image::fill`].
    unsafe fn fill(&self, room: &Room, places: &Places) -> io::Result<()> {
        let mut done = 0;
        for run in room.places.chunk_by(|a, b| a + CLUSTER == *b) {
            let n = run.len() * CLUSTER as usize;
            // SAFETY: the caller's promise; `cut` stays inside the places.
            unsafe { write_places(&self.file, &cut(places, done, n), run[0])? };
            done += n;
        }
        Ok(())
    }

    fn settle(&mut self, room: Room, written: bool) {
        if !written {
            self.free.extend(room.places);
            return;
        }
        for (cluster, at) in (room.first..).zip(room.places) {
            // Another write may have given it room meanwhile. The two were under way together: this one is the later.
            let before = self.table[cluster];
            if before != ABSENT && before != ZEROS {
                self.torn.remove(&before);
                self.freed.push(before);
            }
            self.set(cluster, at);
        }
    }

    /// Whether `len` bytes at `off`, within a cluster that has nothing of its own, read as zeros already.
    fn is_blank(&self, off: u64, len: usize) -> io::Result<bool> {
        match self.table[(off / CLUSTER) as usize] {
            ZEROS => Ok(true),
            ABSENT if self.under.is_none() => Ok(true),
            ABSENT => {
                let mut below = vec![0; len];
                self.read_under(&mut below, off)?;
                Ok(all_zeros(&below))
            }
            _ => Ok(false),
        }
    }

    /// The cluster at `entry` is no longer wanted. Whoever reads goes by the table, which `self` is had alone to change:
    /// nobody reads that place again before a flush has freed it, and another cluster has been written there whole.
    fn give_back(&mut self, entry: u64) {
        punch(&self.file, entry, CLUSTER);
        self.torn.remove(&entry);
        self.freed.push(entry);
    }

    fn write_zeroes(&mut self, off: u64, len: u64, deallocate: bool) -> io::Result<()> {
        self.check(off, usize::try_from(len).map_err(|_| invalid("too long a range"))?)?;
        for (cluster, within, from, n) in pieces(off, len as usize) {
            let at = off + from as u64;
            let (entry, whole) = (self.table[cluster], n as u64 == CLUSTER);
            if entry == ZEROS || entry == ABSENT && self.under.is_none() {
                continue;
            }
            if whole && (deallocate || entry == ABSENT) {
                if entry != ABSENT {
                    self.give_back(entry);
                }
                self.set(cluster, ZEROS);
            } else if entry != ABSENT {
                // Not a hole, though the guest may offer that: see `torn`.
                let end = (entry + within + n as u64).min(self.file.metadata()?.len());
                zero_data(&self.file, entry + within, end, false)?;
            } else if !self.is_blank(at, n)? {
                self.write(&vec![0; n], at)?;
            }
        }
        Ok(())
    }

    fn begin_flush(&mut self) -> Flush {
        let page = |page: usize| {
            let first = page * PAGE_ENTRIES;
            let last = self.table.len().min(first + PAGE_ENTRIES);
            (page, self.table[first..last].iter().flat_map(|e| e.to_le_bytes()).collect())
        };
        // The pages are written without the image being had, when the file can no longer be made longer. It is as long
        // as its table if `create` made it, but one that was cut short would have them written past its end.
        let short = if self.dirty.is_empty() {
            None
        } else {
            lengthen(&self.file, data_start(self.size)).err().map(|e| e.kind())
        };
        let pages = std::mem::take(&mut self.dirty).into_iter().map(page).collect();
        Flush { pages, freed: std::mem::take(&mut self.freed), short }
    }

    fn end_flush(&mut self, mut flush: Flush, written: bool) {
        if written {
            // The table on the disk no longer points at these.
            self.free.append(&mut flush.freed);
        } else {
            self.dirty.extend(flush.pages.iter().map(|(page, _)| page));
            self.freed.append(&mut flush.freed);
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        let flush = self.begin_flush();
        let done = flush.write_out(&self.file);
        self.end_flush(flush, done.is_ok());
        done
    }

    fn discard(&mut self, off: u64, len: u64) {
        let first = off.div_ceil(CLUSTER);
        let last = off.saturating_add(len).min(self.size) / CLUSTER;
        for cluster in first as usize..last as usize {
            let entry = self.table[cluster];
            if entry == ZEROS || entry == ABSENT && self.under.is_none() {
                continue;
            }
            if entry != ABSENT {
                self.give_back(entry);
            }
            self.set(cluster, ZEROS);
        }
    }
}

impl Drop for Cow {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

/// Copy the file of a disk that nobody writes to now, on APFS as a clone. macOS 27 shows old data of the drive in a clone
/// where the file was written to and that has not reached the drive, so it is put there first: whoever wrote it may
/// have been killed.
pub fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    put_on_the_drive(from)?;
    std::fs::copy(from, to).map(drop)
}

fn put_on_the_drive(disk: &Path) -> io::Result<()> {
    // One that cannot be written to is as it was.
    match File::options().read(true).write(true).open(disk) {
        Ok(file) => barrier(&file),
        Err(_) => Ok(()),
    }
}

/// `to` is a copy of the image at `from`: have it find the same image underneath. A name that was found beside `from`
/// stays a name beside `to` if the image underneath is beside it or below it, and is a whole path otherwise, which
/// only an image in the app's library may have (see [`may_name`]): the copy is refused where it could not be opened.
pub fn follow_copy(from: &Path, to: &Path) -> io::Result<()> {
    if !is_cow(from) {
        return Ok(());
    }
    let mut header = Header::read(&File::open(from)?)?;
    let Some(name) = header.backing.as_deref().filter(|name| name.is_relative()) else { return Ok(()) };
    let under = beside(from, name).canonicalize()?;
    let dir = to.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new(".")).canonicalize()?;
    let name = match under.strip_prefix(&dir) {
        Ok(relative) if keeps_to_bundle(relative) => relative.to_path_buf(),
        _ => under,
    };
    if !keeps_to_bundle(&name) && !may_name(&dir, &name, library().as_deref()) {
        return Err(invalid(
            "a copy of an image that sits on another is to be beside that one (or in a folder beside it), or both in \
             notvm's library folder",
        ));
    }
    header.backing = Some(name);
    header.write(&File::options().write(true).open(to)?)
}

/// A disk that can be copied: its size, and what is on it.
pub(crate) trait Source {
    fn size(&self) -> io::Result<u64>;
    /// As [`Image::next_data`].
    fn next_data(&self, off: u64) -> io::Result<Option<u64>>;
    /// Fill `buf` from `off`, which with `buf`'s length is within the disk.
    fn read(&self, buf: &mut [u8], off: u64) -> io::Result<()>;
}

impl Source for Image {
    fn size(&self) -> io::Result<u64> {
        Image::size(self)
    }

    fn next_data(&self, off: u64) -> io::Result<Option<u64>> {
        Image::next_data(self, off)
    }

    fn read(&self, buf: &mut [u8], off: u64) -> io::Result<()> {
        Image::read(self, buf, off)
    }
}

/// Copy the disk in `from` into a new image at `to`, in the format `to`'s name asks for, leaving out what is zeros.
/// A new `.ndisk` is at least `size` bytes.
pub fn convert(from: &Path, to: &Path, size: u64) -> io::Result<()> {
    convert_keyed(from, None, to, size, None)
}

/// How an encrypted disk that is being made is to be locked.
#[derive(Clone, Copy)]
pub struct Lock<'a> {
    pub password: &'a [u8],
    /// [`encrypted::rounds`] outside tests.
    pub rounds: u32,
}

/// [`convert`], from a disk that may be encrypted (`key`) to one that may be (`lock`).
pub fn convert_keyed(
    from: &Path,
    key: Option<&encrypted::DataKey>,
    to: &Path,
    size: u64,
    lock: Option<Lock>,
) -> io::Result<()> {
    // As for a copy of the file.
    put_on_the_drive(from)?;
    write_new(&Image::open_with(File::open(from)?, from, key)?, to, size, 0, lock)
}

/// How much may be written between two looks at the room that is left.
const ROOM_CHECK: u64 = 64 << 20;

/// The room left for new data on the volume that holds `file`.
fn room(file: &File) -> io::Result<u64> {
    let mut v = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: an open descriptor, and room for what the call fills in.
    if unsafe { libc::fstatvfs(file.as_raw_fd(), v.as_mut_ptr()) } != 0 {
        return Err(Error::last_os_error());
    }
    // SAFETY: the call succeeded, so it filled the structure in.
    let v = unsafe { v.assume_init() };
    Ok(u64::from(v.f_bavail).saturating_mul(v.f_frsize))
}

/// [`convert`], from any source. The copy stops, and leaves nothing behind, if less than `keep_free` bytes would be
/// left on the volume: a small compressed image can hold far more than it looks to.
pub(crate) fn write_new(
    source: &dyn Source,
    to: &Path,
    size: u64,
    keep_free: u64,
    lock: Option<Lock>,
) -> io::Result<()> {
    if encrypted::is_encrypted(to) != lock.is_some() {
        return Err(invalid("an encrypted disk's name ends in .nenc, and it takes a password"));
    }
    let length = source.size()?;
    let exists =
        |path: &Path| io::Error::new(io::ErrorKind::AlreadyExists, format!("{} already exists", path.display()));
    if to.exists() {
        return Err(exists(to));
    }
    // Made under another name, which keeps the ending that says its kind, so that a copy cut short by a crash or a
    // power cut is never taken for a disk.
    let name = to.file_name().ok_or_else(|| io::Error::other(format!("{} is not a file", to.display())))?;
    let mut hidden = std::ffi::OsString::from(".part-");
    hidden.push(name);
    let part = to.with_file_name(hidden);
    let _ = std::fs::remove_file(&part);
    let copy = || -> io::Result<()> {
        let mut key = None;
        if let Some(lock) = lock {
            encrypted::create(&part, size.max(length), lock.password, lock.rounds)?;
            key = Some(encrypted::unlock(&File::open(&part)?, lock.password)?);
        } else if is_cow(&part) {
            create(&part, size.max(length), None)?;
        } else {
            File::options().write(true).create_new(true).mode(0o600).open(&part)?.set_len(length)?;
        }
        let file = File::options().read(true).write(true).open(&part)?;
        let mut target = Image::open_with(file, &part, key.as_ref())?;
        let room_for = File::open(&part)?;
        let mut unchecked = ROOM_CHECK;
        let mut buf = vec![0; 1 << 20];
        let mut at = 0;
        while let Some(data) = source.next_data(at)?.filter(|&d| d < length) {
            at = data / CLUSTER * CLUSTER;
            let n = (length - at).min(buf.len() as u64) as usize;
            source.read(&mut buf[..n], at)?;
            for (i, chunk) in buf[..n].chunks(CLUSTER as usize).enumerate() {
                if chunk.iter().any(|&b| b != 0) {
                    unchecked += chunk.len() as u64;
                    if keep_free > 0 && unchecked >= ROOM_CHECK {
                        unchecked = 0;
                        if room(&room_for)? < keep_free.saturating_add(ROOM_CHECK) {
                            return Err(Error::new(ErrorKind::StorageFull, "there is not enough room for the disk"));
                        }
                    }
                    target.write(chunk, at + i as u64 * CLUSTER)?;
                }
            }
            at += n as u64;
        }
        target.flush()?;
        File::open(&part)?.sync_all()?;
        if to.exists() {
            return Err(exists(to));
        }
        std::fs::rename(&part, to)
    };
    let copied = copy();
    if copied.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    copied
}

/// For the tests of writes far past a file's end. The file at `path` was just made [`TRUNCATED`] long and nothing was
/// written to it. A write at its end a second later has APFS set room aside behind the new end, and the next write past
/// that is the one that must not fill the gap: `write` is asked for both, by their offsets from [`TRUNCATED`]. The gap
/// is 48 MiB, and **never to be more**: it is filled inside one call that nothing can stop, and hundreds of gigabytes
/// of it take the Mac down.
#[cfg(test)]
pub(crate) fn fills_no_gap(path: &Path, mut write: impl FnMut(u64)) {
    let file = File::open(path).unwrap();
    assert_eq!(file.metadata().unwrap().len(), TRUNCATED);
    std::thread::sleep(std::time::Duration::from_millis(1200));
    write(0);
    file.sync_all().unwrap();
    let before = file.metadata().unwrap().blocks() * 512;
    write(48 << 20);
    file.sync_all().unwrap();
    let grown = (file.metadata().unwrap().blocks() * 512).saturating_sub(before);
    assert!(grown < 8 << 20, "a write of 64 KiB took {grown} bytes: the gap before it was filled");
}

#[cfg(test)]
pub(crate) const TRUNCATED: u64 = 8 << 20;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fuzz::Rng;

    fn directory(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("notvm-image-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn open(path: &Path) -> io::Result<Image> {
        Image::open(File::options().read(true).write(true).open(path)?, path)
    }

    #[test]
    fn a_table_that_grows_past_the_end_of_the_file_does_not_fill_the_gap() {
        let dir = directory("grow-gap");
        let path = dir.join("a.ndisk");
        create(&path, 1 << 20, None).unwrap();
        open(&path).unwrap().write(&[3; CLUSTER as usize], 0).unwrap();
        // Open all along: the room that APFS set aside behind the end goes once nobody has the file.
        let file = File::options().read(true).write(true).open(&path).unwrap();
        file.set_len(TRUNCATED).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1200));
        file.write_all_at(&[4; CLUSTER as usize], TRUNCATED).unwrap();
        file.sync_all().unwrap();
        let used = || file.metadata().unwrap().blocks() * 512;
        let before = used();
        // A table of 47 MiB, and **no more** (see `fills_no_gap`): the one cluster moves behind it.
        grow(&file, (47 << 20) / 8 * CLUSTER).unwrap();
        let grown = used().saturating_sub(before);
        // The table's part inside the old file is written over with zeros.
        assert!(grown < 2 * TRUNCATED, "growing took {grown} bytes: the gap was filled");
        assert_eq!(bytes(&open(&path).unwrap(), 0, 16), [3; 16]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn writes_that_fail_do_not_move_the_end_of_an_image_past_its_files() {
        let dir = directory("failing");
        let path = dir.join("a.ndisk");
        create(&path, 64 << 20, None).unwrap();
        // Nothing can be written to this one.
        let mut disk = Image::open(File::open(&path).unwrap(), &path).unwrap();
        for i in 0..100 {
            assert!(disk.write(&[3; CLUSTER as usize], i * CLUSTER).is_err());
            assert!(disk.set_aside(i * CLUSTER, 4 * CLUSTER as usize).is_none());
        }
        let Image::Cow(cow) = &disk else { unreachable!() };
        let length = std::fs::metadata(&path).unwrap().len();
        assert!(cow.end <= length + 4 * CLUSTER, "{} in a file of {length}", cow.end);
        drop(disk);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn bytes(image: &Image, off: u64, len: usize) -> Vec<u8> {
        let mut buf = vec![0xee; len];
        image.read(&mut buf, off).unwrap();
        buf
    }

    #[test]
    fn a_disk_goes_into_an_encrypted_one_and_out_again() {
        let dir = directory("encrypt");
        let (plain, sealed, back) = (dir.join("a.img"), dir.join("a.nenc"), dir.join("b.img"));
        let mut data = vec![0u8; 3 * CLUSTER as usize];
        data[100..100_100].fill(b'q');
        std::fs::write(&plain, &data).unwrap();
        let lock = Lock { password: b"a password", rounds: crate::encrypted::tests::ROUNDS };
        assert!(convert(&plain, &sealed, 0).is_err(), "no encrypted disk without a password");
        assert!(convert_keyed(&plain, None, &back, 0, Some(lock)).is_err(), "nor a password for a plain one");
        convert_keyed(&plain, None, &sealed, 0, Some(lock)).unwrap();
        assert_eq!(std::fs::read(&plain).unwrap(), data, "the source is left alone");
        assert!(!std::fs::read(&sealed).unwrap().windows(16).any(|w| w == [b'q'; 16]));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "nothing else is left");
        assert!(convert(&sealed, &back, 0).is_err(), "no reading without the key");
        assert!(open(&sealed).is_err());
        create(&dir.join("over.ndisk"), 1 << 20, Some(Path::new("a.nenc"))).unwrap();
        assert!(open(&dir.join("over.ndisk")).is_err(), "nothing is put on top of an encrypted disk");
        std::fs::remove_file(dir.join("over.ndisk")).unwrap();
        let key = encrypted::unlock(&File::open(&sealed).unwrap(), lock.password).unwrap();
        convert_keyed(&sealed, Some(&key), &back, 0, None).unwrap();
        assert_eq!(std::fs::read(&back).unwrap(), data);
        assert_eq!(info(&sealed).unwrap().size, data.len() as u64);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn holds_what_was_written_and_nothing_else() {
        let dir = directory("plain");
        let path = dir.join("a.ndisk");
        create(&path, 1 << 30, None).unwrap();
        assert!(create(&path, 1 << 30, None).is_err(), "an image is never made over another");
        let mut image = open(&path).unwrap();
        image.write(&[7; 100_000], CLUSTER - 10).unwrap();
        assert_eq!(bytes(&image, CLUSTER - 12, 4), [0, 0, 7, 7]);
        assert_eq!(bytes(&image, 1 << 29, 8), [0; 8]);
        assert!(image.write(&[1], 1 << 30).is_err());
        image.flush().unwrap();
        drop(image);
        assert_eq!(bytes(&open(&path).unwrap(), CLUSTER - 10, 100_000), vec![7; 100_000]);
        assert!(std::fs::metadata(&path).unwrap().blocks() * 512 < 1 << 20);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn grows_without_losing_what_it_holds() {
        let dir = directory("grow");
        let path = dir.join("a.ndisk");
        // Small enough that its table ends in the first data cluster, and grows past several.
        let small = 64 * CLUSTER;
        create(&path, small, None).unwrap();
        let mut image = open(&path).unwrap();
        let mut rng = Rng::new(7);
        let mut expected = vec![0u8; small as usize];
        for _ in 0..40 {
            let at = rng.below(small - 9000);
            let value = rng.value() as u8;
            image.write(&[value; 9000], at).unwrap();
            expected[at as usize..at as usize + 9000].fill(value);
        }
        image.flush().unwrap();
        drop(image);
        let file = File::options().read(true).write(true).open(&path).unwrap();
        assert!(grow(&file, small).is_err(), "never smaller or the same");
        let big = 1 << 40;
        grow(&file, big).unwrap();
        assert!(data_start(big) > 4 * CLUSTER, "the table had to move data out of its way");
        drop(file);
        let mut image = open(&path).unwrap();
        assert_eq!(image.size().unwrap(), big);
        assert_eq!(bytes(&image, 0, small as usize), expected);
        assert_eq!(bytes(&image, big - 8, 8), [0; 8]);
        image.write(&[9; 8], big - 8).unwrap();
        image.write(&[8; 8], 0).unwrap();
        image.flush().unwrap();
        drop(image);
        let image = open(&path).unwrap();
        assert_eq!(bytes(&image, big - 8, 8), [9; 8]);
        assert_eq!(bytes(&image, 0, 8), [8; 8]);
        assert_eq!(bytes(&image, 8, small as usize - 8), expected[8..]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_image_cannot_name_a_file_outside_its_folder_or_be_enormous() {
        let dir = directory("names");
        std::fs::write(dir.join("outside.img"), vec![5; CLUSTER as usize]).unwrap();
        std::fs::create_dir_all(dir.join("bundle")).unwrap();
        std::fs::write(dir.join("bundle/base.img"), vec![1; CLUSTER as usize]).unwrap();
        let top = dir.join("bundle/top.ndisk");
        assert!(create(&top, 1 << 20, Some(Path::new("../outside.img"))).is_err());
        assert!(!top.exists());
        create(&top, 1 << 20, Some(Path::new("base.img"))).unwrap();
        assert_eq!(bytes(&open(&top).unwrap(), 0, 2), [1, 1]);
        // As someone else's bundle could be made: the header says the name, and its stamp is that of the file.
        let file = File::options().read(true).write(true).open(&top).unwrap();
        let mut header = Header::read(&file).unwrap();
        header.backing = Some(PathBuf::from("../outside.img"));
        header.backing_stamp = stamp(&dir.join("outside.img")).unwrap();
        header.write(&file).unwrap();
        let error = open(&top).err().expect("the file outside was taken as the lower layer");
        assert_eq!(error.kind(), ErrorKind::InvalidData);
        header.backing = Some(PathBuf::from("a/../../outside.img"));
        header.write(&file).unwrap();
        assert!(open(&top).is_err());
        // A whole path is refused outside the app's library, whatever the file's stamp says.
        header.backing = Some(dir.join("outside.img"));
        header.write(&file).unwrap();
        let error = open(&top).err().expect("an absolute name was followed");
        assert_eq!(error.kind(), ErrorKind::InvalidData);
        assert!(info(&top).is_err());
        assert!(create(&dir.join("bundle/other.ndisk"), 1 << 20, Some(&dir.join("outside.img"))).is_err());
        // What does not name a disk is refused in the library too.
        LIBRARY.with(|l| *l.borrow_mut() = Some(dir.canonicalize().unwrap()));
        std::fs::write(dir.join("secret.txt"), vec![7; CLUSTER as usize]).unwrap();
        header.backing = Some(dir.join("secret.txt"));
        header.backing_stamp = stamp(&dir.join("secret.txt")).unwrap();
        header.write(&file).unwrap();
        assert!(open(&top).is_err());
        // A link out of the library is not followed.
        let (away, link) = (directory("names-away"), dir.join("link.img"));
        std::fs::write(away.join("far.img"), vec![6; CLUSTER as usize]).unwrap();
        std::os::unix::fs::symlink(away.join("far.img"), &link).unwrap();
        header.backing = Some(link.clone());
        header.backing_stamp = stamp(&link).unwrap();
        header.write(&file).unwrap();
        assert!(open(&top).is_err());
        std::fs::remove_dir_all(&away).unwrap();
        LIBRARY.with(|l| *l.borrow_mut() = None);
        // A disk of more than the most.
        header.size = MAX_SIZE * 2;
        header.write(&file).unwrap();
        assert!(open(&top).is_err());
        // A disk that is large on paper in a file of a few kilobytes is not read in.
        let tiny = dir.join("tiny.ndisk");
        std::fs::write(&tiny, [0; 4096]).unwrap();
        let file = File::options().write(true).open(&tiny).unwrap();
        Header { size: MAX_SIZE, backing: None, backing_stamp: (0, 0) }.write(&file).unwrap();
        file.set_len(8192).unwrap();
        let error = open(&tiny).err().expect("a header of nothing was opened");
        assert!(error.to_string().contains("shorter than the table"), "{error}");
        // The same size as `create` makes it is opened.
        create(&dir.join("full.ndisk"), 1 << 38, None).unwrap();
        assert_eq!(open(&dir.join("full.ndisk")).unwrap().size().unwrap(), 1 << 38);
        assert!(create(&dir.join("big.ndisk"), MAX_SIZE + 1, None).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Bytes the file takes up on the host, with what is still in memory written out.
    fn allocated(file: &File) -> u64 {
        file.sync_all().unwrap();
        file.metadata().unwrap().blocks() * 512
    }

    fn raw(dir: &Path, len: u64) -> DiskFile {
        let file = File::options().read(true).write(true).create_new(true).open(dir.join("a.img")).unwrap();
        file.set_len(len).unwrap();
        file.into()
    }

    /// Whoever had the disk before may have been killed right after it punched holes.
    #[test]
    fn a_disk_is_on_the_drive_before_it_is_read_or_copied() {
        struct Count(std::sync::atomic::AtomicU64);
        impl Watch for Count {
            fn begins(&self) -> u64 {
                self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            }
            fn done(&self, _: u64) {}
        }
        let dir = directory("on-the-drive-first");
        for name in ["a.img", "a.ndisk"] {
            let path = dir.join(name);
            match is_cow(&path) {
                true => create(&path, 1 << 20, None).unwrap(),
                false => raw(&dir, 1 << 20).set_len(1 << 20).unwrap(),
            }
            let count = Arc::new(Count(0.into()));
            let _watched = watch(&File::open(&path).unwrap(), count.clone());
            let barriers = || count.0.swap(0, std::sync::atomic::Ordering::SeqCst);
            let only_read = Image::open(File::open(&path).unwrap(), &path).unwrap();
            assert_eq!(barriers(), 0);
            drop(only_read);
            barriers();
            let image = open(&path).unwrap();
            assert_eq!(barriers(), 1);
            drop(image);
            barriers();
            copy_file(&path, &dir.join("copy")).unwrap();
            assert_eq!(barriers(), 1);
            convert(&path, &dir.join(format!("{name}.ndisk")), 0).unwrap();
            assert!(barriers() >= 1);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 1.4.0 left holes inside clusters. They are not filled where they are, and none are made any more.
    #[test]
    fn a_cluster_with_a_hole_inside_moves_when_it_is_written_to() {
        let dir = directory("torn");
        let path = dir.join("a.ndisk");
        create(&path, 8 << 20, None).unwrap();
        let mut image = open(&path).unwrap();
        for cluster in 0..4 {
            image.write(&[7; CLUSTER as usize], cluster * CLUSTER).unwrap();
        }
        image.write_zeroes(CLUSTER + 8192, 16384, true).unwrap();
        image.flush().unwrap();
        let entries = |image: &Image| match image {
            Image::Cow(cow) => (cow.table[..4].to_vec(), cow.torn.clone()),
            _ => unreachable!(),
        };
        let (before, none) = entries(&image);
        assert!(none.is_empty());
        drop(image);
        let file = DiskFile::from(File::options().read(true).write(true).open(&path).unwrap());
        assert_eq!(torn(&file, &before.iter().copied().collect()).unwrap(), BTreeSet::new(), "zeros, not a hole");
        assert!(punch(&file, before[1] + 8192, 16384) && punch(&file, before[2], 4096));
        drop(file);

        let mut image = open(&path).unwrap();
        assert_eq!(entries(&image), (before.clone(), BTreeSet::from([before[1], before[2]])));
        assert!(image.write_shared(&[8; 512], 2 * CLUSTER + 4096).is_none(), "not where it is");
        assert!(image.write_shared(&[8; 512], 3 * CLUSTER).is_some());
        image.write(&[8; 512], CLUSTER + 8192).unwrap();
        image.write(&[8; CLUSTER as usize], 2 * CLUSTER).unwrap();
        let (after, none) = entries(&image);
        assert!(none.is_empty() && after[1] != before[1] && after[2] != before[2]);
        assert!(image.write_shared(&[9; 512], CLUSTER + 8704).is_some(), "now it has room");
        // Until a flush the table in the file points at the old places, which are as they were.
        let mut old = open(&path).unwrap();
        let mut back = vec![1; CLUSTER as usize];
        old.read(&mut back, CLUSTER).unwrap();
        assert_eq!(back, [vec![7; 8192], vec![0; 16384], vec![7; CLUSTER as usize - 24576]].concat());
        if let Image::Cow(cow) = &mut old {
            cow.dirty.clear();
        }
        drop(old);
        image.flush().unwrap();
        image.accounted().unwrap();
        drop(image);
        open(&path).unwrap().read(&mut back, CLUSTER).unwrap();
        let new = [vec![7; 8192], vec![8; 512], vec![9; 512], vec![0; 15360], vec![7; CLUSTER as usize - 24576]];
        assert_eq!(back, new.concat());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Only a while after the last hole are barriers done without the page mapped, and for each file by itself.
    #[test]
    fn a_barrier_goes_through_all_of_a_file_until_its_holes_are_settled() {
        let dir = directory("settled");
        let file = raw(&dir, 1 << 20);
        let other = File::options().read(true).write(true).create_new(true).open(dir.join("b.img")).unwrap();
        let other = DiskFile::from(other);
        let state = |file: &File| punched().get(&identity(file).unwrap()).copied();
        assert_eq!(state(&file), None, "another program may have punched holes in it");
        barrier(&file).unwrap();
        let settled = Some(Holes::default());
        let last = || state(&file).and_then(|holes| holes.last).expect("a hole was punched");
        assert_eq!(state(&file), settled);
        assert!(punch(&file, 0, CLUSTER));
        assert_eq!(state(&other), None);
        barrier(&other).unwrap();
        let first = last();
        barrier_begun(&file, first + SETTLED - Duration::from_millis(1), plain_barrier).unwrap();
        assert_eq!(last(), first, "what was under way beside the hole may end only now");
        assert_eq!(state(&other), settled);
        barrier_begun(&file, first + SETTLED, plain_barrier).unwrap();
        assert_eq!(state(&file), settled);
        assert!(punch(&file, 0, CLUSTER));
        // One that takes long, and another beside it that does not.
        let long = Punching::new(identity(&file).unwrap());
        assert!(punch(&file, 0, CLUSTER));
        barrier_begun(&file, last() + 2 * SETTLED, plain_barrier).unwrap();
        assert_ne!(state(&file), settled, "a hole was still being punched");
        drop(long);
        // Opened again, which changes nothing as long as a hole is not settled.
        let image = Image::open(File::try_clone(&file).unwrap(), &dir.join("a.img")).unwrap();
        assert!(state(&file).is_some_and(|holes| holes.last.is_some()));
        barrier_begun(&file, last() + SETTLED, plain_barrier).unwrap();
        assert_eq!(state(&file), settled);
        drop(image);
        Image::open(File::open(dir.join("a.img")).unwrap(), &dir.join("a.img")).unwrap();
        assert_eq!(state(&file), None, "another program may have punched holes in it since");
        Image::open(File::try_clone(&file).unwrap(), &dir.join("a.img")).unwrap();
        assert_eq!(state(&file), settled, "it was seen to when the disk was opened");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_where_there_are_no_barriers_is_there_something_else_instead() {
        let told = |error: i32| {
            let (asked, synced) = (std::cell::Cell::new(0), std::cell::Cell::new(false));
            let barrier = || {
                asked.set(asked.get() + 1);
                // Interrupted once, and asked again.
                Err(Error::from_raw_os_error(if asked.get() == 1 { libc::EINTR } else { error }))
            };
            let done = barrier_or(barrier, || {
                synced.set(true);
                Ok(())
            });
            (done.map_err(|e| e.raw_os_error()), synced.get())
        };
        for none in [libc::ENOTTY, libc::ENOTSUP, libc::EINVAL] {
            assert_eq!(told(none), (Ok(()), true));
        }
        for error in [libc::EIO, libc::ENOSPC, libc::ENXIO] {
            assert_eq!(told(error), (Err(Some(error)), false));
        }
    }

    #[test]
    fn a_barrier_that_could_not_map_the_file_fails_until_one_can() {
        let dir = directory("unmapped");
        let file = raw(&dir, 1 << 20);
        assert!(tells_holes(&file), "this test is about APFS");
        // One that is not open for reading cannot be mapped.
        let blind = File::options().write(true).open(dir.join("a.img")).unwrap();
        assert!(barrier(&blind).is_err());
        assert!(barrier(&blind).is_err(), "still not settled");
        barrier(&file).unwrap();
        barrier(&blind).expect("without holes there is no need to map it");
        assert!(punch(&file, 0, CLUSTER));
        assert!(barrier(&blind).is_err());
        barrier(&file).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The file was settled when the barrier began, and a hole was punched before it was over.
    #[test]
    fn a_barrier_is_done_again_if_a_hole_was_punched_beside_it() {
        let dir = directory("beside-plain");
        let file = raw(&dir, 64 << 20);
        file.write_all_at(&[7; CLUSTER as usize], 0).unwrap();
        // What a barrier sees of the file: whether it was mapped, for then its holes look like data.
        let seen = |punches: bool| {
            let seen = Mutex::new(Vec::new());
            let one = |_: &File| {
                seen.lock().unwrap().push(!says_hole(&file, 32 << 20, HOST_PAGE));
                if punches {
                    assert!(punch(&file, 0, CLUSTER));
                }
                plain_barrier(&file)
            };
            barrier_begun(&file, Instant::now(), one).unwrap();
            seen.into_inner().unwrap()
        };
        assert_eq!(seen(false), [true], "nothing is known of the file yet");
        assert_eq!(seen(false), [false], "settled");
        assert_eq!(seen(true), [false, true], "a hole beside it");
        assert_eq!(seen(false), [true], "not settled again so soon");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A barrier that maps the file must not make a hole look like data to a write beside it.
    #[test]
    fn a_hole_is_told_while_barriers_run() {
        const LEN: u64 = 64 << 20;
        let dir = directory("told");
        let file = raw(&dir, LEN);
        let stop = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|threads| {
            threads.spawn(|| {
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    file.write_all_at(&[1; 4096], 0).unwrap();
                    punch(&file, 0, 4096);
                    barrier(&file).unwrap();
                }
            });
            let wrong = (0..3000).filter(|_| !is_hole(&file, 32 << 20, HOST_PAGE)).count();
            for _ in 0..300 {
                zero_range(&file, 16 << 20, 1 << 20, false).unwrap();
            }
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            assert_eq!(wrong, 0, "times that a hole was taken for data");
        });
        file.sync_all().unwrap();
        assert!(allocated(&file) < 1 << 20, "zeros over a hole took {} bytes", allocated(&file));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// What `ask` says of a file while a barrier has `mapped` in memory, or `None` if it waits for that barrier.
    fn beside_a_barrier<T: Send>(mapped: &File, ask: impl FnOnce() -> T + Send) -> Option<T> {
        let untold = untold(identity(mapped).unwrap());
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::scope(|threads| {
            let barrier = untold.read().unwrap();
            let _mapped = Mapped::new(mapped).unwrap();
            threads.spawn(move || tell.send(ask()));
            let answer = told.recv_timeout(Duration::from_secs(5)).ok();
            drop(barrier);
            answer
        })
    }

    #[test]
    fn a_barrier_of_one_disk_holds_up_no_write_to_another() {
        let dir = directory("two-disks");
        let file = raw(&dir, 1 << 20);
        let other = File::options().read(true).write(true).create_new(true).open(dir.join("b.img")).unwrap();
        let other = DiskFile::from(other);
        other.set_len(1 << 20).unwrap();
        assert_eq!(beside_a_barrier(&file, || is_hole(&other, 0, HOST_PAGE)), Some(true));
        assert!(beside_a_barrier(&file, || zero_range(&other, 0, 1 << 20, false).unwrap()).is_some());
        // Nor when there is a write into part of a hole of the first one.
        let written = std::thread::scope(|threads| {
            beside_a_barrier(&file, || {
                threads.spawn(|| write_at(&file, &[1; 512], 512).unwrap());
                std::thread::sleep(Duration::from_millis(200));
                write_at(&other, &[1; 512], 512).unwrap();
            })
        });
        assert!(written.is_some(), "a write to the other disk waited");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Writes that ask where the holes are wait for a barrier only where that cannot be known without.
    #[test]
    fn a_barrier_holds_up_no_write_over_data() {
        let dir = directory("beside");
        // A file of a megabyte has no holes any more once a barrier has put it on the drive.
        let file = raw(&dir, 64 << 20);
        file.write_all_at(&[7; 128 << 10], 0).unwrap();
        let mut zero_head = [9; 16 << 10];
        zero_head[..256].fill(0);
        for (what, buf, off) in [
            ("part of a block of data", &[1; 512][..], 512),
            ("zeros over data", &[0; 32 << 10], 32 << 10),
            ("data that begins with zeros, over a hole", &zero_head, 16 << 20),
            ("part of a block in a hole", &[1; 512], (24 << 20) + 512),
        ] {
            let written = beside_a_barrier(&file, || write_at(&file, buf, off).unwrap());
            assert!(written.is_some(), "{what} waited for the barrier");
            let mut back = vec![5; buf.len()];
            file.read_exact_at(&mut back, off).unwrap();
            assert!(back == buf, "{what}");
        }
        // A hole says that it is data as long as the file is mapped, so this has to wait to leave it one.
        assert_eq!(beside_a_barrier(&file, || is_hole(&file, 32 << 20, HOST_PAGE)), None);
        assert!(is_hole(&file, 32 << 20, HOST_PAGE));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The disk is held for it, so everybody would wait along.
    #[test]
    fn a_barrier_holds_up_no_write_to_an_image() {
        const PART: usize = 32 << 10;
        let dir = directory("beside-image");
        let path = dir.join("a.ndisk");
        create(&path, 1 << 20, None).unwrap();
        let mut image = open(&path).unwrap();
        image.write(&[7; CLUSTER as usize], 0).unwrap();
        let file = image.table_file().unwrap().try_clone().unwrap();
        type Zeros = fn(&mut Image) -> io::Result<()>;
        let ways: [(&str, Zeros); 3] = [
            ("shared", |image| image.write_shared(&[0; PART], 16 << 10).unwrap()),
            ("alone", |image| image.write(&[0; PART], 16 << 10)),
            ("without data", |image| image.write_zeroes(16 << 10, PART as u64, false)),
        ];
        for (what, zeros) in ways {
            // A hole inside a cluster that has room.
            image.write_zeroes(16 << 10, PART as u64, true).unwrap();
            let written = beside_a_barrier(&file, || zeros(&mut image));
            written.unwrap_or_else(|| panic!("{what}: waited for the barrier")).unwrap();
            let read = bytes(&image, 0, CLUSTER as usize);
            let zero = 16 << 10..(16 << 10) + PART;
            assert!(read.iter().enumerate().all(|(i, &b)| b == if zero.contains(&i) { 0 } else { 7 }), "{what}");
        }
        drop(image);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Zeros over what is called a hole are not written: what was just written must never be called one.
    #[test]
    fn data_is_never_called_a_hole_beside_barriers() {
        let dir = directory("never");
        let file = raw(&dir, 16 << 20);
        let stop = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|threads| {
            threads.spawn(|| {
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    file.write_all_at(&[1; 4096], 0).unwrap();
                    punch(&file, 0, 4096);
                    barrier(&file).unwrap();
                }
            });
            let mut wrong = 0;
            for i in 0..5000 {
                let at = (1 + i % 1000) * HOST_PAGE;
                file.write_all_at(&[1; HOST_PAGE as usize], at).unwrap();
                wrong += usize::from(is_hole(&file, at, HOST_PAGE));
                wrong += usize::from(next_in_file(&file, at).unwrap() != Some(at));
                punch(&file, at, HOST_PAGE);
            }
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            assert_eq!(wrong, 0, "times that data was taken for a hole");
        });
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn zeros_written_over_a_hole_take_no_room() {
        let dir = directory("zero-holes");
        let file = raw(&dir, 16 << 20);
        write_at(&file, &vec![0; 1 << 20], 1 << 20).unwrap();
        write_at(&file, &[0; HOLE_WORTH], 8 << 20).unwrap();
        assert_eq!(allocated(&file), 0);
        write_at(&file, &[9; 4096], 4 << 20).unwrap();
        // Over data, and over data and a hole together, they are written.
        write_at(&file, &[0; HOLE_WORTH], (4 << 20) - 4096).unwrap();
        let mut back = vec![0xee; 4096];
        read_zero_filled(&file, &mut back, 4 << 20).unwrap();
        assert_eq!(back, [0; 4096]);
        // At and past the end a write makes the file longer, whatever it holds.
        write_at(&file, &[0; HOLE_WORTH], (16 << 20) - 512).unwrap();
        assert_eq!(file.metadata().unwrap().len(), (16 << 20) - 512 + HOLE_WORTH as u64);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_range_written_with_zeros_reads_as_zeros_and_gives_back_what_it_can() {
        const M: u64 = 1 << 20;
        let dir = directory("zero-range");
        let mut image = Image::Raw(raw(&dir, 64 * M));
        image.write(&vec![0xab; 4 << 20], 0).unwrap();
        // Where the file has data next: blocks are not counted, APFS keeps some ahead of a writer for a while.
        let data = |image: &Image, at: u64| next_in_file(image.raw_file().unwrap(), at).unwrap();
        image.flush().unwrap();
        // Ends that are not on the host's blocks.
        image.write_zeroes(512, M, true).unwrap();
        assert_eq!(bytes(&image, 0, 512), [0xab; 512]);
        assert_eq!(bytes(&image, 512, 1 << 20), vec![0; 1 << 20]);
        assert_eq!(bytes(&image, M + 512, 512), [0xab; 512]);
        assert_eq!(data(&image, 4096), Some(M), "the whole blocks inside are a hole");
        // Asked to keep the room.
        image.write_zeroes(2 * M, M, false).unwrap();
        assert_eq!(bytes(&image, 2 * M, 1 << 20), vec![0; 1 << 20]);
        assert_eq!(data(&image, 2 * M), Some(2 * M));
        // Over a hole, either way, nothing is taken up.
        for deallocate in [false, true] {
            image.write_zeroes(32 * M + 512, 2 * M, deallocate).unwrap();
            assert_eq!(data(&image, 32 * M), None);
        }
        // Parts of one block.
        image.write_zeroes(3 * M + 512, 1024, true).unwrap();
        assert_eq!(bytes(&image, 3 * M, 2048), [[0xab; 512], [0; 512], [0; 512], [0xab; 512]].concat());
        // To the end and past it: the file is as long as before.
        image.write(&[1; 4096], 64 * M - 4096).unwrap();
        image.write_zeroes(64 * M - 512, 4096, true).unwrap();
        assert_eq!(bytes(&image, 64 * M - 1024, 1024), [[1; 512], [0; 512]].concat());
        image.write_zeroes(65 * M, M, true).unwrap();
        assert_eq!(image.size().unwrap(), 64 * M);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn zeros_in_a_copy_that_shares_its_blocks_leave_the_first_alone() {
        let dir = directory("zero-clone");
        let file = raw(&dir, 1 << 20);
        file.write_all_at(&[7; 1 << 20], 0).unwrap();
        file.sync_all().unwrap();
        // How a snapshot is taken.
        std::fs::copy(dir.join("a.img"), dir.join("b.img")).unwrap();
        let mut image = open(&dir.join("a.img")).unwrap();
        image.write_zeroes(100, 500_000, true).unwrap();
        assert_eq!(bytes(&image, 100, 500_000), vec![0; 500_000]);
        assert_eq!(std::fs::read(dir.join("b.img")).unwrap(), vec![7; 1 << 20]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn zeros_take_no_room_in_an_image_and_hide_what_is_underneath() {
        let dir = directory("zero-image");
        std::fs::write(dir.join("base.img"), [vec![1; 3 * CLUSTER as usize], vec![0; CLUSTER as usize]].concat())
            .unwrap();
        create(&dir.join("top.ndisk"), 1 << 24, Some(Path::new("base.img"))).unwrap();
        create(&dir.join("alone.ndisk"), 1 << 24, None).unwrap();
        for (name, under) in [("alone.ndisk", 0), ("top.ndisk", 1)] {
            let path = dir.join(name);
            let mut image = open(&path).unwrap();
            let length = || std::fs::metadata(&path).unwrap().len();
            let empty = length();
            // Zeros where zeros are read already, written or asked for.
            image.write(&vec![0; 1 << 20], 4 * CLUSTER).unwrap();
            image.write(&[0; 512], 3 * CLUSTER + 512).unwrap();
            for deallocate in [false, true] {
                image.write_zeroes(3 * CLUSTER + 512, 1 << 20, deallocate).unwrap();
            }
            assert_eq!(length(), empty, "{name}");
            // Part of a cluster over the backing file's data, and whole ones.
            image.write_zeroes(512, 1024, true).unwrap();
            assert_eq!(bytes(&image, 0, 2048), [[under; 512], [0; 512], [0; 512], [under; 512]].concat());
            image.write_zeroes(CLUSTER, CLUSTER, false).unwrap();
            image.write(&vec![0; CLUSTER as usize], 2 * CLUSTER).unwrap();
            assert_eq!(bytes(&image, CLUSTER, 2 * CLUSTER as usize), vec![0; 2 * CLUSTER as usize], "{name}");
            // Over what the image itself holds, part of it and all of it.
            image.write(&vec![5; 2 * CLUSTER as usize], 8 * CLUSTER).unwrap();
            image.write_zeroes(8 * CLUSTER + 512, 512, true).unwrap();
            assert_eq!(bytes(&image, 8 * CLUSTER, 1536), [[5; 512], [0; 512], [5; 512]].concat());
            image.write_zeroes(8 * CLUSTER, 2 * CLUSTER, true).unwrap();
            assert_eq!(bytes(&image, 8 * CLUSTER, 2 * CLUSTER as usize), vec![0; 2 * CLUSTER as usize]);
            assert!(image.write_zeroes((1 << 24) - 512, 1024, true).is_err(), "past the end");
            image.flush().unwrap();
            drop(image);
            let image = open(&path).unwrap();
            assert_eq!(bytes(&image, CLUSTER, 2 * CLUSTER as usize), vec![0; 2 * CLUSTER as usize], "{name}");
            assert_eq!(bytes(&image, 0, 1024), [[under; 512], [0; 512]].concat());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Run by hand with `NOTVM_TEST_VOLUME` naming a folder on a small volume of its own (a disk image of at most
    /// 200 MB, of APFS, HFS+ or ExFAT), which this fills.
    #[test]
    #[ignore = "needs a small volume of its own"]
    fn zeros_on_the_volume_under_test_and_with_it_full() {
        const M: u64 = 1 << 20;
        let volume = PathBuf::from(std::env::var_os("NOTVM_TEST_VOLUME").expect("NOTVM_TEST_VOLUME"));
        let path = volume.join("a.img");
        let _ = std::fs::remove_file(&path);
        let file = File::options().read(true).write(true).create_new(true).open(&path).unwrap();
        file.set_len(32 * M).unwrap();
        let mut image = Image::from(file);
        image.write(&vec![0xab; 16 << 20], 0).unwrap();
        image.flush().unwrap();
        let check = |image: &Image, what: &str| {
            println!("{what}: holes are told: {}", tells_holes(image.raw_file().unwrap()));
            assert_eq!(bytes(image, 0, 512), [0xab; 512], "{what}");
            assert_eq!(bytes(image, 512, 8 << 20), vec![0; 8 << 20], "{what}");
            assert_eq!(bytes(image, 8 * M + 512, 512), [0xab; 512], "{what}");
        };
        image.write_zeroes(512, 4 * M, true).unwrap();
        image.write_zeroes(512 + 4 * M, 2 * M, false).unwrap();
        image.write(&vec![0; 2 << 20], 512 + 6 * M).unwrap();
        image.write(&[0; 512], 20 * M).unwrap();
        check(&image, "with room");
        // Fill the volume, then ask again.
        let mut fill = File::create(volume.join("fill")).unwrap();
        for size in [1 << 20, 4096] {
            while io::Write::write_all(&mut fill, &vec![1; size]).is_ok() {}
        }
        let _ = fill.sync_all();
        for deallocate in [true, false] {
            println!("full, deallocate {deallocate}: {:?}", image.write_zeroes(512, 8 * M, deallocate));
            check(&image, "full");
        }
        println!("full, zeros over a hole: {:?}", image.write(&vec![0; 1 << 20], 24 * M));
        println!("full, data into a hole: {:?}", image.write(&vec![5; 8 << 20], 24 * M));
        println!("full, flush: {:?}", image.flush());
        check(&image, "after");
        std::fs::remove_file(volume.join("fill")).unwrap();
        std::fs::remove_file(&path).unwrap();
    }

    /// Run as the one above. The volume is filled, and writes of single sectors and odd lengths into holes fail; what
    /// is around them in their blocks still reads as zeros, in the file and in a clone of it.
    #[test]
    #[ignore = "needs a small volume of its own"]
    fn writes_that_fail_on_a_full_volume_leave_their_neighbours_alone() {
        const SIZE: u64 = 32 << 20;
        let volume = PathBuf::from(std::env::var_os("NOTVM_TEST_VOLUME").expect("NOTVM_TEST_VOLUME"));
        let mut failed = 0;
        for seed in 1..=8u64 {
            let (path, fill, copy) = (volume.join("b.img"), volume.join("fill"), volume.join("c.img"));
            for old in [&path, &fill, &copy] {
                let _ = std::fs::remove_file(old);
            }
            let file = File::options().read(true).write(true).create_new(true).open(&path).unwrap();
            let file = DiskFile::from(file);
            file.set_len(SIZE).unwrap();
            // What each sector reads as, where that is known: not where a write failed.
            let mut model = vec![Some(0u8); (SIZE / 512) as usize];
            let mut random = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let mut next = |below: u64| {
                random ^= random << 13;
                random ^= random >> 7;
                random ^= random << 17;
                random % below
            };
            let check = |file: &File, model: &[Option<u8>], what: &str| {
                let mut all = vec![0; SIZE as usize];
                read_zero_filled(file, &mut all, 0).unwrap();
                for (i, (sector, expect)) in all.chunks(512).zip(model).enumerate() {
                    if let Some(byte) = *expect {
                        assert!(sector.iter().all(|&b| b == byte), "seed {seed}, {what}: sector {i}");
                    }
                }
            };
            for step in 0..2000 {
                if step == 700 {
                    let mut filler = File::create(&fill).unwrap();
                    for size in [1 << 20, 4096] {
                        while io::Write::write_all(&mut filler, &vec![1; size]).is_ok() {}
                    }
                    let _ = filler.sync_all();
                }
                let choice = next(100);
                let at = next(SIZE / 512 - 800);
                let n = [1, 3, 8, 9, 16, 64, 128, 376, 700][next(9) as usize];
                let sectors = at as usize..(at + n) as usize;
                if choice < 65 {
                    let byte = next(255) as u8 + 1;
                    let written = write_at(&file, &vec![byte; (n * 512) as usize], at * 512);
                    failed += u32::from(written.is_err());
                    model[sectors].fill(written.is_ok().then_some(byte));
                } else if choice < 85 {
                    let (start, stop) =
                        ((at * 512).next_multiple_of(HOST_PAGE), (at + n) * 512 / HOST_PAGE * HOST_PAGE);
                    if start < stop {
                        let whole = (start / 512) as usize..(stop / 512) as usize;
                        model[whole].fill(punch(&file, start, stop - start).then_some(0));
                    }
                } else if choice < 95 {
                    let _ = barrier(&file);
                    check(&file, &model, "live");
                } else {
                    let _ = std::fs::remove_file(&copy);
                    let name = |p: &Path| std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
                    // SAFETY: two names that end in a zero.
                    if unsafe { libc::clonefile(name(&path).as_ptr(), name(&copy).as_ptr(), 0) } == 0 {
                        check(&File::open(&copy).unwrap(), &model, "clone");
                    }
                }
            }
            for old in [&path, &fill, &copy] {
                let _ = std::fs::remove_file(old);
            }
        }
        assert!(failed > 0, "the volume never filled");
    }

    /// Pieces of `memory`, of odd lengths and not in order of address, that make up `len` bytes.
    fn scattered(memory: &mut [u8], len: usize, random: &mut impl FnMut(u64) -> u64) -> Vec<libc::iovec> {
        let mut places = Vec::new();
        let (mut left, mut rest) = (len, memory);
        while left > 0 {
            let n = (1 + random(9000) as usize).min(left);
            let (piece, after) = rest.split_at_mut(n);
            places.push(libc::iovec { iov_base: piece.as_mut_ptr().cast(), iov_len: n });
            (left, rest) = (left - n, after);
        }
        places.reverse();
        places
    }

    fn gathered(places: &Places) -> Vec<u8> {
        // SAFETY: the test's own memory.
        let piece = |p: &libc::iovec| unsafe { std::slice::from_raw_parts(p.iov_base.cast::<u8>(), p.iov_len) };
        places.iter().flat_map(piece).copied().collect()
    }

    #[test]
    fn what_goes_straight_to_and_from_memory_is_what_goes_through_a_buffer() {
        let dir = directory("places");
        create(&dir.join("base.ndisk"), 1 << 20, None).unwrap();
        create(&dir.join("d.ndisk"), 1 << 20, None).unwrap();
        create(&dir.join("top.ndisk"), 1 << 20, Some(Path::new("base.ndisk"))).unwrap();
        let raw = Image::Raw(raw(&dir, 1 << 19));
        let mut state = 7u64;
        let mut random = |n: u64| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (state >> 33) % n
        };
        for mut disk in [raw, open(&dir.join("d.ndisk")).unwrap(), open(&dir.join("top.ndisk")).unwrap()] {
            let mut expected = vec![0u8; 1 << 20];
            let mut memory = vec![0u8; 1 << 20];
            let (mut read, mut written) = (0, 0);
            for step in 0..600u32 {
                let unit = if random(4) == 0 { 512 } else { 4096 };
                let off = random((1 << 20) / unit) * unit;
                let len = ((1 + random(60)) * unit).min((1 << 20) - off) as usize;
                let places = scattered(&mut memory, len, &mut random);
                let range = off as usize..off as usize + len;
                if step % 2 == 0 {
                    let byte = if random(3) == 0 { 0 } else { step as u8 };
                    // SAFETY: the places are `memory`, which nothing else touches.
                    unsafe {
                        places.iter().for_each(|p| std::ptr::write_bytes(p.iov_base.cast::<u8>(), byte, p.iov_len));
                        match disk.write_places(&places, off) {
                            Some(done) => (written += 1, done.unwrap()).1,
                            None => disk.write(&gathered(&places), off).unwrap(),
                        }
                    }
                    expected[range].fill(byte);
                } else {
                    // SAFETY: as above.
                    match unsafe { disk.read_places(&places, off) } {
                        Some(done) => (read += 1, done.unwrap()).1,
                        None => continue,
                    }
                    assert!(gathered(&places) == expected[range], "step {step}");
                }
                if step % 97 == 0 {
                    let from = random(12) * CLUSTER;
                    disk.write_zeroes(from, 2 * CLUSTER, true).unwrap();
                    expected[from as usize..(from + 2 * CLUSTER) as usize].fill(0);
                }
            }
            assert!(read > 50 && written > 50, "{read} read and {written} written the short way");
            assert!(bytes(&disk, 0, 1 << 20) == expected);
            let places = scattered(&mut memory, 8192, &mut random);
            if !disk.grows() {
                // SAFETY: as above.
                assert!(unsafe { disk.read_places(&places, (1 << 20) - 4096) }.unwrap().is_err(), "past the end");
                assert!(unsafe { disk.write_places(&places, (1 << 20) - 4096) }.is_none());
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn leaves_the_image_underneath_alone() {
        let dir = directory("under");
        let base = dir.join("base.img");
        std::fs::write(&base, vec![1; 3 * CLUSTER as usize]).unwrap();
        let top = dir.join("top.ndisk");
        create(&top, 1 << 20, Some(Path::new("base.img"))).unwrap();
        let mut image = open(&top).unwrap();
        assert_eq!(bytes(&image, 0, 2), [1, 1]);
        image.write(&[2; 4], 4).unwrap();
        assert_eq!(bytes(&image, 2, 8), [1, 1, 2, 2, 2, 2, 1, 1]);
        // Discarded means gone, not "what was underneath".
        image.discard(CLUSTER, CLUSTER);
        assert_eq!(bytes(&image, CLUSTER, 2), [0, 0]);
        // Past the end of the smaller disk underneath.
        assert_eq!(bytes(&image, 3 * CLUSTER - 1, 2), [1, 0]);
        image.flush().unwrap();
        drop(image);
        assert_eq!(std::fs::read(&base).unwrap(), vec![1; 3 * CLUSTER as usize]);
        // Written to since: the two no longer belong together.
        std::fs::write(&base, vec![3; CLUSTER as usize]).unwrap();
        assert!(open(&top).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Holes, barriers, reads and writes at once: what a clone has is what is on the drive.
    #[test]
    fn what_was_written_beside_holes_and_barriers_is_on_the_drive() {
        const LEN: u64 = 1 << 20;
        const USED: u64 = 3 * CLUSTER;
        const ROUNDS: usize = 200;
        let dir = directory("on-the-drive");
        let (file, path, copy) = (raw(&dir, LEN), dir.join("a.img"), dir.join("copy"));
        let name = |p: &Path| std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
        // The threads stay and begin each round together: ones that are new each time hardly meet.
        let together = std::sync::Barrier::new(5);
        let wrong = std::thread::scope(|threads| {
            for t in 1..5 {
                let (file, together) = (&file, &together);
                threads.spawn(move || {
                    let mut rng = Rng::new(t * 7919 + u64::from(std::process::id()));
                    let mut buf = vec![0; CLUSTER as usize];
                    for _ in 0..ROUNDS {
                        together.wait();
                        for _ in 0..30 {
                            // Whole clusters, and a few blocks anywhere.
                            let (at, len) = match rng.below(3) {
                                0 => (rng.below(3) * CLUSTER, CLUSTER),
                                _ => (rng.below(USED / HOST_PAGE) * HOST_PAGE, (1 + rng.below(4)) * HOST_PAGE),
                            };
                            let buf = &mut buf[..len.min(USED - at) as usize];
                            match rng.below(20) {
                                0..4 => drop(punch(file, at, buf.len() as u64)),
                                4..6 => barrier(file).unwrap(),
                                6..11 => read_zero_filled(file, buf, at).unwrap(),
                                _ => {
                                    buf.fill(1 + rng.below(255) as u8);
                                    file.write_all_at(buf, at).unwrap();
                                }
                            }
                        }
                        together.wait();
                    }
                });
            }
            let mut wrong = Vec::new();
            for round in 0..ROUNDS {
                together.wait();
                together.wait();
                barrier(&file).unwrap();
                let _ = std::fs::remove_file(&copy);
                // SAFETY: two names that end in a zero.
                assert_eq!(unsafe { libc::clonefile(name(&path).as_ptr(), name(&copy).as_ptr(), 0) }, 0);
                if std::fs::read(&path).unwrap() != std::fs::read(&copy).unwrap() {
                    wrong.push(round);
                }
            }
            wrong
        });
        assert!(wrong.is_empty(), "not all on the drive after rounds {wrong:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn past_the_end_of_a_smaller_image_underneath_there_are_zeros() {
        let dir = directory("smaller");
        let (below, path) = (dir.join("below.ndisk"), dir.join("a.ndisk"));
        create(&below, 2 * CLUSTER, None).unwrap();
        create(&path, 8 * CLUSTER, Some(Path::new("below.ndisk"))).unwrap();
        let mut disk = open(&path).unwrap();
        assert_eq!(bytes(&disk, CLUSTER, 4 * CLUSTER as usize), vec![0; 4 * CLUSTER as usize]);
        // A part of a cluster, which takes what is around it from underneath.
        disk.write(&[7; 512], 5 * CLUSTER + 512).unwrap();
        disk.write_zeroes(6 * CLUSTER, 512, false).unwrap();
        assert_eq!(bytes(&disk, 5 * CLUSTER, 1536), [[0; 512], [7; 512], [0; 512]].concat());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_was_flushed_survives_without_a_goodbye() {
        let dir = directory("crash");
        let path = dir.join("a.ndisk");
        create(&path, 1 << 24, None).unwrap();
        let mut image = open(&path).unwrap();
        image.write(&[5; 8], 0).unwrap();
        image.flush().unwrap();
        image.write(&[6; 8], 1 << 20).unwrap();
        std::mem::forget(image); // the machine stops here
        let image = open(&path).unwrap();
        assert_eq!(bytes(&image, 0, 8), [5; 8]);
        assert_eq!(bytes(&image, 1 << 20, 8), [0; 8]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_freed_cluster_is_not_reused_before_a_flush() {
        let dir = directory("reuse");
        let path = dir.join("a.ndisk");
        create(&path, 1 << 24, None).unwrap();
        let mut image = open(&path).unwrap();
        image.write(&[1; 8], 0).unwrap();
        image.flush().unwrap();
        let length = || std::fs::metadata(&path).unwrap().len();
        let before = length();
        image.discard(0, CLUSTER);
        image.write(&[2; 8], CLUSTER).unwrap();
        assert_eq!(length(), before + CLUSTER);
        image.flush().unwrap();
        image.write(&[3; 8], 2 * CLUSTER).unwrap();
        assert_eq!(length(), before + CLUSTER);
        assert_eq!(bytes(&image, 2 * CLUSTER, 10), [3, 3, 3, 3, 3, 3, 3, 3, 0, 0]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_changes_while_a_flush_is_under_way_is_left_to_the_next_one() {
        let dir = directory("flush");
        let path = dir.join("d.ndisk");
        create(&path, 1 << 20, None).unwrap();
        let mut disk = open(&path).unwrap();
        disk.write(&[1; 4096], 0).unwrap();
        disk.write(&[2; 4096], CLUSTER).unwrap();
        disk.flush().unwrap();
        // The first cluster is let go, and a flush of that begins.
        disk.discard(0, CLUSTER);
        let flush = disk.begin_flush().unwrap();
        // Meanwhile a new cluster is written, which must not go where the first was, and the second is let go.
        disk.write(&[3; 4096], 2 * CLUSTER).unwrap();
        disk.discard(CLUSTER, CLUSTER);
        let entries = |disk: &Image| match disk {
            Image::Cow(cow) => (cow.table[2], cow.free.clone(), cow.freed.clone()),
            _ => unreachable!(),
        };
        let first = data_start(1 << 20);
        let (third, free, freed) = entries(&disk);
        assert_eq!((third, free, freed), (first + 2 * CLUSTER, vec![], vec![first + CLUSTER]));
        flush.write_out(disk.table_file().unwrap()).unwrap();
        disk.end_flush(flush, true);
        assert_eq!(entries(&disk).1, vec![first], "only what the table on the disk no longer points at");
        // Dead now: the file holds what was there when the flush began, and nothing of what came after.
        let after = |path: &Path| open(path).map(|d| [0, 1, 2].map(|c| bytes(&d, c * CLUSTER, 1)[0])).unwrap();
        std::fs::copy(&path, dir.join("dead.ndisk")).unwrap();
        let dead = after(&dir.join("dead.ndisk"));
        assert_eq!((dead[0], dead[2]), (0, 0));
        // One that fails is done again by the next.
        disk.write(&[4; 4096], 3 * CLUSTER).unwrap();
        let failed = disk.begin_flush().unwrap();
        disk.end_flush(failed, false);
        assert_eq!(entries(&disk).2, vec![first + CLUSTER]);
        disk.flush().unwrap();
        std::fs::copy(&path, dir.join("later.ndisk")).unwrap();
        assert_eq!(after(&dir.join("later.ndisk")), [0, 0, 3]);
        assert_eq!(bytes(&open(&dir.join("later.ndisk")).unwrap(), 3 * CLUSTER, 1), [4]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_flush_of_a_file_shorter_than_its_table_lengthens_it_first() {
        let dir = directory("short-table");
        File::create(dir.join("base.img")).unwrap().set_len(CLUSTER).unwrap();
        let path = dir.join("d.ndisk");
        // A table of 4 MiB.
        let size = 32 << 30;
        create(&path, size, Some(Path::new("base.img"))).unwrap();
        File::options().write(true).open(&path).unwrap().set_len(HOST_PAGE).unwrap();
        let mut disk = open(&path).unwrap();
        // Only the last page of the table changes, and no cluster is placed.
        disk.discard(size - CLUSTER, CLUSTER);
        let flush = disk.begin_flush().unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), data_start(size));
        flush.write_out(disk.table_file().unwrap()).unwrap();
        disk.end_flush(flush, true);
        assert_eq!(std::fs::metadata(&path).unwrap().len(), data_start(size));
        drop(disk);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn room_set_aside_is_part_of_the_disk_only_once_it_is_settled() {
        let dir = directory("room");
        let path = dir.join("d.ndisk");
        create(&path, 1 << 20, None).unwrap();
        let mut disk = open(&path).unwrap();
        let mut data = vec![7u8; 2 * CLUSTER as usize];
        let len = data.len();
        let places = [libc::iovec { iov_base: data.as_mut_ptr().cast(), iov_len: len }];
        assert!(disk.set_aside(4096, len).is_none(), "not whole clusters");
        assert!(disk.set_aside(15 * CLUSTER, len).is_none(), "past the end");
        let room = disk.set_aside(CLUSTER, len).unwrap();
        // SAFETY: the places are `data`, which nothing else touches.
        unsafe { disk.fill(&room, &places).unwrap() };
        assert_eq!(bytes(&disk, CLUSTER, 1), [0], "not yet");
        // Another write to the first of them comes in between.
        disk.write(&[9; 512], CLUSTER).unwrap();
        disk.settle(room, true);
        assert_eq!(bytes(&disk, CLUSTER, len), data);
        // One that fails leaves the disk as it was, and its room to the next.
        let room = disk.set_aside(CLUSTER, len).unwrap();
        let places = room.places.clone();
        disk.settle(room, false);
        assert_eq!(bytes(&disk, CLUSTER, len), data);
        let again = disk.set_aside(4 * CLUSTER, len).unwrap();
        assert_eq!(BTreeSet::from_iter(places), BTreeSet::from_iter(again.places.clone()));
        disk.settle(again, false);
        disk.flush().unwrap();
        drop(disk);
        let disk = open(&path).expect("no cluster is there twice");
        assert_eq!(bytes(&disk, CLUSTER, len), data);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn behaves_like_a_disk_under_random_use() {
        let dir = directory("random");
        let path = dir.join("a.ndisk");
        const SIZE: usize = 1 << 21;
        create(&path, SIZE as u64, None).unwrap();
        let mut model = vec![0u8; SIZE];
        let mut image = open(&path).unwrap();
        let mut rng = Rng::new(7);
        for _ in 0..4000 {
            let at = rng.below(SIZE as u64) as usize;
            let len = (rng.below(200_000) as usize + 1).min(SIZE - at);
            match rng.below(10) {
                9 if rng.below(2) == 0 => {
                    image.write_zeroes(at as u64, len as u64, rng.below(2) == 0).unwrap();
                    model[at..at + len].fill(0);
                }
                0..4 => {
                    let data = rng.bytes(len);
                    image.write(&data, at as u64).unwrap();
                    model[at..at + len].copy_from_slice(&data);
                }
                4..8 => assert_eq!(bytes(&image, at as u64, len), &model[at..at + len]),
                8 => {
                    image.discard(at as u64, len as u64);
                    let (a, b) =
                        (at.next_multiple_of(CLUSTER as usize), (at + len) / CLUSTER as usize * CLUSTER as usize);
                    if a < b {
                        model[a..b].fill(0);
                    }
                }
                _ => {
                    image.flush().unwrap();
                    if rng.below(4) == 0 {
                        drop(image);
                        image = open(&path).unwrap();
                    }
                }
            }
        }
        drop(image);
        // To raw and back, the contents are the same.
        let raw = dir.join("b.img");
        convert(&path, &raw, 0).unwrap();
        assert!(std::fs::read(&raw).unwrap() == model);
        let again = dir.join("c.ndisk");
        convert(&raw, &again, 0).unwrap();
        assert!(bytes(&open(&again).unwrap(), 0, SIZE) == model);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn copying_a_mostly_empty_disk_skips_what_is_empty() {
        let dir = directory("sparse");
        let raw = dir.join("a.img");
        let file = File::create_new(&raw).unwrap();
        file.set_len(1 << 40).unwrap();
        file.write_all_at(&[4; 8], 1 << 39).unwrap();
        drop(file);
        // A terabyte read through would take minutes.
        let cow = dir.join("b.ndisk");
        convert(&raw, &cow, 0).unwrap();
        let top = dir.join("c.ndisk");
        create(&top, 1 << 40, Some(Path::new("b.ndisk"))).unwrap();
        let flat = dir.join("d.img");
        convert(&top, &flat, 0).unwrap();
        assert_eq!(bytes(&open(&flat).unwrap(), 1 << 39, 10), [4, 4, 4, 4, 4, 4, 4, 4, 0, 0]);
        assert!(std::fs::metadata(&flat).unwrap().blocks() * 512 < 1 << 24);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_copy_elsewhere_finds_the_same_image_underneath() {
        let dir = directory("copy");
        std::fs::write(dir.join("base.img"), [1; 512]).unwrap();
        let top = dir.join("top.ndisk");
        create(&top, 1 << 20, Some(Path::new("base.img"))).unwrap();
        std::fs::create_dir(dir.join("away")).unwrap();
        let copy = dir.join("away/copy.ndisk");
        std::fs::copy(&top, &copy).unwrap();
        assert!(open(&copy).is_err());
        // Outside the library the copy cannot be given a whole path, so it is refused rather than made unopenable.
        assert!(follow_copy(&top, &copy).is_err());
        assert!(open(&copy).is_err());
        // A copy beside the same image is found by a name; one in the library by a whole path.
        let beside = dir.join("beside.ndisk");
        std::fs::copy(&top, &beside).unwrap();
        follow_copy(&top, &beside).unwrap();
        assert_eq!(Header::read(&File::open(&beside).unwrap()).unwrap().backing.unwrap(), Path::new("base.img"));
        assert_eq!(bytes(&open(&beside).unwrap(), 0, 4), [1; 4]);
        LIBRARY.with(|l| *l.borrow_mut() = Some(dir.canonicalize().unwrap()));
        follow_copy(&top, &copy).unwrap();
        assert!(Header::read(&File::open(&copy).unwrap()).unwrap().backing.unwrap().is_absolute());
        assert_eq!(bytes(&open(&copy).unwrap(), 0, 4), [1; 4]);
        LIBRARY.with(|l| *l.borrow_mut() = None);
        // The library's folder is not an image's to name from outside it.
        assert!(open(&copy).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn new_images_are_private_to_the_user() {
        let dir = directory("modes");
        let (new, raw) = (dir.join("a.ndisk"), dir.join("b.img"));
        create(&new, 1 << 20, None).unwrap();
        assert_eq!(std::fs::metadata(&new).unwrap().mode() & 0o777, 0o600);
        convert(&new, &raw, 0).unwrap();
        assert_eq!(std::fs::metadata(&raw).unwrap().mode() & 0o777, 0o600);
        let flat = dir.join("c.ndisk");
        convert(&raw, &flat, 0).unwrap();
        assert_eq!(std::fs::metadata(&flat).unwrap().mode() & 0o777, 0o600);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn refuses_damaged_images() {
        let dir = directory("damaged");
        let path = dir.join("a.ndisk");
        create(&path, 1 << 24, None).unwrap();
        for entry in [2u64, 123, CLUSTER, 1 << 60] {
            let file = File::options().write(true).open(&path).unwrap();
            file.write_all_at(&entry.to_le_bytes(), TABLE).unwrap();
            assert!(open(&path).is_err(), "entry {entry}");
        }
        let mut rng = Rng::new(1);
        for _ in 0..200 {
            let mut header = rng.bytes(64);
            if rng.below(2) == 0 {
                header[..8].copy_from_slice(MAGIC);
            }
            std::fs::write(&path, header).unwrap();
            let _ = open(&path);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Images whose header, table or data were changed, one that sits on another and one that does not: opened if they
    /// are still whole, and then used as a disk is. An error is fine; a panic or a hang is not.
    #[test]
    fn damaged_images_are_errors_and_never_panics() {
        let dir = directory("fuzz");
        let size = 1 << 22;
        let (base, top) = (dir.join("base.ndisk"), dir.join("top.ndisk"));
        create(&base, size, None).unwrap();
        let mut rng = Rng::new(5);
        let mut image = open(&base).unwrap();
        for _ in 0..12 {
            let at = rng.below(size - 70_000);
            image.write(&rng.blob(70_000), at).unwrap();
        }
        image.discard(CLUSTER, 2 * CLUSTER);
        image.flush().unwrap();
        drop(image);
        create(&top, size, Some(Path::new("base.ndisk"))).unwrap();
        let mut image = open(&top).unwrap();
        for _ in 0..8 {
            let at = rng.below(size - 4096);
            image.write(&rng.bytes(4096), at).unwrap();
        }
        image.flush().unwrap();
        drop(image);
        let pristine = [("a.ndisk", std::fs::read(&base).unwrap()), ("top.ndisk", std::fs::read(&top).unwrap())];
        for seed in crate::fuzz::seeds("ndisk", 400) {
            let mut rng = Rng::new(seed);
            let (name, good) = &pristine[(seed % 2) as usize];
            let mut bytes = good.clone();
            rng.damage(&mut bytes);
            // The table is in the second cluster: entries that point at the header, at each other, or off the end.
            for _ in 0..rng.below(4) {
                let at = TABLE as usize + (rng.below(clusters(size) as u64) * 8) as usize;
                if at + 8 <= bytes.len() {
                    bytes[at..at + 8].copy_from_slice(&rng.value().to_le_bytes());
                }
            }
            let path = dir.join(name);
            std::fs::write(&path, &bytes).unwrap();
            let Ok(mut image) = open(&path) else { continue };
            let disk = image.size().unwrap();
            for _ in 0..24 {
                let at = rng.below(disk + 8);
                let len = rng.below(200_000) as usize;
                let mut buf = vec![0; len];
                match rng.below(6) {
                    0 | 1 => drop(image.read(&mut buf, at)),
                    2 => drop(image.write(&rng.bytes(len.min(70_000)), at)),
                    3 => image.discard(at, rng.value() >> rng.below(40)),
                    4 => drop(image.next_data(at)),
                    _ => drop(image.flush()),
                }
            }
            drop(image.flush());
            let (mut at, mut seen) = (0, 0);
            while let Ok(Some(data)) = image.next_data(at) {
                assert!(data >= at, "{data} is before {at}");
                at = data + 1;
                seen += 1;
                if seen > 100 {
                    break;
                }
            }
            drop(image);
            let _ = info(&path);
            let _ = convert(&path, &dir.join("out.img"), 0);
            let _ = std::fs::remove_file(dir.join("out.img"));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_raw_disk_is_never_taken_for_an_image() {
        let dir = directory("probe");
        let path = dir.join("a.img");
        let mut header = MAGIC.to_vec();
        header.resize(4096, 0xff);
        std::fs::write(&path, &header).unwrap();
        assert!(matches!(open(&path).unwrap(), Image::Raw(_)));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
