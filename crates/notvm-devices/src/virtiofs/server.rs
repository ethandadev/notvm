//! The FUSE side of a shared folder: the requests of the guest's virtiofs driver, carried out on one directory.
//!
//! The guest is not trusted with anything outside that directory. Every path is walked from it one name at a time
//! without following symbolic links (the guest resolves those itself, inside its own view), and a name is never
//! `..` or holds a `/`.
use crate::image::reach;
use std::collections::HashMap;
use std::ffi::{CString, OsString};
use std::fs::File;
use std::io::{Error, Result, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, Weak};

/// The most a single WRITE carries.
pub const MAX_WRITE: usize = 1 << 20;

pub(super) const ROOT: u64 = 1;
/// The most files and directories the guest may have open at once. Each file is a descriptor of this process, which
/// has few of them, and each directory a listing.
pub(super) const MAX_HANDLES: usize = 4096;
/// The most files and directories the guest may know at once. It says when it has forgotten one; a guest that does
/// not would have this process remember every name it was ever told.
const MAX_NODES: usize = 1 << 21;
/// The most deleted files held open for the guest, beside its handles. Each is a descriptor of this process, and stays
/// for as long as the guest knows the file, which may be long after it has closed it.
const MAX_KEPT: usize = MAX_HANDLES;
/// The most directory entries held for the guest between all the directories it has open. One directory alone may
/// hold more.
const MAX_LISTED: usize = 1 << 20;
/// The guest user and group that the shared files appear to belong to: the first ordinary one of a Linux system.
const GUEST_ID: u32 = 1000;
/// How long the guest may go on believing what it was told, in seconds. The Mac changes files too.
const VALID: u64 = 1;

/// A file that the guest wants longer by no more than this has zeros added. Setting its length would cut off what the
/// Mac adds between that and the look at the length before; for more it is done all the same, as zeros take room.
const ADDED_AS_ZEROS: u64 = 1 << 20;

// macOS's flags for the calls that take a path below an open directory: no symbolic link anywhere on the way, and
// nothing outside that directory (`sys/fcntl.h`, `sys/stdio.h`).
const AT_SYMLINK_NOFOLLOW_ANY: i32 = 0x800;
const AT_RESOLVE_BENEATH: i32 = 0x2000;
const O_RESOLVE_BENEATH: i32 = 0x1000;
const RENAME_NOFOLLOW_ANY: u32 = 0x10;
const RENAME_RESOLVE_BENEATH: u32 = 0x20;
const BELOW: i32 = AT_SYMLINK_NOFOLLOW_ANY | AT_RESOLVE_BENEATH;
/// macOS's error for a path that leads out of the directory.
const ENOTCAPABLE: i32 = 107;

// Linux error numbers, where macOS's differ.
const LINUX_EAGAIN: i32 = 11;
const LINUX_ENAMETOOLONG: i32 = 36;
const LINUX_ENOSYS: i32 = 38;
const LINUX_ENOTEMPTY: i32 = 39;
const LINUX_ELOOP: i32 = 40;
const LINUX_EOVERFLOW: i32 = 75;
const LINUX_EOPNOTSUPP: i32 = 95;
const LINUX_EILSEQ: i32 = 84;
const LINUX_ESTALE: i32 = 116;
const LINUX_EDQUOT: i32 = 122;

// Linux open flags.
const L_ACCESS: u32 = 3;
const L_EXCL: u32 = 0o200;
pub(super) const L_TRUNC: u32 = 0o1000;
const L_APPEND: u32 = 0o2000;

/// An error as the guest knows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Errno(i32);

impl From<Error> for Errno {
    fn from(e: Error) -> Errno {
        Errno(match e.raw_os_error().unwrap_or(libc::EIO) {
            libc::EAGAIN => LINUX_EAGAIN,
            libc::ENAMETOOLONG => LINUX_ENAMETOOLONG,
            libc::ENOSYS => LINUX_ENOSYS,
            libc::ENOTEMPTY => LINUX_ENOTEMPTY,
            libc::ELOOP => LINUX_ELOOP,
            libc::EOVERFLOW => LINUX_EOVERFLOW,
            libc::ENOTSUP | libc::EOPNOTSUPP => LINUX_EOPNOTSUPP,
            // A name that is not Unicode, which a Mac's disk does not take.
            libc::EILSEQ => LINUX_EILSEQ,
            libc::ESTALE => LINUX_ESTALE,
            libc::EDQUOT => LINUX_EDQUOT,
            ENOTCAPABLE => libc::ENOENT,
            // The rest of the common ones are numbered alike.
            n @ 1..=34 => n,
            _ => libc::EIO,
        })
    }
}

/// The longest one file may grow to when no other limit is given (1 TiB): a guest that asks for a file of an exabyte
/// is refused, whatever the Mac would do with the sparse file.
pub const FILE_MAX: u64 = 1 << 40;

/// The most files, folders and links a guest may add to what it shares in one run, less what it removes: far more
/// than real work makes, and few enough that empty ones do not use the Mac's disk up.
const MAX_NEW: u64 = 1_000_000;

const EDQUOT: Errno = Errno(LINUX_EDQUOT);
const EFBIG: Errno = Errno(libc::EFBIG);
const ENOSPC: Errno = Errno(libc::ENOSPC);
const ENOENT: Errno = Errno(libc::ENOENT);
const EBADF: Errno = Errno(libc::EBADF);
const ESTALE: Errno = Errno(LINUX_ESTALE);
const EEXIST: Errno = Errno(libc::EEXIST);
const EINVAL: Errno = Errno(libc::EINVAL);

type Reply = std::result::Result<Vec<u8>, Errno>;

/// The result of a libc call that returns -1 on failure.
fn check(result: i32) -> std::result::Result<i32, Errno> {
    if result < 0 {
        Err(Error::last_os_error().into())
    } else {
        Ok(result)
    }
}

pub(super) fn le32(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4).map_or(0, |s| u32::from_le_bytes(s.try_into().unwrap()))
}

pub(super) fn le64(b: &[u8], at: usize) -> u64 {
    b.get(at..at + 8).map_or(0, |s| u64::from_le_bytes(s.try_into().unwrap()))
}

#[derive(Default)]
pub(super) struct Bytes(pub(super) Vec<u8>);

impl Bytes {
    pub(super) fn u32(mut self, v: u32) -> Bytes {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }

    pub(super) fn u64(mut self, v: u64) -> Bytes {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
}

/// The NUL-terminated name at the start of `b`, and what follows it. Only a single path component will do.
fn name(b: &[u8]) -> std::result::Result<(&[u8], &[u8]), Errno> {
    let end = b.iter().position(|&c| c == 0).ok_or(EINVAL)?;
    let name = &b[..end];
    // The last leads to what macOS keeps beside a file's contents.
    if name.is_empty() || name == b"." || name == b".." || name.contains(&b'/') || name == b"..namedfork" {
        return Err(EINVAL);
    }
    Ok((name, &b[end + 1..]))
}

fn c_string(b: &[u8]) -> std::result::Result<CString, Errno> {
    CString::new(b).map_err(|_| EINVAL)
}

fn open_at(dir: RawFd, name: &CString, flags: i32, mode: u32) -> std::result::Result<OwnedFd, Errno> {
    // SAFETY: `name` is a C string and `dir` an open descriptor.
    let fd = check(unsafe { libc::openat(dir, name.as_ptr(), flags | libc::O_CLOEXEC, mode) })?;
    // SAFETY: just opened, and ours alone.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn stat_at(dir: RawFd, name: &CString, flags: i32) -> std::result::Result<libc::stat, Errno> {
    // SAFETY: a zeroed `stat` is a valid one for the call to fill.
    let mut s: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: as in `open_at`, and `s` is writable.
    check(unsafe { libc::fstatat(dir, name.as_ptr(), &mut s, flags) })?;
    Ok(s)
}

/// Where the open `file` is now.
fn path_of(file: &impl AsRawFd) -> std::result::Result<Vec<u8>, Errno> {
    let mut path = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: the descriptor is open, and the buffer as long as this request wants it.
    check(unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH_NOFIRMLINK, path.as_mut_ptr()) })?;
    path.truncate(path.iter().position(|&c| c == 0).unwrap_or(0));
    Ok(path)
}

pub(super) fn stat_open(file: &impl AsRawFd) -> std::result::Result<libc::stat, Errno> {
    // SAFETY: as in `stat_at`.
    let mut s: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: the descriptor is open and `s` writable.
    check(unsafe { libc::fstat(file.as_raw_fd(), &mut s) })?;
    Ok(s)
}

/// Its attributes, if `file` is an ordinary one: reading a pipe or a device of the Mac is not offered.
fn ordinary(file: &File) -> std::result::Result<libc::stat, Errno> {
    let s = stat_open(file)?;
    if s.st_mode & libc::S_IFMT != libc::S_IFREG {
        return Err(EINVAL);
    }
    Ok(s)
}

/// `struct fuse_attr`.
fn attr(s: &libc::stat) -> Bytes {
    Bytes::default()
        .u64(s.st_ino)
        .u64(s.st_size as u64)
        .u64(s.st_blocks as u64)
        .u64(s.st_atime as u64)
        .u64(s.st_mtime as u64)
        .u64(s.st_ctime as u64)
        .u32(s.st_atime_nsec as u32)
        .u32(s.st_mtime_nsec as u32)
        .u32(s.st_ctime_nsec as u32)
        .u32(s.st_mode as u32)
        .u32(s.st_nlink as u32)
        .u32(GUEST_ID)
        .u32(GUEST_ID)
        .u32(0) // rdev
        .u32(4096)
        .u32(0)
}

/// `struct fuse_attr_out`.
fn attr_out(s: &libc::stat) -> Vec<u8> {
    let mut out = Bytes::default().u64(VALID).u64(0).0;
    out.extend(attr(s).0);
    out
}

/// What tells a file from every other there was or will be on its disk: the disk, and the file's number there.
type Identity = (libc::dev_t, u64);

fn same_file(a: &libc::stat, b: &libc::stat) -> bool {
    (a.st_dev, a.st_ino) == (b.st_dev, b.st_ino)
}

/// What is remembered of one file, for all the names and handles the guest has of it ([`Server::still_shared`]).
#[derive(Default)]
pub(super) struct Marks {
    /// When it had been changed last, as it was seen in the folder or changed by the guest; none after a look that did not
    /// find it there.
    seen: Mutex<Option<(i64, i64)>>,
    /// It was found elsewhere, and has not been looked up in the folder since.
    outside: AtomicBool,
    /// The guest itself deleted its last name.
    deleted: AtomicBool,
}

impl Marks {
    fn saw(&self, s: &libc::stat) {
        *self.seen.lock().unwrap() = Some((s.st_mtime, s.st_mtime_nsec));
    }

    /// Those of a deleted file that is only the guest's.
    pub(super) fn own(s: &libc::stat) -> Arc<Marks> {
        let marks = Marks { deleted: true.into(), ..Marks::default() };
        marks.saw(s);
        marks.into()
    }
}

/// Where one name is, for the call that does something with it.
struct Place {
    /// The directory it is in. Without one, `name` is the whole way from the shared folder, for macOS to go in the same
    /// call and without following a link ([`Server::one_call`]).
    dir: Option<OwnedFd>,
    name: CString,
}

/// A file or directory the guest has looked up, by where it is.
pub(super) struct Node {
    pub(super) parent: u64,
    pub(super) name: Vec<u8>,
    /// Lookups the guest has not yet forgotten.
    pub(super) lookups: u64,
    /// Nodes that have this one as their parent.
    pub(super) children: u64,
    /// The name has been deleted, or something else put in its place.
    pub(super) deleted: bool,
    /// The file itself, if it was open at that time: Linux goes on using such files.
    pub(super) kept: Option<File>,
    /// Which file it was when the guest was told of it, where that can be said ([`Server::identity`]).
    pub(super) file: Option<Identity>,
    pub(super) marks: Arc<Marks>,
}

/// What a node is now.
enum Now<'a> {
    /// What has its name.
    Named(Place, libc::stat),
    /// A file the guest has open, and which no longer has that name: it was deleted, or the Mac moved it or put
    /// another in its place.
    Open(&'a File),
}

pub(super) struct Entry {
    pub(super) name: Vec<u8>,
    pub(super) inode: u64,
    pub(super) kind: u8,
}

pub(super) enum Handle {
    /// An open file, the node it was opened as, and the guest's flags for it.
    File(File, u64, u32),
    /// A directory, as it was when last read from the start.
    Dir(Vec<Entry>),
}

/// How much the guest may grow what it shares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The most the files in the folder may add up to in length (`--share-quota`), or no limit.
    pub quota: Option<u64>,
    /// The longest one file may be made, by writing, by `ftruncate` or by `fallocate`.
    pub file_max: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { quota: None, file_max: FILE_MAX }
    }
}

/// What a test does as a request comes to a point of its way.
#[cfg(test)]
pub(super) type Meanwhile = Box<dyn Fn(&str) + Send>;

