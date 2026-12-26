//! A USB stick made of files from the Mac: the files and folders are gathered ([`gather`]), and a disk image holding
//! them is written ([`write`]) in FAT32, or in exFAT when a file is too big for FAT32. The image has no partition
//! table, as a floppy has not; Linux, Windows and macOS all read such a stick.
//!
//! Each file goes in one run of clusters, so the image is written in one pass, directories first, then the files'
//! contents, copied from the Mac's files. The image is sparse: the room left free in it takes no room on the Mac.

mod exfat;
mod fat32;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The biggest file FAT32 holds.
pub const FAT32_MOST_FILE: u64 = (4 << 30) - 1;

/// How much a stick may hold.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// The files' sizes, added up.
    pub bytes: u64,
    /// Files and folders, counted together.
    pub entries: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { bytes: 256 << 30, entries: 100_000 }
    }
}

/// The deepest folder looked into.
const DEEPEST: usize = 64;

/// A file or folder that goes on the stick.
#[derive(Debug)]
pub(crate) enum Node {
    File { name: String, source: PathBuf, size: u64, modified: SystemTime },
    Folder { name: String, modified: SystemTime, children: Vec<Node> },
}

impl Node {
    pub(crate) fn name(&self) -> &str {
        match self {
            Node::File { name, .. } | Node::Folder { name, .. } => name,
        }
    }

    pub(crate) fn modified(&self) -> SystemTime {
        match self {
            Node::File { modified, .. } | Node::Folder { modified, .. } => *modified,
        }
    }
}

/// What goes on a stick.
#[derive(Debug)]
pub struct Contents {
    pub(crate) top: Vec<Node>,
    /// The files' sizes, added up.
    pub bytes: u64,
    /// Files and folders.
    pub entries: usize,
    /// What was found but cannot go on a stick (a link to a folder, a link to nothing, a socket), and is left out.
    pub left_out: Vec<PathBuf>,
    largest: u64,
}

/// The file system of a stick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Fat32,
    ExFat,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::Fat32 => "FAT32",
            Format::ExFat => "exFAT",
        }
    }
}

impl Contents {
    /// FAT32, which every system reads, unless a file is too big for it, or a folder holds too many names.
    pub fn format(&self) -> Format {
        if self.largest > FAT32_MOST_FILE || !fat32::fits(&self.top) {
            Format::ExFat
        } else {
            Format::Fat32
        }
    }
}

/// Gather the files and folders at `paths`, and what is in the folders, as they are to go on a stick. A link in a
/// folder is followed to a file inside what was given; a link out of it is refused, as the user did not give what it
/// points to. The paths themselves may be links: they are what the user chose.
pub fn gather(paths: &[PathBuf], limits: Limits) -> Result<Contents, String> {
    let mut contents = Contents { top: Vec::new(), bytes: 0, entries: 0, left_out: Vec::new(), largest: 0 };
    if paths.is_empty() {
        return Err("there is nothing to put on the stick".into());
    }
    for path in paths {
        let name = path
            .file_name()
            .ok_or_else(|| format!("{} has no name to give it on the stick", path.display()))?
            .to_str()
            .ok_or_else(|| format!("{}: the name is not text", path.display()))?
            .to_string();
        let real = fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let meta = fs::metadata(&real).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut walk = Walk { root: &real, limits, contents: &mut contents };
        if let Some(node) = walk.node(name, &real, &meta, 0)? {
            contents.top.push(node);
        }
    }
    check_names(&contents.top, Path::new(""))?;
    if contents.top.is_empty() {
        return Err("none of that can go on a stick".into());
    }
    Ok(contents)
}

struct Walk<'a> {
    /// What was given, which links may not point out of.
    root: &'a Path,
    limits: Limits,
    contents: &'a mut Contents,
}

