//! Snapshots: copies of the disk image, kept beside it, that can be gone back to. On APFS a copy takes no time and no
//! space until one side changes. With the disk go the UEFI variables, the TPM's state, the identity and the fingerprint
//! reader's templates, which are what else outlives a machine that is off: an encrypted disk does not unlock with
//! another TPM's, and a system that enrolled a finger expects the reader to still hold it.
//!
//! Snapshots form a tree: each remembers the one the disk had come from when it was taken, and `.current` in the
//! snapshot directory names the one the disk comes from now.
use notvm_devices::{encrypted, image};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

mod edit;
mod room;

/// What the disk was before a `restore`, so that going back can itself be undone. One that is there already is never
/// written over: the next is `before-restore-2`, and so on.
const BEFORE_RESTORE: &str = "before-restore";
/// What is kept beside a disk as `<disk>.<kind>`.
pub(crate) const STATE: [&str; 4] = ["nvram", "tpm", "identity", "fingerprint"];
/// Where in the snapshot directory their copies are. Hidden, so that it is not listed as a snapshot.
const STATE_DIRECTORY: &str = ".state";
/// The file in the snapshot directory that names the snapshot the disk comes from.
const CURRENT: &str = ".current";

/// The file that a command changing the snapshots holds locked.
const LOCK: &str = ".lock";

