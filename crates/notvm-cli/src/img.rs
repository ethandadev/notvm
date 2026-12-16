//! `notvm img`: make, convert, import and describe disk images.
use crate::snapshot;
use notvm_core::smbios::HardwareProfile;
use notvm_devices::image;
use notvm_devices::import::{self, Foreign, Format};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

const USAGE: &str = "usage: notvm img create <new.ndisk> [--size <GB>] [--backing <disk>]
       notvm img convert <disk> <new disk>    (raw or .ndisk, by their names; reads .qcow2 and .vmdk too)
       notvm img import <image> <new disk>    (qcow2, VMDK or raw, whatever the file is called)
       notvm img info <disk>
       notvm img grow <disk> <GB>             (while no machine uses it; then grow the partition in the guest)";

/// Hold `disk` so that no machine writes to it while it is read.
fn hold(disk: &Path) -> io::Result<File> {
    let file = File::open(disk).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", disk.display())))?;
    file.try_lock_shared().map_err(|_| io::Error::other(format!("{} is in use by a machine", disk.display())))?;
    Ok(file)
}

/// Only raw and `.ndisk` disks are worked on where they are.
fn our_own(disk: &Path) -> io::Result<()> {
    if !import::named(disk) {
        // Called a raw disk, but it may hold another program's image.
        return if image::is_cow(disk) { Ok(()) } else { import::refuse_packed(disk) };
    }
    Err(io::Error::other(format!(
        "{} is not a raw or .ndisk disk; make one of it first with `notvm img import`",
        disk.display()
    )))
}

/// How a new image at `top` is to name the image underneath: by name alone when the two are side by side, so that
/// they can be moved together.
fn backing_name(top: &Path, under: &Path) -> io::Result<PathBuf> {
    let directory = |p: &Path| match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.canonicalize(),
        _ => Path::new(".").canonicalize(),
    };
    let under = under.canonicalize()?;
    Ok(match under.file_name() {
        Some(name) if directory(top)? == directory(&under)? => name.into(),
        _ => under,
    })
}

fn create(new: &Path, size: Option<u64>, backing: Option<&Path>) -> io::Result<()> {
    // As large as the disk a machine is told it has, unless asked otherwise.
    let usual = HardwareProfile::default().disk_bytes;
    match backing {
        None => image::create(new, size.unwrap_or(usual), None),
        Some(under) => {
            our_own(under)?;
            let _held = hold(under)?;
            let size = size.unwrap_or(usual).max(image::info(under)?.size);
            snapshot::unused_state(new)?;
            image::create(new, size, Some(&backing_name(new, under)?))?;
            // The new machine starts with the UEFI variables and TPM of the one underneath.
            snapshot::carry_state(under, new)
        }
    }
}

fn convert(from: &Path, to: &Path) -> io::Result<()> {
    if import::named(from) {
        return import(from, to);
    }
    our_own(to)?;
    if !image::is_cow(from) {
        if let Some(format) = import::looks_like(from) {
            eprintln!(
                "notvm: note: {} looks like a {} image, and is copied byte for byte; `notvm img import` reads the \
                 disk in it",
                from.display(),
                format.name()
            );
        }
    }
    let _held = hold(from)?;
    snapshot::unused_state(to)?;
    image::convert(from, to, HardwareProfile::default().disk_bytes)?;
    snapshot::carry_state(from, to)
}

/// `e`, saying which file it is about if it does not already.
fn about(path: &Path, e: io::Error) -> io::Error {
    let (said, path) = (e.to_string(), path.display().to_string());
    if said.contains(&path) {
        return e;
    }
    io::Error::new(e.kind(), format!("{path}: {said}"))
}

/// Copy the disk in another program's image (or a raw one) into a new raw or `.ndisk` disk.
fn import(from: &Path, to: &Path) -> io::Result<()> {
    // Holds the image, and the parts of it, until the copy is done.
    let source = Foreign::open(from).map_err(|e| about(from, e))?;
    snapshot::unused_state(to)?;
    source.copy_to(to, HardwareProfile::default().disk_bytes).map_err(|e| about(from, e))?;
    match source.format() {
        // A raw disk may be one of notvm's machines', with its UEFI variables and TPM beside it. Nothing beside
        // another program's image is one of those.
        Format::Raw => snapshot::carry_state(from, to),
        Format::Qcow2 | Format::Vmdk => Ok(()),
    }
}