pub struct Server {
    root: OwnedFd,
    path: std::path::PathBuf,
    read_only: bool,
    /// The folder's disk, if it numbers its files for good.
    disk: Option<libc::dev_t>,
    /// It keeps the times of a change finely enough for two changes to have two times.
    pub(super) fine_times: bool,
    /// macOS goes a whole path in the call that does something with its end, so that nothing can be moved in between.
    /// One that cannot goes step by step, and looks before and after: what was made or renamed too late is undone, but a
    /// file deleted in that instant is not brought back.
    pub(super) one_call: bool,
    limits: Limits,
    /// What the files in the folder add up to in length (a sparse file counts whole), where there is a quota: counted
    /// when the share starts and at each mount, then as the guest grows, shrinks and deletes files.
    pub(super) used: u64,
    /// How many entries the guest has added, and the most it may. Not started over by a new mount.
    new: u64,
    max_new: u64,
    pub(super) nodes: HashMap<u64, Node>,
    /// (parent, name) to node.
    pub(super) names: HashMap<(u64, Vec<u8>), u64>,
    pub(super) handles: HashMap<u64, Handle>,
    marks: HashMap<Identity, Weak<Marks>>,
    /// What the Mac does in the middle of a request: called with how far that is.
    #[cfg(test)]
    pub(super) meanwhile: Option<Meanwhile>,
    pub(super) next_node: u64,
    pub(super) next_handle: u64,
    max_nodes: usize,
    max_kept: usize,
    max_listed: usize,
}

impl Server {
    #[cfg(test)]
    pub fn new(root: &Path, read_only: bool) -> Result<Server> {
        Server::with_limits(root, read_only, Limits::default())
    }

