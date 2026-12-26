//! What can be changed about a snapshot after it was taken: a note on it.
use super::*;

/// What is kept of a snapshot's note in the state directory, as `<name>.note`.
pub(super) const NOTE: &str = "note";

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_is_written_listed_and_removed() {
        let dir = std::env::temp_dir().join(format!("notvm-note-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let disk = dir.join("disk.img");
        fs::write(&disk, "a disk").unwrap();
        save(&disk, "a").unwrap();
        save(&disk, "b").unwrap();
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
        save(&disk, "b").unwrap();
        assert_eq!(note_of(&disk, "b"), None);
        fs::remove_dir_all(dir).unwrap();
    }
}
