//! `--stealth`: leave out or change what tells a guest that it is not on a machine of its own.
//!
//! A machine that has run is kept as it was made, as are its saved states: only a disk that is new gets the hidden
//! hardware without `--stealth`. See `docs/stealth.md`.
use notvm_core::smbios::Draw;
use notvm_net::nat::Lan;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

fn random() -> u64 {
    let mut bytes = [0u8; 8];
    // SAFETY: room for as much as is asked for.
    unsafe { libc::getentropy(bytes.as_mut_ptr().cast(), bytes.len()) };
    u64::from_le_bytes(bytes)
}

/// The mark in `<disk>.identity`, after the seed, of a machine made with the hidden hardware by default: the drawn
/// serial numbers, and the chipset IDs that `--stealth` also gives. A file without it (every one made before) is a
/// machine that is shown them only with `--stealth`, as it always was.
const MARK: &str = "default";

/// What a machine is shown that is its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Own {
    /// What its serial numbers, UUID and addresses are drawn from.
    pub seed: u64,
    /// Whether it also has the Intel host bridge and display function and the chipset's USB and audio IDs.
    pub chipset: bool,
}

fn file_of(disk: &Path) -> std::path::PathBuf {
    let mut name = disk.as_os_str().to_owned();
    name.push(".identity");
    name.into()
}

/// The seed in the text of an identity file, and whether it carries the mark.
pub fn parse(text: &str) -> Option<(u64, bool)> {
    let mut lines = text.lines();
    let seed = u64::from_str_radix(lines.next()?.trim(), 16).ok()?;
    Some((seed, lines.any(|line| line.trim() == MARK)))
}

/// Whether nothing has ever run on `disk`: no state kept beside it, and a plain raw image with nothing written. Only
/// then is a disk without an identity file a new machine; every other is one that has been running with the fixed
/// default identity, which Windows' activation and others may be tied to, so it keeps it. Any doubt says no.
fn is_new(disk: &Path) -> bool {
    use std::os::unix::io::AsRawFd;
    if ["nvram", "tpm", "suspend", "snapshots"].iter().any(|kind| {
        let mut name = disk.as_os_str().to_owned();
        name.push(".");
        name.push(kind);
        fs::symlink_metadata(&name).is_ok()
    }) {
        return false;
    }
    if notvm_devices::image::is_cow(disk) || notvm_devices::encrypted::is_encrypted(disk) {
        return false;
    }
    let Ok(file) = File::open(disk) else { return false };
    let Ok(length) = file.metadata().map(|m| m.len()) else { return false };
    // SAFETY: a file descriptor that is ours, and no memory.
    let data = unsafe { libc::lseek(file.as_raw_fd(), 0, libc::SEEK_DATA) };
    if data < 0 {
        // Nothing but a hole to the end, which is what a sparse file that was never written reads as.
        return io::Error::last_os_error().raw_os_error() == Some(libc::ENXIO) || length == 0;
    }
    // A file system that does not tell holes from data answers 0 for a file that has any length; a file of data is
    // not new.
    length == 0
}

/// Write the identity of a disk that has just been made, with the mark: its own serial numbers from the first start.
/// One that is there already is left as it is.
pub fn mark_new(disk: &Path) -> io::Result<()> {
    match File::options().write(true).create_new(true).open(file_of(disk)) {
        Ok(mut file) => writeln!(file, "{:016x}\n{MARK}", random()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e),
    }
}

/// What the machine on `disk` is shown that is its own, kept beside the disk so that the guest finds the same machine
/// each time. With `stealth` it always has one (made now if it has none; with no disk to keep it by, a new one each
/// time). Without, only a machine made with it does: one whose file has the mark, or a disk nothing has ever run on,
/// which gets its file now. Every other disk gets `None`, and so the fixed default identity it has always had.
pub fn identity(disk: Option<&Path>, stealth: bool) -> io::Result<Option<Own>> {
    let Some(disk) = disk.filter(|d| d.is_file()) else {
        return Ok(stealth.then(|| Own { seed: random(), chipset: true }));
    };
    let name = file_of(disk);
    let damaged = || io::Error::other(format!("{} is damaged", name.display()));
    match fs::read_to_string(&name) {
        Ok(text) => match parse(&text) {
            Some((seed, marked)) => Ok((stealth || marked).then_some(Own { seed, chipset: stealth || marked })),
            None if stealth || text.lines().any(|line| line.trim() == MARK) => Err(damaged()),
            None => Ok(None),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if stealth {
                return seed_unmarked(&name).map(|seed| Some(Own { seed, chipset: true }));
            }
            if !is_new(disk) {
                return Ok(None);
            }
            // Where the disk is kept cannot be written to: it stays as it is, with the default identity.
            if mark_new(disk).is_err() {
                return Ok(None);
            }
            let text = fs::read_to_string(&name)?;
            parse(&text).map(|(seed, _)| Some(Own { seed, chipset: true })).ok_or_else(damaged)
        }
        Err(e) => Err(e),
    }
}

