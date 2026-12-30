//! What can be changed about a snapshot after it was taken: its name, and a note on it.
use super::*;
use std::os::unix::fs::MetadataExt;

/// What is kept of a snapshot's note in the state directory, as `<name>.note`.
pub(super) const NOTE: &str = "note";
/// The file in the snapshot directory that says which snapshot is being renamed, and to what, until it is done.
const RENAMING: &str = ".renaming";
/// Where the app keeps the pictures of the machine's screen, as `<name>.png`.
const PICTURES: &str = ".pictures";

/// The note on the snapshot `name`, if it has one.
pub fn note_of(disk: &Path, name: &str) -> Option<String> {
    fs::read_to_string(kept(disk, name, NOTE)).ok().filter(|note| !note.is_empty())
}

/// The snapshot `name`, spelled as it is listed: a drive that pays no heed to case finds it under other spellings too.
fn listed(disk: &Path, name: &str) -> io::Result<()> {
    existing(disk, name)?;
    if !list(disk)?.iter().any(|n| n == name) {
        return Err(io::Error::other(format!("there is no snapshot {name:?}")));
    }
    Ok(())
}

/// Write `text` on the snapshot `name`, in place of any note it has. An empty one removes it.
pub fn note(disk: &Path, name: &str, text: &str) -> io::Result<()> {
    let _lock = lock(disk)?;
    listed(disk, name)?;
    // A line of `list` is a snapshot, and a tab ends its name.
    if text.chars().any(char::is_control) {
        return Err(io::Error::other("a note is one line, without tabs"));
    }
    fs::create_dir_all(directory(disk).join(STATE_DIRECTORY))?;
    write_name(&kept(disk, name, NOTE), Some(text).filter(|t| !t.is_empty()))
}

/// The lines of `list`: each name, and a tab and the note of one that has one.
pub fn lines(disk: &Path) -> io::Result<Vec<String>> {
    let line = |name: String| match note_of(disk, &name) {
        Some(note) => format!("{name}\t{note}"),
        None => name,
    };
    Ok(list(disk)?.into_iter().map(line).collect())
}

/// Every file kept for the snapshot `name` besides its disk, which there need not be all of.
fn sidecars(disk: &Path, name: &str) -> Vec<PathBuf> {
    let state = STATE.into_iter().chain(["parent", NOTE]).map(|kind| kept(disk, name, kind));
    state.chain([directory(disk).join(PICTURES).join(format!("{name}.png"))]).collect()
}

/// Give the snapshot `old` the name `new`. What is to be done is written down first: a rename that is stopped part way
/// is finished by the next snapshot command.
pub fn rename(disk: &Path, old: &str, new: &str) -> io::Result<()> {
    let _lock = lock(disk)?;
    listed(disk, old)?;
    let to = path_of(disk, new)?;
    short_enough(new)?;
    // Only the case differs: on most Macs both names are then the same files, and `new` is not taken by another.
    let recased = old != new && old.eq_ignore_ascii_case(new) && !list(disk)?.iter().any(|n| n == new);
    if !recased {
        if fs::symlink_metadata(&to).is_ok() {
            return Err(io::Error::other(format!("there already is a snapshot {new:?}")));
        }
        // What was left of an earlier snapshot of the new name is not to become part of this one.
        for left in sidecars(disk, new) {
            write_name(&left, None)?;
        }
    }
    write_name(&directory(disk).join(RENAMING), Some(&format!("{old}\n{new}")))?;
    File::open(directory(disk))?.sync_all()?;
    apply(disk, old, new, &mut || Ok(()))
}

/// Do what is left of renaming `old` to `new`: every step passes over what is done already. `step` is called before
/// each, for a test to stop at.
fn apply(disk: &Path, old: &str, new: &str, step: &mut dyn FnMut() -> io::Result<()>) -> io::Result<()> {
    let mut moved = |from: PathBuf, to: PathBuf| {
        step()?;
        match fs::rename(from, to) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    };
    for (from, to) in sidecars(disk, old).into_iter().zip(sidecars(disk, new)) {
        moved(from, to)?;
    }
    moved(directory(disk).join(old), directory(disk).join(new))?;
    // The files are read as they are: what names `old` no longer names a snapshot that is there.
    // `restore` writes a name down as it was typed, so another case of it counts too, unless a snapshot is listed so.
    let names = list(disk)?;
    let names_old = |path: &Path| {
        fs::read_to_string(path).is_ok_and(|text| {
            let name = text.trim();
            name == old || (name.eq_ignore_ascii_case(old) && !names.iter().any(|n| n == name))
        })
    };
    let parents = names.iter().map(|name| kept(disk, name, "parent"));
    for file in parents.chain([directory(disk).join(CURRENT)]) {
        if names_old(&file) {
            step()?;
            write_name(&file, Some(new))?;
        }
    }
    step()?;
    write_name(&directory(disk).join(RENAMING), None)
}

