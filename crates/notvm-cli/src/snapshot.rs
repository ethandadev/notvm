//! Disk snapshots: copies of the disk image, kept beside it, that can be gone back to. On APFS a copy takes no time
//! and no space until one side changes. The machine has no other state that outlives it, so while it is off this is
//! all of it.
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

/// What the disk was before the last `restore`, so that going back can itself be undone.
const BEFORE_RESTORE: &str = "before-restore";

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
    fs::copy(disk, to)?;
    Ok(())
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
    let _ = fs::remove_file(&previous);
    fs::copy(disk, previous)?;
    // The disk is replaced in one step, so it is never left half written.
    fs::rename(next, disk)
}

pub fn delete(disk: &Path, name: &str) -> io::Result<()> {
    fs::remove_file(existing(disk, name)?)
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
        [disk, "list"] => list(Path::new(disk)).map(|names| names.iter().for_each(|n| println!("{n}"))),
        _ => {
            eprintln!("usage: notvm snapshot <disk> save|restore|delete <name>\n       notvm snapshot <disk> list");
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
        let running = open_locked(&disk).unwrap();
        assert!(save(&disk, "while-running").is_err());
        drop(running);
        fs::remove_dir_all(dir).unwrap();
    }
}