    pub fn with_limits(root: &Path, read_only: bool, limits: Limits) -> Result<Server> {
        let dir = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY).open(root)?;
        raise_file_limit();
        let kind = kind_of_disk(&dir);
        let (numbers_for_good, fine_times) = known_of_disk(&kind);
        let disk = numbers_for_good.then(|| dir.metadata().map(|m| m.dev() as libc::dev_t)).transpose()?;
        let one_call = goes_in_one_call(dir.as_raw_fd());
        let mut server = Server {
            root: dir.into(),
            path: root.to_path_buf(),
            read_only,
            disk,
            fine_times,
            one_call,
            limits,
            used: 0,
            new: 0,
            max_new: MAX_NEW,
            nodes: HashMap::new(),
            names: HashMap::new(),
            handles: HashMap::new(),
            marks: HashMap::new(),
            #[cfg(test)]
            meanwhile: None,
            next_node: ROOT + 1,
            next_handle: 1,
            max_nodes: MAX_NODES,
            max_kept: MAX_KEPT,
            max_listed: MAX_LISTED,
        };
        server.measure();
        Ok(server)
    }

    /// Add up the lengths of the files in the folder again, when there is a quota (a symbolic link is not followed,
    /// and a file with two names counts for both). It stops after [`MAX_NODES`] entries, so a folder with more is
    /// counted as less than it is: the quota is then easier on the guest, which the documentation says.
    fn measure(&mut self) {
        if self.limits.quota.is_none() {
            return;
        }
        // Where the folder is now: it may have been moved, and something else be in its old place.
        let path = path_of(&self.root).map_or_else(|_| self.path.clone(), |p| OsString::from_vec(p).into());
        let (mut total, mut seen, mut pending) = (0u64, 0usize, vec![path]);
        while let Some(dir) = pending.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                seen += 1;
                if seen > MAX_NODES {
                    self.used = total;
                    return;
                }
                let Ok(meta) = std::fs::symlink_metadata(entry.path()) else { continue };
                if meta.is_dir() {
                    pending.push(entry.path());
                } else if meta.is_file() {
                    total = total.saturating_add(meta.len());
                }
            }
        }
        self.used = total;
    }

    /// Whether a file of `old` bytes may become `new`, which is a growth only if `new` is more: not past the longest
    /// one file may be, and not past what is left of the quota.
    fn allow(&self, old: u64, new: u64) -> std::result::Result<(), Errno> {
        if new <= old {
            return Ok(());
        }
        if new > self.limits.file_max {
            return Err(EFBIG);
        }
        match self.limits.quota {
            Some(quota) if self.used.saturating_add(new - old) > quota => Err(ENOSPC),
            _ => Ok(()),
        }
    }

    /// A file went from `old` bytes to `new`.
    fn resized(&mut self, old: u64, new: u64) {
        if self.limits.quota.is_some() {
            self.used = self.used.saturating_add(new).saturating_sub(old);
        }
    }

    /// The length of the ordinary file at `place`, if it has no other name; what deleting it gives back. Only asked for
    /// where there is a quota.
    fn freed_by_removing(&self, place: &Place) -> u64 {
        if self.limits.quota.is_none() {
            return 0;
        }
        match self.stat(place) {
            Ok(s) if s.st_mode & libc::S_IFMT == libc::S_IFREG && s.st_nlink == 1 => s.st_size.max(0) as u64,
            _ => 0,
        }
    }

    /// Whether the guest may add one more file, folder or link.
    fn room_for_entry(&self) -> std::result::Result<(), Errno> {
        if self.new >= self.max_new {
            return Err(EDQUOT);
        }
        Ok(())
    }

    /// One was added. The Mac is told in the log when that was the last there is room for.
    fn entry_made(&mut self) {
        self.new += 1;
        if self.new == self.max_new {
            eprintln!(
                "notvm: the machine has added {} files and folders to the shared folder: no more in this run",
                self.new
            );
        }
    }

    /// The guest has unmounted, or started again.
    pub fn reset(&mut self) {
        self.nodes.clear();
        self.names.clear();
        self.handles.clear();
        self.marks.clear();
        // What the Mac did to the folder meanwhile is counted too.
        self.measure();
    }

    /// Carry out one request. `room` is how much the guest can take back; an empty answer means none is due.
    pub fn handle(&mut self, request: &[u8], room: usize) -> Vec<u8> {
        if request.len() < 40 {
            return Vec::new();
        }
        let (opcode, unique, node) = (le32(request, 4), le64(request, 8), le64(request, 16));
        let body = &request[40..];
        // FORGET and BATCH_FORGET are never answered.
        match opcode {
            2 => {
                self.forget(node, le64(body, 0));
                return Vec::new();
            }
            42 => {
                for i in 0..le32(body, 0) as usize {
                    let at = 8 + i * 16;
                    if at + 16 > body.len() {
                        break;
                    }
                    self.forget(le64(body, at), le64(body, at + 8));
                }
                return Vec::new();
            }
            _ => {}
        }
        let (error, data) = match self.run(opcode, node, body, room.saturating_sub(16)) {
            Ok(data) => (0, data),
            Err(e) => (-e.0, Vec::new()),
        };
        let mut out = Bytes::default().u32(16 + data.len() as u32).u32(error as u32).u64(unique).0;
        out.extend(data);
        out
    }

    fn run(&mut self, opcode: u32, node: u64, body: &[u8], room: usize) -> Reply {
        // What would change the folder.
        if self.read_only && matches!(opcode, 4 | 6 | 8..=13 | 16 | 35 | 43 | 45) {
            return Err(Errno(libc::EROFS));
        }
        // What makes something new has the guest know one more; refused before it is made.
        if matches!(opcode, 6 | 8 | 9 | 35) {
            self.room_for_node()?;
        }
        // CREATE may also only open what is there, so it asks for itself.
        if matches!(opcode, 6 | 8 | 9) {
            self.room_for_entry()?;
        }
        match opcode {
            1 => self.lookup(node, name(body)?.0),
            3 => self.getattr(node, body),
            4 => self.setattr(node, body),
            5 => self.readlink(node),
            6 => {
                let (new, rest) = name(body)?;
                let end = rest.iter().position(|&c| c == 0).ok_or(EINVAL)?;
                keeps_inside(&rest[..end])?;
                let (dir, target, new_c) = (self.directory(node)?, c_string(&rest[..end])?, c_string(new)?);
                // SAFETY: both are C strings, and `dir` is open.
                check(unsafe { libc::symlinkat(target.as_ptr(), dir.as_raw_fd(), new_c.as_ptr()) })?;
                self.made_inside(&dir, node, &new_c, libc::S_IFLNK)?;
                self.entry_made();
                self.lookup(node, new)
            }
            8 => {
                // Only ordinary files: the others mean nothing to the Mac.
                let mode = le32(body, 0);
                if mode & libc::S_IFMT as u32 != libc::S_IFREG as u32 {
                    return Err(Errno(libc::EPERM));
                }
                let new = name(body.get(16..).ok_or(EINVAL)?)?.0;
                Ok(self.create(node, new, 1 | L_EXCL, mode)?.1)
            }
            9 => {
                let new = name(body.get(8..).ok_or(EINVAL)?)?.0;
                let dir = self.directory(node)?;
                let mode = (le32(body, 0) & 0o777 | 0o700) as libc::mode_t;
                let new_c = c_string(new)?;
                // SAFETY: as above.
                check(unsafe { libc::mkdirat(dir.as_raw_fd(), new_c.as_ptr(), mode) })?;
                self.made_inside(&dir, node, &new_c, libc::S_IFDIR)?;
                self.entry_made();
                self.lookup(node, new)
            }
            10 | 11 => {
                let old = name(body)?.0;
                // First, as it goes the way once more: nothing may come between the look at the folder and the delete.
                self.last_seen(node, old);
                let place = self.child(node, old)?;
                let flags = if opcode == 11 { libc::AT_REMOVEDIR } else { 0 };
                let freed = self.freed_by_removing(&place);
                self.step("ready");
                let below = if place.dir.is_none() { BELOW } else { 0 };
                // SAFETY: as above.
                check(unsafe { libc::unlinkat(self.dir(&place), place.name.as_ptr(), flags | below) })?;
                self.deleted_by_guest(node, old);
                self.resized(freed, 0);
                self.new = self.new.saturating_sub(1);
                self.unname(node, old);
                Ok(Vec::new())
            }
            12 => self.rename(node, le64(body, 0), 0, body.get(8..).ok_or(EINVAL)?),
            45 => self.rename(node, le64(body, 0), le32(body, 8), body.get(16..).ok_or(EINVAL)?),
            // LINK. With a second name of its own for a file, the guest would keep it when the Mac moves it out.
            13 => Err(Errno(libc::EPERM)),
            14 => {
                self.room_for_handle()?;
                let flags = le32(body, 0);
                let file = self.open(node, flags)?;
                if flags & L_TRUNC != 0 {
                    self.empty(&file, node)?;
                }
                Ok(self.opened(Handle::File(file, node, flags)))
            }
            15 => {
                let (offset, size) = (le64(body, 8), le32(body, 16) as usize);
                let file = self.file(le64(body, 0))?;
                let mut data = vec![0; size.min(room).min(MAX_WRITE)];
                let mut done = 0;
                while done < data.len() {
                    match file.read_at(&mut data[done..], offset.saturating_add(done as u64))? {
                        0 => break,
                        n => done += n,
                    }
                }
                data.truncate(done);
                // Now, not before: what was read is told only if the file was in the folder then.
                self.shared_file(le64(body, 0))?;
                Ok(data)
            }
            16 => {
                let (offset, size) = (le64(body, 8), le32(body, 16) as usize);
                let data = body.get(40..).and_then(|d| d.get(..size)).ok_or(EINVAL)?;
                let handle = le64(body, 0);
                // An append comes with the end as the guest knows it, and the Mac may have moved that since. What the
                // guest changed in memory it mapped (FUSE_WRITE_CACHE) has its place in any case.
                let appends = le32(body, 32) & L_APPEND != 0 && le32(body, 20) & 1 == 0;
                let file = self.shared_file(handle)?;
                let start = if appends { file.metadata()?.len() } else { offset };
                let end = start.checked_add(size as u64).ok_or(EFBIG)?;
                // The length now is asked for only where it is compared with something.
                let old = if appends {
                    start
                } else if self.limits.quota.is_some() || end > self.limits.file_max {
                    file.metadata()?.len()
                } else {
                    0
                };
                self.allow(old, end)?;
                let written = if appends {
                    append(file, data)
                } else {
                    reach(file, offset, size as u64).and_then(|()| file.write_all_at(data, offset))
                };
                self.changed(handle);
                // Also after a write that failed, which may have made the file longer.
                if self.limits.quota.is_some() {
                    let now = self.file(handle)?.metadata()?.len();
                    self.resized(old, now);
                }
                written?;
                Ok(Bytes::default().u32(size as u32).u32(0).0)
            }
            17 => self.statfs(),
            18 | 29 => {
                self.handles.remove(&le64(body, 0));
                Ok(Vec::new())
            }
            20 => {
                self.file(le64(body, 0))?.sync_data()?;
                Ok(Vec::new())
            }
            // Nothing is held back from the host, so there is nothing to flush.
            25 | 30 => Ok(Vec::new()),
            26 => {
                // INIT: version 7.31, reads in the background, writes of up to a mebibyte; and what the guest has read
                // of a file is read again once its time has changed (FUSE_AUTO_INVAL_DATA), as the Mac writes too.
                let flags: u32 = 1 << 0 | 1 << 3 | 1 << 5 | 1 << 12 | 1 << 22;
                self.reset();
                let out = Bytes::default().u32(7).u32(31).u32(le32(body, 8)).u32(flags & le32(body, 12));
                // 64 requests in the background, congested at 48.
                let out = out.u32(64 | 48 << 16).u32(MAX_WRITE as u32).u32(1).u32((MAX_WRITE / 4096) as u32);
                let mut out = out.0;
                out.resize(64, 0);
                Ok(out)
            }
            27 => {
                self.room_for_handle()?;
                let entries = self.entries(node)?;
                self.room_for_listing(None, entries.len())?;
                Ok(self.opened(Handle::Dir(entries)))
            }
            28 => self.readdir(node, le64(body, 0), le64(body, 8), (le32(body, 16) as usize).min(room)),
            35 => {
                self.room_for_handle()?;
                let new = name(body.get(16..).ok_or(EINVAL)?)?.0;
                let (flags, mode) = (le32(body, 0), le32(body, 4));
                let (file, mut out) = self.create(node, new, flags, mode)?;
                let created = le64(&out, 0);
                out.extend(self.opened(Handle::File(file, created, flags)));
                Ok(out)
            }
            38 => {
                self.reset();
                Ok(Vec::new())
            }
            43 => {
                // Only making a file longer; punching holes and the like are not offered.
                let (offset, length, mode) = (le64(body, 8), le64(body, 16), le32(body, 24));
                if mode != 0 {
                    return Err(Errno(LINUX_EOPNOTSUPP));
                }
                let handle = le64(body, 0);
                let file = self.shared_file(handle)?.try_clone()?;
                let end = offset.checked_add(length).ok_or(EFBIG)?;
                let old = file.metadata()?.len();
                if old < end {
                    self.allow(old, end)?;
                    let longer = if end - old <= ADDED_AS_ZEROS {
                        append(&file, &vec![0; (end - old) as usize])
                    } else {
                        file.set_len(end)
                    };
                    self.changed(handle);
                    // Also when the disk was full halfway.
                    self.resized(old, file.metadata()?.len());
                    longer?;
                }
                Ok(Vec::new())
            }
            // Extended attributes, locks and the rest: the guest does without.
            _ => Err(Errno(LINUX_ENOSYS)),
        }
    }

    /// For a test to do something at this point of a request.
    #[cfg(test)]
    fn step(&self, reached: &str) {
        if let Some(meanwhile) = &self.meanwhile {
            meanwhile(reached);
        }
    }

    #[cfg(not(test))]
    fn step(&self, _reached: &str) {}

    /// The directory node `id` names, opened; it is in the folder.
    fn directory(&self, id: u64) -> std::result::Result<OwnedFd, Errno> {
        let dir = self.walk(id)?;
        self.step("opened");
        self.still_inside(&dir, id)?;
        self.step("inside");
        Ok(dir)
    }

    /// Whether the open directory `dir`, that node `id` names, is in the folder at this moment: the Mac may move one out
    /// between any two steps. What tells the guest something asks after it has looked, too.
    fn still_inside(&self, dir: &impl AsRawFd, id: u64) -> std::result::Result<(), Errno> {
        if id == ROOT {
            return Ok(());
        }
        let inside = match path_of(dir) {
            Ok(path) => self.within(&path).is_some(),
            // A path can be too long to be told: then the way there is gone once more.
            Err(_) => same_file(&stat_open(&self.walk(id)?)?, &stat_open(dir)?),
        };
        inside.then_some(()).ok_or(ENOENT)
    }

    /// The way from the shared folder, wherever that is now, to `path`, as the system tells it of something open; none
    /// if that is not in the folder.
    fn within<'a>(&self, path: &'a [u8]) -> Option<&'a [u8]> {
        let mut root = path_of(&self.root).ok()?;
        if root.last() != Some(&b'/') {
            root.push(b'/');
        }
        path.strip_prefix(root.as_slice())
    }

    /// Whether the open `file`, that the guest has as node `id`, is still its to use: one that the Mac moved out of the
    /// folder is not, and stays so until it is looked up in the folder again.
    ///
    /// Of one that was deleted it cannot be told where it was then. It is the guest's as long as nothing has been written
    /// to it, but by the guest, since it was last seen in the folder. That goes by the time of its last change, which the
    /// Mac can put back, and which a program that writes through memory it mapped changes late: a file that was moved out,
    /// written to, given its old time again and deleted, all while the guest had it open and asked nothing of it, is still
    /// shown. The other time, of any change to the file, is no help: deleting it changes that too. Where times are coarse
    /// it is the guest's only if the guest itself deleted it.
    ///
    /// A change to an open file can follow only after this look, so one that is under way as the Mac moves the file out may
    /// still reach it.
    pub(super) fn still_shared(&self, file: &File, id: u64) -> std::result::Result<(), Errno> {
        let marks = &self.nodes.get(&id).ok_or(ESTALE)?.marks;
        if marks.outside.load(Relaxed) {
            return Err(ESTALE);
        }
        // More than once, as the Mac may rename it within the folder between two looks.
        for _ in 0..3 {
            // Asked first: a change after this is not taken for one that was in the folder.
            let s = stat_open(file)?;
            if s.st_nlink == 0 || marks.deleted.load(Relaxed) && self.is_nowhere(file, &s) {
                let unchanged = *marks.seen.lock().unwrap() == Some((s.st_mtime, s.st_mtime_nsec));
                if if self.fine_times { unchanged } else { marks.deleted.load(Relaxed) } {
                    return Ok(());
                }
                break;
            }
            if self.has_name_inside(file, &s, id) {
                marks.saw(&s);
                return Ok(());
            }
        }
        // Only this request is refused, unless it is known to be elsewhere: a folder on the way there may be closed for a
        // moment. But if it is deleted before it is seen in the folder again, nobody knows where it was.
        if self.is_elsewhere(file) {
            marks.outside.store(true, Relaxed);
        }
        *marks.seen.lock().unwrap() = None;
        Err(ESTALE)
    }

    /// Whether the open `file` is found at a place that is not in the folder.
    fn is_elsewhere(&self, file: &File) -> bool {
        let Ok(path) = path_of(file) else { return false };
        let there = c_string(&path).and_then(|path| stat_at(libc::AT_FDCWD, &path, AT_SYMLINK_NOFOLLOW_ANY));
        self.within(&path).is_none() && there.is_ok_and(|there| stat_open(file).is_ok_and(|s| same_file(&there, &s)))
    }

    /// Whether the open `file`, which is `s`, has no name any more. ExFAT says of a deleted file, too, that it has one.
    fn is_nowhere(&self, file: &File, s: &libc::stat) -> bool {
        let is_there = || {
            let told = c_string(&path_of(file).ok()?).ok()?;
            stat_at(libc::AT_FDCWD, &told, AT_SYMLINK_NOFOLLOW_ANY).ok().filter(|there| same_file(there, s))
        };
        s.st_nlink == 0 || self.disk.is_none() && is_there().is_none()
    }

    /// Whether `file`, which is `s`, is found in the folder: by the name the guest has for it, by the one macOS tells,
    /// which may be an old one or that of another file by now, or by another the guest knows.
    fn has_name_inside(&self, file: &File, s: &libc::stat, id: u64) -> bool {
        let is_there = |place: std::result::Result<Place, Errno>| {
            place.and_then(|p| self.stat(&p)).is_ok_and(|found| same_file(&found, s))
        };
        if is_there(self.place_of(id)) {
            return true;
        }
        let told = path_of(file);
        if let Some(way) = told.as_ref().ok().and_then(|path| self.within(path)) {
            if is_there(self.place_at(way.split(|&c| c == b'/').collect())) {
                return true;
            }
        }
        let this = self.identity(s);
        let mut names = self.nodes.iter().filter(|(_, n)| this.is_some() && !n.deleted && n.file == this);
        names.any(|(&other, _)| is_there(self.place_of(other)))
    }

    /// Node `id` was in the folder when `s` was asked for.
    pub(super) fn saw(&self, id: u64, s: &libc::stat) {
        if let Some(node) = self.nodes.get(&id) {
            node.marks.saw(s);
        }
    }

    /// The guest itself has changed the file it has open as `handle`.
    fn changed(&self, handle: u64) {
        if let Some(Handle::File(file, node, _)) = self.handles.get(&handle) {
            if let Ok(s) = stat_open(file) {
                self.saw(*node, &s);
            }
        }
    }

    /// The guest is about to take the name `child` in `parent` away: if it has the file open, that is seen once more.
    fn last_seen(&self, parent: u64, child: &[u8]) {
        if let Some(&id) = self.names.get(&(parent, child.to_vec())) {
            let _ = self.opened_by_any_name(id).map(|file| self.still_shared(file, id));
        }
    }

    /// It has: if that was the last name of the file, nobody else gets at it any more.
    fn deleted_by_guest(&self, parent: u64, child: &[u8]) {
        let Some(id) = self.names.get(&(parent, child.to_vec())) else { return };
        let Some(file) = self.opened_by_any_name(*id) else { return };
        let gone = stat_open(file).is_ok_and(|s| self.is_nowhere(file, &s));
        if let Some(node) = self.nodes.get(id).filter(|_| gone) {
            node.marks.deleted.store(true, Relaxed);
        }
    }

    /// The names from the shared folder to node `id`.
    fn names_to(&self, id: u64) -> std::result::Result<Vec<&[u8]>, Errno> {
        let mut names = Vec::new();
        let mut at = id;
        while at != ROOT {
            let node = self.nodes.get(&at).filter(|n| !n.deleted).ok_or(ENOENT)?;
            names.push(node.name.as_slice());
            at = node.parent;
            // A directory moved into itself would loop.
            if names.len() > 1024 {
                return Err(Errno(LINUX_ELOOP));
            }
        }
        names.reverse();
        Ok(names)
    }

    /// The directory node `id` names, opened by going there from the top.
    fn walk(&self, id: u64) -> std::result::Result<OwnedFd, Errno> {
        self.go(&self.names_to(id)?)
    }

    fn go(&self, names: &[&[u8]]) -> std::result::Result<OwnedFd, Errno> {
        let flags = libc::O_RDONLY | libc::O_DIRECTORY;
        if self.one_call {
            let below = libc::O_NOFOLLOW_ANY | O_RESOLVE_BENEATH;
            return open_at(self.root.as_raw_fd(), &path_from(names)?, flags | below, 0);
        }
        let mut dir = open_at(self.root.as_raw_fd(), &c_string(b".")?, flags, 0)?;
        for name in names {
            dir = open_at(dir.as_raw_fd(), &c_string(name)?, flags | libc::O_NOFOLLOW, 0)?;
        }
        Ok(dir)
    }

    /// Where `names` lead from the shared folder.
    fn place_at(&self, mut names: Vec<&[u8]>) -> std::result::Result<Place, Errno> {
        let whole = path_from(&names)?;
        if self.one_call {
            return Ok(Place { dir: None, name: whole });
        }
        let name = c_string(names.pop().unwrap_or(b"."))?;
        let dir = self.go(&names)?;
        self.step("opened");
        if !names.is_empty() && !path_of(&dir).is_ok_and(|path| self.within(&path).is_some()) {
            return Err(ENOENT);
        }
        Ok(Place { dir: Some(dir), name })
    }

    /// Where node `id` is.
    fn place_of(&self, id: u64) -> std::result::Result<Place, Errno> {
        self.place_at(self.names_to(id)?)
    }

    /// Where `child` of the directory `parent` is, or would be.
    fn child(&self, parent: u64, child: &[u8]) -> std::result::Result<Place, Errno> {
        let mut names = self.names_to(parent)?;
        names.push(child);
        self.place_at(names)
    }

    /// The directory that the name of `place` counts from.
    fn dir(&self, place: &Place) -> RawFd {
        place.dir.as_ref().map_or(self.root.as_raw_fd(), |dir| dir.as_raw_fd())
    }

    /// The flags that have a call with `place` follow no link.
    fn no_links(&self, place: &Place) -> i32 {
        if place.dir.is_none() {
            BELOW
        } else {
            libc::AT_SYMLINK_NOFOLLOW
        }
    }

    /// What is at `place`, if that is in the folder.
    fn stat(&self, place: &Place) -> std::result::Result<libc::stat, Errno> {
        self.step("asking");
        let s = stat_at(self.dir(place), &place.name, self.no_links(place))?;
        self.step("asked");
        match &place.dir {
            Some(dir) if !path_of(dir).is_ok_and(|p| self.within(&p).is_some() || Ok(p) == path_of(&self.root)) => {
                Err(ENOENT)
            }
            _ => Ok(s),
        }
    }

    fn open_place(&self, place: &Place, flags: i32, mode: u32) -> std::result::Result<File, Errno> {
        let below = if place.dir.is_none() { libc::O_NOFOLLOW_ANY | O_RESOLVE_BENEATH } else { libc::O_NOFOLLOW };
        Ok(open_at(self.dir(place), &place.name, flags | below, mode)?.into())
    }

    /// Whether `dir`, in which `name` was just made for the guest, is in the folder. If the Mac moved it out at that
    /// moment, what was made is taken away again: it is an empty folder or a link.
    fn made_inside(
        &self,
        dir: &OwnedFd,
        id: u64,
        name: &CString,
        kind: libc::mode_t,
    ) -> std::result::Result<(), Errno> {
        self.step("made");
        self.still_inside(dir, id).inspect_err(|_| {
            let made = stat_at(dir.as_raw_fd(), name, libc::AT_SYMLINK_NOFOLLOW);
            if made.is_ok_and(|s| s.st_mode & libc::S_IFMT == kind) {
                let flags = if kind == libc::S_IFDIR { libc::AT_REMOVEDIR } else { 0 };
                // SAFETY: `name` is a C string, and `dir` open.
                unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), flags) };
            }
        })
    }

    /// Open the ordinary file `new` in `parent` with Linux `flags`, and make it if it is not there: the file, and the
    /// answer to a lookup of it.
    fn create(
        &mut self,
        parent: u64,
        new: &[u8],
        flags: u32,
        mode: u32,
    ) -> std::result::Result<(File, Vec<u8>), Errno> {
        let place = self.child(parent, new)?;
        self.step("ready");
        let host = host_flags(flags);
        // Whether it was there is known for sure only from making it.
        let made = self
            .room_for_entry()
            .and_then(|()| self.open_place(&place, host | libc::O_CREAT | libc::O_EXCL, owner(mode)));
        let (file, made) = match made {
            Ok(file) => (file, true),
            Err(e) if flags & L_EXCL != 0 || !matches!(e, EEXIST | EDQUOT) => return Err(e),
            Err(e) => match self.open_place(&place, host, 0) {
                Err(ENOENT) => return Err(e),
                file => (file?, false),
            },
        };
        ordinary(&file)?;
        self.step("created");
        let known = self.lookup(parent, new).and_then(|out| {
            let id = le64(&out, 0);
            // The Mac may already have put another in its place, or moved it.
            if self.is_same(id, &stat_open(&file)?) && self.still_shared(&file, id).is_ok() {
                return Ok(out);
            }
            self.forget(id, 1);
            Err(ESTALE)
        });
        if made && known.is_err() {
            self.take_back(&file);
        }
        let out = known?;
        if made {
            self.entry_made();
        } else if flags & L_TRUNC != 0 {
            self.empty(&file, le64(&out, 0))?;
        }
        Ok((file, out))
    }

    /// The guest made `file`, empty, just as the Mac moved the folder that it is in out: nothing of it stays there.
    fn take_back(&self, file: &File) {
        let Ok(path) = path_of(file) else { return };
        let (Ok(name), Ok(s)) = (c_string(&path), stat_open(file)) else { return };
        let there = stat_at(libc::AT_FDCWD, &name, AT_SYMLINK_NOFOLLOW_ANY);
        if self.within(&path).is_none() && s.st_size == 0 && there.is_ok_and(|there| same_file(&there, &s)) {
            // SAFETY: a C string.
            unsafe { libc::unlink(name.as_ptr()) };
        }
    }

    /// Cut the open `file`, that is node `id`, to nothing.
    fn empty(&mut self, file: &File, id: u64) -> std::result::Result<(), Errno> {
        let before = stat_open(file)?;
        file.set_len(0)?;
        self.saw(id, &stat_open(file)?);
        let freed = if before.st_nlink == 1 { before.st_size.max(0) as u64 } else { 0 };
        self.resized(freed, 0);
        Ok(())
    }

    /// The node of the directory that node `id` is in, or was.
    fn parent(&self, id: u64) -> u64 {
        self.nodes.get(&id).map_or(ROOT, |n| n.parent)
    }

    /// Which file `s` is of: only of ordinary files, a folder of the same name being as good as the one before, and only
    /// on the folder's own disk.
    fn identity(&self, s: &libc::stat) -> Option<Identity> {
        let ordinary = s.st_mode & libc::S_IFMT == libc::S_IFREG;
        (ordinary && self.disk == Some(s.st_dev)).then_some((s.st_dev, s.st_ino))
    }

    /// Whether `s` is of the file that node `id` was, as far as that can be said.
    fn is_same(&self, id: u64, s: &libc::stat) -> bool {
        let was = self.nodes.get(&id).and_then(|n| n.file);
        was.is_none() || was == self.identity(s)
    }

    /// Remember that node `id` is `file`, which was opened for it. A deleted one stays what it is.
    pub(super) fn identify(&mut self, id: u64, file: &File) {
        let now = stat_open(file).ok().and_then(|s| self.identity(&s));
        if self.kept(id).is_none() {
            self.set_file(id, now);
        }
    }

    /// The folder's own number on its disk, and the file `number` there as it is told apart from others.
    pub(super) fn number(&self) -> u64 {
        stat_open(&self.root).map_or(0, |s| s.st_ino)
    }

    pub(super) fn numbered(&self, number: u64) -> Option<Identity> {
        self.disk.filter(|_| number != 0).map(|disk| (disk, number))
    }

    /// Node `id` is `file`, with what is remembered of that.
    pub(super) fn set_file(&mut self, id: u64, file: Option<Identity>) {
        if self.nodes.get(&id).is_none_or(|n| n.file == file) {
            return;
        }
        let marks = self.marks_of(file);
        if let Some(node) = self.nodes.get_mut(&id) {
            (node.file, node.marks) = (file, marks);
        }
    }

    fn marks_of(&mut self, file: Option<Identity>) -> Arc<Marks> {
        let Some(file) = file else { return Arc::default() };
        let known = self.marks.entry(file).or_default();
        known.upgrade().unwrap_or_else(|| {
            let marks = Arc::default();
            *known = Arc::downgrade(&marks);
            marks
        })
    }

    fn now(&self, id: u64) -> std::result::Result<Now<'_>, Errno> {
        if let Some(file) = self.kept(id) {
            return self.still_shared(file, id).map(|()| Now::Open(file));
        }
        let named = self.place_of(id).and_then(|place| self.stat(&place).map(|s| (place, s)));
        let error = match named {
            Ok((place, s)) if self.is_same(id, &s) => return Ok(Now::Named(place, s)),
            // Linux then asks for the name anew.
            Ok(_) => ESTALE,
            Err(e) => e,
        };
        let file = self.opened_as(id).ok_or(error)?;
        self.still_shared(file, id).map(|()| Now::Open(file))
    }

    /// `struct fuse_entry_out` for `child` of `parent`, which the guest now knows.
    fn lookup(&mut self, parent: u64, child: &[u8]) -> Reply {
        let s = self.stat(&self.child(parent, child)?)?;
        let key = (parent, child.to_vec());
        // The Mac has put another file in its place: the guest is told of a new one, and goes on with the old one where
        // it has that open.
        if self.names.get(&key).is_some_and(|&id| !self.is_same(id, &s)) {
            self.unname(parent, child);
        }
        let file = self.identity(&s);
        let id = match self.names.get(&key) {
            Some(&id) => id,
            None => {
                self.room_for_node()?;
                let id = self.next_node;
                self.next_node += 1;
                let name = child.to_vec();
                let node = Node {
                    parent,
                    name,
                    lookups: 0,
                    children: 0,
                    deleted: false,
                    kept: None,
                    file,
                    marks: self.marks_of(file),
                };
                self.nodes.insert(id, node);
                self.names.insert(key, id);
                if let Some(p) = self.nodes.get_mut(&parent) {
                    p.children += 1;
                }
                id
            }
        };
        if let Some(node) = self.nodes.get_mut(&id) {
            node.lookups += 1;
        }
        self.set_file(id, file);
        // Here it is, whatever was known of it.
        if let Some(node) = self.nodes.get(&id) {
            node.marks.outside.store(false, Relaxed);
            node.marks.saw(&s);
        }
        let mut out = Bytes::default().u64(id).u64(0).u64(VALID).u64(VALID).u64(0).0;
        out.extend(attr(&s).0);
        Ok(out)
    }

    fn forget(&mut self, id: u64, count: u64) {
        if let Some(node) = self.nodes.get_mut(&id) {
            node.lookups = node.lookups.saturating_sub(count);
            self.drop_unused(id);
        }
    }

    /// Remove `id`, and then its parents, if nothing refers to them any more.
    fn drop_unused(&mut self, mut id: u64) {
        while self.nodes.get(&id).is_some_and(|n| n.lookups == 0 && n.children == 0) {
            let Some(node) = self.nodes.remove(&id) else { return };
            if let Some(file) = node.file.filter(|_| Arc::strong_count(&node.marks) == 1) {
                self.marks.remove(&file);
            }
            let key = (node.parent, node.name);
            if self.names.get(&key) == Some(&id) {
                self.names.remove(&key);
            }
            if let Some(parent) = self.nodes.get_mut(&node.parent) {
                parent.children = parent.children.saturating_sub(1);
            }
            id = node.parent;
        }
    }

    /// `child` of `parent` is gone; whatever is created there next is something else.
    fn unname(&mut self, parent: u64, child: &[u8]) {
        if let Some(id) = self.names.remove(&(parent, child.to_vec())) {
            self.orphan(id);
        }
    }

    /// Node `id` no longer has a name on the host.
    fn orphan(&mut self, id: u64) {
        // Past the most, the handle still works; only the file cannot be opened anew.
        let kept = self
            .opened_as(id)
            .filter(|_| self.nodes.values().filter(|n| n.kept.is_some()).count() < self.max_kept)
            .and_then(|file| file.try_clone().ok());
        if let Some(node) = self.nodes.get_mut(&id) {
            node.deleted = true;
            node.kept = kept;
        }
    }

    /// Node `id` as the guest has it open.
    fn opened_as(&self, id: u64) -> Option<&File> {
        self.handles.values().find_map(|h| match h {
            Handle::File(file, node, _) if *node == id => Some(file),
            _ => None,
        })
    }

    /// The file at node `id` as the guest has it open, be it by another name.
    fn opened_by_any_name(&self, id: u64) -> Option<&File> {
        let marks = &self.nodes.get(&id)?.marks;
        self.handles.values().find_map(|h| match h {
            Handle::File(file, n, _) if self.nodes.get(n).is_some_and(|n| Arc::ptr_eq(&n.marks, marks)) => Some(file),
            _ => None,
        })
    }

    /// The file kept for a node whose name is gone.
    fn kept(&self, id: u64) -> Option<&File> {
        self.nodes.get(&id)?.kept.as_ref()
    }

    fn rename(&mut self, from: u64, to: u64, flags: u32, names: &[u8]) -> Reply {
        let (old, rest) = name(names)?;
        let new = name(rest)?.0;
        // First, as for a delete.
        self.last_seen(to, new);
        let (from_dir, to_dir) = (self.walk(from)?, self.walk(to)?);
        let within_one = same_file(&stat_open(&from_dir)?, &stat_open(&to_dir)?);
        self.step("opened");
        self.still_inside(&from_dir, from)?;
        self.still_inside(&to_dir, to)?;
        // The whole way in one call, or else from the two directories.
        let place = |parent: u64, dir: &OwnedFd, child: &[u8]| match self.one_call {
            true => self.child(parent, child),
            false => Ok(Place { dir: Some(dir.try_clone()?), name: c_string(child)? }),
        };
        let (source, target) = (place(from, &from_dir, old)?, place(to, &to_dir, new)?);
        let below = if self.one_call { RENAME_NOFOLLOW_ANY | RENAME_RESOLVE_BENEATH } else { 0 };
        // Linux's RENAME_NOREPLACE and RENAME_EXCHANGE.
        let host = match flags {
            0 => 0,
            1 => libc::RENAME_EXCL,
            2 => libc::RENAME_SWAP,
            _ => return Err(EINVAL),
        };
        let (moving, there) = (self.stat(&source), self.stat(&target));
        // Two names of one file stay two when one is renamed to the other, and a file renamed to its own name, or to
        // one that differs in capitals only, is there as before.
        let replaces = flags == 0 && matches!((&moving, &there), (Ok(a), Ok(b)) if !same_file(a, b));
        // A file that is replaced is given back.
        let freed = if replaces { self.freed_by_removing(&target) } else { 0 };
        self.step("ready");
        // Step by step it could be another folder's file by now that is there.
        let host = if flags == 0 && !self.one_call && there.is_err() { libc::RENAME_EXCL } else { host };
        let rename = |a: RawFd, from: &CString, b: RawFd, to: &CString, flags: u32| {
            // SAFETY: both are C strings, and both directories open.
            check(unsafe { libc::renameatx_np(a, from.as_ptr(), b, to.as_ptr(), flags) })
        };
        rename(self.dir(&source), &source.name, self.dir(&target), &target.name, host | below)?;
        self.step("renamed");
        // The Mac moved one of the two out at that moment. What came from there goes back, before the guest can look at
        // it: it may be the Mac's own. What went there comes back, if it is still what the guest had and replaced nothing:
        // else the folder would be left with neither. Within one directory nothing came or went.
        let (old_c, new_c) = (c_string(old)?, c_string(new)?);
        let came = self.still_inside(&from_dir, from);
        if let Err(e) = came.and_then(|()| self.still_inside(&to_dir, to)) {
            let now = stat_at(to_dir.as_raw_fd(), &new_c, libc::AT_SYMLINK_NOFOLLOW);
            let unchanged = matches!((moving, now), (Ok(a), Ok(b)) if same_file(&a, &b)
                && (a.st_size, a.st_mtime, a.st_mtime_nsec) == (b.st_size, b.st_mtime, b.st_mtime_nsec));
            if !within_one && (came.is_err() || unchanged && !replaces) {
                let back = if flags == 2 { libc::RENAME_SWAP } else { libc::RENAME_EXCL };
                rename(to_dir.as_raw_fd(), &new_c, from_dir.as_raw_fd(), &old_c, back)?;
            }
            return Err(e);
        }
        if replaces {
            self.deleted_by_guest(to, new);
        }
        self.resized(freed, 0);
        if replaces {
            self.new = self.new.saturating_sub(1);
        }
        // Move what the guest knows about along with the files.
        let moved = self.names.remove(&(from, old.to_vec()));
        let replaced = self.names.remove(&(to, new.to_vec()));
        self.place(moved, to, new);
        match replaced {
            Some(id) if flags == 2 => self.place(Some(id), from, old),
            Some(id) => self.orphan(id),
            None => {}
        }
        Ok(Vec::new())
    }

    fn place(&mut self, id: Option<u64>, parent: u64, child: &[u8]) {
        let Some(id) = id else { return };
        let Some(node) = self.nodes.get_mut(&id) else { return };
        let old = std::mem::replace(&mut node.parent, parent);
        node.name = child.to_vec();
        self.names.insert((parent, child.to_vec()), id);
        if let Some(p) = self.nodes.get_mut(&parent) {
            p.children += 1;
        }
        if let Some(p) = self.nodes.get_mut(&old) {
            p.children = p.children.saturating_sub(1);
            self.drop_unused(old);
        }
    }

    fn file(&self, handle: u64) -> std::result::Result<&File, Errno> {
        match self.handles.get(&handle) {
            Some(Handle::File(file, ..)) => Ok(file),
            _ => Err(EBADF),
        }
    }

    /// As [`Server::file`], if it is still in the folder.
    fn shared_file(&self, handle: u64) -> std::result::Result<&File, Errno> {
        match self.handles.get(&handle) {
            Some(Handle::File(file, node, _)) => self.still_shared(file, *node).map(|()| file),
            _ => Err(EBADF),
        }
    }

    /// Whether the guest may come to know one more file.
    fn room_for_node(&self) -> std::result::Result<(), Errno> {
        if self.nodes.len() >= self.max_nodes {
            return Err(Errno(libc::ENOMEM));
        }
        Ok(())
    }

    /// Whether a listing of `length` entries may be held, in place of the one of the handle `replacing`.
    fn room_for_listing(&self, replacing: Option<u64>, length: usize) -> std::result::Result<(), Errno> {
        let held: usize = self
            .handles
            .iter()
            .filter(|(&id, _)| Some(id) != replacing)
            .map(|(_, h)| if let Handle::Dir(entries) = h { entries.len() } else { 0 })
            .sum();
        if held > 0 && held + length > self.max_listed {
            return Err(Errno(libc::ENFILE));
        }
        Ok(())
    }

    /// Whether one more handle may be opened.
    fn room_for_handle(&self) -> std::result::Result<(), Errno> {
        if self.handles.len() >= MAX_HANDLES {
            return Err(Errno(libc::EMFILE));
        }
        Ok(())
    }

    fn opened(&mut self, handle: Handle) -> Vec<u8> {
        let id = self.next_handle;
        self.next_handle += 1;
        self.handles.insert(id, handle);
        Bytes::default().u64(id).u64(0).0
    }

    /// Open the ordinary file at node `id` with Linux `flags`. It is not emptied yet if they say so.
    pub(super) fn open(&self, id: u64, flags: u32) -> std::result::Result<File, Errno> {
        if self.read_only && (flags & L_ACCESS != 0 || flags & L_TRUNC != 0) {
            return Err(Errno(libc::EROFS));
        }
        if let Some(file) = self.kept(id) {
            self.still_shared(file, id)?;
            return Ok(file.try_clone()?);
        }
        // Non-blocking, so that a pipe put there on the Mac cannot stall us.
        let file = self.open_place(&self.place_of(id)?, host_flags(flags), 0)?;
        self.step("opened file");
        if !self.is_same(id, &ordinary(&file)?) {
            return Err(ESTALE);
        }
        self.still_shared(&file, id)?;
        Ok(file)
    }

    fn getattr(&mut self, node: u64, body: &[u8]) -> Reply {
        // With a handle, which works for files that have since been deleted.
        if le32(body, 0) & 1 != 0 {
            let handle = le64(body, 8);
            if let Ok(file) = self.file(handle) {
                let s = stat_open(file)?;
                self.shared_file(handle)?;
                return Ok(attr_out(&s));
            }
        }
        match self.now(node)? {
            Now::Named(_, s) => Ok(attr_out(&s)),
            Now::Open(file) => Ok(attr_out(&stat_open(file)?)),
        }
    }

    fn setattr(&mut self, node: u64, body: &[u8]) -> Reply {
        const MODE: u32 = 1;
        const SIZE: u32 = 8;
        const ATIME: u32 = 16;
        const MTIME: u32 = 32;
        const FH: u32 = 64;
        const ATIME_NOW: u32 = 128;
        const MTIME_NOW: u32 = 256;
        let valid = le32(body, 0);
        let handle = (valid & FH != 0).then(|| le64(body, 8)).filter(|&h| self.file(h).is_ok());
        if valid & SIZE != 0 {
            let file = match handle {
                Some(h) => self.shared_file(h)?.try_clone()?,
                None => self.open(node, 1)?,
            };
            let (old, new) = (file.metadata()?.len(), le64(body, 16));
            self.allow(old, new)?;
            file.set_len(new)?;
            match handle {
                Some(h) => self.changed(h),
                None => self.saw(node, &stat_open(&file)?),
            }
            self.resized(old, file.metadata()?.len());
        }
        let now = match handle {
            Some(h) => Now::Open(self.shared_file(h)?),
            None => self.now(node)?,
        };
        // Owners are not the guest's to change; saying yes keeps `cp -a` and its like quiet.
        if valid & MODE != 0 {
            let kind = match &now {
                Now::Named(_, s) => s.st_mode & libc::S_IFMT,
                Now::Open(_) => libc::S_IFREG,
            };
            if kind != libc::S_IFLNK {
                let keep = if kind == libc::S_IFDIR { 0o700 } else { 0o600 };
                let mode = (le32(body, 68) & 0o1777 | keep) as libc::mode_t;
                check(match &now {
                    // SAFETY: the name is a C string, and the directory open.
                    Now::Named(place, _) => unsafe {
                        libc::fchmodat(self.dir(place), place.name.as_ptr(), mode, self.no_links(place))
                    },
                    // SAFETY: the descriptor is open.
                    Now::Open(file) => unsafe { libc::fchmod(file.as_raw_fd(), mode) },
                })?;
            }
        }
        if valid & (ATIME | MTIME | ATIME_NOW | MTIME_NOW) != 0 {
            let time = |set: u32, now: u32, at: usize, nanos: usize| libc::timespec {
                tv_sec: le64(body, at) as libc::time_t,
                tv_nsec: if valid & now != 0 {
                    libc::UTIME_NOW
                } else if valid & set != 0 {
                    le32(body, nanos).min(999_999_999) as libc::c_long
                } else {
                    libc::UTIME_OMIT
                },
            };
            let times = [time(ATIME, ATIME_NOW, 32, 56), time(MTIME, MTIME_NOW, 40, 60)];
            check(match &now {
                // SAFETY: as above, and `times` holds two entries.
                Now::Named(place, _) => unsafe {
                    libc::utimensat(self.dir(place), place.name.as_ptr(), times.as_ptr(), self.no_links(place))
                },
                // SAFETY: as above.
                Now::Open(file) => unsafe { libc::futimens(file.as_raw_fd(), times.as_ptr()) },
            })?;
        }
        Ok(attr_out(&match now {
            Now::Named(place, _) => {
                let s = self.stat(&place)?;
                if self.is_same(node, &s) {
                    self.saw(node, &s);
                }
                s
            }
            Now::Open(file) => {
                let s = stat_open(file)?;
                match handle {
                    Some(h) => self.changed(h),
                    None => self.saw(node, &s),
                }
                s
            }
        }))
    }

    fn readlink(&self, node: u64) -> Reply {
        let name = c_string(&self.nodes.get(&node).filter(|n| !n.deleted).ok_or(ENOENT)?.name)?;
        let dir = self.directory(self.parent(node))?;
        let mut target = vec![0u8; libc::PATH_MAX as usize];
        // SAFETY: the buffer is writable for the length given.
        let n = unsafe { libc::readlinkat(dir.as_raw_fd(), name.as_ptr(), target.as_mut_ptr().cast(), target.len()) };
        if n < 0 {
            return Err(Error::last_os_error().into());
        }
        target.truncate(n as usize);
        self.step("read");
        self.still_inside(&dir, self.parent(node))?;
        Ok(target)
    }

    fn statfs(&self) -> Reply {
        // SAFETY: a zeroed `statfs` is a valid one for the call to fill.
        let mut s: libc::statfs = unsafe { std::mem::zeroed() };
        // SAFETY: the descriptor is open and `s` writable.
        check(unsafe { libc::fstatfs(self.root.as_raw_fd(), &mut s) })?;
        // With a quota the guest is told the room that is left of it, if that is less than the Mac's.
        if let Some(quota) = self.limits.quota {
            let size = u64::from(s.f_bsize.max(1));
            let left = quota.saturating_sub(self.used) / size;
            s.f_blocks = s.f_blocks.min(quota / size);
            s.f_bfree = s.f_bfree.min(left);
            s.f_bavail = s.f_bavail.min(left);
        }
        let mut out = Bytes::default()
            .u64(s.f_blocks)
            .u64(s.f_bfree)
            .u64(s.f_bavail)
            .u64(s.f_files)
            .u64(s.f_ffree)
            .u32(s.f_bsize)
            .u32(255)
            .u32(s.f_bsize)
            .0;
        out.resize(80, 0);
        Ok(out)
    }

    fn entries(&self, node: u64) -> std::result::Result<Vec<Entry>, Errno> {
        let dir = self.directory(node)?;
        let own = stat_open(&dir)?.st_ino;
        // SAFETY: `fdopendir` takes over the descriptor on success, which `into_raw_fd` has let go of.
        let stream = unsafe { libc::fdopendir(std::os::fd::IntoRawFd::into_raw_fd(dir)) };
        if stream.is_null() {
            return Err(Error::last_os_error().into());
        }
        let mut entries = vec![
            Entry { name: b".".to_vec(), inode: own, kind: libc::DT_DIR },
            Entry { name: b"..".to_vec(), inode: own, kind: libc::DT_DIR },
        ];
        loop {
            // SAFETY: the stream is open; the entry is valid until the next call.
            let entry = unsafe { libc::readdir(stream) };
            if entry.is_null() {
                break;
            }
            // SAFETY: not null, and `d_name` is a C string.
            let (name, inode, kind) = unsafe {
                let name = std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()).to_bytes().to_vec();
                (name, (*entry).d_ino, (*entry).d_type)
            };
            if name != b"." && name != b".." {
                entries.push(Entry { name, inode, kind });
            }
        }
        self.step("read");
        // SAFETY: the stream is open, and its descriptor is, until the next line.
        let inside = self.still_inside(&unsafe { libc::dirfd(stream) }, node);
        // SAFETY: opened above, closed once.
        unsafe { libc::closedir(stream) };
        inside.map(|()| entries)
    }

    /// As many `struct fuse_dirent`s as fit in `size`, from the one numbered `offset`.
    fn readdir(&mut self, node: u64, handle: u64, offset: u64, size: usize) -> Reply {
        // Reading from the start again shows what is there now.
        // Only of a directory that was opened: a number the guest chose is not made into a handle, and a file's is
        // not taken from it.
        if offset == 0 && matches!(self.handles.get(&handle), Some(Handle::Dir(_))) {
            let fresh = self.entries(node)?;
            self.room_for_listing(Some(handle), fresh.len())?;
            self.handles.insert(handle, Handle::Dir(fresh));
        }
        let Some(Handle::Dir(entries)) = self.handles.get(&handle) else { return Err(EBADF) };
        let mut out = Vec::new();
        for (i, e) in entries.iter().enumerate().skip(offset as usize) {
            let length = (24 + e.name.len()).next_multiple_of(8);
            if out.len() + length > size {
                break;
            }
            let header = Bytes::default().u64(e.inode).u64(i as u64 + 1).u32(e.name.len() as u32).u32(e.kind as u32);
            let start = out.len();
            out.extend(header.0);
            out.extend_from_slice(&e.name);
            out.resize(start + length, 0);
        }
        Ok(out)
    }
}

