//! The report's folder: made where only its owner can read it, then zipped or moved to where it was asked for.

use super::facts;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub struct Bundle {
    /// A folder of our own, removed at the end.
    outer: PathBuf,
    /// The report, inside it.
    inner: PathBuf,
    files: Vec<String>,
}

/// Make `path` and what is above it, for its owner alone.
fn folder(path: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)
}

/// A new file that only its owner can read. Nothing already there is written over.
fn new_file(path: &Path) -> io::Result<fs::File> {
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

/// Refuse to write where there is something already.
pub fn check_free(out: &Path) -> Result<(), String> {
    match fs::symlink_metadata(out) {
        Ok(_) => Err(format!("{} is there already", out.display())),
        Err(_) => Ok(()),
    }
}

impl Bundle {
    /// A new, empty report, in a folder called `name`.
    pub fn new(name: &str) -> io::Result<Bundle> {
        let mut bytes = [0u8; 8];
        // SAFETY: room for as much as is asked for.
        unsafe { libc::getentropy(bytes.as_mut_ptr().cast(), bytes.len()) };
        let outer = std::env::temp_dir().join(format!("notvm-report-{:016x}", u64::from_le_bytes(bytes)));
        DirBuilder::new().mode(0o700).create(&outer)?;
        let inner = outer.join(name);
        let bundle = Bundle { outer, inner, files: Vec::new() };
        folder(&bundle.inner)?;
        Ok(bundle)
    }

    /// Where the file `name` goes, with the folders above it made.
    pub fn path(&self, name: &str) -> io::Result<PathBuf> {
        let path = self.inner.join(name);
        if let Some(parent) = path.parent() {
            folder(parent)?;
        }
        Ok(path)
    }

    pub fn add(&mut self, name: &str, contents: &[u8]) -> io::Result<()> {
        new_file(&self.path(name)?)?.write_all(contents)?;
        self.files.push(name.to_string());
        Ok(())
    }

    /// Take in the file `name` that another wrote at `path(name)`, if it is there.
    pub fn take(&mut self, name: &str) -> io::Result<bool> {
        let path = self.inner.join(name);
        if !fs::symlink_metadata(&path).is_ok_and(|file| file.is_file() && file.len() > 0) {
            let _ = fs::remove_file(path);
            return Ok(false);
        }
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        self.files.push(name.to_string());
        Ok(true)
    }

    pub fn files(&self) -> &[String] {
        &self.files
    }

    /// Put the report at `out`: zipped if that ends in ".zip", and as a folder if not.
    pub fn finish(self, out: &Path) -> Result<(), String> {
        let cannot = |e: io::Error| format!("cannot write {}: {e}", out.display());
        check_free(out)?;
        if let Some(parent) = out.parent() {
            folder(parent).map_err(cannot)?;
        }
        if out.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("zip")) {
            let zip = self.outer.join("report.zip");
            let words = ["-c", "-k", "--norsrc", "--noextattr", "--noqtn", "--noacl", "--keepParent"];
            let (from, to) = (self.inner.to_string_lossy(), zip.to_string_lossy());
            let args: Vec<&str> = words.into_iter().chain([&*from, &*to]).collect();
            let done = facts::run("/usr/bin/ditto", &args, Duration::from_secs(120), 1 << 10);
            if !matches!(done, Some((Some(0), _))) {
                return Err("ditto could not make the zip".into());
            }
            fs::set_permissions(&zip, fs::Permissions::from_mode(0o600)).map_err(cannot)?;
            // A link cannot take the place of a file; across volumes, or where there are none, the zip is copied.
            match fs::hard_link(&zip, out) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(cannot(e)),
                Err(_) => copy(&zip, out).map_err(cannot),
            }
        } else {
            match fs::rename(&self.inner, out) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::CrossesDevices => copy(&self.inner, out).map_err(cannot),
                Err(e) => Err(cannot(e)),
            }
        }
    }
}

/// Copy a file, or a folder and what is in it, to `to`, where there is nothing yet.
fn copy(from: &Path, to: &Path) -> io::Result<()> {
    if !from.is_dir() {
        return io::copy(&mut fs::File::open(from)?, &mut new_file(to)?).map(|_| ());
    }
    DirBuilder::new().mode(0o700).create(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        copy(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(())
}

impl Drop for Bundle {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.outer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::machine::tests::temporary;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn a_report_is_its_owners_alone_and_nothing_is_written_over() {
        let folder = temporary("bundle");
        let mode = |path: PathBuf| fs::metadata(path).unwrap().mode() & 0o777;
        let report = || {
            let mut bundle = Bundle::new("notvm-report-x").unwrap();
            bundle.add("summary.txt", b"all well").unwrap();
            bundle.add("machine/log.txt", b"a line").unwrap();
            fs::write(bundle.path("machine/screen.png").unwrap(), "picture").unwrap();
            assert!(bundle.take("machine/screen.png").unwrap());
            assert!(!bundle.take("machine/none.png").unwrap());
            assert_eq!(bundle.files(), ["summary.txt", "machine/log.txt", "machine/screen.png"]);
            bundle
        };

        let out = folder.join("new/as-folder");
        let bundle = report();
        let temporary = bundle.outer.clone();
        assert_eq!(mode(temporary.clone()), 0o700);
        bundle.finish(&out).unwrap();
        assert!(!temporary.exists());
        assert_eq!((mode(out.clone()), mode(out.join("machine"))), (0o700, 0o700));
        for file in ["summary.txt", "machine/log.txt", "machine/screen.png"] {
            assert_eq!(mode(out.join(file)), 0o600, "{file}");
        }
        assert!(report().finish(&out).unwrap_err().ends_with("is there already"));

        let zip = folder.join("r.zip");
        report().finish(&zip).unwrap();
        assert_eq!(mode(zip.clone()), 0o600);
        assert!(report().finish(&zip).unwrap_err().ends_with("is there already"));
        let unpacked = folder.join("unpacked");
        let args = ["-x", "-k", &zip.to_string_lossy(), &unpacked.to_string_lossy()];
        assert!(matches!(facts::run("/usr/bin/ditto", &args, Duration::from_secs(60), 1 << 10), Some((Some(0), _))));
        assert_eq!(fs::read_to_string(unpacked.join("notvm-report-x/machine/log.txt")).unwrap(), "a line");

        let copied = folder.join("copied");
        copy(&out, &copied).unwrap();
        assert_eq!(mode(copied.join("machine/log.txt")), 0o600);
        assert!(copy(&out, &copied).is_err());
        fs::remove_dir_all(folder).unwrap();
    }
}
