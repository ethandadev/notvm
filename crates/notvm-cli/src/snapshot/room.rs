//! APFS shares a copy's room with what it was copied from. ExFAT, HFS+ and FAT32 write every copy out in full, so
//! there the room is asked about before anything is done, and a shortage is said in words.

use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Room beyond the files themselves, which these file systems round up and write names for.
const SPARE: u64 = 1 << 20;

/// What a copy of those `files` that exist takes.
pub fn of(files: impl IntoIterator<Item = PathBuf>) -> u64 {
    files.into_iter().filter_map(|file| std::fs::metadata(file).ok()).map(|m| m.len()).sum()
}

/// The name of a file system that writes copies out in full.
fn writes_out(kind: &str) -> Option<&'static str> {
    match kind {
        "exfat" => Some("ExFAT"),
        "hfs" => Some("HFS+"),
        "msdos" => Some("FAT32"),
        _ => None,
    }
}

/// The kind of file system `at` is on and the room left on it.
fn volume(at: &Path) -> Option<(String, u64)> {
    let path = std::ffi::CString::new(at.as_os_str().as_bytes()).ok()?;
    // SAFETY: a zeroed `statfs` is a valid one for the call to fill from a null-terminated path.
    let mut found: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: as above.
    if unsafe { libc::statfs(path.as_ptr(), &mut found) } != 0 {
        return None;
    }
    let kind: Vec<u8> = found.f_fstypename.iter().map(|&c| c as u8).take_while(|&c| c != 0).collect();
    Some((String::from_utf8_lossy(&kind).into_owned(), found.f_bavail.saturating_mul(u64::from(found.f_bsize))))
}

/// `bytes` in words, in megabytes below a gigabyte, rounded by `whole`.
fn size(bytes: u64, whole: fn(u64, u64) -> u64) -> String {
    if bytes < 1_000_000_000 {
        format!("{} MB", whole(bytes, 1_000_000))
    } else {
        format!("{:.1} GB", whole(bytes, 100_000_000) as f64 / 10.0)
    }
}

/// Why `what`, which needs `needs` bytes, cannot be done on a volume of this `kind` with `free` bytes left.
fn short(what: &str, needs: u64, kind: &str, free: u64) -> Option<String> {
    let name = writes_out(kind)?;
    if needs.saturating_add(SPARE) <= free {
        return None;
    }
    // Rounded so that making as much room as is said is enough, and there never seems to be more than there is.
    let needs = size(needs.saturating_add(SPARE), u64::div_ceil);
    let free = size(free, |bytes, unit| bytes / unit);
    Some(format!(
        "{what} needs {needs} free on this drive, which has {free}: {name} writes every copy of a disk \
         out in full. Free up room; nothing was changed"
    ))
}

/// Refuse `what` if the copies it makes, each of so many bytes beside `at`, would not all fit.
pub fn check(what: &str, copies: &[(&Path, u64)]) -> io::Result<()> {
    let device = |at: &Path| std::fs::metadata(at).map(|m| m.dev()).ok();
    for &(at, _) in copies {
        let needs = copies.iter().filter(|c| device(c.0) == device(at)).map(|c| c.1).sum();
        if let Some(why) = volume(at).and_then(|(kind, free)| short(what, needs, &kind, free)) {
            return Err(io::Error::new(io::ErrorKind::StorageFull, why));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn too_little_room_is_said_where_copies_take_room() {
        let said = short("taking a snapshot", 8_000_000_000, "exfat", 7_960_000_000).unwrap();
        assert!(
            said.starts_with("taking a snapshot needs 8.1 GB free on this drive, which has 7.9 GB: ExFAT"),
            "{said}"
        );
        let said = short("", 70_000_000, "exfat", 59_900_000).unwrap();
        assert!(said.contains("needs 72 MB free on this drive, which has 59 MB"), "{said}");
        assert!(short("", 8_000_000_000, "hfs", 7_000_000_000).unwrap().contains("HFS+"));
        assert!(short("", 8_000_000_000, "msdos", 0).unwrap().contains("FAT32"));
        assert_eq!(short("", 8_000_000_000, "exfat", 8_000_000_000 + SPARE), None);
        // A clone takes nothing, and of other kinds it is not known.
        assert_eq!(short("", 8_000_000_000, "apfs", 0), None);
        assert_eq!(short("", 8_000_000_000, "smbfs", 0), None);
    }

    #[test]
    fn the_volume_of_a_folder_is_known_and_a_file_that_is_not_there_takes_nothing() {
        let (kind, free) = volume(&std::env::temp_dir()).unwrap();
        assert!(!kind.is_empty() && free > 0);
        assert_eq!(of([std::env::temp_dir().join("notvm-no-such-file")]), 0);
    }
}