/// Write `data` at the end of `file`, wherever that is by then: the Mac may be adding to the file at the same time.
fn append(mut file: &File, data: &[u8]) -> Result<()> {
    let set = |flags: i32| {
        // SAFETY: the descriptor is open.
        match unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETFL, flags) } {
            -1 => Err(Error::last_os_error()),
            _ => Ok(()),
        }
    };
    // SAFETY: as above.
    let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
    if flags < 0 {
        return Err(Error::last_os_error());
    }
    set(flags | libc::O_APPEND)?;
    let written = file.write_all(data);
    set(flags)?;
    written
}

/// Whether a disk of that kind gives a file a number that stays its own, and whether it keeps times finely. On ExFAT the
/// number changes with the file's length, and what a server on the network says is not known. HFS+ keeps whole seconds.
fn known_of_disk(kind: &[u8]) -> (bool, bool) {
    (matches!(kind, b"apfs" | b"hfs"), kind == b"apfs")
}

/// The kind of disk `dir` is on.
fn kind_of_disk(dir: &File) -> Vec<u8> {
    // SAFETY: a zeroed `statfs` is a valid one for the call to fill.
    let mut s: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: the descriptor is open and `s` writable.
    if unsafe { libc::fstatfs(dir.as_raw_fd(), &mut s) } != 0 {
        return Vec::new();
    }
    s.f_fstypename.iter().take_while(|&&c| c != 0).map(|&c| c as u8).collect()
}

