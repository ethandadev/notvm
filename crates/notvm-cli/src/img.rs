//! `notvm img`: make, convert, import and describe disk images.
use crate::password;
use crate::snapshot;
use crate::suspend;
use notvm_core::boot::NVRAM_SIZE;
use notvm_core::smbios::HardwareProfile;
use notvm_devices::encrypted::{self, is_encrypted};
use notvm_devices::image::{self, Lock};
use notvm_devices::import::{self, Foreign, Format};
use notvm_devices::sealed;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub const USAGE: &str = "usage: notvm img create <new.ndisk> [--size <GB>] [--backing <disk>]
       notvm img create --encrypt <new.nenc> [--size <GB>]
       notvm img convert <disk> <new disk>    (raw or .ndisk, by their names; reads .qcow2, .vmdk, .vdi, .vhd and .vhdx too)
       notvm img import <image> <new disk>    (qcow2, VMDK, VDI, VHD, VHDX or raw, whatever the file is called;
                                              --alone: not if the image reads another file)
       notvm img needs <image>                (the other files it reads, each ended by a NUL)
       notvm img info <disk>
       notvm img passwd <disk.nenc>           (change the password)
       (a new disk named .nenc is encrypted; --password-stdin or --password-keychain <account> say where a
       password comes from, rather than the terminal)
       notvm img grow <disk> <GB>             (while no machine uses it; then grow the partition in the guest)";

/// Hold `disk` so that no machine writes to it while it is read.
fn hold(disk: &Path) -> io::Result<File> {
    let file = File::open(disk).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", disk.display())))?;
    file.try_lock_shared().map_err(|_| io::Error::other(format!("{} is in use by a machine", disk.display())))?;
    Ok(file)
}

/// Only raw and `.ndisk` disks are worked on where they are.
fn our_own(disk: &Path) -> io::Result<()> {
    if is_encrypted(disk) {
        return Ok(());
    }
    if !import::named(disk) {
        // Called a raw disk, but it may hold another program's image.
        return if image::is_cow(disk) { Ok(()) } else { import::refuse_at_start(disk, None, None, false).map(|_| ()) };
    }
    Err(io::Error::other(format!(
        "{} is not a raw or .ndisk disk; make one of it first with `notvm img import`",
        disk.display()
    )))
}

/// How a new image at `top` is to name the image underneath: by a name relative to the folder of `top` when the one is
/// beside the other or below it, so that they can be moved together. Otherwise by its whole path, which `image::create`
/// accepts only inside notvm's library folder.
fn backing_name(top: &Path, under: &Path) -> io::Result<PathBuf> {
    let directory = match top.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.canonicalize()?,
        _ => Path::new(".").canonicalize()?,
    };
    let under = under.canonicalize()?;
    Ok(match under.strip_prefix(&directory) {
        Ok(relative) if !relative.as_os_str().is_empty() => relative.to_path_buf(),
        _ => under,
    })
}

/// How the passwords of one command are come by.
#[derive(Clone, Default)]
struct Passwords {
    from: password::From,
    /// Outside tests, as many as take about a second.
    rounds: Option<u32>,
}

impl Passwords {
    fn rounds(&self) -> u32 {
        self.rounds.unwrap_or_else(encrypted::rounds)
    }

    /// The key of the disk at `from`, if it is an encrypted one.
    fn key_of(&self, from: &Path) -> io::Result<Option<encrypted::DataKey>> {
        if !is_encrypted(from) {
            return Ok(None);
        }
        let file = File::open(from)?;
        // Said before the password is asked for, if the file is no such disk.
        encrypted::size_of(&file).map_err(|e| about(from, e))?;
        encrypted::unlock(&file, &self.from.existing()?).map(Some).map_err(|e| about(from, e))
    }

    /// The password for a new disk at `to`, if its name makes it an encrypted one.
    fn new_for(&self, to: &Path) -> io::Result<Option<encrypted::DataKey>> {
        if !is_encrypted(to) {
            return Ok(None);
        }
        // Before anything is typed.
        if to.exists() {
            return Err(io::Error::other(format!("{} already exists", to.display())));
        }
        self.from.new_password().map(Some)
    }
}

