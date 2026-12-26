//! Screenshots are asked for over and over, mostly of a screen on which nothing has changed, which is not written
//! again.

use notvm_core::fb::Picture;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

/// What tells the file we wrote from any other: where it is on disk, its length and its time.
type Stamp = (u64, u64, u64, i64, i64);

/// The most paths remembered. Some callers use a new name each time.
const MOST: usize = 32;

/// The hash of the picture last written to each path, and the file that made.
static WRITTEN: Mutex<Option<HashMap<PathBuf, (u64, Stamp)>>> = Mutex::new(None);

fn stamp(path: &Path) -> Option<Stamp> {
    let m = std::fs::symlink_metadata(path).ok().filter(|m| m.is_file())?;
    Some((m.dev(), m.ino(), m.len(), m.mtime(), m.mtime_nsec()))
}

/// Date the file now, as the date says when the screen was last seen.
fn touch(path: &Path) -> io::Result<()> {
    let file = std::fs::OpenOptions::new().write(true).custom_flags(libc::O_NOFOLLOW).open(path)?;
    file.set_modified(SystemTime::now())
}

/// Have `path` hold `picture`: by `write`, unless the file there is the one last written for the same picture, which
/// then only gets a new date.
pub fn keep(path: &Path, picture: &Picture, write: impl FnOnce(&[u8]) -> io::Result<()>) -> io::Result<()> {
    let mut hasher = DefaultHasher::new();
    picture.hash(&mut hasher);
    let hash = hasher.finish();
    let mut written = WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
    let written = written.get_or_insert_with(HashMap::new);
    let same = written.get(path).is_some_and(|&(last, file)| last == hash && stamp(path) == Some(file));
    if !(same && touch(path).is_ok()) {
        written.remove(path);
        write(&picture.png())?;
    }
    if written.len() >= MOST {
        written.clear();
    }
    if let Some(file) = stamp(path) {
        written.insert(path.to_owned(), (hash, file));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use notvm_core::fb::Framebuffer;
    use std::time::Duration;

    #[test]
    fn the_same_picture_is_not_written_again_and_a_missing_or_other_file_is() {
        let dir = std::env::temp_dir().join(format!("notvm-shot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("screen.png");
        let screen = Framebuffer::new(4, 4);
        let mut writes = 0;
        let mut take = || {
            let mut wrote = false;
            keep(&path, &screen.picture_within(u32::MAX), |png| {
                wrote = true;
                std::fs::write(&path, png)
            })
            .unwrap();
            writes += usize::from(wrote);
            wrote
        };
        let date = || std::fs::metadata(&path).unwrap().modified().unwrap();

        assert!(take());
        let first = std::fs::read(&path).unwrap();
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(SystemTime::UNIX_EPOCH).unwrap();
        // Another date than we left, so not known to be ours.
        assert!(take());
        std::thread::sleep(Duration::from_millis(5));
        let before = date();
        assert!(!take());
        assert!(date() > before, "the date says when it was last seen");
        assert!(!take());

        std::fs::remove_file(&path).unwrap();
        assert!(take());
        std::fs::write(&path, b"other").unwrap();
        assert!(take());
        assert_eq!(std::fs::read(&path).unwrap(), first);

        screen.blank_scanout();
        screen.write_scanout(0, 0, 1, &[0xff_0000]);
        assert!(take());
        assert_ne!(std::fs::read(&path).unwrap(), first);
        assert_eq!(writes, 5);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// However those who ask at once come out, the next to ask gets the picture there is.
    #[test]
    fn askers_at_once_leave_no_old_picture_behind() {
        let dir = std::env::temp_dir().join(format!("notvm-shot-many-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("screen.png");
        let screen = Framebuffer::new(16, 16);
        let take = || {
            let picture = screen.picture_within(u32::MAX);
            keep(&path, &picture, |png| std::fs::write(&path, png)).unwrap();
            picture.png()
        };
        for round in 0..100 {
            std::thread::scope(|s| {
                (0..3).for_each(|_| drop(s.spawn(take)));
                screen.write_scanout(round % 16, 0, 1, &[round % 3]);
            });
            let last = take();
            assert_eq!(std::fs::read(&path).unwrap(), last, "round {round}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_link_at_the_path_is_written_over_and_not_dated() {
        let dir = std::env::temp_dir().join(format!("notvm-shot-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (path, other) = (dir.join("screen.png"), dir.join("other"));
        std::fs::write(&other, b"kept").unwrap();
        std::os::unix::fs::symlink(&other, &path).unwrap();
        let picture = Framebuffer::new(2, 2).picture_within(u32::MAX);
        let mut writes = 0;
        for _ in 0..2 {
            keep(&path, &picture, |_| {
                writes += 1;
                Ok(())
            })
            .unwrap();
        }
        assert_eq!((writes, std::fs::read(&other).unwrap()), (2, b"kept".to_vec()));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