/// `names` as one path.
fn path_from(names: &[&[u8]]) -> std::result::Result<CString, Errno> {
    let path = if names.is_empty() { b".".to_vec() } else { names.join(&b'/') };
    if path.len() >= libc::PATH_MAX as usize {
        return Err(Errno(LINUX_ENAMETOOLONG));
    }
    c_string(&path)
}

/// The error, by macOS's number, with which each call that goes a way from the open directory `dir` refuses `way`: the six
/// calls, a rename once for each of its two names. `way` must lead to nothing.
fn refusals(dir: RawFd, way: &CString, at: i32, rename: u32, open: i32) -> [i32; 7] {
    let error = |result: i32| if result < 0 { Error::last_os_error().raw_os_error().unwrap_or(0) } else { 0 };
    let omit = libc::timespec { tv_sec: 0, tv_nsec: libc::UTIME_OMIT };
    let (way, here) = (way.as_ptr(), c".".as_ptr());
    // SAFETY: a zeroed `stat` is a valid one for the call to fill; C strings, and two times.
    unsafe {
        let mut s: libc::stat = std::mem::zeroed();
        [
            error(libc::fstatat(dir, way, &mut s, at)),
            error(libc::unlinkat(dir, way, at)),
            error(libc::fchmodat(dir, way, 0o600, at)),
            error(libc::utimensat(dir, way, [omit, omit].as_ptr(), at)),
            error(libc::renameatx_np(dir, way, dir, here, rename)),
            error(libc::renameatx_np(dir, here, dir, way, rename)),
            error(libc::openat(dir, way, libc::O_RDONLY | libc::O_CLOEXEC | open)),
        ]
    }
}

