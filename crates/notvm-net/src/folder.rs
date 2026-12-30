//! A folder of the host's that is reached only through its descriptor. A path is walked one name at a time with
//! `openat`, never following a link by itself: a link is read, and followed here only if it leads back inside. So a
//! name that is swapped for a link while a request is being served leads nowhere outside the folder.

use std::collections::VecDeque;
use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs::{self, File};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};

/// The most folders one below the other that are walked into: each holds a descriptor.
pub(crate) const DEPTH: usize = 128;
/// The most links followed for one path.
const LINKS: usize = 32;
/// The most entries [`size`] counts; few in the tests, so that they can pass it.
const ENTRIES: u64 = if cfg!(test) { 1_000 } else { 2_000_000 };

/// What a file is, as the system says it.
#[derive(Clone, Copy)]
pub(crate) struct Stat(libc::stat);

impl Stat {
    fn kind(&self) -> libc::mode_t {
        self.0.st_mode & libc::S_IFMT
    }
    pub(crate) fn is_dir(&self) -> bool {
        self.kind() == libc::S_IFDIR
    }
    pub(crate) fn is_file(&self) -> bool {
        self.kind() == libc::S_IFREG
    }
    pub(crate) fn is_link(&self) -> bool {
        self.kind() == libc::S_IFLNK
    }
    pub(crate) fn len(&self) -> u64 {
        u64::try_from(self.0.st_size).unwrap_or(0)
    }
    /// The seconds since 1970 at which it was last written.
    pub(crate) fn modified(&self) -> u64 {
        u64::try_from(self.0.st_mtime).unwrap_or(0)
    }
    /// Which file it is, whatever it is called.
    pub(crate) fn id(&self) -> (i32, u64) {
        (self.0.st_dev, self.0.st_ino)
    }
}

/// Why a path was not reached.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// It leads out of the folder, or round in circles.
    Outside,
    /// A folder on the way is not there.
    Missing,
}

/// Where a path leads: the folders down to it, each open, and its name in the last of them.
pub(crate) struct Place {
    dirs: Vec<OwnedFd>,
    /// `None` where the path leads to the last folder itself (the shared one, for an empty path).
    name: Option<CString>,
}

impl Place {
    /// The folder the name is in.
    pub(crate) fn dir(&self) -> RawFd {
        self.dirs.last().map_or(-1, AsRawFd::as_raw_fd)
    }

    /// The name, or `.` for a path that leads to the folder itself.
    pub(crate) fn name(&self) -> &CStr {
        self.name.as_deref().unwrap_or(c".")
    }

    pub(crate) fn is_folder_itself(&self) -> bool {
        self.name.is_none()
    }

    /// What is there now, a link as itself.
    pub(crate) fn stat(&self) -> io::Result<Stat> {
        stat_at(self.dir(), self.name())
    }

    /// Which folders lead to the name.
    pub(crate) fn above(&self) -> Vec<(i32, u64)> {
        self.dirs.iter().filter_map(|d| stat_at(d.as_raw_fd(), c".").ok().map(|s| s.id())).collect()
    }
}

fn check(result: libc::c_int) -> io::Result<libc::c_int> {
    if result < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(result)
}

pub(crate) fn stat_at(dir: RawFd, name: &CStr) -> io::Result<Stat> {
    // SAFETY: a `stat` of zeros is a value of the type, and the call fills it.
    let mut about: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: the name is terminated and `about` is a `stat` to fill.
    check(unsafe { libc::fstatat(dir, name.as_ptr(), &mut about, libc::AT_SYMLINK_NOFOLLOW) })?;
    Ok(Stat(about))
}

fn open_at(dir: RawFd, name: &CStr, flags: libc::c_int) -> io::Result<OwnedFd> {
    let flags = flags | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: the name is terminated; the mode is what a new file is made with, less the umask.
    let fd = check(unsafe { libc::openat(dir, name.as_ptr(), flags, 0o666 as libc::c_uint) })?;
    // SAFETY: a descriptor just opened, owned by nothing else.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn open_dir(dir: RawFd, name: &CStr) -> io::Result<OwnedFd> {
    open_at(dir, name, libc::O_RDONLY | libc::O_DIRECTORY)
}