fn describe(disk: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    if import::named(disk) {
        let source = Foreign::open(disk).map_err(|e| about(disk, e))?;
        println!("format:   {}", source.format().name());
        println!("size:     {:.1} GB", source.size() as f64 / 1e9);
        println!("takes up: {:.1} GB", std::fs::metadata(disk)?.blocks() as f64 * 512.0 / 1e9);
        return Ok(());
    }
    let info = image::info(disk)?;
    println!("format:   {}", if image::is_cow(disk) { "notvm copy-on-write" } else { "raw" });
    println!("size:     {:.1} GB", info.size as f64 / 1e9);
    println!("takes up: {:.1} GB", std::fs::metadata(disk)?.blocks() as f64 * 512.0 / 1e9);
    if let Some(under) = info.backing {
        println!("on top of: {}", under.display());
    }
    Ok(())
}

/// Make the disk hold `gigabytes`, raw or `.ndisk`. Only bigger: what is on it stays where it is.
fn grow(disk: &Path, gigabytes: &str) -> io::Result<()> {
    let size = gigabytes
        .parse::<u64>()
        .ok()
        .and_then(|g| g.checked_mul(1_000_000_000))
        .ok_or_else(|| io::Error::other(format!("{gigabytes}: not a number of gigabytes")))?;
    our_own(disk)?;
    let file = File::options()
        .read(true)
        .write(true)
        .open(disk)
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", disk.display())))?;
    file.try_lock().map_err(|_| io::Error::other(format!("{} is in use by a machine", disk.display())))?;
    if image::is_cow(disk) {
        return image::grow(&file, size);
    }
    if size <= file.metadata()?.len() {
        return Err(io::Error::other("a disk can only be made bigger"));
    }
    file.set_len(size)
}

/// The options of `create`, after the new image's name.
fn options<'a>(mut rest: &[&'a str]) -> Option<(Option<u64>, Option<&'a str>)> {
    let (mut size, mut backing) = (None, None);
    loop {
        match rest {
            [] => return Some((size, backing)),
            ["--size", gigabytes, tail @ ..] => {
                size = Some(gigabytes.parse::<u64>().ok()?.checked_mul(1_000_000_000)?);
                rest = tail;
            }
            ["--backing", disk, tail @ ..] => {
                backing = Some(*disk);
                rest = tail;
            }
            _ => return None,
        }
    }
}

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}

pub fn command(args: &[String]) -> ! {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match &args[..] {
        ["create", new, rest @ ..] => {
            let Some((size, backing)) = options(rest) else { usage() };
            create(Path::new(new), size, backing.map(Path::new))
        }
        ["convert", from, to] => convert(Path::new(from), Path::new(to)),
        ["import", from, to] => import(Path::new(from), Path::new(to)),
        ["info", disk] => describe(Path::new(disk)),
        ["grow", disk, gigabytes] => grow(Path::new(disk), gigabytes),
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
    use std::fs;

    #[test]
    fn another_machines_tpm_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("notvm-img-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let under = dir.join("under.img");
        fs::write(&under, vec![0u8; 4096]).unwrap();
        // The disk that was here is gone, but its keys are not.
        for name in ["over.ndisk", "converted.ndisk"] {
            fs::write(dir.join(format!("{name}.tpm")), "someone's keys").unwrap();
        }
        assert!(create(&dir.join("over.ndisk"), Some(1 << 20), Some(&under)).is_err());
        assert!(convert(&under, &dir.join("converted.ndisk")).is_err());
        for name in ["over.ndisk", "converted.ndisk"] {
            assert!(!dir.join(name).exists());
            assert_eq!(fs::read_to_string(dir.join(format!("{name}.tpm"))).unwrap(), "someone's keys");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn another_programs_disk_is_not_worked_on_as_a_raw_one() {
        let dir = std::env::temp_dir().join(format!("notvm-img-foreign-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        // Not an image at all, whatever it is called.
        let other = dir.join("other.qcow2");
        fs::write(&other, vec![0u8; 4096]).unwrap();
        assert!(grow(&other, "1").is_err());
        assert!(create(&dir.join("over.ndisk"), None, Some(&other)).is_err());
        assert!(convert(&other, &dir.join("new.img")).is_err());
        let raw = dir.join("raw.img");
        fs::write(&raw, vec![1u8; 4096]).unwrap();
        assert!(convert(&raw, &dir.join("new.vmdk")).is_err());
        assert!(import(&raw, &dir.join("new.vmdk")).is_err());
        assert_eq!(fs::metadata(&other).unwrap().len(), 4096);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        import(&raw, &dir.join("new.img")).unwrap();
        assert_eq!(fs::read(dir.join("new.img")).unwrap(), vec![1u8; 4096]);
        fs::remove_dir_all(&dir).unwrap();
    }
}