fn create(new: &Path, size: Option<u64>, backing: Option<&Path>) -> io::Result<()> {
    // As large as the disk a machine is told it has, unless asked otherwise.
    let usual = HardwareProfile::default().disk_bytes;
    if is_encrypted(new) {
        return Err(io::Error::other("an encrypted disk is made with `notvm img create --encrypt`"));
    }
    match backing {
        // A machine of its own from the start: its serial numbers are drawn now and kept.
        None => image::create(new, size.unwrap_or(usual), None)
            .and_then(|()| crate::stealth::mark_new(new, crate::stealth::newest(None))),
        Some(under) => {
            if is_encrypted(under) {
                return Err(io::Error::other("nothing can be put on top of an encrypted disk"));
            }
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

fn create_encrypted(new: &Path, size: Option<u64>, passwords: &Passwords) -> io::Result<()> {
    if !is_encrypted(new) {
        return Err(io::Error::other("the name of an encrypted disk ends in .nenc"));
    }
    snapshot::unused_state(new)?;
    let password = passwords.new_for(new)?.expect("an encrypted disk");
    let size = size.unwrap_or(HardwareProfile::default().disk_bytes);
    encrypted::create(new, size, &password, passwords.rounds())?;
    crate::stealth::mark_new(new, crate::stealth::newest(None))
}

fn convert(from: &Path, to: &Path, passwords: &Passwords) -> io::Result<()> {
    if import::named(from) {
        return import(from, to, false, passwords);
    }
    our_own(to)?;
    if !image::is_cow(from) && !is_encrypted(from) {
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
    // The old password first, then the new one.
    let key = passwords.key_of(from)?;
    let password = passwords.new_for(to)?;
    let lock = password.as_deref().map(|password| Lock { password, rounds: passwords.rounds() });
    with_state((from, key.as_ref()), (to, password.as_deref()), |new| {
        image::convert_keyed(from, key.as_ref(), new, HardwareProfile::default().disk_bytes, lock)
    })?;
    note_plaintext(from, to);
    Ok(())
}

/// Make the new disk at `to` with `make`, and give it the variables, TPM, fingerprint templates and identity of the
/// machine at `from`. What
/// an encrypted disk's key sealed only that key opens, and an encrypted disk takes nothing in the clear: both are
/// sealed or opened on the way, and never written as they are first. The disk has its name only once they are beside
/// it. `from` comes with its key if it is encrypted, `to` with its password.
fn with_state(
    from: (&Path, Option<&encrypted::DataKey>),
    to: (&Path, Option<&[u8]>),
    make: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let ((from, from_key), (to, password)) = (from, to);
    if !is_encrypted(from) && !is_encrypted(to) {
        make(to)?;
        return snapshot::carry_state(from, to);
    }
    if to.exists() {
        return Err(io::Error::other(format!("{} already exists", to.display())));
    }
    // Under another name, with the ending that says its kind.
    let mut name = std::ffi::OsString::from(".making-");
    name.push(to.file_name().ok_or_else(|| io::Error::other(format!("{} is not a file", to.display())))?);
    let new = to.with_file_name(name);
    // Left by a run that was stopped.
    let _ = fs::remove_file(&new);
    let beside = |disk: &Path, kind: &str| {
        let mut name = disk.as_os_str().to_owned();
        name.push(format!(".{kind}"));
        PathBuf::from(name)
    };
    let done = make(&new).and_then(|()| {
        snapshot::carry_kinds(from, to, &["identity"])?;
        let to_key = match password {
            Some(password) => Some(encrypted::unlock(&File::open(&new)?, password).map_err(|e| about(to, e))?),
            None => None,
        };
        let old = ["nvram", "tpm", "fingerprint"].map(|kind| beside(from, kind));
        let kept = ["nvram", "tpm", "fingerprint"].map(|kind| beside(to, kind));
        sealed::carry(
            (old.each_ref().map(PathBuf::as_path), from_key),
            (kept.each_ref().map(PathBuf::as_path), to_key.as_ref()),
            NVRAM_SIZE as usize,
        )?;
        fs::rename(&new, to)
    });
    done.inspect_err(|_| {
        // None of these was there before: `unused_state` saw to that.
        let _ = fs::remove_file(&new);
        snapshot::STATE.iter().for_each(|kind| drop(fs::remove_file(beside(to, kind))));
    })
}

/// Nothing is removed: say what is still there in the clear.
fn note_plaintext(from: &Path, to: &Path) {
    if is_encrypted(to) && !is_encrypted(from) {
        eprintln!(
            "notvm: note: {} is still there, not encrypted, and so are any .nvram, .tpm and .fingerprint files (see \
             docs/encryption.md)",
            from.display()
        );
    }
}

/// `e`, saying which file it is about if it does not already.
fn about(path: &Path, e: io::Error) -> io::Error {
    let (said, path) = (e.to_string(), path.display().to_string());
    if said.contains(&path) {
        return e;
    }
    io::Error::new(e.kind(), format!("{path}: {said}"))
}

/// Say which other files are read for an image, which names them itself.
fn say_others(image: &Path, source: &Foreign) {
    for other in source.others() {
        eprintln!("notvm: note: also reading {}, which {} needs", other.display(), image.display());
    }
}

/// The files an image reads besides itself, each ended by a NUL, which no name holds, for the app to ask about before
/// it has the image imported.
fn needed(image: &Path) -> io::Result<Vec<u8>> {
    let mut names = Vec::new();
    if is_encrypted(image) {
        return Ok(names);
    }
    for other in Foreign::open(image).map_err(|e| about(image, e))?.others() {
        names.extend_from_slice(other.as_os_str().as_encoded_bytes());
        names.push(0);
    }
    Ok(names)
}

/// Copy the disk in another program's image (or a raw one) into a new raw or `.ndisk` disk.
fn import(from: &Path, to: &Path, alone: bool, passwords: &Passwords) -> io::Result<()> {
    // One of notvm's own, which only its key reads.
    if is_encrypted(from) {
        return convert(from, to, passwords);
    }
    // Holds the image, and the parts of it, until the copy is done.
    let source = if alone { Foreign::open_alone(from) } else { Foreign::open(from) }.map_err(|e| about(from, e))?;
    say_others(from, &source);
    snapshot::unused_state(to)?;
    let password = passwords.new_for(to)?;
    let lock = password.as_deref().map(|password| Lock { password, rounds: passwords.rounds() });
    let copy =
        |new: &Path| source.copy_locked(new, HardwareProfile::default().disk_bytes, lock).map_err(|e| about(from, e));
    match source.format() {
        // A raw disk may be one of notvm's machines', with its UEFI variables and TPM beside it. Nothing beside
        // another program's image is one of those.
        Format::Raw => with_state((from, None), (to, password.as_deref()), copy)?,
        // So may a raw disk that only ends like a fixed VHD.
        _ if source.known_by_footer() => with_state((from, None), (to, password.as_deref()), copy)?,
        Format::Qcow2 | Format::Vmdk | Format::Vdi | Format::Vhd | Format::Vhdx => copy(to)?,
    }
    note_plaintext(from, to);
    Ok(())
}

fn describe(disk: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    if import::named(disk) {
        let source = Foreign::open(disk).map_err(|e| about(disk, e))?;
        say_others(disk, &source);
        println!("format:   {}", source.format().name());
        println!("size:     {:.1} GB", source.size() as f64 / 1e9);
        println!("takes up: {:.1} GB", std::fs::metadata(disk)?.blocks() as f64 * 512.0 / 1e9);
        return Ok(());
    }
    let info = image::info(disk)?;
    let format = match () {
        _ if is_encrypted(disk) => "notvm encrypted (the size is the header's word, not checked without the password)",
        _ if image::is_cow(disk) => "notvm copy-on-write",
        _ => "raw",
    };
    println!("format:   {format}");
    println!("size:     {:.1} GB", info.size as f64 / 1e9);
    println!("takes up: {:.1} GB", std::fs::metadata(disk)?.blocks() as f64 * 512.0 / 1e9);
    if let Some(under) = info.backing {
        println!("on top of: {}", under.display());
    }
    Ok(())
}

/// Make the disk hold `gigabytes`, raw or `.ndisk`. Only bigger: what is on it stays where it is.
fn grow(disk: &Path, gigabytes: &str, passwords: &Passwords) -> io::Result<()> {
    let size = gigabytes
        .parse::<u64>()
        .ok()
        .and_then(|g| g.checked_mul(1_000_000_000))
        .ok_or_else(|| io::Error::other(format!("{gigabytes}: not a number of gigabytes")))?;
    our_own(disk)?;
    let file = writable(disk)?;
    if is_encrypted(disk) {
        return encrypted::grow(&file, size, &passwords.from.existing()?, passwords.rounds())
            .map_err(|e| about(disk, e));
    }
    if image::is_cow(disk) {
        return image::grow(&file, size);
    }
    if size <= file.metadata()?.len() {
        return Err(io::Error::other("a disk can only be made bigger"));
    }
    file.set_len(size)
}

/// `disk`, open for writing, held by nobody else and with no machine suspended on it.
fn writable(disk: &Path) -> io::Result<File> {
    let file = File::options()
        .read(true)
        .write(true)
        .open(disk)
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", disk.display())))?;
    file.try_lock().map_err(|_| io::Error::other(format!("{} is in use by a machine", disk.display())))?;
    // A machine does not resume on a disk that has changed, and what was not saved in it would be lost.
    if fs::symlink_metadata(suspend::file_of(disk)).is_ok() {
        return Err(io::Error::other(format!(
            "the machine on {} is suspended, and would not resume after this: start it and shut it down first",
            disk.display()
        )));
    }
    Ok(file)
}

fn change_password(disk: &Path, passwords: &Passwords) -> io::Result<()> {
    if !is_encrypted(disk) {
        return Err(io::Error::other("only an encrypted disk (.nenc) has a password"));
    }
    let file = writable(disk)?;
    encrypted::size_of(&file).map_err(|e| about(disk, e))?;
    let old = passwords.from.existing()?;
    // A wrong one is said before a new one is asked for.
    encrypted::unlock(&file, &old).map_err(|e| about(disk, e))?;
    let new = passwords.from.new_password()?;
    encrypted::change_password(&file, &old, &new, passwords.rounds()).map_err(|e| about(disk, e))?;
    eprintln!("notvm: the password is changed; copies and snapshots made before still open with the old one");
    Ok(())
}

/// Take out the options that say where passwords come from, wherever they are.
fn password_options<'a>(args: &[&'a str]) -> Option<(Passwords, Vec<&'a str>)> {
    let mut passwords = Passwords::default();
    let mut rest = Vec::new();
    let mut words = args.iter();
    while let Some(&word) = words.next() {
        match word {
            "--password-stdin" => passwords.from = password::From::Stdin,
            "--password-keychain" => passwords.from = password::From::Keychain(words.next()?.to_string()),
            _ => rest.push(word),
        }
    }
    Some((passwords, rest))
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
    let Some((passwords, args)) = password_options(&args) else { usage() };
    let done = match &args[..] {
        ["create", "--encrypt", new, rest @ ..] | ["create", new, "--encrypt", rest @ ..] => {
            let Some((size, None)) = options(rest) else { usage() };
            create_encrypted(Path::new(new), size, &passwords)
        }
        ["create", new, rest @ ..] => {
            let Some((size, backing)) = options(rest) else { usage() };
            create(Path::new(new), size, backing.map(Path::new))
        }
        ["convert", from, to] => convert(Path::new(from), Path::new(to), &passwords),
        ["import", from, to] => import(Path::new(from), Path::new(to), false, &passwords),
        ["import", "--alone", from, to] => import(Path::new(from), Path::new(to), true, &passwords),
        ["needs", image] => needed(Path::new(image)).and_then(|names| io::stdout().write_all(&names)),
        ["passwd", disk] => change_password(Path::new(disk), &passwords),
        ["info", disk] => describe(Path::new(disk)),
        ["grow", disk, gigabytes] => grow(Path::new(disk), gigabytes, &passwords),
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
    fn a_disk_made_here_gets_its_own_identity_and_one_on_another_does_not() {
        let dir = std::env::temp_dir().join(format!("notvm-img-id-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (plain, over) = (dir.join("a.ndisk"), dir.join("b.ndisk"));
        create(&plain, Some(1 << 20), None).unwrap();
        let text = fs::read_to_string(dir.join("a.ndisk.identity")).unwrap();
        assert!(
            matches!(crate::stealth::parse(&text), Some(w) if w.marked && w.hardware == crate::stealth::newest(None))
        );
        create(&over, Some(1 << 20), Some(&plain)).unwrap();
        // It carries what is underneath it, which is the same machine, so it has the same identity.
        assert_eq!(fs::read(dir.join("b.ndisk.identity")).unwrap(), fs::read(dir.join("a.ndisk.identity")).unwrap());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_disk_known_as_a_vhd_by_its_footer_alone_comes_with_what_is_beside_it() {
        let dir = std::env::temp_dir().join(format!("notvm-img-footer-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut footer = [0u8; 512];
        footer[..8].copy_from_slice(b"conectix");
        footer[16..24].copy_from_slice(&u64::MAX.to_be_bytes());
        footer[48..56].copy_from_slice(&(1u64 << 20).to_be_bytes());
        footer[60..64].copy_from_slice(&2u32.to_be_bytes());
        let sum = !footer.iter().map(|&b| u32::from(b)).sum::<u32>();
        footer[64..68].copy_from_slice(&sum.to_be_bytes());
        for (name, state) in [("a.img", true), ("b.vhd", false)] {
            let (from, to) = (dir.join(name), dir.join(format!("{name}.new.img")));
            fs::write(&from, [&vec![1u8; 1 << 20][..], &footer].concat()).unwrap();
            fs::write(dir.join(format!("{name}.nvram")), b"variables").unwrap();
            import(&from, &to, false, &Passwords::default()).unwrap();
            assert_eq!(fs::read(&to).unwrap(), vec![1u8; 1 << 20]);
            assert_eq!(dir.join(format!("{name}.new.img.nvram")).exists(), state, "{name}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_names_an_image_needs_are_ended_by_a_nul_each() {
        let dir = std::env::temp_dir().join(format!("notvm-img-needs-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("d-flat.vmdk"), [1u8; 2048]).unwrap();
        let text = "# Disk DescriptorFile\nversion=1\nCID=fffffffe\nparentCID=ffffffff\n\
                    createType=\"vmfs\"\nRW 4 VMFS \"d-flat.vmdk\"\n";
        fs::write(dir.join("d.vmdk"), text).unwrap();
        let mut wanted = dir.join("d-flat.vmdk").into_os_string().into_encoded_bytes();
        wanted.push(0);
        assert_eq!(needed(&dir.join("d.vmdk")).unwrap(), wanted);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_imported_or_converted_machine_keeps_variables_and_a_tpm_that_its_disk_opens() {
        let dir = std::env::temp_dir().join(format!("notvm-img-carry-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (plain, one, two, back) = (dir.join("a.img"), dir.join("b.nenc"), dir.join("c.nenc"), dir.join("d.img"));
        fs::write(&plain, vec![0u8; 1 << 20]).unwrap();
        fs::write(dir.join("a.img.nvram"), b"variables").unwrap();
        fs::write(dir.join("a.img.tpm"), b"tpm state").unwrap();
        fs::write(dir.join("a.img.fingerprint"), b"4300\n").unwrap();
        let passwords = Passwords { from: password::From::Given(b"a password".to_vec()), rounds: Some(1000) };
        let state = |disk: &str| {
            let file = File::open(dir.join(disk)).unwrap();
            let key = encrypted::unlock(&file, b"a password").unwrap();
            let opened = ["opened.nvram", "opened.tpm", "opened.fingerprint"].map(|name| dir.join(name));
            let files = ["nvram", "tpm", "fingerprint"].map(|kind| dir.join(format!("{disk}.{kind}")));
            assert!(files.iter().all(|f| sealed::is_sealed(&fs::read(f).unwrap())), "{disk}");
            let from = files.each_ref().map(PathBuf::as_path);
            let to = opened.each_ref().map(PathBuf::as_path);
            sealed::carry((from, Some(&key)), (to, None), NVRAM_SIZE as usize).unwrap();
            assert_eq!(fs::read(&opened[2]).unwrap(), b"4300\n", "{disk}");
            (fs::read(&opened[0]).unwrap()[..9].to_vec(), fs::read(&opened[1]).unwrap())
        };
        let expected = (b"variables".to_vec(), b"tpm state".to_vec());
        import(&plain, &one, false, &passwords).unwrap();
        assert_eq!(state("b.nenc"), expected);
        convert(&one, &two, &passwords).unwrap();
        assert_eq!(state("c.nenc"), expected);
        convert(&two, &back, &passwords).unwrap();
        assert_eq!(&fs::read(dir.join("d.img.nvram")).unwrap()[..9], b"variables");
        assert_eq!(fs::read(dir.join("d.img.tpm")).unwrap(), b"tpm state");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A conversion that fails after the variables were sealed leaves no disk, and nothing of the source's state as
    /// it was: it is never copied to the new disk's side as it is.
    #[test]
    fn a_conversion_that_fails_leaves_nothing_beside_the_new_disk() {
        let dir = std::env::temp_dir().join(format!("notvm-img-fails-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let plain = dir.join("a.img");
        fs::write(&plain, vec![0u8; 1 << 20]).unwrap();
        fs::write(dir.join("a.img.nvram"), b"variables").unwrap();
        // Sealed, beside a disk that is not encrypted: refused.
        fs::write(dir.join("a.img.tpm"), b"NOTVMSLD and no key").unwrap();
        fs::write(dir.join("a.img.identity"), b"who").unwrap();
        let passwords = Passwords { from: password::From::Given(b"a password".to_vec()), rounds: Some(1000) };
        assert!(import(&plain, &dir.join("b.nenc"), false, &passwords).is_err());
        let mut left: Vec<_> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, ["a.img", "a.img.identity", "a.img.nvram", "a.img.tpm"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_disk_that_a_machine_is_suspended_on_is_left_as_it_is() {
        let dir = std::env::temp_dir().join(format!("notvm-img-suspended-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let passwords = Passwords { from: password::From::Given(b"a password".to_vec()), rounds: Some(1000) };
        let (plain, sealed) = (dir.join("a.img"), dir.join("b.nenc"));
        fs::write(&plain, [7; 4096]).unwrap();
        create_encrypted(&sealed, Some(1 << 20), &passwords).unwrap();
        for disk in [&plain, &sealed] {
            let before = fs::read(disk).unwrap();
            fs::write(suspend::file_of(disk), b"a state").unwrap();
            let said = grow(disk, "1", &passwords).unwrap_err().to_string();
            assert!(said.contains("is suspended"), "{said}");
            assert!(fs::read(disk).unwrap() == before);
        }
        let before = fs::read(&sealed).unwrap();
        assert!(change_password(&sealed, &passwords).unwrap_err().to_string().contains("is suspended"));
        assert!(fs::read(&sealed).unwrap() == before);
        // Resumed and shut down.
        fs::remove_file(suspend::file_of(&sealed)).unwrap();
        change_password(&sealed, &passwords).unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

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
        assert!(convert(&under, &dir.join("converted.ndisk"), &Passwords::default()).is_err());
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
        assert!(grow(&other, "1", &Passwords::default()).is_err());
        assert!(create(&dir.join("over.ndisk"), None, Some(&other)).is_err());
        assert!(convert(&other, &dir.join("new.img"), &Passwords::default()).is_err());
        let raw = dir.join("raw.img");
        fs::write(&raw, vec![1u8; 4096]).unwrap();
        assert!(convert(&raw, &dir.join("new.vmdk"), &Passwords::default()).is_err());
        assert!(import(&raw, &dir.join("new.vmdk"), false, &Passwords::default()).is_err());
        assert_eq!(fs::metadata(&other).unwrap().len(), 4096);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        import(&raw, &dir.join("new.img"), false, &Passwords::default()).unwrap();
        assert_eq!(fs::read(dir.join("new.img")).unwrap(), vec![1u8; 4096]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_password_options_are_taken_wherever_they_stand() {
        let args = ["import", "--password-keychain", "work", "a.img", "a.nenc"];
        let (passwords, rest) = password_options(&args).unwrap();
        assert_eq!(passwords.from, password::From::Keychain("work".into()));
        assert_eq!(rest, ["import", "a.img", "a.nenc"]);
        assert_eq!(password_options(&["x", "--password-stdin"]).unwrap().0.from, password::From::Stdin);
        assert!(password_options(&["--password-keychain"]).is_none());
    }

    #[test]
    fn an_encrypted_disk_is_only_made_and_read_as_one() {
        let dir = std::env::temp_dir().join(format!("notvm-img-sealed-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (sealed, raw) = (dir.join("a.nenc"), dir.join("a.img"));
        fs::write(&raw, vec![1u8; 4096]).unwrap();
        encrypted::create(&sealed, 1 << 20, b"a password", 1000).unwrap();
        let ask = Passwords::default();
        assert!(create(&dir.join("new.nenc"), None, None).is_err(), "--encrypt has to be said");
        assert!(create_encrypted(&dir.join("new.img"), None, &ask).is_err());
        assert!(create_encrypted(&sealed, None, &ask).is_err(), "nothing is made over a disk");
        assert!(create(&dir.join("over.ndisk"), None, Some(&sealed)).is_err());
        assert!(change_password(&raw, &ask).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        describe(&sealed).unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }
}