/// Whether macOS goes a whole path in one call without leaving the directory `dir`. It was not always so, and not every
/// call says of a flag that it does not know it. So it is asked for what only a call that obeys answers.
fn goes_in_one_call(dir: RawFd) -> bool {
    obeys(|way, links_only| match links_only {
        true => refusals(dir, way, AT_SYMLINK_NOFOLLOW_ANY, RENAME_NOFOLLOW_ANY, libc::O_NOFOLLOW_ANY),
        false => {
            let open = libc::O_NOFOLLOW_ANY | O_RESOLVE_BENEATH;
            refusals(dir, way, BELOW, RENAME_NOFOLLOW_ANY | RENAME_RESOLVE_BENEATH, open)
        }
    })
}

/// Whether every call refuses, by the errors `ask` tells, to go up out of the directory, and to go through a link (`/var`
/// is one on every Mac) with the flag for that alone. The name at the end is too long for there to be anything, which is
/// the error of a call that went there.
fn obeys(ask: impl Fn(&CString, bool) -> [i32; 7]) -> bool {
    let to = |start: &str| CString::new([start.as_bytes(), &[b'x'; 300]].concat()).unwrap_or_default();
    ask(&to("../"), false) == [ENOTCAPABLE; 7] && ask(&to("/var/"), true) == [libc::ELOOP; 7]
}

/// The Mac's usual limit of 256 open files is the guest's to use up in no time.
fn raise_file_limit() {
    let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: `limit` is writable, then readable.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) == 0 {
            limit.rlim_cur = limit.rlim_max.min(10240);
            libc::setrlimit(libc::RLIMIT_NOFILE, &limit);
        }
    }
}

/// Whether a link the guest makes, to `target`, may be made: not empty, not to an absolute path, and without a `..`
/// anywhere. Each link on its own might stay inside, but links can be chained (`sub/a -> ..`, `sub/b -> a/..`, and so
/// on) to climb out of the folder, and what follows them on the Mac, a program of its own, would leave it.
fn keeps_inside(target: &[u8]) -> std::result::Result<(), Errno> {
    if target.is_empty() {
        return Err(EINVAL);
    }
    if target.starts_with(b"/") || target.split(|&c| c == b'/').any(|part| part == b"..") {
        return Err(Errno(libc::EPERM));
    }
    Ok(())
}

/// The permissions of a new file: what the guest asked for, and always readable and writable by its owner, who
/// would otherwise be locked out on the Mac.
fn owner(mode: u32) -> u32 {
    mode & 0o777 | 0o600
}