/// Finish a rename that was stopped part way. Only for whoever holds the snapshots' lock.
pub(super) fn finish_rename(disk: &Path) -> io::Result<()> {
    let written = directory(disk).join(RENAMING);
    let names = match fs::read_to_string(&written) {
        Ok(names) => names,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if let Some((old, new)) = names.split_once('\n') {
        if let (Ok(from), Ok(to)) = (path_of(disk, old), path_of(disk, new)) {
            // Both there, and not one file under two spellings: something that knows nothing of renames has since
            // made a snapshot of one of the names, which is not to be written over.
            let file = |path: &Path| fs::symlink_metadata(path).ok().map(|m| m.ino());
            if !matches!((file(&from), file(&to)), (Some(a), Some(b)) if a != b) {
                apply(disk, old, new, &mut || Ok(()))?;
            }
        }
    }
    write_name(&written, None)
}

/// Before a command that only reads: finish a stopped rename if no other command is at work. One that cannot be
/// finished now does not stop the reading.
pub(super) fn settle(disk: &Path) {
    if directory(disk).join(RENAMING).exists() {
        let _ = lock(disk);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::once_free;
    use super::*;

    #[test]
    fn a_note_is_written_listed_and_removed() {
        let dir = std::env::temp_dir().join(format!("notvm-note-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let disk = dir.join("disk.img");
        fs::write(&disk, "a disk").unwrap();
        once_free(|| save(&disk, "a")).unwrap();
        once_free(|| save(&disk, "b")).unwrap();
        note(&disk, "a", "before the update: it works").unwrap();
        assert_eq!(lines(&disk).unwrap(), ["a\tbefore the update: it works", "b"]);
        assert!(note(&disk, "a", "two\nlines").is_err());
        assert!(note(&disk, "gone", "text").is_err());
        note(&disk, "a", "").unwrap();
        assert_eq!(lines(&disk).unwrap(), ["a", "b"]);
        // A note goes with its snapshot, and one that was left behind is not given to the next of the name.
        note(&disk, "b", "old").unwrap();
        delete(&disk, "b").unwrap();
        assert!(!kept(&disk, "b", NOTE).exists());
        fs::write(kept(&disk, "b", NOTE), "left behind").unwrap();
        once_free(|| save(&disk, "b")).unwrap();
        assert_eq!(note_of(&disk, "b"), None);
        fs::remove_dir_all(dir).unwrap();
    }

    /// Everything in `directory` and below, with what is in it.
    fn contents(directory: &Path) -> Vec<(PathBuf, String)> {
        let mut found = Vec::new();
        for entry in fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                found.extend(contents(&path));
            } else if !path.ends_with(".lock") {
                let text = fs::read_to_string(&path).unwrap();
                found.push((path, text));
            }
        }
        found.sort();
        found
    }

    /// A disk with `old` in the middle of a tree, everything kept of it, and another snapshot taken from it.
    fn tree_with_old(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("notvm-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let disk = dir.join("disk.img");
        fs::write(&disk, "a disk").unwrap();
        for kind in STATE {
            fs::write(beside(&disk, kind), kind).unwrap();
        }
        once_free(|| save(&disk, "root")).unwrap();
        once_free(|| save(&disk, "old")).unwrap();
        once_free(|| save(&disk, "child")).unwrap();
        once_free(|| restore(&disk, "old", Discard { current: true, state: false })).unwrap();
        note(&disk, "old", "a note").unwrap();
        fs::create_dir_all(directory(&disk).join(PICTURES)).unwrap();
        fs::write(directory(&disk).join(PICTURES).join("old.png"), "picture").unwrap();
        (dir, disk)
    }

    fn check_renamed(disk: &Path, new: &str) {
        assert_eq!(list(disk).unwrap().len(), 3);
        assert_eq!(parent_of(disk, "child").as_deref(), Some(new));
        assert_eq!(parent_of(disk, new).as_deref(), Some("root"));
        assert_eq!(current(disk).as_deref(), Some(new));
        assert_eq!(note_of(disk, new).as_deref(), Some("a note"));
        assert!(sidecars(disk, new).iter().all(|file| file.exists()));
        assert!(!directory(disk).join(RENAMING).exists());
    }

    #[test]
    fn a_rename_takes_everything_along() {
        let (dir, disk) = tree_with_old("rename");
        // A snapshot's name, one that is not taken.
        for bad in ["../out", ".hidden", "", "a b", "root", "old"] {
            assert!(rename(&disk, "old", bad).is_err(), "{bad}");
        }
        assert!(rename(&disk, "gone", "other").is_err());
        // What another left under the new name does not come to belong to this one.
        fs::write(kept(&disk, "new", "tpm"), "another's keys").unwrap();
        rename(&disk, "old", "new").unwrap();
        check_renamed(&disk, "new");
        assert_eq!(fs::read_to_string(kept(&disk, "new", "tpm")).unwrap(), "tpm");
        assert!(sidecars(&disk, "old").iter().all(|file| !file.exists()));
        rename(&disk, "new", "New").unwrap();
        assert!(list(&disk).unwrap().contains(&"New".to_string()));
        check_renamed(&disk, "New");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_rename_stopped_at_any_step_is_finished_by_the_next_command() {
        for new in ["new", "Old"] {
            let mut stop_at = 0;
            loop {
                let (dir, disk) = tree_with_old("rename-stopped");
                write_name(&directory(&disk).join(RENAMING), Some(&format!("old\n{new}"))).unwrap();
                let mut steps = 0;
                let done = apply(&disk, "old", new, &mut || {
                    if steps == stop_at {
                        return Err(io::Error::other("stopped"));
                    }
                    steps += 1;
                    Ok(())
                });
                settle(&disk);
                check_renamed(&disk, new);
                assert!(list(&disk).unwrap().iter().any(|n| n == new));
                // And nothing more changes after that.
                let after = contents(&directory(&disk));
                settle(&disk);
                assert_eq!(contents(&directory(&disk)), after);
                fs::remove_dir_all(dir).unwrap();
                if done.is_ok() {
                    break;
                }
                stop_at += 1;
            }
            assert!(stop_at >= 10, "{stop_at} steps");
        }
    }

    #[test]
    fn the_parent_of_a_snapshot_with_the_longest_name_can_be_renamed() {
        let (dir, disk) = tree_with_old("rename-long");
        let long = "x".repeat(NAME_MAX);
        assert!(rename(&disk, "child", &format!("{long}x")).is_err());
        assert!(save(&disk, &format!("{long}x")).is_err());
        rename(&disk, "child", &long).unwrap();
        rename(&disk, "old", &"y".repeat(NAME_MAX)).unwrap();
        assert_eq!(parent_of(&disk, &long), Some("y".repeat(NAME_MAX)));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_rename_keeps_links_written_in_another_case() {
        let (dir, disk) = tree_with_old("rename-case");
        for file in [kept(&disk, "child", "parent"), directory(&disk).join(CURRENT)] {
            fs::write(file, "OLD").unwrap();
        }
        rename(&disk, "old", "new").unwrap();
        check_renamed(&disk, "new");
        // And where only the case changes.
        for file in [kept(&disk, "child", "parent"), directory(&disk).join(CURRENT)] {
            fs::write(file, "NEW").unwrap();
        }
        rename(&disk, "new", "New").unwrap();
        check_renamed(&disk, "New");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_stopped_rename_writes_over_nothing_made_since() {
        let (dir, disk) = tree_with_old("rename-since");
        fs::write(directory(&disk).join("new"), "made since").unwrap();
        write_name(&directory(&disk).join(RENAMING), Some("old\nnew")).unwrap();
        settle(&disk);
        assert_eq!(fs::read_to_string(directory(&disk).join("new")).unwrap(), "made since");
        assert!(existing(&disk, "old").is_ok() && !directory(&disk).join(RENAMING).exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
