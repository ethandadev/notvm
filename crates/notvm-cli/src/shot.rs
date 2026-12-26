//! Screenshots are asked for over and over, mostly of a screen on which nothing has changed, which is not written
//! again.
//!
//! A file may be on a drive that has stopped answering, so writing one keeps nothing from the others: only those who
//! ask for the same path wait, and not for ever.

use notvm_core::fb::Picture;
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant, SystemTime};

/// What tells the file we wrote from any other: where it is on disk, its length and its time.
type Stamp = (u64, u64, u64, i64, i64);

/// The most paths remembered. Some callers use a new name each time.
const MOST: usize = 32;

/// How long to wait for a path that another is writing.
const PATIENCE: Duration = Duration::from_secs(5);

/// The hash of the picture last written to a path, and the file that made. Held while the path is written: two at
/// once would share the temporary file.
type Written = Arc<Mutex<Option<(u64, Stamp)>>>;

/// Each file's own. This one is held only to find them.
static PATHS: Mutex<BTreeMap<PathBuf, Written>> = Mutex::new(BTreeMap::new());

/// One name for the file at `path` however it is spelled: through a link to its folder, or in capitals, which the Mac's
/// drives mostly take for the same.
fn key(path: &Path) -> PathBuf {
    let folder = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    match (std::fs::canonicalize(folder), path.file_name()) {
        (Ok(folder), Some(name)) => folder.join(name.to_string_lossy().to_lowercase()),
        _ => path.to_owned(),
    }
}

fn of(path: &Path) -> Written {
    // Found out before the lock is taken: a drive that has stopped answering would keep it.
    let path = key(path);
    let mut paths = PATHS.lock().unwrap_or_else(|e| e.into_inner());
    if paths.len() >= MOST && !paths.contains_key(&path) {
        // All but those that someone is at.
        paths.retain(|_, written| Arc::strong_count(written) > 1);
    }
    paths.entry(path).or_default().clone()
}

fn wait_for(written: &Written, patience: Duration) -> io::Result<MutexGuard<'_, Option<(u64, Stamp)>>> {
    let began = Instant::now();
    loop {
        match written.try_lock() {
            Ok(held) => return Ok(held),
            Err(TryLockError::Poisoned(e)) => return Ok(e.into_inner()),
            Err(TryLockError::WouldBlock) if began.elapsed() < patience => std::thread::sleep(Duration::from_millis(5)),
            Err(TryLockError::WouldBlock) => {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "an earlier picture is still being written there"))
            }
        }
    }
}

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
    keep_within(PATIENCE, path, picture, write)
}

fn keep_within(
    patience: Duration,
    path: &Path,
    picture: &Picture,
    write: impl FnOnce(&[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let mut hasher = DefaultHasher::new();
    picture.hash(&mut hasher);
    let hash = hasher.finish();
    let written = of(path);
    let mut written = wait_for(&written, patience)?;
    let same = written.is_some_and(|(last, file)| last == hash && stamp(path) == Some(file));
    if !(same && touch(path).is_ok()) {
        *written = None;
        write(&picture.png())?;
    }
    *written = stamp(path).map(|file| (hash, file));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use notvm_core::fb::Framebuffer;
    use std::time::Duration;

    /// Held by the test that makes more paths than are remembered and by the one that needs its own remembered.
    static REMEMBERED: Mutex<()> = Mutex::new(());

    #[test]
    fn the_same_picture_is_not_written_again_and_a_missing_or_other_file_is() {
        let _alone = REMEMBERED.lock().unwrap_or_else(|e| e.into_inner());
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

    /// A drive that has stopped answering holds up whoever writes to it, and no one else.
    #[test]
    fn a_write_that_hangs_keeps_only_its_own_path() {
        let _alone = REMEMBERED.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("notvm-shot-hung-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (hung, other) = (dir.join("hung.png"), dir.join("other.png"));
        let picture = Framebuffer::new(2, 2).picture_within(u32::MAX);
        let ((began, begun), (end, ended)) = (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
        std::thread::scope(|s| {
            let (path, seen) = (&hung, &picture);
            s.spawn(move || {
                keep(path, seen, |png| {
                    began.send(()).unwrap();
                    ended.recv().unwrap();
                    std::fs::write(path, png)
                })
                .unwrap()
            });
            begun.recv().unwrap();
            // More paths than are remembered, none of which may push out the one being written.
            for n in 0..MOST + 1 {
                let path = dir.join(format!("{n}.png"));
                keep(&path, &picture, |png| std::fs::write(&path, png)).unwrap();
            }
            keep(&other, &picture, |png| std::fs::write(&other, png)).unwrap();
            let short = Duration::from_millis(20);
            let error = keep_within(short, &hung, &picture, |_| panic!("written twice at once")).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::TimedOut);
            end.send(()).unwrap();
        });
        assert_eq!(std::fs::read(&hung).unwrap(), picture.png());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn one_file_spelled_two_ways_is_written_by_one_at_a_time() {
        let dir = std::env::temp_dir().join(format!("notvm-shot-spelled-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("folder")).unwrap();
        std::os::unix::fs::symlink(dir.join("folder"), dir.join("link")).unwrap();
        let one = of(&dir.join("folder/screen.png"));
        assert!(Arc::ptr_eq(&one, &of(&dir.join("link/SCREEN.png"))));
        assert!(!Arc::ptr_eq(&one, &of(&dir.join("folder/other.png"))));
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