fn read_link(dir: RawFd, name: &CStr) -> io::Result<PathBuf> {
    let mut to = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: the buffer is as long as is said.
    let n = unsafe { libc::readlinkat(dir, name.as_ptr(), to.as_mut_ptr().cast(), to.len()) };
    let n = usize::try_from(n).map_err(|_| io::Error::last_os_error())?;
    to.truncate(n);
    Ok(PathBuf::from(OsString::from_vec(to)))
}

/// The regular file `name` in `dir`, to read. Anything else is refused: a pipe would be waited on for ever.
pub(crate) fn open_file(dir: RawFd, name: &CStr) -> io::Result<File> {
    let file = File::from(open_at(dir, name, libc::O_RDONLY | libc::O_NONBLOCK)?);
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(file)
}

/// Make the file `name` in `dir`, which is not there: anything that is, a link too, makes this fail.
pub(crate) fn create_new(dir: RawFd, name: &CStr) -> io::Result<File> {
    open_at(dir, name, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL).map(File::from)
}

pub(crate) fn make_dir(dir: RawFd, name: &CStr) -> io::Result<()> {
    // SAFETY: the name is terminated.
    check(unsafe { libc::mkdirat(dir, name.as_ptr(), 0o777) }).map(drop)
}

pub(crate) fn rename(from: RawFd, name: &CStr, to: RawFd, new: &CStr) -> io::Result<()> {
    // SAFETY: both names are terminated.
    check(unsafe { libc::renameat(from, name.as_ptr(), to, new.as_ptr()) }).map(drop)
}

pub(crate) fn unlink(dir: RawFd, name: &CStr, folder: bool) -> io::Result<()> {
    let flags = if folder { libc::AT_REMOVEDIR } else { 0 };
    // SAFETY: the name is terminated.
    check(unsafe { libc::unlinkat(dir, name.as_ptr(), flags) }).map(drop)
}

/// The names in the folder `name` of `dir`.
pub(crate) fn names(dir: RawFd, name: &CStr) -> io::Result<Vec<CString>> {
    // A descriptor of its own, which `fdopendir` takes and reads from the start.
    let fd = open_dir(dir, name)?;
    // SAFETY: an open folder; on success the stream owns the descriptor.
    let stream = unsafe { libc::fdopendir(fd.as_raw_fd()) };
    if stream.is_null() {
        return Err(io::Error::last_os_error());
    }
    std::mem::forget(fd);
    let mut names = Vec::new();
    loop {
        // SAFETY: the stream is open until it is closed below.
        let entry = unsafe { libc::readdir(stream) };
        if entry.is_null() {
            break;
        }
        // SAFETY: the name in an entry is terminated, and lives until the next read.
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
        if name != c"." && name != c".." {
            names.push(name.to_owned());
        }
    }
    // SAFETY: the stream is not used again.
    unsafe { libc::closedir(stream) };
    Ok(names)
}

fn too_deep() -> io::Error {
    io::Error::other("folders too deep")
}

/// Remove `name` of `dir`, and all that is in it, and add to `removed` how many entries went. A link is removed, not
/// followed.
pub(crate) fn remove(dir: RawFd, name: &CStr, depth: usize, removed: &mut u64) -> io::Result<()> {
    if !stat_at(dir, name)?.is_dir() {
        unlink(dir, name, false)?;
        *removed += 1;
        return Ok(());
    }
    if depth >= DEPTH {
        return Err(too_deep());
    }
    let inside = open_dir(dir, name)?;
    for child in names(inside.as_raw_fd(), c".")? {
        remove(inside.as_raw_fd(), &child, depth + 1, removed)?;
    }
    unlink(dir, name, true)?;
    *removed += 1;
    Ok(())
}

/// Copy `name` of `dir` to `new` of `to`, which is not there. Links are not copied: what they lead to may be outside
/// the folder.
pub(crate) fn copy(dir: RawFd, name: &CStr, to: RawFd, new: &CStr, depth: usize) -> io::Result<()> {
    let about = stat_at(dir, name)?;
    if about.is_dir() {
        if depth >= DEPTH {
            return Err(too_deep());
        }
        let from = open_dir(dir, name)?;
        make_dir(to, new)?;
        let into = open_dir(to, new)?;
        for child in names(from.as_raw_fd(), c".")? {
            copy(from.as_raw_fd(), &child, into.as_raw_fd(), &child, depth + 1)?;
        }
    } else if about.is_file() {
        let mut from = open_file(dir, name)?;
        // A clone takes no room until one of the two changes; where the volume cannot, the bytes are copied.
        // SAFETY: an open file, an open folder and a terminated name.
        if unsafe { libc::fclonefileat(from.as_raw_fd(), to, new.as_ptr(), 0) } != 0 {
            io::copy(&mut from, &mut create_new(to, new)?)?;
        }
    }
    Ok(())
}