/// Held by a command while it changes the snapshots, so that no two do at once. It is not the disk's lock, which a
/// running machine holds: what only changes names is done while it runs. None when there are no snapshots to guard.
fn lock(disk: &Path) -> io::Result<Option<File>> {
    if !directory(disk).is_dir() {
        return Ok(None);
    }
    let file = File::options().write(true).create(true).truncate(false).open(directory(disk).join(LOCK))?;
    // A program that is just being started holds a copy of each open file, and its lock with it, for a moment.
    for _ in 0..20 {
        if file.try_lock().is_ok() {
            edit::finish_rename(disk)?;
            return Ok(Some(file));
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    Err(io::Error::other(format!("another snapshot command is working on {}", disk.display())))
}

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

/// The longest name a new snapshot may have. The files kept of it have longer ones, up to `.<name>.fingerprint.part`,
/// and a file's name ends at 255 bytes.
const NAME_MAX: usize = 234;

/// Refuse a new name that is too long. Not `path_of`'s work: a snapshot that has a long one stays usable.
fn short_enough(name: &str) -> io::Result<()> {
    if name.len() > NAME_MAX {
        return Err(io::Error::other(format!("a snapshot's name may be {NAME_MAX} letters long")));
    }
    Ok(())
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

/// Where `whole` writes what is to take `to`'s place: beside it, also when `to` is a link to another drive.
fn folder(to: &Path) -> &Path {
    to.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

/// On APFS this shares the space until one side changes.
fn copy_whole(from: &Path, to: &Path) -> io::Result<()> {
    whole(to, |part| image::copy_file(from, part))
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

/// The snapshot named in the file at `path`, if it names one that is there.
fn named_in(disk: &Path, path: &Path) -> Option<String> {
    let name = fs::read_to_string(path).ok()?;
    let name = name.trim();
    existing(disk, name).is_ok().then(|| name.to_string())
}

/// Write `name` in the file at `path`, or remove the file if there is none.
fn write_name(path: &Path, name: Option<&str>) -> io::Result<()> {
    match name {
        Some(name) => whole(path, |part| fs::write(part, name)),
        None => match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    }
}

fn parent_of(disk: &Path, name: &str) -> Option<String> {
    named_in(disk, &kept(disk, name, "parent"))
}

fn current(disk: &Path) -> Option<String> {
    named_in(disk, &directory(disk).join(CURRENT))
}

/// The room a snapshot of the disk as it is takes where copies take room.
fn size_of_copy(disk: &Path) -> u64 {
    room::of(STATE.map(|kind| beside(disk, kind)).into_iter().chain([disk.to_path_buf()]))
}

/// Keep what the disk is now as `name`, a child of the snapshot it comes from. The caller holds the disk.
fn keep(disk: &Path, name: &str) -> io::Result<()> {
    let to = path_of(disk, name)?;
    short_enough(name)?;
    if fs::symlink_metadata(&to).is_ok() {
        return Err(io::Error::other(format!("there already is a snapshot {name:?}")));
    }
    let parent = current(disk);
    fs::create_dir_all(directory(disk))?;
    room::check("taking a snapshot", &[(&directory(disk), size_of_copy(disk))])?;
    // The disk last: it is what makes the snapshot one that is listed.
    save_state(disk, name)?;
    write_name(&kept(disk, name, edit::NOTE), None)?;
    write_name(&kept(disk, name, "parent"), parent.as_deref())?;
    copy_whole(disk, &to)?;
    write_name(&directory(disk).join(CURRENT), Some(name))
}

pub fn save(disk: &Path, name: &str) -> io::Result<()> {
    let _lock = open_locked(disk)?;
    path_of(disk, name)?;
    fs::create_dir_all(directory(disk))?;
    let _snapshots = lock(disk)?;
    keep(disk, name)
}

/// What a `restore` may throw away. Nothing, unless it is asked for.
#[derive(Clone, Copy, Default)]
pub struct Discard {
    /// What the disk, UEFI variables and TPM hold now, which is otherwise kept as a snapshot of its own.
    pub current: bool,
    /// The memory of a suspended machine, which belongs to the disk as it is now.
    pub state: bool,
}

/// The first of `before-restore`, `before-restore-2`, … that is not taken.
fn unused_name(disk: &Path) -> io::Result<String> {
    for n in 1u32.. {
        let name = if n == 1 { BEFORE_RESTORE.to_string() } else { format!("{BEFORE_RESTORE}-{n}") };
        if fs::symlink_metadata(path_of(disk, &name)?).is_err() {
            return Ok(name);
        }
    }
    unreachable!()
}

/// Go back to the snapshot `name`. Returns the name of the snapshot that what was there is kept as, if it is.
pub fn restore(disk: &Path, name: &str, discard: Discard) -> io::Result<Option<String>> {
    let _lock = open_locked(disk)?;
    let _snapshots = lock(disk)?;
    let from = existing(disk, name)?;
    let suspended = crate::suspend::file_of(disk);
    if !discard.state && suspended.exists() {
        return Err(io::Error::other(format!(
            "the machine is suspended, and going back would throw away what was open in it; start it and shut it down \
             first, or add --discard-state ({} is what would be removed)",
            suspended.display()
        )));
    }
    let previous = if discard.current { None } else { Some(unused_name(disk)?) };
    // Asked for all at once, so that a snapshot is not left behind by a restore that then cannot be done.
    let restored = room::of(STATE.map(|kind| kept(disk, name, kind)).into_iter().chain([from.clone()]));
    let kept_first = previous.as_ref().map_or(0, |_| size_of_copy(disk));
    room::check("going back to a snapshot", &[(&directory(disk), kept_first), (folder(disk), restored)])?;
    if let Some(previous) = &previous {
        keep(disk, previous)?;
    }
    // The disk is replaced in one step, so it is never left half written.
    copy_whole(&from, disk)?;
    // A suspended machine's memory belongs to the disk that was replaced.
    match fs::remove_file(suspended) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    // A snapshot made before state was kept has none, and leaves the machine's as it is.
    for kind in STATE {
        let kept = kept(disk, name, kind);
        if kept.exists() {
            copy_whole(&kept, &beside(disk, kind))?;
        }
    }
    write_name(&directory(disk).join(CURRENT), Some(name))?;
    Ok(previous)
}

/// The snapshots as a tree, a line each, with a line saying which the disk comes from.
pub fn tree(disk: &Path) -> io::Result<Vec<String>> {
    let names = list(disk)?;
    let parents: Vec<Option<String>> = names.iter().map(|name| parent_of(disk, name)).collect();
    let current = current(disk);
    let mut lines = Vec::new();
    let mut seen = vec![false; names.len()];
    // Depth first, without recursion: the next to be written is at the end.
    let roots = |seen: &[bool]| (0..names.len()).find(|&i| !seen[i] && parents[i].is_none());
    // A parent file that goes in a circle leaves some with no root above them; they are shown as roots.
    while let Some(root) = roots(&seen).or_else(|| seen.iter().position(|&s| !s)) {
        let mut pending = vec![(root, 0)];
        while let Some((at, depth)) = pending.pop() {
            if std::mem::replace(&mut seen[at], true) {
                continue;
            }
            lines.push(format!("{}{}", "  ".repeat(depth), names[at]));
            if current.as_deref() == Some(names[at].as_str()) {
                lines.push(format!("{}(the disk now)", "  ".repeat(depth + 1)));
            }
            let children = (0..names.len()).rev().filter(|&i| parents[i].as_deref() == Some(names[at].as_str()));
            pending.extend(children.map(|i| (i, depth + 1)));
        }
    }
    Ok(lines)
}

/// Give the machine whose disk is at `to` the UEFI variables and TPM of the one at `from`.
pub fn carry_state(from: &Path, to: &Path) -> io::Result<()> {
    carry_kinds(from, to, &STATE)
}

/// [`carry_state`], for those of the files that `kinds` names.
pub fn carry_kinds(from: &Path, to: &Path, kinds: &[&str]) -> io::Result<()> {
    kinds.iter().try_for_each(|kind| carry(&beside(from, kind), &beside(to, kind)))
}

/// Another machine's state, left behind when its disk was moved, is not to be written over by a new disk at `to`:
/// an encrypted disk may not open without its TPM.
pub fn unused_state(to: &Path) -> io::Result<()> {
    match STATE.into_iter().map(|kind| beside(to, kind)).find(|file| file.exists()) {
        Some(found) => Err(io::Error::other(format!("{} already exists; move it away first", found.display()))),
        None => Ok(()),
    }
}

/// Refuse `to` as the place of a second machine made from the one at `disk`.
fn free_for_a_copy(disk: &Path, to: &Path) -> io::Result<()> {
    if fs::symlink_metadata(to).is_ok() {
        return Err(io::Error::other(format!("{} already exists", to.display())));
    }
    let kind = |path: &Path| (image::is_cow(path), encrypted::is_encrypted(path));
    if kind(disk) != kind(to) {
        return Err(io::Error::other(
            "a copy keeps the disk's kind: .ndisk for .ndisk, .nenc for .nenc, another name for a raw disk",
        ));
    }
    let memory = crate::suspend::file_of(to);
    if memory.exists() {
        return Err(io::Error::other(format!("{} already exists; move it away first", memory.display())));
    }
    unused_state(to)
}

/// The files of a copy that is being made, removed again if it is not finished. Only for a place that
/// `free_for_a_copy` passed, so that nothing of anyone's is there.
struct Unfinished<'a>(Option<&'a Path>);

impl Drop for Unfinished<'_> {
    fn drop(&mut self) {
        if let Some(to) = self.0 {
            STATE.iter().for_each(|kind| drop(fs::remove_file(beside(to, kind))));
            let _ = fs::remove_file(crate::suspend::file_of(to));
            let _ = fs::remove_file(to);
        }
    }
}

/// Copy the disk, keeping the time it was last written: a saved state is for a disk of that length and time.
fn copy_disk(disk: &Path, to: &Path) -> io::Result<()> {
    let written = fs::metadata(disk)?.modified()?;
    whole(to, |part| {
        image::copy_file(disk, part)?;
        image::follow_copy(disk, part)?;
        File::options().write(true).open(part)?.set_modified(written)
    })
}

/// A second machine like this one: its disk, UEFI variables and TPM, at `to`.
pub fn duplicate(disk: &Path, to: &Path) -> io::Result<()> {
    let _lock = open_locked(disk)?;
    free_for_a_copy(disk, to)?;
    let mut unfinished = Unfinished(Some(to));
    carry_state(disk, to)?;
    copy_disk(disk, to)?;
    unfinished.0 = None;
    Ok(())
}

/// Make `to` a copy of a machine that is not running. A suspended one's memory goes with it, so both carry on from the
/// same moment; `fresh` leaves the memory behind and gives the copy another identity instead. Says whether the copy is
/// suspended.
///
/// A copy with the memory keeps the identity and network address: the system in that memory already knows them.
pub fn fork(disk: &Path, to: &Path, fresh: bool) -> io::Result<bool> {
    let _lock = open_locked(disk)?;
    free_for_a_copy(disk, to)?;
    let memory = crate::suspend::file_of(disk);
    let resumes = !fresh && memory.exists();
    let mut unfinished = Unfinished(Some(to));
    carry_state(disk, to)?;
    if fresh {
        crate::stealth::renew(to)?;
    }
    if resumes {
        // The copy of a file that only its owner may read is the same.
        copy_whole(&memory, &crate::suspend::file_of(to))?;
    }
    copy_disk(disk, to)?;
    unfinished.0 = None;
    Ok(resumes)
}

/// Make `to` a copy of the running machine on `disk`, to carry on from this moment. `write` saves the machine as the
/// state of `to`, and calls what it is given once the disk is up to date; nothing may write to the disk or the files
/// beside it until it returns. On failure nothing is left at `to`.
pub fn fork_running(
    disk: &Path,
    to: &Path,
    write: impl FnOnce(&dyn Fn() -> Result<(), String>) -> Result<(), String>,
) -> Result<(), String> {
    free_for_a_copy(disk, to).map_err(|e| e.to_string())?;
    let mut unfinished = Unfinished(Some(to));
    write(&|| {
        carry_state(disk, to)
            .and_then(|()| copy_disk(disk, to))
            .map_err(|e| format!("cannot copy to {}: {e}", to.display()))
    })?;
    unfinished.0 = None;
    Ok(())
}

/// Delete one snapshot. Those taken from it become children of the one it was taken from.
pub fn delete(disk: &Path, name: &str) -> io::Result<()> {
    let _snapshots = lock(disk)?;
    let path = existing(disk, name)?;
    let parent = parent_of(disk, name);
    let children: Vec<String> =
        list(disk)?.into_iter().filter(|n| parent_of(disk, n).as_deref() == Some(name)).collect();
    for child in &children {
        write_name(&kept(disk, child, "parent"), parent.as_deref().filter(|&p| p != child))?;
    }
    if current(disk).as_deref() == Some(name) {
        write_name(&directory(disk).join(CURRENT), parent.as_deref())?;
    }
    fs::remove_file(path)?;
    for kind in STATE.into_iter().chain(["parent", edit::NOTE]) {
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

pub const USAGE: &str = "usage: notvm snapshot <disk> save|delete <name>
       notvm snapshot <disk> rename <old name> <new name>
       notvm snapshot <disk> restore <name> [--discard-current] [--discard-state]
       notvm snapshot <disk> note <name> <text>                 (empty text removes it; list shows it)
       notvm snapshot <disk> list|tree
       notvm snapshot <disk> duplicate <new disk>
       notvm snapshot <disk> fork <new disk> [--new-identity]   (takes a suspended machine's memory along)
A second disk is not part of a snapshot, and going back leaves it as it is.";

/// `notvm snapshot <disk> ...`
pub fn command(args: &[String]) -> ! {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let usage = || -> ! {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    if let [disk, ..] = args[..] {
        edit::settle(Path::new(disk));
    }
    let done = match args[..] {
        [disk, "save", name] => save(Path::new(disk), name),
        [disk, "restore", name, ref flags @ ..] => {
            let mut discard = Discard::default();
            for &flag in flags {
                match flag {
                    "--discard-current" => discard.current = true,
                    "--discard-state" => discard.state = true,
                    _ => usage(),
                }
            }
            restore(Path::new(disk), name, discard).map(|previous| {
                if let Some(previous) = previous {
                    println!("what the disk held is kept as the snapshot {previous}");
                }
            })
        }
        [disk, "delete", name] => delete(Path::new(disk), name),
        [disk, "duplicate", to] => duplicate(Path::new(disk), Path::new(to)),
        [disk, "fork", to, ref flags @ ..] if flags.is_empty() || *flags == ["--new-identity"] => {
            fork(Path::new(disk), Path::new(to), !flags.is_empty()).map(|resumes| {
                if resumes {
                    println!("the copy carries on from where the machine was suspended, with the same identity");
                } else if crate::suspend::file_of(Path::new(disk)).exists() {
                    println!("the copy starts afresh, from a disk as a power cut would have left it");
                }
            })
        }
        [disk, "rename", old, new] => edit::rename(Path::new(disk), old, new),
        [disk, "note", name, text] => edit::note(Path::new(disk), name, text),
        [disk, "list"] => edit::lines(Path::new(disk)).map(|lines| lines.iter().for_each(|l| println!("{l}"))),
        [disk, "tree"] => tree(Path::new(disk)).map(|lines| lines.iter().for_each(|l| println!("{l}"))),
        _ => usage(),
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

    /// `work`, tried again while the disk's lock is held: a program another test is starting holds a copy of each open
    /// file, and its lock with it, for a moment.
    pub(super) fn once_free<T>(mut work: impl FnMut() -> io::Result<T>) -> io::Result<T> {
        for _ in 0..500 {
            match work() {
                Err(e) if e.to_string().contains("in use by another notvm") => {
                    std::thread::sleep(std::time::Duration::from_millis(10))
                }
                done => return done,
            }
        }
        work()
    }

    #[test]
    fn room_for_a_linked_disk_is_asked_where_the_link_is() {
        assert_eq!(folder(Path::new("there/disk.img")), Path::new("there"));
        assert_eq!(folder(Path::new("disk.img")), Path::new("."));
    }

    #[test]
    fn the_disk_goes_back_and_forth() {
        let dir = std::env::temp_dir().join(format!("notvm-snapshot-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let disk = dir.join("disk.img");
        fs::write(&disk, "one").unwrap();
        once_free(|| save(&disk, "first")).unwrap();
        assert!(save(&disk, "first").is_err());
        assert!(save(&disk, "../escape").is_err());
        fs::write(&disk, "two").unwrap();
        assert_eq!(once_free(|| restore(&disk, "first", Discard::default())).unwrap().as_deref(), Some(BEFORE_RESTORE));
        assert_eq!(fs::read_to_string(&disk).unwrap(), "one");
        once_free(|| restore(&disk, BEFORE_RESTORE, Discard { current: true, state: false })).unwrap();
        assert_eq!(fs::read_to_string(&disk).unwrap(), "two");
        assert_eq!(list(&disk).unwrap(), [BEFORE_RESTORE, "first"]);
        once_free(|| delete(&disk, "first")).unwrap();
        assert!(restore(&disk, "first", Discard::default()).is_err());
        // The UEFI variables and the TPM go and come back with the disk.
        let tpm = beside(&disk, "tpm");
        fs::write(&tpm, "old keys").unwrap();
        once_free(|| save(&disk, "keys")).unwrap();
        fs::write(&tpm, "new keys").unwrap();
        let previous = once_free(|| restore(&disk, "keys", Discard::default())).unwrap().unwrap();
        assert_eq!(previous, "before-restore-2");
        assert_eq!(fs::read_to_string(&tpm).unwrap(), "old keys");
        once_free(|| restore(&disk, &previous, Discard::default())).unwrap();
        assert_eq!(fs::read_to_string(&tpm).unwrap(), "new keys");
        let twin = dir.join("twin.img");
        once_free(|| duplicate(&disk, &twin)).unwrap();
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

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("notvm-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn going_back_twice_loses_nothing_and_a_suspended_machine_is_asked_about() {
        let dir = scratch("restore-keeps");
        let disk = dir.join("disk.img");
        fs::write(&disk, "base").unwrap();
        save(&disk, "base").unwrap();
        fs::write(&disk, "first work").unwrap();
        let first = restore(&disk, "base", Discard::default()).unwrap().unwrap();
        fs::write(&disk, "second work").unwrap();
        let second = restore(&disk, "base", Discard::default()).unwrap().unwrap();
        assert_ne!(first, second);
        let read = |name: &str| fs::read_to_string(existing(&disk, name).unwrap()).unwrap();
        assert_eq!((read(&first), read(&second)), ("first work".into(), "second work".into()));
        // What was open in a suspended machine is not thrown away unasked, and nothing changes meanwhile.
        fs::write(&disk, "suspended work").unwrap();
        let memory = crate::suspend::file_of(&disk);
        fs::write(&memory, "memory").unwrap();
        let before = list(&disk).unwrap();
        let said = restore(&disk, "base", Discard::default()).unwrap_err().to_string();
        assert!(said.contains("--discard-state"), "{said}");
        assert!(restore(&disk, "base", Discard { current: true, state: false }).is_err());
        assert_eq!(fs::read_to_string(&disk).unwrap(), "suspended work");
        assert!(memory.exists() && list(&disk).unwrap() == before);
        restore(&disk, "base", Discard { current: false, state: true }).unwrap();
        assert!(!memory.exists());
        assert_eq!(fs::read_to_string(&disk).unwrap(), "base");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn snapshots_make_a_tree_that_survives_deleting_from_its_middle() {
        let dir = scratch("tree");
        let disk = dir.join("disk.img");
        fs::write(&disk, "a disk").unwrap();
        assert!(tree(&disk).unwrap().is_empty());
        save(&disk, "a").unwrap();
        save(&disk, "b").unwrap();
        save(&disk, "c").unwrap();
        restore(&disk, "a", Discard { current: true, state: false }).unwrap();
        save(&disk, "d").unwrap();
        assert_eq!(tree(&disk).unwrap(), ["a", "  b", "    c", "  d", "    (the disk now)"]);
        delete(&disk, "b").unwrap();
        assert_eq!(tree(&disk).unwrap(), ["a", "  c", "  d", "    (the disk now)"]);
        delete(&disk, "d").unwrap();
        assert_eq!(tree(&disk).unwrap(), ["a", "  (the disk now)", "  c"]);
        delete(&disk, "a").unwrap();
        assert_eq!(tree(&disk).unwrap(), ["c"]);
        // Parent files that go in a circle, as only a damaged directory has them, do not stop the listing.
        save(&disk, "e").unwrap();
        fs::write(kept(&disk, "c", "parent"), "e").unwrap();
        fs::write(kept(&disk, "e", "parent"), "c").unwrap();
        assert_eq!(tree(&disk).unwrap().iter().filter(|l| !l.contains('(')).count(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    fn shape() -> crate::suspend::Shape {
        crate::suspend::Shape {
            cpus: 1,
            memory_mb: 1,
            screen: (0, 0),
            monitors: 1,
            firmware: true,
            tpm: true,
            accelerated: false,
            vulkan: false,
            low_mb: 0,
            second: None,
        }
    }

    fn processors() -> notvm_core::cpus::Processors {
        notvm_core::cpus::Processors { cpus: vec![None], interrupts: vec![4; 9], counter: 12 }
    }

    #[test]
    fn a_suspended_machine_forks_into_one_that_resumes_too() {
        use notvm_core::bus::Bus;
        use std::os::unix::fs::MetadataExt;
        let dir = scratch("fork");
        let (disk, twin, fresh) = (dir.join("disk.img"), dir.join("twin.img"), dir.join("fresh.img"));
        fs::write(&disk, "a disk").unwrap();
        fs::write(beside(&disk, "tpm"), "keys").unwrap();
        fs::write(beside(&disk, "nvram"), "variables").unwrap();
        fs::write(beside(&disk, "identity"), "0000000000000001\ndefault\nhardware 2\n").unwrap();
        fs::write(beside(&disk, "fingerprint"), "templates").unwrap();
        crate::suspend::write(
            &disk,
            &shape(),
            notvm_core::hardware::CURRENT,
            &processors(),
            &Bus::default(),
            &[&vec![7; 1 << 20]],
        )
        .unwrap();
        // A copy made later than the disk was written: the time goes with it, or the state would not be accepted.
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(fork(&disk, &twin, false).unwrap());
        assert!(crate::suspend::open(&twin, &shape()).unwrap().is_some());
        assert!(crate::suspend::open(&disk, &shape()).unwrap().is_some());
        assert_eq!(fs::metadata(crate::suspend::file_of(&twin)).unwrap().mode() & 0o777, 0o600);
        for kind in STATE {
            assert_eq!(fs::read(beside(&twin, kind)).unwrap(), fs::read(beside(&disk, kind)).unwrap());
        }
        // Afresh: no memory, and an identity of its own.
        assert!(!fork(&disk, &fresh, true).unwrap());
        assert!(!crate::suspend::file_of(&fresh).exists());
        assert_ne!(fs::read(beside(&fresh, "identity")).unwrap(), fs::read(beside(&disk, "identity")).unwrap());
        // The hardware it was made with stays: its system has the drivers for it.
        let kept = crate::stealth::parse(&fs::read_to_string(beside(&fresh, "identity")).unwrap()).unwrap();
        assert_eq!((kept.marked, kept.hardware), (true, notvm_core::hardware::V1_0));
        assert_eq!(fs::read(beside(&fresh, "tpm")).unwrap(), b"keys");
        assert_eq!(fs::read(beside(&fresh, "fingerprint")).unwrap(), b"templates");
        let copy = dir.join("copy.img");
        duplicate(&disk, &copy).unwrap();
        assert_eq!(fs::read(beside(&copy, "fingerprint")).unwrap(), b"templates");
        // Nothing is written over, and what is there of another machine stays.
        assert!(fork(&disk, &twin, false).is_err());
        let left = dir.join("left.img");
        fs::write(crate::suspend::file_of(&left), "someone's memory").unwrap();
        assert!(fork(&disk, &left, false).is_err() && duplicate(&disk, &left).is_err());
        assert_eq!(fs::read(crate::suspend::file_of(&left)).unwrap(), b"someone's memory");
        // A machine that is running cannot be forked from outside.
        let running = open_locked(&disk).unwrap();
        assert!(fork(&disk, &dir.join("other.img"), false).is_err());
        drop(running);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_running_machine_is_copied_after_its_devices_have_written_out() {
        use notvm_core::bus::{Bus, Device};
        use notvm_core::state::Writer;
        use std::sync::{Arc, Mutex};
        /// A disk controller with something still to write when the machine is saved.
        struct Cache(PathBuf, bool);
        impl Device for Cache {
            fn read(&mut self, _: u64, _: usize) -> u64 {
                0
            }
            fn write(&mut self, _: u64, _: usize, _: u64) {}
            fn save(&mut self, _: &mut Writer) -> Result<(), String> {
                if self.1 {
                    return Err("this device cannot be saved".into());
                }
                fs::write(&self.0, "a disk with everything on it").map_err(|e| e.to_string())
            }
        }
        let dir = scratch("fork-running");
        let (disk, twin) = (dir.join("disk.img"), dir.join("twin.img"));
        fs::write(&disk, "a disk").unwrap();
        fs::write(beside(&disk, "tpm"), "keys").unwrap();
        let held = open_locked(&disk).unwrap();
        let bus = |fails| {
            let mut bus = Bus::default();
            bus.add(0x1000, 0x1000, Arc::new(Mutex::new(Cache(disk.clone(), fails))));
            bus
        };
        let memory = vec![7; 1 << 20];
        let write = |bus: &Bus, prepare: &dyn Fn() -> Result<(), String>| {
            crate::suspend::write_after(
                &twin,
                &shape(),
                notvm_core::hardware::CURRENT,
                &processors(),
                bus,
                &[&memory],
                prepare,
            )
        };
        fork_running(&disk, &twin, |prepare| write(&bus(false), prepare)).unwrap();
        assert_eq!(fs::read(&twin).unwrap(), b"a disk with everything on it");
        assert_eq!(fs::read(beside(&twin, "tpm")).unwrap(), b"keys");
        assert!(crate::suspend::open(&twin, &shape()).unwrap().is_some());
        // The original has no saved state: it is still running.
        assert!(!crate::suspend::file_of(&disk).exists());
        fs::remove_file(&twin).unwrap();
        for kind in STATE {
            let _ = fs::remove_file(beside(&twin, kind));
        }
        fs::remove_file(crate::suspend::file_of(&twin)).unwrap();
        // A failure part way, before or after the copying, leaves nothing.
        assert!(fork_running(&disk, &twin, |prepare| write(&bus(true), prepare)).is_err());
        assert!(fork_running(&disk, &twin, |prepare| prepare().and(Err("out of room".into()))).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2, "only the original disk and its TPM");
        drop(held);
        fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod lock_tests {
    use super::*;

    #[test]
    fn one_snapshot_command_at_a_time() {
        let dir = std::env::temp_dir().join(format!("notvm-one-at-a-time-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let disk = dir.join("disk.img");
        fs::write(&disk, "a disk").unwrap();
        assert!(delete(&disk, "a").is_err());
        assert!(!directory(&disk).exists(), "nothing is made for a disk with no snapshots");
        save(&disk, "a").unwrap();
        let held = lock(&disk).unwrap();
        assert!(delete(&disk, "a").unwrap_err().to_string().contains("another snapshot command"));
        assert!(save(&disk, "b").is_err());
        assert!(restore(&disk, "a", Discard::default()).is_err());
        assert_eq!(list(&disk).unwrap(), ["a"]);
        drop(held);
        delete(&disk, "a").unwrap();
        fs::remove_dir_all(dir).unwrap();
    }
}
