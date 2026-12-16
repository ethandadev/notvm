//! The FUSE side of a shared folder: the requests of the guest's virtiofs driver, carried out on one directory.
//!
//! The guest is not trusted with anything outside that directory. Every path is walked from it one name at a time
//! without following symbolic links (the guest resolves those itself, inside its own view), and a name is never
//! `..` or holds a `/`.
use std::collections::HashMap;
use std::ffi::CString;
use std::fs::File;
use std::io::{Error, Result};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::Path;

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

// Linux error numbers, where macOS's differ.
const LINUX_EAGAIN: i32 = 11;
const LINUX_ENAMETOOLONG: i32 = 36;
const LINUX_ENOSYS: i32 = 38;
const LINUX_ENOTEMPTY: i32 = 39;
const LINUX_ELOOP: i32 = 40;
const LINUX_EOVERFLOW: i32 = 75;
const LINUX_EOPNOTSUPP: i32 = 95;
const LINUX_EDQUOT: i32 = 122;

// Linux open flags.
const L_ACCESS: u32 = 3;
const L_EXCL: u32 = 0o200;
pub(super) const L_TRUNC: u32 = 0o1000;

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
            libc::EDQUOT => LINUX_EDQUOT,
            // The rest of the common ones are numbered alike.
            n @ 1..=34 => n,
            _ => libc::EIO,
        })
    }
}

const ENOENT: Errno = Errno(libc::ENOENT);
const EBADF: Errno = Errno(libc::EBADF);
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

fn le32(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4).map_or(0, |s| u32::from_le_bytes(s.try_into().unwrap()))
}

fn le64(b: &[u8], at: usize) -> u64 {
    b.get(at..at + 8).map_or(0, |s| u64::from_le_bytes(s.try_into().unwrap()))
}

#[derive(Default)]
struct Bytes(Vec<u8>);

impl Bytes {
    fn u32(mut self, v: u32) -> Bytes {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }

    fn u64(mut self, v: u64) -> Bytes {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
}

/// The NUL-terminated name at the start of `b`, and what follows it. Only a single path component will do.
fn name(b: &[u8]) -> std::result::Result<(&[u8], &[u8]), Errno> {
    let end = b.iter().position(|&c| c == 0).ok_or(EINVAL)?;
    let name = &b[..end];
    if name.is_empty() || name == b"." || name == b".." || name.contains(&b'/') {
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

fn stat_at(dir: RawFd, name: &CString) -> std::result::Result<libc::stat, Errno> {
    // SAFETY: a zeroed `stat` is a valid one for the call to fill.
    let mut s: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: as in `open_at`, and `s` is writable.
    check(unsafe { libc::fstatat(dir, name.as_ptr(), &mut s, libc::AT_SYMLINK_NOFOLLOW) })?;
    Ok(s)
}

fn stat_file(file: &File) -> std::result::Result<libc::stat, Errno> {
    // SAFETY: as in `stat_at`.
    let mut s: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: the descriptor is open and `s` writable.
    check(unsafe { libc::fstat(file.as_raw_fd(), &mut s) })?;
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

pub struct Server {
    root: OwnedFd,
    read_only: bool,
    pub(super) nodes: HashMap<u64, Node>,
    /// (parent, name) to node.
    pub(super) names: HashMap<(u64, Vec<u8>), u64>,
    pub(super) handles: HashMap<u64, Handle>,
    pub(super) next_node: u64,
    pub(super) next_handle: u64,
    max_nodes: usize,
    max_kept: usize,
    max_listed: usize,
}

impl Server {
    pub fn new(root: &Path, read_only: bool) -> Result<Server> {
        let dir = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY).open(root)?;
        raise_file_limit();
        Ok(Server {
            root: dir.into(),
            read_only,
            nodes: HashMap::new(),
            names: HashMap::new(),
            handles: HashMap::new(),
            next_node: ROOT + 1,
            next_handle: 1,
            max_nodes: MAX_NODES,
            max_kept: MAX_KEPT,
            max_listed: MAX_LISTED,
        })
    }

    /// The guest has unmounted, or started again.
    pub fn reset(&mut self) {
        self.nodes.clear();
        self.names.clear();
        self.handles.clear();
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
        if matches!(opcode, 6 | 8 | 9 | 13 | 35) {
            self.room_for_node()?;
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
                let (dir, target) = (self.directory(node)?, c_string(&rest[..end])?);
                // SAFETY: both are C strings, and `dir` is open.
                check(unsafe { libc::symlinkat(target.as_ptr(), dir.as_raw_fd(), c_string(new)?.as_ptr()) })?;
                self.lookup(node, new)
            }
            8 => {
                // Only ordinary files: the others mean nothing to the Mac.
                let mode = le32(body, 0);
                if mode & libc::S_IFMT as u32 != libc::S_IFREG as u32 {
                    return Err(Errno(libc::EPERM));
                }
                let new = name(body.get(16..).ok_or(EINVAL)?)?.0;
                let dir = self.directory(node)?;
                open_at(dir.as_raw_fd(), &c_string(new)?, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL, owner(mode))?;
                self.lookup(node, new)
            }
            9 => {
                let new = name(body.get(8..).ok_or(EINVAL)?)?.0;
                let dir = self.directory(node)?;
                let mode = (le32(body, 0) & 0o777 | 0o700) as libc::mode_t;
                // SAFETY: as above.
                check(unsafe { libc::mkdirat(dir.as_raw_fd(), c_string(new)?.as_ptr(), mode) })?;
                self.lookup(node, new)
            }
            10 | 11 => {
                let old = name(body)?.0;
                let dir = self.directory(node)?;
                let flags = if opcode == 11 { libc::AT_REMOVEDIR } else { 0 };
                // SAFETY: as above.
                check(unsafe { libc::unlinkat(dir.as_raw_fd(), c_string(old)?.as_ptr(), flags) })?;
                self.unname(node, old);
                Ok(Vec::new())
            }
            12 => self.rename(node, le64(body, 0), 0, body.get(8..).ok_or(EINVAL)?),
            45 => self.rename(node, le64(body, 0), le32(body, 8), body.get(16..).ok_or(EINVAL)?),
            13 => {
                let new = name(body.get(8..).ok_or(EINVAL)?)?.0;
                let (from, old) = self.locate(le64(body, 0))?;
                let to = self.directory(node)?;
                // SAFETY: as above.
                check(unsafe {
                    libc::linkat(from.as_raw_fd(), old.as_ptr(), to.as_raw_fd(), c_string(new)?.as_ptr(), 0)
                })?;
                self.lookup(node, new)
            }
            14 => {
                self.room_for_handle()?;
                let file = self.open(node, le32(body, 0))?;
                Ok(self.opened(Handle::File(file, node, le32(body, 0))))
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
                Ok(data)
            }
            16 => {
                let (offset, size) = (le64(body, 8), le32(body, 16) as usize);
                let data = body.get(40..).and_then(|d| d.get(..size)).ok_or(EINVAL)?;
                self.file(le64(body, 0))?.write_all_at(data, offset)?;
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
                // INIT: version 7.31, reads in the background, writes of up to a mebibyte.
                let flags: u32 = 1 << 0 | 1 << 3 | 1 << 5 | 1 << 22;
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
                let dir = self.directory(node)?;
                let mut host = host_flags(flags) | libc::O_CREAT;
                if flags & L_EXCL != 0 {
                    host |= libc::O_EXCL;
                }
                let file = File::from(open_at(dir.as_raw_fd(), &c_string(new)?, host, owner(mode))?);
                let mut out = self.lookup(node, new)?;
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
                let file = self.file(le64(body, 0))?;
                let end = offset.checked_add(length).ok_or(EINVAL)?;
                if file.metadata()?.len() < end {
                    file.set_len(end)?;
                }
                Ok(Vec::new())
            }
            // Extended attributes, locks and the rest: the guest does without.
            _ => Err(Errno(LINUX_ENOSYS)),
        }
    }

    /// The directory node `id` names, opened.
    fn directory(&self, id: u64) -> std::result::Result<OwnedFd, Errno> {
        let mut names = Vec::new();
        let mut at = id;
        while at != ROOT {
            let node = self.nodes.get(&at).filter(|n| !n.deleted).ok_or(ENOENT)?;
            names.push(&node.name);
            at = node.parent;
            // A directory moved into itself would loop.
            if names.len() > 1024 {
                return Err(Errno(LINUX_ELOOP));
            }
        }
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW;
        let mut dir = open_at(self.root.as_raw_fd(), &c_string(b".")?, flags, 0)?;
        for name in names.into_iter().rev() {
            dir = open_at(dir.as_raw_fd(), &c_string(name)?, flags, 0)?;
        }
        Ok(dir)
    }

    /// The directory node `id` is in, opened, and its name there.
    fn locate(&self, id: u64) -> std::result::Result<(OwnedFd, CString), Errno> {
        if id == ROOT {
            return Ok((self.directory(ROOT)?, c_string(b".")?));
        }
        let node = self.nodes.get(&id).filter(|n| !n.deleted).ok_or(ENOENT)?;
        Ok((self.directory(node.parent)?, c_string(&node.name)?))
    }

    /// `struct fuse_entry_out` for `child` of `parent`, which the guest now knows.
    fn lookup(&mut self, parent: u64, child: &[u8]) -> Reply {
        let dir = self.directory(parent)?;
        let s = stat_at(dir.as_raw_fd(), &c_string(child)?)?;
        let key = (parent, child.to_vec());
        let id = match self.names.get(&key) {
            Some(&id) => id,
            None => {
                self.room_for_node()?;
                let id = self.next_node;
                self.next_node += 1;
                let node = Node { parent, name: child.to_vec(), lookups: 0, children: 0, deleted: false, kept: None };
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
        let open = self.handles.values().find_map(|h| match h {
            Handle::File(file, node, _) if *node == id => Some(file),
            _ => None,
        });
        // Past the most, the handle still works; only the file cannot be opened anew.
        let kept = open
            .filter(|_| self.nodes.values().filter(|n| n.kept.is_some()).count() < self.max_kept)
            .and_then(|file| file.try_clone().ok());
        if let Some(node) = self.nodes.get_mut(&id) {
            node.deleted = true;
            node.kept = kept;
        }
    }

    /// The file kept for a node whose name is gone.
    fn kept(&self, id: u64) -> Option<&File> {
        self.nodes.get(&id)?.kept.as_ref()
    }

    fn rename(&mut self, from: u64, to: u64, flags: u32, names: &[u8]) -> Reply {
        let (old, rest) = name(names)?;
        let new = name(rest)?.0;
        let (from_dir, to_dir) = (self.directory(from)?, self.directory(to)?);
        let (old_c, new_c) = (c_string(old)?, c_string(new)?);
        // Linux's RENAME_NOREPLACE and RENAME_EXCHANGE.
        let host = match flags {
            0 => 0,
            1 => libc::RENAME_EXCL,
            2 => libc::RENAME_SWAP,
            _ => return Err(EINVAL),
        };
        // SAFETY: as above.
        check(unsafe {
            libc::renameatx_np(from_dir.as_raw_fd(), old_c.as_ptr(), to_dir.as_raw_fd(), new_c.as_ptr(), host)
        })?;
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

    /// Open the ordinary file at node `id` with Linux `flags`.
    pub(super) fn open(&self, id: u64, flags: u32) -> std::result::Result<File, Errno> {
        if self.read_only && (flags & L_ACCESS != 0 || flags & L_TRUNC != 0) {
            return Err(Errno(libc::EROFS));
        }
        if let Some(file) = self.kept(id) {
            return Ok(file.try_clone()?);
        }
        let (dir, name) = self.locate(id)?;
        // Non-blocking, so that a pipe put there on the Mac cannot stall us.
        let file = File::from(open_at(dir.as_raw_fd(), &name, host_flags(flags), 0)?);
        if stat_file(&file)?.st_mode & libc::S_IFMT != libc::S_IFREG {
            return Err(EINVAL);
        }
        Ok(file)
    }

    fn getattr(&mut self, node: u64, body: &[u8]) -> Reply {
        // With a handle, which works for files that have since been deleted.
        if le32(body, 0) & 1 != 0 {
            if let Ok(file) = self.file(le64(body, 8)) {
                return Ok(attr_out(&stat_file(file)?));
            }
        }
        if let Some(file) = self.kept(node) {
            return Ok(attr_out(&stat_file(file)?));
        }
        let (dir, name) = self.locate(node)?;
        Ok(attr_out(&stat_at(dir.as_raw_fd(), &name)?))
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
        let located = self.locate(node);
        if valid & SIZE != 0 {
            match handle {
                Some(h) => self.file(h)?.set_len(le64(body, 16))?,
                None => self.open(node, 1)?.set_len(le64(body, 16))?,
            }
        }
        // Owners are not the guest's to change; saying yes keeps `cp -a` and its like quiet.
        if valid & MODE != 0 {
            let (dir, name) = located.as_ref().map_err(|&e| e)?;
            let s = stat_at(dir.as_raw_fd(), name)?;
            if s.st_mode & libc::S_IFMT != libc::S_IFLNK {
                let keep = if s.st_mode & libc::S_IFMT == libc::S_IFDIR { 0o700 } else { 0o600 };
                let mode = (le32(body, 68) & 0o1777 | keep) as libc::mode_t;
                // SAFETY: as above.
                check(unsafe { libc::fchmodat(dir.as_raw_fd(), name.as_ptr(), mode, libc::AT_SYMLINK_NOFOLLOW) })?;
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
            match handle {
                // SAFETY: the descriptor is open and `times` holds two entries.
                Some(h) => check(unsafe { libc::futimens(self.file(h)?.as_raw_fd(), times.as_ptr()) })?,
                None => {
                    let (dir, name) = located.as_ref().map_err(|&e| e)?;
                    // SAFETY: as above.
                    check(unsafe {
                        libc::utimensat(dir.as_raw_fd(), name.as_ptr(), times.as_ptr(), libc::AT_SYMLINK_NOFOLLOW)
                    })?
                }
            };
        }
        let open = match handle {
            Some(h) => Some(self.file(h)?),
            None => self.kept(node),
        };
        match open {
            Some(file) => Ok(attr_out(&stat_file(file)?)),
            None => {
                let (dir, name) = located?;
                Ok(attr_out(&stat_at(dir.as_raw_fd(), &name)?))
            }
        }
    }

    fn readlink(&self, node: u64) -> Reply {
        let (dir, name) = self.locate(node)?;
        let mut target = vec![0u8; libc::PATH_MAX as usize];
        // SAFETY: the buffer is writable for the length given.
        let n = unsafe { libc::readlinkat(dir.as_raw_fd(), name.as_ptr(), target.as_mut_ptr().cast(), target.len()) };
        if n < 0 {
            return Err(Error::last_os_error().into());
        }
        target.truncate(n as usize);
        Ok(target)
    }

    fn statfs(&self) -> Reply {
        // SAFETY: a zeroed `statfs` is a valid one for the call to fill.
        let mut s: libc::statfs = unsafe { std::mem::zeroed() };
        // SAFETY: the descriptor is open and `s` writable.
        check(unsafe { libc::fstatfs(self.root.as_raw_fd(), &mut s) })?;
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
        let own = stat_at(dir.as_raw_fd(), &c_string(b".")?)?.st_ino;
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
        // SAFETY: opened above, closed once.
        unsafe { libc::closedir(stream) };
        Ok(entries)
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
        0 => libc::O_RDONLY,
        1 => libc::O_WRONLY,
        _ => libc::O_RDWR,
    };
    let truncate = if linux & L_TRUNC != 0 { libc::O_TRUNC } else { 0 };
    access | truncate | libc::O_NOFOLLOW | libc::O_NONBLOCK
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A request, and the error and data of its answer.
    fn ask(server: &mut Server, opcode: u32, node: u64, body: &[u8]) -> (i32, Vec<u8>) {
        let mut request = Bytes::default().u32(40 + body.len() as u32).u32(opcode).u64(7).u64(node).0;
        request.resize(40, 0);
        request.extend_from_slice(body);
        let reply = server.handle(&request, 1 << 20);
        assert_eq!(le32(&reply, 0) as usize, reply.len());
        assert_eq!(le64(&reply, 8), 7);
        (le32(&reply, 4) as i32, reply[16..].to_vec())
    }

    fn named(prefix: Bytes, name: &str) -> Vec<u8> {
        let mut b = prefix.0;
        b.extend_from_slice(name.as_bytes());
        b.push(0);
        b
    }

    /// A scratch directory holding `share/` to be shared, and `secret` beside it.
    fn scratch(test: &str) -> std::path::PathBuf {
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