/// The lengths of the files of `name` in `dir`, added up, a link not followed. Where there is too much to count
/// (too deep, too many, no descriptors left) it is `u64::MAX`, so that a quota is not got round by hiding files from the count.
pub(crate) fn size(dir: RawFd, name: &CStr) -> u64 {
    look(dir, name).0
}

/// How many entries `name` of `dir` is: itself and all that is in it, or `u64::MAX` as for [`size`].
pub(crate) fn count(dir: RawFd, name: &CStr) -> u64 {
    look(dir, name).1
}

/// [`size`] and [`count`] of `name` in `dir`.
fn look(dir: RawFd, name: &CStr) -> (u64, u64) {
    fn add(dir: RawFd, name: &CStr, depth: usize, left: &mut u64) -> Option<u64> {
        *left = left.checked_sub(1)?;
        // What is not there, or cannot be looked at, counts for nothing.
        let Ok(about) = stat_at(dir, name) else { return Some(0) };
        if about.is_file() {
            return Some(about.len());
        }
        if !about.is_dir() {
            return Some(0);
        }
        if depth >= DEPTH {
            return None;
        }
        // A folder that could not be opened for want of descriptors is not an empty one.
        let none = |e: io::Error| (!matches!(e.raw_os_error(), Some(libc::EMFILE | libc::ENFILE))).then_some(0);
        let inside = match open_dir(dir, name) {
            Ok(inside) => inside,
            Err(e) => return none(e),
        };
        let children = match names(inside.as_raw_fd(), c".") {
            Ok(children) => children,
            Err(e) => return none(e),
        };
        children
            .iter()
            .try_fold(0u64, |sum, child| Some(sum.saturating_add(add(inside.as_raw_fd(), child, depth + 1, left)?)))
    }
    let mut left = ENTRIES;
    match add(dir, name, 0, &mut left) {
        Some(bytes) => (bytes, ENTRIES - left),
        None => (u64::MAX, u64::MAX),
    }
}

/// The shared folder, held open.
pub(crate) struct Folder {
    root: OwnedFd,
    /// Where it was when it was opened, for links that name it in full.
    path: PathBuf,
}

