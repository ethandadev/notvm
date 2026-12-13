//! Snapshots: copies of the disk image, kept beside it, that can be gone back to. On APFS a copy takes no time and no
//! space until one side changes. With the disk go the UEFI variables and the TPM's state, which are all else that
//! outlives a machine that is off: an encrypted disk does not unlock with another TPM's.
use notvm_devices::image;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

/// What the disk was before the last `restore`, so that going back can itself be undone.
const BEFORE_RESTORE: &str = "before-restore";
/// What is kept beside a disk as `<disk>.<kind>`.
const STATE: [&str; 3] = ["nvram", "tpm", "identity"];
/// Where in the snapshot directory their copies are. Hidden, so that it is not listed as a snapshot.
const STATE_DIRECTORY: &str = ".state";

/// Open a disk image for a VM or for a snapshot of it. Two users at once would corrupt it, so it is locked for as
/// long as the file stays open.
pub fn open_locked(disk: &Path) -> io::Result<File> {
    let file = File::options().read(true).write(true).open(disk)?;
    file.try_lock().map_err(|_| io::Error::other(format!("{} is in use by another notvm", disk.display())))?;
    Ok(file)
}

fn directory(disk: &Path) -> PathBuf {
    let mut name = disk.as_os_str().to_owned();
    name.push(".snapshots");
    name.into()
}

fn path_of(disk: &Path, name: &str) -> io::Result<PathBuf> {
    let plain = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    if name.is_empty() || name.starts_with('.') || !name.chars().all(plain) {
        return Err(io::Error::other("a snapshot's name may have letters, digits, '.', '_' and '-'"));
    }
    Ok(directory(disk).join(name))
}

fn beside(path: &Path, kind: &str) -> PathBuf {
    let mut with = path.as_os_str().to_owned();
    with.push(".");
    with.push(kind);
    with.into()
}

/// Where the snapshot `name` keeps its copy of a state file.
fn kept(disk: &Path, name: &str, kind: &str) -> PathBuf {
    directory(disk).join(STATE_DIRECTORY).join(format!("{name}.{kind}"))
}

/// Make `to` with `write`, under another name until it is whole and on the disk: a full disk or a power cut leaves
/// what was at `to` before, and never a part of the new that could be taken for all of it.
fn whole(to: &Path, write: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    let mut name = std::ffi::OsString::from(".");
    name.push(to.file_name().ok_or_else(|| io::Error::other(format!("{} is not a file", to.display())))?);
    name.push(".part");
    let part = to.with_file_name(name);
    let _ = fs::remove_file(&part);
    let done = write(&part).and_then(|()| File::open(&part)?.sync_all()).and_then(|()| fs::rename(&part, to));
    if done.is_err() {
        let _ = fs::remove_file(&part);
    }
    done
}

/// On APFS this shares the space until one side changes.
fn copy_whole(from: &Path, to: &Path) -> io::Result<()> {
    whole(to, |part| fs::copy(from, part).map(drop))
}