impl Walk<'_> {
    fn count(&mut self, size: u64) -> Result<(), String> {
        self.contents.entries += 1;
        self.contents.bytes = self.contents.bytes.saturating_add(size);
        self.contents.largest = self.contents.largest.max(size);
        if self.contents.entries > self.limits.entries {
            return Err(format!("that is more than {} files and folders", self.limits.entries));
        }
        if self.contents.bytes > self.limits.bytes {
            return Err(format!("that is more than {} GiB", self.limits.bytes >> 30));
        }
        Ok(())
    }

    /// What `path`, found as `meta`, becomes on the stick; None for what is left out.
    fn node(&mut self, name: String, path: &Path, meta: &fs::Metadata, depth: usize) -> Result<Option<Node>, String> {
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        if meta.is_file() {
            self.count(meta.len())?;
            return Ok(Some(Node::File { name, source: path.to_path_buf(), size: meta.len(), modified }));
        }
        if !meta.is_dir() {
            self.contents.left_out.push(path.to_path_buf());
            return Ok(None);
        }
        if depth >= DEEPEST {
            return Err(format!("{} is more than {DEEPEST} folders deep", path.display()));
        }
        self.count(0)?;
        let mut found = fs::read_dir(path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .map(|entry| entry.map(|e| e.path()))
            .collect::<io::Result<Vec<_>>>()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        // The same stick from the same files.
        found.sort();
        let mut children = Vec::new();
        for child in found {
            let Some(child_name) = child.file_name().and_then(|n| n.to_str()).map(str::to_string) else {
                return Err(format!("{}: the name is not text", child.display()));
            };
            // Finder's notes on how a folder is shown.
            if child_name == ".DS_Store" {
                continue;
            }
            let here = fs::symlink_metadata(&child).map_err(|e| format!("{}: {e}", child.display()))?;
            let node = if here.file_type().is_symlink() {
                let Ok(target) = fs::canonicalize(&child) else {
                    self.contents.left_out.push(child);
                    continue;
                };
                if !target.starts_with(self.root) {
                    return Err(format!(
                        "{} is a link to {}, outside what was given; give that as well, or take the link out",
                        child.display(),
                        target.display()
                    ));
                }
                let meta = fs::metadata(&target).map_err(|e| format!("{}: {e}", child.display()))?;
                // A folder through a link could hold itself.
                if !meta.is_file() {
                    self.contents.left_out.push(child);
                    continue;
                }
                self.node(child_name, &target, &meta, depth + 1)?
            } else {
                self.node(child_name, &child, &here, depth + 1)?
            };
            children.extend(node);
        }
        Ok(Some(Node::Folder { name, modified, children }))
    }
}

/// Refuse a name the stick cannot hold, and two in one folder that differ only in case, which on the stick are one.
fn check_names(nodes: &[Node], folder: &Path) -> Result<(), String> {
    let mut seen = HashSet::new();
    for node in nodes {
        let name = node.name();
        let place = folder.join(name);
        if let Some(c) = name.chars().find(|&c| c < ' ' || "\"*/:<>?\\|".contains(c)) {
            return Err(format!("{}: a USB stick's names cannot hold {c:?}", place.display()));
        }
        if name.ends_with(['.', ' ']) || name == "." || name == ".." {
            return Err(format!("{}: a USB stick's names cannot end in a dot or a space", place.display()));
        }
        if name.encode_utf16().count() > 255 {
            return Err(format!("{}: the name is longer than a USB stick's 255 characters", place.display()));
        }
        if !seen.insert(upcased(name)) {
            return Err(format!(
                "{} is there twice, in capitals and small letters, which a USB stick cannot tell apart",
                place.display()
            ));
        }
        if let Node::Folder { children, .. } = node {
            check_names(children, &place)?;
        }
    }
    Ok(())
}

/// The capital of one UTF-16 unit, as the stick's table of capitals has it: Unicode's, where it is one unit.
pub(crate) fn upcase_unit(unit: u16) -> u16 {
    let Some(c) = char::from_u32(unit.into()) else { return unit };
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(u), None) if (u as u32) <= 0xffff => u as u16,
        _ => unit,
    }
}

pub(crate) fn upcased(name: &str) -> Vec<u16> {
    name.encode_utf16().map(upcase_unit).collect()
}