fn seed_unmarked(name: &Path) -> io::Result<u64> {
    match File::options().write(true).create_new(true).open(name) {
        Ok(mut file) => {
            let seed = random();
            writeln!(file, "{seed:016x}")?;
            Ok(seed)
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            let text = fs::read_to_string(name)?;
            parse(&text).map(|(seed, _)| seed).ok_or_else(|| io::Error::other(format!("{} is damaged", name.display())))
        }
        Err(e) => Err(e),
    }
}

/// Give the machine on `disk` another identity, if it has one of its own: a copy that boots afresh is not to say it
/// is the machine it was copied from. What it is shown besides the serial numbers (the mark) stays.
pub fn renew(disk: &Path) -> io::Result<()> {
    let name = file_of(disk);
    let marked = match fs::read_to_string(&name) {
        Ok(text) => parse(&text).is_some_and(|(_, marked)| marked),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let mut file = File::options().write(true).truncate(true).open(&name)?;
    writeln!(file, "{:016x}", random())?;
    if marked {
        writeln!(file, "{MARK}")?;
    }
    Ok(())
}

/// A home network of this machine's own: a router's address, its maker, the address it gave out, and its IPv6
/// network's global ID.
pub fn lan(seed: u64) -> Lan {
    let mut draw = Draw(!seed);
    let [a, b, c, subnet, host, ..] = draw.next().to_le_bytes();
    let [g0, g1, g2, g3, g4, ..] = draw.next().to_le_bytes();
    // TP-Link's. The third number stays clear of those that real routers come set to.
    Lan::private([0x50, 0xc7, 0xbf, a, b, c], 80 + subnet % 100, 20 + host % 200, [g0, g1, g2, g3, g4])
}

/// The option `--stealth` still refuses, if any: each is a virtio device that a guest sees is virtual. `--gpu` is not
/// among them. The person who asks for both has said the display adapter may show, and 3D needs it to be one.
pub fn refused(share: bool, balloon: bool) -> Option<&'static str> {
    [("--share", share), ("--balloon", balloon)].into_iter().find(|&(_, asked)| asked).map(|(flag, _)| flag)
}