fn host_flags(linux: u32) -> i32 {
    let access = match linux & L_ACCESS {
        // To be emptied it has to be open for writing.
        0 if linux & L_TRUNC == 0 => libc::O_RDONLY,
        1 => libc::O_WRONLY,
        _ => libc::O_RDWR,
    };
    access | libc::O_NONBLOCK
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn what_is_saved_is_pinned() {
        use crate::virtio::Persist;
        use notvm_core::state::Writer;
        use std::os::unix::fs::MetadataExt;
        let dir = scratch("pinned");
        let share = dir.join("share");
        // The Mac's own numbers of the folder and of what is in it are others each time.
        let saved = |s: &Server, file: u64| {
            let mut w = Writer::default();
            s.save(&mut w).unwrap();
            for (number, by) in [(std::fs::metadata(&share).unwrap().ino(), 1u64), (file, 2)] {
                let at: Vec<_> = (0..w.0.len() - 7).filter(|&i| w.0[i..i + 8] == number.to_le_bytes()).collect();
                assert_eq!(at.len(), 1);
                w.0[at[0]..at[0] + 8].copy_from_slice(&by.to_le_bytes());
            }
            w.0
        };
        // A file that is open and deleted; then one that is there, and a folder being read.
        let mut s = Server::new(&share, false).unwrap();
        ask(&mut s, 35, ROOT, &named(Bytes::default().u32(2).u32(0o644).u64(0), "open"));
        std::fs::write(share.join("open"), "contents").unwrap();
        let number = std::fs::metadata(share.join("open")).unwrap().ino();
        assert_eq!(ask(&mut s, 10, ROOT, &named(Bytes::default(), "open")).0, 0);
        assert_eq!((s.nodes.len(), s.handles.len()), (1, 1));
        let mut all = saved(&s, number);
        let mut s = Server::new(&share, false).unwrap();
        ask(&mut s, 35, ROOT, &named(Bytes::default().u32(2).u32(0o644).u64(0), "file"));
        s.handles.clear();
        let entries =
            vec![Entry { name: b"a".to_vec(), inode: 3, kind: 4 }, Entry { name: b"bc".to_vec(), inode: 5, kind: 6 }];
        s.handles.insert(7, Handle::Dir(entries));
        all.extend(saved(&s, std::fs::metadata(share.join("file")).unwrap().ino()));
        crate::pci::saved::pinned("a shared folder", &all, (259, 0x55c1_cef7_281d_07c7));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A request, and the error and data of its answer.
    pub fn ask(server: &mut Server, opcode: u32, node: u64, body: &[u8]) -> (i32, Vec<u8>) {
        let mut request = Bytes::default().u32(40 + body.len() as u32).u32(opcode).u64(7).u64(node).0;
        request.resize(40, 0);
        request.extend_from_slice(body);
        let reply = server.handle(&request, 1 << 20);
        assert_eq!(le32(&reply, 0) as usize, reply.len());
        assert_eq!(le64(&reply, 8), 7);
        (le32(&reply, 4) as i32, reply[16..].to_vec())
    }

    pub fn named(prefix: Bytes, name: &str) -> Vec<u8> {
        let mut b = prefix.0;
        b.extend_from_slice(name.as_bytes());
        b.push(0);
        b
    }

    /// A macOS that ignores a flag, or says it does not know it, does not go in one call: be it for one call only.
    #[test]
    fn only_a_macos_that_obeys_goes_a_way_in_one_call() {
        let dir = scratch("one-call");
        let open = File::open(dir.join("share")).unwrap();
        assert!(goes_in_one_call(open.as_raw_fd()), "this macOS does");
        assert!(!goes_in_one_call(-1), "no directory, no answer");
        let new = |links_only: bool| if links_only { libc::ELOOP } else { ENOTCAPABLE };
        assert!(obeys(|_, links_only| [new(links_only); 7]));
        for call in 0..7 {
            for (old, only) in
                [(libc::EINVAL, None), (libc::ENAMETOOLONG, Some(true)), (libc::ENAMETOOLONG, Some(false))]
            {
                assert!(!obeys(|_, links_only| {
                    let mut answers = [new(links_only); 7];
                    if only.is_none_or(|only| only == links_only) {
                        answers[call] = old;
                    }
                    answers
                }));
            }
        }
        // And each call here tells the difference: without the flags, all go to the end of the way.
        for way in ["../", "/var/"] {
            let way = CString::new(format!("{way}{}", "x".repeat(300))).unwrap();
            assert_eq!(refusals(open.as_raw_fd(), &way, 0, 0, 0), [libc::ENAMETOOLONG; 7]);
        }
        assert_eq!(std::fs::read_dir(dir.join("share")).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_a_macs_own_disks_number_files_for_good_and_only_apfs_keeps_fine_times() {
        assert_eq!(known_of_disk(b"apfs"), (true, true));
        assert_eq!(known_of_disk(b"hfs"), (true, false));
        for other in [&b"exfat"[..], b"msdos", b"smbfs", b"nfs", b""] {
            assert_eq!(known_of_disk(other), (false, false));
        }
    }

    /// A scratch directory holding `share/` to be shared, and `secret` beside it.
    pub fn scratch(test: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("notvm-virtiofs-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("share")).unwrap();
        std::fs::write(dir.join("secret"), "not yours").unwrap();
        dir
    }

    #[test]
    fn creates_writes_reads_lists_and_renames() {
        let dir = scratch("files");
        let mut s = Server::new(&dir.join("share"), false).unwrap();

        let (error, made) = ask(&mut s, 9, ROOT, &named(Bytes::default().u32(0o755).u32(0), "sub"));
        assert_eq!(error, 0);
        let sub = le64(&made, 0);

        // CREATE for reading and writing.
        let (error, made) = ask(&mut s, 35, sub, &named(Bytes::default().u32(2).u32(0o644).u64(0), "a.txt"));
        assert_eq!(error, 0);
        let (file, handle) = (le64(&made, 0), le64(&made, 128));
        let mut write = Bytes::default().u64(handle).u64(0).u32(5).u32(0).u64(0).u64(0).0;
        write.extend_from_slice(b"hello");
        assert_eq!(le32(&ask(&mut s, 16, file, &write).1, 0), 5);
        let read = Bytes::default().u64(handle).u64(1).u32(100).u32(0).u64(0).u64(0).0;
        assert_eq!(ask(&mut s, 15, file, &read).1, b"ello");
        assert_eq!(std::fs::read(dir.join("share/sub/a.txt")).unwrap(), b"hello");

        let (_, opened) = ask(&mut s, 27, sub, &[0; 8]);
        let read = Bytes::default().u64(le64(&opened, 0)).u64(0).u32(4096).u32(0).0;
        let (error, listing) = ask(&mut s, 28, sub, &read);
        assert_eq!(error, 0);
        assert!(listing.windows(5).any(|w| w == b"a.txt"));

        // Renaming the directory takes the file the guest knows with it.
        let mut rename = Bytes::default().u64(ROOT).0;
        rename.extend_from_slice(b"sub\0moved\0");
        assert_eq!(ask(&mut s, 12, ROOT, &rename).0, 0);
        let (error, attributes) = ask(&mut s, 3, file, &[0; 16]);
        assert_eq!((error, le64(&attributes, 24)), (0, 5));

        // Forgetting the directory first keeps it while its file is known.
        ask_nothing(&mut s, 2, sub, &Bytes::default().u64(1).0);
        assert_eq!(ask(&mut s, 3, file, &[0; 16]).0, 0);
        ask_nothing(&mut s, 2, file, &Bytes::default().u64(1).0);
        assert!(s.nodes.is_empty() && s.names.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn ask_nothing(server: &mut Server, opcode: u32, node: u64, body: &[u8]) {
        let mut request = Bytes::default().u32(40).u32(opcode).u64(7).u64(node).0;
        request.resize(40, 0);
        request.extend_from_slice(body);
        assert!(server.handle(&request, 0).is_empty());
    }

    #[test]
    fn a_deleted_file_that_is_open_lives_on() {
        let dir = scratch("deleted");
        let mut s = Server::new(&dir.join("share"), false).unwrap();
        let (_, made) = ask(&mut s, 35, ROOT, &named(Bytes::default().u32(2).u32(0o644).u64(0), "t"));
        let file = le64(&made, 0);
        assert_eq!(ask(&mut s, 10, ROOT, &named(Bytes::default(), "t")).0, 0);
        // Something new under the old name is not the old file.
        std::fs::write(dir.join("share/t"), "newcomer").unwrap();
        let (error, attributes) = ask(&mut s, 3, file, &[0; 16]);
        assert_eq!((error, le64(&attributes, 24)), (0, 0));
        let (error, opened) = ask(&mut s, 14, file, &Bytes::default().u32(0).u32(0).0);
        assert_eq!(error, 0);
        let read = Bytes::default().u64(le64(&opened, 0)).u64(0).u32(100).u32(0).u64(0).u64(0).0;
        assert_eq!(ask(&mut s, 15, file, &read).1, b"");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Created, deleted and closed, but never forgotten: each would hold a descriptor of this process for good.
    #[test]
    fn deleted_files_do_not_use_up_the_descriptors() {
        let dir = scratch("kept");
        let mut s = Server::new(&dir.join("share"), false).unwrap();
        s.max_kept = 3;
        for _ in 0..10 {
            let (_, made) = ask(&mut s, 35, ROOT, &named(Bytes::default().u32(2).u32(0o644).u64(0), "t"));
            let handle = le64(&made, 128);
            assert_eq!(ask(&mut s, 10, ROOT, &named(Bytes::default(), "t")).0, 0);
            assert_eq!(ask(&mut s, 18, ROOT, &Bytes::default().u64(handle).0).0, 0);
        }
        assert_eq!(s.nodes.values().filter(|n| n.kept.is_some()).count(), 3);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn open_files_are_open_again_after_a_suspend() {
        use crate::virtio::Persist;
        use notvm_core::state::{Reader, Writer};
        let dir = scratch("suspend");
        std::fs::write(dir.join("kept"), "still here").unwrap();
        std::fs::write(dir.join("gone"), "only the guest has this").unwrap();
        let mut before = Server::new(&dir, false).unwrap();
        let mut open = |name: &str| {
            let (_, entry) = ask(&mut before, 1, ROOT, &named(Bytes::default(), name));
            let node = le64(&entry, 0);
            let (_, opened) = ask(&mut before, 14, node, &Bytes::default().u32(0).u32(0).0);
            le64(&opened, 0)
        };
        let (kept, gone) = (open("kept"), open("gone"));
        assert_eq!(ask(&mut before, 10, ROOT, &named(Bytes::default(), "gone")).0, 0);
        let mut w = Writer::default();
        before.save(&mut w).unwrap();
        drop(before);

        let mut after = Server::new(&dir, false).unwrap();
        let mut r = Reader::new(&w.0);
        after.restore(&mut r).unwrap();
        r.finish().unwrap();
        let read =
            |server: &mut Server, handle: u64| ask(server, 15, ROOT, &Bytes::default().u64(handle).u64(0).u32(100).0);
        assert_eq!(read(&mut after, kept), (0, b"still here".to_vec()));
        assert_eq!(read(&mut after, gone), (0, b"only the guest has this".to_vec()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_saved_state_whose_counts_do_not_add_up_is_refused() {
        use crate::virtio::Persist;
        use notvm_core::state::{Reader, Writer};
        let dir = scratch("counts");
        let saved = |change: &dyn Fn(&mut Server)| {
            let _ = std::fs::remove_dir_all(dir.join("share/sub"));
            let mut s = Server::new(&dir.join("share"), false).unwrap();
            let (_, made) = ask(&mut s, 9, ROOT, &named(Bytes::default().u32(0o755).u32(0), "sub"));
            let sub = le64(&made, 0);
            ask(&mut s, 35, sub, &named(Bytes::default().u32(2).u32(0o644).u64(0), "f"));
            change(&mut s);
            let mut w = Writer::default();
            s.save(&mut w).unwrap();
            let mut to = Server::new(&dir.join("share"), false).unwrap();
            to.restore(&mut Reader::new(&w.0))
        };
        assert!(saved(&|_| {}).is_ok());
        // `sub` has one child, which the next removal would take away from zero.
        assert!(saved(&|s| s.nodes.get_mut(&2).unwrap().children = 0).is_err());
        assert!(saved(&|s| s.nodes.get_mut(&2).unwrap().children = 7).is_err());
        // A parent that is not there, a node that is its own parent, one numbered past the next.
        assert!(saved(&|s| s.nodes.get_mut(&3).unwrap().parent = 99).is_err());
        assert!(saved(&|s| s.nodes.get_mut(&2).unwrap().parent = 2).is_err());
        assert!(saved(&|s| s.next_node = 3).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn nothing_outside_the_folder_can_be_reached() {
        let dir = scratch("escape");
        std::os::unix::fs::symlink("..", dir.join("share/up")).unwrap();
        std::os::unix::fs::symlink("../secret", dir.join("share/link")).unwrap();
        let mut s = Server::new(&dir.join("share"), false).unwrap();

        // Names that are not one component.
        for bad in ["..", ".", "../secret", "up/secret", ""] {
            assert_eq!(ask(&mut s, 1, ROOT, &named(Bytes::default(), bad)).0, -libc::EINVAL, "{bad:?}");
        }
        // A link is only a link: it is not walked through, and not opened.
        let up = le64(&ask(&mut s, 1, ROOT, &named(Bytes::default(), "up")).1, 0);
        assert!(ask(&mut s, 1, up, &named(Bytes::default(), "secret")).0 < 0);
        let link = le64(&ask(&mut s, 1, ROOT, &named(Bytes::default(), "link")).1, 0);
        assert_eq!(ask(&mut s, 14, link, &[0; 8]).0, -LINUX_ELOOP);
        assert_eq!(ask(&mut s, 5, link, &[]).1, b"../secret");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// SYMLINK: the new name, then where it points.
    fn symlink(server: &mut Server, dir: u64, new: &str, target: &str) -> i32 {
        let mut body = named(Bytes::default(), new);
        body.extend_from_slice(target.as_bytes());
        body.push(0);
        ask(server, 6, dir, &body).0
    }

    #[test]
    fn a_link_may_not_point_outside_the_folder() {
        let dir = scratch("links");
        let mut s = Server::new(&dir.join("share"), false).unwrap();
        for ok in ["a", "./a/b", "a/b/"] {
            assert_eq!(symlink(&mut s, ROOT, "ok", ok), 0, "{ok}");
            assert_eq!(ask(&mut s, 10, ROOT, &named(Bytes::default(), "ok")).0, 0);
        }
        for bad in ["/etc/passwd", "/", "..", "../secret", "a/../../secret", "./..", "a/../b"] {
            assert_eq!(symlink(&mut s, ROOT, "bad", bad), -libc::EPERM, "{bad}");
            assert!(!dir.join("share/bad").exists() && std::fs::symlink_metadata(dir.join("share/bad")).is_err());
        }
        assert_eq!(symlink(&mut s, ROOT, "empty", ""), -libc::EINVAL);
        // Not even one step up, below the top: chains of such links climb out of the folder.
        let (_, sub) = ask(&mut s, 9, ROOT, &named(Bytes::default().u32(0o755).u32(0), "sub"));
        let sub = le64(&sub, 0);
        assert_eq!(symlink(&mut s, sub, "up", "../a"), -libc::EPERM);
        assert_eq!(symlink(&mut s, sub, "out", "../../secret"), -libc::EPERM);
        // sub/a -> .., sub/b -> a/.., and so on, each of which stays inside on its own.
        for (new, target) in [("a", ".."), ("b", "a/.."), ("c", "b/.."), ("d", "c/..")] {
            assert_eq!(symlink(&mut s, sub, new, target), -libc::EPERM, "{new} -> {target}");
            assert!(std::fs::symlink_metadata(dir.join("share/sub").join(new)).is_err());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_handle_the_guest_names_is_not_made_or_taken() {
        let dir = scratch("handles");
        let mut s = Server::new(&dir.join("share"), false).unwrap();
        let (_, made) = ask(&mut s, 35, ROOT, &named(Bytes::default().u32(2).u32(0o644).u64(0), "f"));
        let (file, handle) = (le64(&made, 0), le64(&made, 128));
        let read_dir =
            |s: &mut Server, handle: u64| ask(s, 28, ROOT, &Bytes::default().u64(handle).u64(0).u32(4096).u32(0).0).0;
        // Reading a directory from the start with a file's handle, or one that is not open, opens nothing.
        assert_eq!(read_dir(&mut s, handle), -libc::EBADF);
        assert_eq!(read_dir(&mut s, 999_999), -libc::EBADF);
        assert_eq!(s.handles.len(), 1);
        assert!(matches!(s.handles.get(&handle), Some(Handle::File(..))));
        let mut write = Bytes::default().u64(handle).u64(0).u32(2).u32(0).u64(0).u64(0).0;
        write.extend_from_slice(b"ok");
        assert_eq!(ask(&mut s, 16, file, &write).0, 0, "the file is still open");
        // A directory that is open is read again from the start.
        let (_, opened) = ask(&mut s, 27, ROOT, &[0; 8]);
        assert_eq!(read_dir(&mut s, le64(&opened, 0)), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_guest_may_hold_only_so_many_handles() {
        let dir = scratch("many-handles");
        let mut s = Server::new(&dir.join("share"), false).unwrap();
        for _ in 0..MAX_HANDLES {
            assert_eq!(ask(&mut s, 27, ROOT, &[0; 8]).0, 0);
        }
        assert_eq!(ask(&mut s, 27, ROOT, &[0; 8]).0, -libc::EMFILE);
        assert_eq!(ask(&mut s, 35, ROOT, &named(Bytes::default().u32(2).u32(0o644).u64(0), "f")).0, -libc::EMFILE);
        assert!(!dir.join("share/f").exists());
        // Releasing one makes room.
        assert_eq!(ask(&mut s, 29, ROOT, &Bytes::default().u64(1).0).0, 0);
        assert_eq!(ask(&mut s, 27, ROOT, &[0; 8]).0, 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_guest_may_know_only_so_many_files() {
        let dir = scratch("many-nodes");
        for name in ["a", "b", "c"] {
            std::fs::write(dir.join("share").join(name), name).unwrap();
        }
        let mut s = Server::new(&dir.join("share"), false).unwrap();
        s.max_nodes = 2;
        let lookup = |s: &mut Server, name: &str| ask(s, 1, ROOT, &named(Bytes::default(), name));
        let a = le64(&lookup(&mut s, "a").1, 0);
        assert_eq!(lookup(&mut s, "b").0, 0);
        assert_eq!(lookup(&mut s, "c").0, -libc::ENOMEM);
        assert_eq!(lookup(&mut s, "a").0, 0, "what is known already can be looked up again");
        assert_eq!(ask(&mut s, 35, ROOT, &named(Bytes::default().u32(2).u32(0o644).u64(0), "d")).0, -libc::ENOMEM);
        assert_eq!(ask(&mut s, 9, ROOT, &named(Bytes::default().u32(0o755).u32(0), "e")).0, -libc::ENOMEM);
        assert!(!dir.join("share/d").exists() && !dir.join("share/e").exists());
        assert!(s.handles.is_empty());
        // Forgetting one makes room.
        ask_nothing(&mut s, 2, a, &Bytes::default().u64(2).0);
        assert_eq!(lookup(&mut s, "c").0, 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn open_directories_hold_only_so_many_entries_between_them() {
        let dir = scratch("listed");
        for n in 0..8 {
            std::fs::write(dir.join("share").join(n.to_string()), "").unwrap();
        }
        let mut s = Server::new(&dir.join("share"), false).unwrap();
        // Ten entries a listing, with `.` and `..`.
        s.max_listed = 25;
        let open = |s: &mut Server| ask(s, 27, ROOT, &[0; 8]);
        let first = le64(&open(&mut s).1, 0);
        assert_eq!(open(&mut s).0, 0);
        assert_eq!(open(&mut s).0, -libc::ENFILE);
        // Reading one again takes no more room than it had.
        let read = Bytes::default().u64(first).u64(0).u32(4096).u32(0).0;
        assert_eq!(ask(&mut s, 28, ROOT, &read).0, 0);
        assert_eq!(ask(&mut s, 29, ROOT, &Bytes::default().u64(first).0).0, 0);
        assert_eq!(open(&mut s).0, 0);
        // A directory larger than all of it can still be listed, alone.
        let mut s = Server::new(&dir.join("share"), false).unwrap();
        s.max_listed = 5;
        assert_eq!(open(&mut s).0, 0);
        assert_eq!(open(&mut s).0, -libc::ENFILE);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_read_only_folder_stays_as_it_is() {
        let dir = scratch("ro");
        std::fs::write(dir.join("share/kept"), "as it was").unwrap();
        let mut s = Server::new(&dir.join("share"), true).unwrap();
        let kept = le64(&ask(&mut s, 1, ROOT, &named(Bytes::default(), "kept")).1, 0);
        assert_eq!(ask(&mut s, 14, kept, &Bytes::default().u32(0).u32(0).0).0, 0);
        assert_eq!(ask(&mut s, 14, kept, &Bytes::default().u32(1).u32(0).0).0, -libc::EROFS);
        assert_eq!(ask(&mut s, 10, ROOT, &named(Bytes::default(), "kept")).0, -libc::EROFS);
        assert!(dir.join("share/kept").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// CREATE a file for reading and writing in the root: its node and handle.
    pub fn create(s: &mut Server, name: &str) -> (u64, u64) {
        let (error, made) = ask(s, 35, ROOT, &named(Bytes::default().u32(2).u32(0o644).u64(0), name));
        assert_eq!(error, 0, "{name}");
        (le64(&made, 0), le64(&made, 128))
    }

    pub fn write(s: &mut Server, file: (u64, u64), offset: u64, data: &[u8]) -> i32 {
        let mut body = Bytes::default().u64(file.1).u64(offset).u32(data.len() as u32).u32(0).u64(0).u64(0).0;
        body.extend_from_slice(data);
        ask(s, 16, file.0, &body).0
    }

    pub fn truncate(s: &mut Server, file: (u64, u64), length: u64) -> i32 {
        // FATTR_SIZE | FATTR_FH
        let body = Bytes::default().u32(8 | 64).u32(0).u64(file.1).u64(length).0;
        ask(s, 4, file.0, &body).0
    }

    pub fn allocate(s: &mut Server, file: (u64, u64), offset: u64, length: u64) -> i32 {
        ask(s, 43, file.0, &Bytes::default().u64(file.1).u64(offset).u64(length).u32(0).u32(0).0).0
    }

    pub fn limited(dir: &std::path::Path, quota: Option<u64>, file_max: u64) -> Server {
        Server::with_limits(&dir.join("share"), false, Limits { quota, file_max }).unwrap()
    }

    #[test]
    fn a_guest_makes_only_so_many_new_files_and_folders() {
        let dir = scratch("entries");
        std::fs::write(dir.join("share/before"), "there").unwrap();
        let mut s = limited(&dir, None, FILE_MAX);
        s.max_new = 3;
        let mkdir = |s: &mut Server, name: &str| ask(s, 9, ROOT, &named(Bytes::default().u32(0o755).u32(0), name)).0;
        create(&mut s, "one");
        assert_eq!(mkdir(&mut s, "two"), 0);
        assert_eq!(symlink(&mut s, ROOT, "three", "one"), 0);
        // Each way of making one is refused, and nothing is made.
        let refused = -LINUX_EDQUOT;
        assert_eq!(mkdir(&mut s, "d"), refused);
        assert_eq!(symlink(&mut s, ROOT, "l", "one"), refused);
        let mknod = named(Bytes::default().u32(libc::S_IFREG as u32 | 0o644).u32(0).u32(0).u32(0), "n");
        assert_eq!(ask(&mut s, 8, ROOT, &mknod).0, refused);
        let new = named(Bytes::default().u32(2).u32(0o644).u64(0), "f");
        assert_eq!(ask(&mut s, 35, ROOT, &new).0, refused);
        let (error, before) = ask(&mut s, 1, ROOT, b"before\0");
        assert_eq!(error, 0);
        let link = named(Bytes::default().u64(le64(&before, 0)), "h");
        assert_eq!(ask(&mut s, 13, ROOT, &link).0, -libc::EPERM);
        assert_eq!(std::fs::read_dir(dir.join("share")).unwrap().count(), 4);
        // What is there is opened all the same, also by a CREATE.
        create(&mut s, "before");
        // A rename makes nothing; one that replaces a file, and a delete, give room back.
        let rename = |s: &mut Server, names: &[u8]| {
            let mut body = Bytes::default().u64(ROOT).0;
            body.extend_from_slice(names);
            ask(s, 12, ROOT, &body).0
        };
        assert_eq!(rename(&mut s, b"one\0before\0"), 0);
        assert_eq!(mkdir(&mut s, "d"), 0);
        assert_eq!(mkdir(&mut s, "e"), refused);
        assert_eq!(ask(&mut s, 11, ROOT, b"d\0").0, 0);
        assert_eq!(mkdir(&mut s, "e"), 0);
        // Mounting again does not start the count over.
        s.reset();
        assert_eq!(mkdir(&mut s, "g"), refused);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn with_no_quota_given_a_share_is_as_it_was_but_one_file_is_capped() {
        let dir = scratch("nocap");
        let mut s = Server::new(&dir.join("share"), false).unwrap();
        assert_eq!(s.limits, Limits { quota: None, file_max: 1 << 40 });
        let file = create(&mut s, "a");
        // Plenty of room, as before: a gigabyte sparse, and bytes written deep in it.
        assert_eq!(truncate(&mut s, file, 1 << 30), 0);
        assert_eq!(write(&mut s, file, 1 << 30, b"x"), 0);
        // But not a file of an exabyte, which would have been made sparse on the Mac.
        assert_eq!(truncate(&mut s, file, 1 << 60), -libc::EFBIG);
        assert_eq!(truncate(&mut s, file, (1 << 40) + 1), -libc::EFBIG);
        assert_eq!(write(&mut s, file, 1 << 50, b"x"), -libc::EFBIG);
        assert_eq!(write(&mut s, file, u64::MAX - 1, b"abc"), -libc::EFBIG, "the end does not wrap");
        assert_eq!(allocate(&mut s, file, 0, 1 << 41), -libc::EFBIG);
        assert_eq!(allocate(&mut s, file, u64::MAX, 2), -libc::EFBIG);
        assert_eq!(std::fs::metadata(dir.join("share/a")).unwrap().len(), (1 << 30) + 1);
        // At the cap itself is allowed.
        assert_eq!(truncate(&mut s, file, 1 << 40), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_write_far_past_the_end_of_a_file_does_not_fill_the_gap() {
        use crate::image::{fills_no_gap, TRUNCATED};
        let dir = scratch("gap");
        let mut s = Server::new(&dir.join("share"), false).unwrap();
        let file = create(&mut s, "a");
        assert_eq!(truncate(&mut s, file, TRUNCATED), 0);
        fills_no_gap(&dir.join("share/a"), |off| {
            assert_eq!(write(&mut s, file, TRUNCATED + off, &[3; 64 << 10]), 0);
        });
        let bytes = std::fs::read(dir.join("share/a")).unwrap();
        assert_eq!(bytes.len(), (56 << 20) + (64 << 10));
        assert!(bytes[56 << 20..].iter().all(|&b| b == 3));
        assert!(bytes[9 << 20..56 << 20].iter().all(|&b| b == 0));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_quota_refuses_the_write_the_truncate_and_the_allocation_that_pass_it() {
        let dir = scratch("quota");
        let mut s = limited(&dir, Some(100), FILE_MAX);
        let a = create(&mut s, "a");
        assert_eq!(write(&mut s, a, 0, &[1; 60]), 0);
        // 60 of 100 are used: 40 more fit in this file or another, and not 41.
        assert_eq!(write(&mut s, a, 60, &[1; 41]), -libc::ENOSPC);
        assert_eq!(std::fs::metadata(dir.join("share/a")).unwrap().len(), 60, "nothing of it was written");
        assert_eq!(write(&mut s, a, 60, &[1; 40]), 0);
        assert_eq!(write(&mut s, a, 0, &[2; 100]), 0, "overwriting what is there takes no room");
        assert_eq!(write(&mut s, a, 100, b"x"), -libc::ENOSPC);
        let b = create(&mut s, "b");
        assert_eq!(write(&mut s, b, 0, b"x"), -libc::ENOSPC);
        // A sparse file counts in full: a huge truncate or a write far out is refused at once.
        assert_eq!(truncate(&mut s, b, 1 << 30), -libc::ENOSPC);
        assert_eq!(write(&mut s, b, 1 << 30, b"x"), -libc::ENOSPC);
        assert_eq!(allocate(&mut s, b, 0, 101), -libc::ENOSPC);
        assert_eq!(std::fs::metadata(dir.join("share/b")).unwrap().len(), 0);
        // Making one shorter gives the room back, to this file or another.
        assert_eq!(truncate(&mut s, a, 10), 0);
        assert_eq!(write(&mut s, b, 0, &[3; 90]), 0);
        assert_eq!(allocate(&mut s, b, 0, 91), -libc::ENOSPC);
        assert_eq!(truncate(&mut s, b, 90), 0, "the length it has is no growth");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn deleting_replacing_and_truncating_give_room_back_and_a_quota_is_not_got_round() {
        let dir = scratch("room");
        std::fs::write(dir.join("share/old"), [9u8; 70]).unwrap();
        // What was in the folder before counts.
        let mut s = limited(&dir, Some(100), FILE_MAX);
        assert_eq!(s.used, 70);
        let a = create(&mut s, "a");
        assert_eq!(write(&mut s, a, 0, &[1; 31]), -libc::ENOSPC);
        assert_eq!(write(&mut s, a, 0, &[1; 30]), 0);
        // Deleting a file gives its length back, once.
        assert_eq!(ask(&mut s, 10, ROOT, &named(Bytes::default(), "old")).0, 0);
        assert_eq!(s.used, 30);
        let b = create(&mut s, "b");
        assert_eq!(write(&mut s, b, 0, &[2; 70]), 0);
        assert_eq!(write(&mut s, b, 70, b"x"), -libc::ENOSPC);
        // Replacing a file by renaming over it gives its length back.
        let mut rename = Bytes::default().u64(ROOT).0;
        rename.extend_from_slice(b"a\0b\0");
        assert_eq!(ask(&mut s, 12, ROOT, &rename).0, 0);
        assert_eq!(s.used, 30, "b's 70 went, a's 30 stayed");
        // Opening a file to truncate it, and creating over one, do too.
        let c = create(&mut s, "c");
        assert_eq!(write(&mut s, c, 0, &[3; 70]), 0);
        assert_eq!(s.used, 100);
        let c_node = c.0;
        assert_eq!(ask(&mut s, 14, c_node, &Bytes::default().u32(2 | L_TRUNC).u32(0).0).0, 0);
        assert_eq!(s.used, 30);
        let made = ask(&mut s, 35, ROOT, &named(Bytes::default().u32(2 | L_TRUNC).u32(0o644).u64(0), "b"));
        assert_eq!(made.0, 0);
        assert_eq!(s.used, 0);
        // The count is the folder's, as the Mac sees it, when the guest mounts again.
        std::fs::write(dir.join("share/from-the-mac"), [0u8; 40]).unwrap();
        s.reset();
        assert_eq!(s.used, 40);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_guest_is_told_the_room_the_quota_leaves() {
        let dir = scratch("statfs");
        let mut s = limited(&dir, Some(1 << 20), FILE_MAX);
        let a = create(&mut s, "a");
        assert_eq!(write(&mut s, a, 0, &vec![0; 4096]), 0);
        let (error, out) = ask(&mut s, 17, ROOT, &[]);
        assert_eq!(error, 0);
        let (blocks, free, available, size) = (le64(&out, 0), le64(&out, 8), le64(&out, 16), le32(&out, 40) as u64);
        assert!(size > 0);
        assert_eq!(blocks, (1 << 20) / size);
        assert_eq!((free, available), (((1 << 20) - 4096) / size, ((1 << 20) - 4096) / size));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_read_only_share_has_nothing_to_grow() {
        let dir = scratch("rolimit");
        std::fs::write(dir.join("share/kept"), "x").unwrap();
        let mut s =
            Server::with_limits(&dir.join("share"), true, Limits { quota: Some(10), file_max: FILE_MAX }).unwrap();
        let kept = le64(&ask(&mut s, 1, ROOT, &named(Bytes::default(), "kept")).1, 0);
        let handle = le64(&ask(&mut s, 14, kept, &Bytes::default().u32(0).u32(0).0).1, 0);
        assert_eq!(write(&mut s, (kept, handle), 0, b"y"), -libc::EROFS);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn survives_anything_the_guest_asks_under_a_quota() {
        use crate::fuzz::Rng;
        let dir = scratch("fuzzquota");
        let mut s = limited(&dir, Some(1 << 20), 1 << 16);
        let mut rng = Rng::new(5);
        let names: [&str; 3] = ["a", "b", "c"];
        for _ in 0..5000 {
            let name = names[rng.below(3) as usize];
            let (error, made) = ask(&mut s, 35, ROOT, &named(Bytes::default().u32(2).u32(0o644).u64(0), name));
            if error != 0 {
                continue;
            }
            let file = (le64(&made, 0), le64(&made, 128));
            let amount = [0, 1, 100, 70_000, 1 << 20, u64::MAX][rng.below(6) as usize];
            match rng.below(4) {
                0 => {
                    write(&mut s, file, amount, b"zz");
                }
                1 => {
                    truncate(&mut s, file, amount);
                }
                2 => {
                    allocate(&mut s, file, 0, amount);
                }
                _ => {
                    ask(&mut s, 10, ROOT, &named(Bytes::default(), name));
                }
            }
            // The count never runs past what is allowed, and is what the folder holds.
            assert!(s.used <= 3 * (1 << 16), "{}", s.used);
        }
        let held: u64 =
            std::fs::read_dir(dir.join("share")).unwrap().flatten().map(|e| e.metadata().unwrap().len()).sum();
        assert!(held <= 3 * (1 << 16), "{held}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn survives_anything_the_guest_asks() {
        use crate::fuzz::Rng;
        let dir = scratch("fuzz");
        let mut s = Server::new(&dir.join("share"), false).unwrap();
        let names: [&[u8]; 8] = [b"a", b"b", b"c", b"..", b".", b"a/b", b"", b"up"];
        for seed in 0..20_000 {
            let mut rng = Rng::new(seed);
            let opcode = rng.below(48) as u32;
            let node = if rng.below(8) == 0 { rng.value() } else { 1 + rng.below(8) };
            let mut body = Vec::new();
            // The fixed part of a request, then names.
            let fixed = [0, 8, 16, 24, 40, 88][rng.below(6) as usize];
            for _ in 0..fixed / 8 {
                let word = if rng.below(2) == 0 { rng.below(8) } else { rng.value() };
                body.extend_from_slice(&word.to_le_bytes());
            }
            for _ in 0..rng.below(3) {
                body.extend_from_slice(names[rng.below(8) as usize]);
                body.push(0);
            }
            let mut request = Bytes::default().u32(40 + body.len() as u32).u32(opcode).u64(seed).u64(node).0;
            request.resize(40, 0);
            request.extend(body);
            if rng.below(64) == 0 {
                request.truncate(rng.below(60) as usize);
            }
            let room = rng.below(1 << 21) as usize;
            s.handle(&request, room);
        }
        // Whatever happened, what lies beside the folder is untouched.
        assert_eq!(std::fs::read(dir.join("secret")).unwrap(), b"not yours");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