/// The date and time as FAT keeps them, (date, time, hundredths over the two seconds), in the Mac's time zone for
/// FAT32, which has no zone, and in UTC for exFAT, which says so.
pub(crate) fn dos_time(at: SystemTime, utc: bool) -> (u16, u16, u8) {
    let since = at.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    let seconds = since.as_secs().min(i64::MAX as u64) as libc::time_t;
    // SAFETY: a zeroed `tm` is a valid one, and both calls only fill it in.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if utc {
            libc::gmtime_r(&seconds, &mut tm);
        } else {
            libc::localtime_r(&seconds, &mut tm);
        }
        tm
    };
    let year = tm.tm_year + 1900;
    if year < 1980 {
        return (1 << 5 | 1, 0, 0);
    }
    if year > 2107 {
        return (127 << 9 | 12 << 5 | 31, 23 << 11 | 59 << 5 | 29, 199);
    }
    let date = ((year - 1980) as u16) << 9 | ((tm.tm_mon + 1) as u16) << 5 | tm.tm_mday as u16;
    // A leap second is the one before it.
    let second = tm.tm_sec.min(59);
    let time = (tm.tm_hour as u16) << 11 | (tm.tm_min as u16) << 5 | (second as u16 / 2);
    let hundredths = (second % 2) as u8 * 100 + (since.subsec_millis() / 10) as u8;
    (date, time, hundredths)
}

/// A volume's serial number, from the time it is made.
pub(crate) fn serial_number() -> u32 {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    (now.as_secs() as u32).rotate_left(16) ^ now.subsec_nanos()
}

/// Write a stick holding `contents` to a new file at `image`, in `format`, with `spare` bytes free beside what it
/// holds. The file is made only readable by its owner, and taken away again if it cannot be finished.
pub fn write(contents: &Contents, image: &Path, format: Format, label: &str, spare: u64) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = File::options().read(true).write(true).create_new(true).mode(0o600).open(image)?;
    let written = match format {
        Format::Fat32 => fat32::write(&file, &contents.top, label, spare),
        Format::ExFat => exfat::write(&file, &contents.top, label, spare),
    }
    .and_then(|()| file.sync_all());
    if written.is_err() {
        let _ = fs::remove_file(image);
    }
    written
}

/// The files' sizes under `nodes`, added up.
pub(crate) fn total_size(nodes: &[Node]) -> u64 {
    nodes
        .iter()
        .map(|n| match n {
            Node::File { size, .. } => *size,
            Node::Folder { children, .. } => total_size(children),
        })
        .fold(0, u64::saturating_add)
}

/// The room a file of `size` bytes takes, in clusters of `cluster` bytes.
pub(crate) fn clusters_for(size: u64, cluster: u64) -> u64 {
    size.div_ceil(cluster)
}

/// Copy the Mac's file `source`, which was `size` bytes, into `image` at `at`. A file that has shrunk since it was
/// gathered is refused; one that has grown is cut to the size it had.
pub(crate) fn copy_in(image: &File, at: u64, source: &Path, size: u64) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    // A pipe that has taken the file's place is not waited for.
    // The error names the file: among many, "Permission denied" alone does not say which.
    let mut from = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(source)
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", source.display())))?;
    if !from.metadata()?.is_file() {
        return Err(io::Error::other(format!("{} is no longer a file", source.display())));
    }
    let mut buffer = vec![0u8; 1 << 20];
    let mut done = 0u64;
    while done < size {
        let want = (size - done).min(buffer.len() as u64) as usize;
        let got = from.read(&mut buffer[..want])?;
        if got == 0 {
            return Err(io::Error::other(format!("{} got shorter while it was copied", source.display())));
        }
        // The image is new and sparse: what is nothing but zeros is there already, and takes no room so.
        if buffer[..got].iter().any(|&b| b != 0) {
            image.write_all_at(&buffer[..got], at + done)?;
        }
        done += got as u64;
    }
    Ok(())
}