/// Copy `from` over `to`, if there is a `from`; otherwise there is to be no `to` either.
fn carry(from: &Path, to: &Path) -> io::Result<()> {
    if from.exists() {
        return copy_whole(from, to);
    }
    match fs::remove_file(to) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn save_state(disk: &Path, name: &str) -> io::Result<()> {
    fs::create_dir_all(directory(disk).join(STATE_DIRECTORY))?;
    for kind in STATE {
        carry(&beside(disk, kind), &kept(disk, name, kind))?;
    }
    Ok(())
}

fn existing(disk: &Path, name: &str) -> io::Result<PathBuf> {
    let path = path_of(disk, name)?;
    if !path.is_file() {
        return Err(io::Error::other(format!("there is no snapshot {name:?}")));
    }
    Ok(path)
}

pub fn save(disk: &Path, name: &str) -> io::Result<()> {
    let _lock = open_locked(disk)?;
    let to = path_of(disk, name)?;
    if to.exists() {
        return Err(io::Error::other(format!("there already is a snapshot {name:?}")));
    }
    fs::create_dir_all(directory(disk))?;
    // The disk last: it is what makes the snapshot one that is listed.
    save_state(disk, name)?;
    copy_whole(disk, &to)
}

pub fn restore(disk: &Path, name: &str) -> io::Result<()> {
    let _lock = open_locked(disk)?;
    let from = existing(disk, name)?;
    let dir = directory(disk);
    // Copy first: `from` may be the very snapshot that is about to be replaced.
    let next = dir.join(".next");
    let _ = fs::remove_file(&next);
    fs::copy(from, &next)?;
    let previous = dir.join(BEFORE_RESTORE);
    // The state is read before it is set aside: it may be `before-restore` that is gone back to.
    let state = STATE.map(|kind| fs::read(kept(disk, name, kind)).ok());
    copy_whole(disk, &previous)?;
    save_state(disk, BEFORE_RESTORE)?;
    // A suspended machine's memory belongs to the disk being replaced.
    let _ = fs::remove_file(crate::suspend::file_of(disk));
    // The disk is replaced in one step, so it is never left half written.
    fs::rename(next, disk)?;
    // A snapshot made before state was kept has none, and leaves the machine's as it is.
    for (kind, bytes) in STATE.into_iter().zip(state) {
        if let Some(bytes) = bytes {
            whole(&beside(disk, kind), |part| fs::write(part, bytes))?;
        }
    }
    Ok(())
}

/// Give the machine whose disk is at `to` the UEFI variables and TPM of the one at `from`.
pub fn carry_state(from: &Path, to: &Path) -> io::Result<()> {
    STATE.into_iter().try_for_each(|kind| carry(&beside(from, kind), &beside(to, kind)))
}

/// Another machine's state, left behind when its disk was moved, is not to be written over by a new disk at `to`:
/// an encrypted disk may not open without its TPM.
pub fn unused_state(to: &Path) -> io::Result<()> {
    match STATE.into_iter().map(|kind| beside(to, kind)).find(|file| file.exists()) {
        Some(found) => Err(io::Error::other(format!("{} already exists; move it away first", found.display()))),
        None => Ok(()),
    }
}

/// A second machine like this one: its disk, UEFI variables and TPM, at `to`.
pub fn duplicate(disk: &Path, to: &Path) -> io::Result<()> {
    let _lock = open_locked(disk)?;
    if to.exists() {
        return Err(io::Error::other(format!("{} already exists", to.display())));
    }
    if image::is_cow(disk) != image::is_cow(to) {
        return Err(io::Error::other("a copy keeps the disk's kind: .ndisk for .ndisk, another name for a raw disk"));
    }
    unused_state(to)?;
    carry_state(disk, to)?;
    whole(to, |part| {
        fs::copy(disk, part)?;
        image::follow_copy(disk, part)
    })
}

pub fn delete(disk: &Path, name: &str) -> io::Result<()> {
    fs::remove_file(existing(disk, name)?)?;
    for kind in STATE {
        let _ = fs::remove_file(kept(disk, name, kind));
    }
    Ok(())
}

pub fn list(disk: &Path) -> io::Result<Vec<String>> {
    let entries = match fs::read_dir(directory(disk)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut names = Vec::new();
    for entry in entries {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if !name.starts_with('.') {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

/// `notvm snapshot <disk> ...`
pub fn command(args: &[String]) -> ! {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args[..] {
        [disk, "save", name] => save(Path::new(disk), name),
        [disk, "restore", name] => restore(Path::new(disk), name),
        [disk, "delete", name] => delete(Path::new(disk), name),
        [disk, "duplicate", to] => duplicate(Path::new(disk), Path::new(to)),
        [disk, "list"] => list(Path::new(disk)).map(|names| names.iter().for_each(|n| println!("{n}"))),
        _ => {
            eprintln!(
                "usage: notvm snapshot <disk> save|restore|delete <name>\n       notvm snapshot <disk> list\n       \
                 notvm snapshot <disk> duplicate <new disk>"
            );
            std::process::exit(2);
        }
    };
    if let Err(e) = done {
        eprintln!("notvm: {e}");
        std::process::exit(1);
    }
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_disk_goes_back_and_forth() {
        let dir = std::env::temp_dir().join(format!("notvm-snapshot-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let disk = dir.join("disk.img");
        fs::write(&disk, "one").unwrap();
        save(&disk, "first").unwrap();
        assert!(save(&disk, "first").is_err());
        assert!(save(&disk, "../escape").is_err());
        fs::write(&disk, "two").unwrap();
        restore(&disk, "first").unwrap();
        assert_eq!(fs::read_to_string(&disk).unwrap(), "one");
        restore(&disk, BEFORE_RESTORE).unwrap();
        assert_eq!(fs::read_to_string(&disk).unwrap(), "two");
        assert_eq!(list(&disk).unwrap(), [BEFORE_RESTORE, "first"]);
        delete(&disk, "first").unwrap();
        assert!(restore(&disk, "first").is_err());
        // The UEFI variables and the TPM go and come back with the disk.
        let tpm = beside(&disk, "tpm");
        fs::write(&tpm, "old keys").unwrap();
        save(&disk, "keys").unwrap();
        fs::write(&tpm, "new keys").unwrap();
        restore(&disk, "keys").unwrap();
        assert_eq!(fs::read_to_string(&tpm).unwrap(), "old keys");
        restore(&disk, BEFORE_RESTORE).unwrap();
        assert_eq!(fs::read_to_string(&tpm).unwrap(), "new keys");
        let twin = dir.join("twin.img");
        duplicate(&disk, &twin).unwrap();
        assert!(duplicate(&disk, &twin).is_err());
        assert_eq!(fs::read_to_string(beside(&twin, "tpm")).unwrap(), "new keys");
        assert!(!beside(&twin, "nvram").exists());
        // What is left of another machine where the copy is to go is not written over.
        let stray = dir.join("stray.img");
        fs::write(beside(&stray, "tpm"), "someone's keys").unwrap();
        assert!(duplicate(&disk, &stray).is_err());
        assert_eq!(fs::read_to_string(beside(&stray, "tpm")).unwrap(), "someone's keys");
        assert!(!stray.exists());
        // Nothing half made is left, or listed, when a copy fails.
        assert!(copy_whole(&dir.join("not-there"), &dir.join("never.img")).is_err());
        assert!(fs::read_dir(&dir).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".part")));
        let running = open_locked(&disk).unwrap();
        assert!(save(&disk, "while-running").is_err());
        drop(running);
        fs::remove_dir_all(dir).unwrap();
    }
}