/// What `--stealth --gpu` says at start, so nobody takes the machine for fully hidden: the one device that cannot be
/// disguised, and what a guest sees of it.
pub const GPU_NOTICE: &str = "notvm: --stealth with --gpu: the guest sees a virtio-gpu display adapter \
    (PCI 1af4:1050, as every virtio-gpu is). Everything else stays hidden";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stealth_refuses_the_virtio_devices_it_can_leave_out_but_not_the_gpu() {
        assert_eq!(refused(false, false), None);
        assert_eq!(refused(true, false), Some("--share"));
        assert_eq!(refused(false, true), Some("--balloon"));
        assert_eq!(refused(true, true), Some("--share"));
        assert!(GPU_NOTICE.contains("virtio-gpu") && !GPU_NOTICE.contains('\n'));
    }

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("notvm-stealth-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn identity_of(disk: &Path) -> std::path::PathBuf {
        file_of(disk)
    }

    #[test]
    fn a_disk_keeps_its_identity() {
        let dir = folder("keeps");
        let disk = dir.join("disk.img");
        fs::write(&disk, "a disk").unwrap();
        let first = identity(Some(&disk), true).unwrap().unwrap();
        assert_eq!(identity(Some(&disk), true).unwrap(), Some(first));
        let seed = first.seed;
        assert_eq!(lan(seed), lan(seed));
        assert_ne!(lan(seed), lan(seed ^ 1));
        // Over IPv6 too: a unique local network of its own, not the usual fd00:a::/64.
        let (router6, other) = (lan(seed).router6, lan(seed ^ 1).router6);
        assert_ne!(router6.segments()[..4], other.segments()[..4]);
        assert_eq!(router6.octets()[0], 0xfd);
        assert_ne!(router6.segments()[..4], notvm_net::nat::PREFIX6.segments()[..4]);
        let (a, b) = (identity(None, true).unwrap().unwrap(), identity(None, true).unwrap().unwrap());
        assert_ne!(a.seed, b.seed);
        assert_eq!(identity(None, false).unwrap(), None);
        fs::write(identity_of(&disk), "not a number").unwrap();
        assert!(identity(Some(&disk), true).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    /// The one that matters: a disk that was running before this, with no identity file, keeps the fixed default
    /// identity exactly, and nothing is written beside it.
    #[test]
    fn a_disk_that_already_exists_keeps_the_default_identity() {
        let dir = folder("existing");
        let disk = dir.join("disk.img");
        fs::write(&disk, vec![0x5a; 8192]).unwrap();
        assert_eq!(identity(Some(&disk), false).unwrap(), None);
        assert!(!identity_of(&disk).exists());
        // Empty, but something has run on it: the UEFI variables, the TPM, a suspended machine or snapshots.
        let blank = dir.join("blank.img");
        for kind in ["nvram", "tpm", "suspend", "snapshots"] {
            File::create(&blank).unwrap();
            let state = dir.join(format!("blank.img.{kind}"));
            fs::write(&state, "x").unwrap();
            assert_eq!(identity(Some(&blank), false).unwrap(), None, "{kind}");
            assert!(!identity_of(&blank).exists());
            fs::remove_file(state).unwrap();
        }
        // Another kind of image is told by its name and never taken for new.
        for name in ["a.ndisk", "a.nenc"] {
            File::create(dir.join(name)).unwrap();
            assert_eq!(identity(Some(&dir.join(name)), false).unwrap(), None);
        }
        // What the profile would be: untouched.
        let mut profile = notvm_core::smbios::HardwareProfile::default();
        let before = profile.clone();
        if let Some(own) = identity(Some(&disk), false).unwrap() {
            profile.personalize(own.seed);
        }
        assert_eq!(format!("{profile:?}"), format!("{before:?}"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_new_disk_draws_an_identity_once_and_keeps_it() {
        let dir = folder("new");
        let disk = dir.join("new.img");
        let file = File::create(&disk).unwrap();
        file.set_len(1 << 30).unwrap();
        let first = identity(Some(&disk), false).unwrap().expect("a disk nothing has run on is a new machine");
        assert!(first.chipset);
        assert_eq!(parse(&fs::read_to_string(identity_of(&disk)).unwrap()), Some((first.seed, true)));
        // Written to now, and started again: the same machine, whether or not it is asked to be hidden.
        fs::write(&disk, vec![1; 4096]).unwrap();
        assert_eq!(identity(Some(&disk), false).unwrap(), Some(first));
        assert_eq!(identity(Some(&disk), true).unwrap(), Some(first));
        // One that `img create` made has its file from the start.
        let made = dir.join("made.img");
        fs::write(&made, vec![1; 4096]).unwrap();
        mark_new(&made).unwrap();
        let own = identity(Some(&made), false).unwrap().unwrap();
        mark_new(&made).unwrap();
        assert_eq!(identity(Some(&made), false).unwrap(), Some(own));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_identity_made_by_stealth_alone_stays_stealths() {
        let dir = folder("old");
        let disk = dir.join("disk.img");
        fs::write(&disk, "data").unwrap();
        // As every file was made before the mark: a seed and nothing else.
        fs::write(identity_of(&disk), "00000000000000ab\n").unwrap();
        assert_eq!(identity(Some(&disk), false).unwrap(), None);
        assert_eq!(identity(Some(&disk), true).unwrap(), Some(Own { seed: 0xab, chipset: true }));
        assert_eq!(fs::read_to_string(identity_of(&disk)).unwrap(), "00000000000000ab\n");
        // A damaged file is only a complaint where it is used.
        fs::write(identity_of(&disk), "not a number").unwrap();
        assert_eq!(identity(Some(&disk), false).unwrap(), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_new_identity_keeps_what_the_machine_was_made_with() {
        let dir = folder("renew");
        let (marked, plain) = (dir.join("m.img"), dir.join("p.img"));
        fs::write(identity_of(&marked), "0000000000000001\ndefault\n").unwrap();
        fs::write(identity_of(&plain), "0000000000000001\n").unwrap();
        renew(&marked).unwrap();
        renew(&plain).unwrap();
        let (m, p) =
            (fs::read_to_string(identity_of(&marked)).unwrap(), fs::read_to_string(identity_of(&plain)).unwrap());
        assert!(matches!(parse(&m), Some((seed, true)) if seed != 1));
        assert!(matches!(parse(&p), Some((seed, false)) if seed != 1));
        renew(&dir.join("none.img")).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }
}