impl Folder {
    pub(crate) fn open(folder: &Path) -> io::Result<Folder> {
        let path = folder.canonicalize()?;
        let name =
            CString::new(path.as_os_str().as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        let root = open_dir(libc::AT_FDCWD, &name)?;
        Ok(Folder { root, path })
    }

    pub(crate) fn fd(&self) -> RawFd {
        self.root.as_raw_fd()
    }

    /// Walk to `path`, relative to the folder. Links on the way are followed as long as they stay inside; a link at
    /// the end is followed only if `follow`. The last name need not be there.
    pub(crate) fn walk(&self, path: &Path, follow: bool) -> Result<Place, Refused> {
        let mut left: VecDeque<OsString> = VecDeque::new();
        for part in path.components() {
            match part {
                Component::Normal(name) => left.push_back(name.to_os_string()),
                Component::CurDir => {}
                _ => return Err(Refused::Outside),
            }
        }
        let mut dirs = vec![self.root.try_clone().map_err(|_| Refused::Missing)?];
        let mut links = 0;
        while let Some(part) = left.pop_front() {
            if part == OsStr::new("..") {
                // Only a link brings these: up to the folder that was walked through, and never past the first.
                dirs.pop();
                if dirs.is_empty() {
                    return Err(Refused::Outside);
                }
                continue;
            }
            let name = CString::new(part.into_vec()).map_err(|_| Refused::Outside)?;
            let at = dirs.last().ok_or(Refused::Outside)?.as_raw_fd();
            let last = left.is_empty();
            let about = match stat_at(at, &name) {
                Ok(about) => about,
                Err(e) if last && e.kind() == io::ErrorKind::NotFound => return Ok(Place { dirs, name: Some(name) }),
                Err(_) => return Err(Refused::Missing),
            };
            if about.is_link() && (!last || follow) {
                links += 1;
                if links > LINKS {
                    return Err(Refused::Outside);
                }
                let to = read_link(at, &name).map_err(|_| Refused::Missing)?;
                let to = if to.is_absolute() {
                    dirs.truncate(1);
                    self.inside(&to).ok_or(Refused::Outside)?
                } else {
                    to
                };
                for part in to.components().rev() {
                    match part {
                        Component::Normal(name) => left.push_front(name.to_os_string()),
                        Component::ParentDir => left.push_front("..".into()),
                        _ => {}
                    }
                }
            } else if last {
                return Ok(Place { dirs, name: Some(name) });
            } else {
                if dirs.len() > DEPTH {
                    return Err(Refused::Outside);
                }
                let next = open_dir(at, &name).map_err(|_| Refused::Missing)?;
                dirs.push(next);
            }
        }
        Ok(Place { dirs, name: None })
    }

    /// What a link that names a place in full is, from the folder, if it is in it. It is only a way to a relative
    /// path, which is then walked like any other.
    fn inside(&self, to: &Path) -> Option<PathBuf> {
        if let Ok(rest) = to.strip_prefix(&self.path) {
            return Some(rest.to_path_buf());
        }
        // The folder may be named another way (`/tmp` for `/private/tmp`).
        fs::canonicalize(to).ok()?.strip_prefix(&self.path).ok().map(Path::to_path_buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("notvm-folder-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("share/sub")).unwrap();
        fs::write(dir.join("secret"), "outside").unwrap();
        fs::write(dir.join("share/sub/a"), "inside").unwrap();
        dir
    }

    #[test]
    fn links_are_followed_inside_and_nowhere_else() {
        let dir = folder("links");
        let share = dir.join("share");
        symlink("sub", share.join("near")).unwrap();
        symlink(share.join("sub"), share.join("full")).unwrap();
        symlink("../sub/a", share.join("sub/round")).unwrap();
        symlink("..", share.join("up")).unwrap();
        symlink(&dir, share.join("out")).unwrap();
        symlink("self", share.join("self")).unwrap();
        let folder = Folder::open(&share).unwrap();
        for path in ["near/a", "full/a", "sub/round", "near/round"] {
            let place = folder.walk(Path::new(path), true).unwrap();
            assert_eq!(place.stat().unwrap().len(), 6, "{path}");
        }
        for path in ["up/secret", "out/secret", "out", "up", "self"] {
            assert_eq!(folder.walk(Path::new(path), true).err(), Some(Refused::Outside), "{path}");
        }
        // As itself, a link at the end is only a name.
        assert!(folder.walk(Path::new("out"), false).unwrap().stat().unwrap().is_link());
        assert_eq!(folder.walk(Path::new("none/a"), false).err(), Some(Refused::Missing));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_folder_swapped_for_a_link_after_the_walk_leads_nowhere_else() {
        let dir = folder("swap");
        let share = dir.join("share");
        let folder = Folder::open(&share).unwrap();
        let place = folder.walk(Path::new("sub/secret"), false).unwrap();
        // Between the walk and the use, the folder becomes a link that leads out.
        fs::rename(share.join("sub"), share.join("was")).unwrap();
        symlink(&dir, share.join("sub")).unwrap();
        // What was opened is still what is used.
        create_new(place.dir(), place.name()).unwrap();
        assert!(share.join("was/secret").exists());
        assert_eq!(fs::read_to_string(dir.join("secret")).unwrap(), "outside");
        // And a file swapped for a link is not opened through it.
        symlink(dir.join("secret"), share.join("was/b")).unwrap();
        let place = folder.walk(Path::new("was/b"), false).unwrap();
        assert!(open_file(place.dir(), place.name()).is_err());
        assert!(create_new(place.dir(), place.name()).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sizes_count_files_and_not_what_links_lead_to() {
        let dir = folder("size");
        let share = dir.join("share");
        symlink(dir.join("secret"), share.join("out")).unwrap();
        let folder = Folder::open(&share).unwrap();
        assert_eq!(size(folder.fd(), c"."), 6);
        let deep = (0..=DEPTH).fold(share.clone(), |path, _| path.join("d"));
        fs::create_dir_all(deep).unwrap();
        assert_eq!(size(folder.fd(), c"."), u64::MAX);
        fs::remove_dir_all(dir).unwrap();
    }
}
