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

/// The key of the line that names the hardware revision (see `notvm_core::hardware`), after the seed. A file without
/// one (every file made before this line existed) is a machine with the hardware v0.9.0 showed.
const HARDWARE: &str = "hardware";

/// What a machine is shown that is its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Own {
    /// What its serial numbers, UUID and addresses are drawn from.
    pub seed: u64,
    /// Whether it also has the Intel host bridge and display function and the chipset's USB and audio IDs.
    pub chipset: bool,
    /// The hardware revision it is shown (`notvm_core::hardware`).
    pub hardware: u32,
}

/// What the text of an identity file says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Written {
    pub seed: u64,
    pub marked: bool,
    pub hardware: u32,
}

fn file_of(disk: &Path) -> std::path::PathBuf {
    let mut name = disk.as_os_str().to_owned();
    name.push(".identity");
    name.into()
}

/// The seed in the text of an identity file, whether it carries the mark, and its hardware revision: the number on
/// the line `hardware <n>`, [`notvm_core::hardware::V0_9`] where there is none or it is not a number, and no more than
/// the newest this version knows.
pub fn parse(text: &str) -> Option<Written> {
    let mut lines = text.lines();
    let seed = u64::from_str_radix(lines.next()?.trim(), 16).ok()?;
    let (mut marked, mut hardware) = (false, None);
    for line in lines {
        let line = line.trim();
        marked |= line == MARK;
        if hardware.is_none() {
            hardware = line.strip_prefix(HARDWARE).filter(|rest| rest.starts_with(char::is_whitespace)).map(|rest| {
                rest.trim()
                    .parse::<u32>()
                    .map_or(notvm_core::hardware::V0_9, |n| n.clamp(1, notvm_core::hardware::CURRENT))
            });
        }
    }
    Some(Written { seed, marked, hardware: hardware.unwrap_or(notvm_core::hardware::V0_9) })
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

/// The firmware a machine of revision `hardware` starts with where `given` was asked for, or why it cannot start.
pub fn firmware(given: &str, hardware: u32) -> Result<String, String> {
    use notvm_core::hardware::{firmware_for, FIRMWARE};
    match firmware_for(given.as_ref(), hardware) {
        Some(used) => Ok(used.into_os_string().into_string().unwrap_or_else(|_| given.into())),
        None => Err(format!(
            "this machine's own firmware, {FIRMWARE}, is missing in {}, and it is not started with another one. Every \
             release of notvm from 1.6 on has the file, and scripts/build-firmware.sh RELEASE laptop builds it",
            Path::new(given).parent().filter(|folder| *folder != Path::new("")).unwrap_or(Path::new(".")).display()
        )),
    }
}

/// The hardware revision of a machine made now: the newest whose firmware is there, beside the file `--firmware` names
/// if it is notvm's own, else where this program's are: in its app, or in the checkout it was built in.
pub fn newest(firmware: Option<&Path>) -> u32 {
    use notvm_core::hardware::{newest_with, FIRMWARE, OLDER_FIRMWARE};
    let ours = |given: &&Path| given.file_name().is_some_and(|name| name == OLDER_FIRMWARE || name == FIRMWARE);
    if let Some(given) = firmware.filter(ours) {
        return newest_with(given);
    }
    let program = std::env::current_exe().and_then(fs::canonicalize).unwrap_or_default();
    newest_beside(&program)
}

fn newest_beside(program: &Path) -> u32 {
    use notvm_core::hardware::{newest_with, OLDER_FIRMWARE, V1_5};
    let Some(folder) = program.parent() else { return V1_5 };
    let folders = ["../Resources", "../../artifacts"];
    folders.iter().map(|to| newest_with(&folder.join(to).join(OLDER_FIRMWARE))).max().unwrap_or(V1_5)
}

/// Write the identity of a disk that has just been made, with the mark: its own serial numbers from the first start, and
/// the revision `hardware`, which it keeps. One that is there already is left as it is.
pub fn mark_new(disk: &Path, hardware: u32) -> io::Result<()> {
    use notvm_core::hardware::{CURRENT, FIRMWARE};
    match File::options().write(true).create_new(true).open(file_of(disk)) {
        Ok(mut file) => {
            writeln!(file, "{:016x}\n{MARK}\n{HARDWARE} {hardware}", random())?;
            if hardware < CURRENT {
                eprintln!(
                    "notvm: this new machine gets hardware revision {hardware} and keeps it: {FIRMWARE}, the firmware of \
                     revision {CURRENT}, is not there"
                );
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e),
    }
}

/// What the machine on `disk` is shown that is its own, kept beside the disk so that the guest finds the same machine
/// each time. With `stealth` it always has one (made now if it has none; with no disk to keep it by, a new one each
/// time). Without, only a machine made with it does: one whose file has the mark, or a disk nothing has ever run on,
/// which gets its file now. Every other disk gets `None`, and so the fixed default identity it has always had.
/// `firmware` is what the machine is to start with, which a new one's hardware depends on ([`newest`]).
pub fn identity(disk: Option<&Path>, stealth: bool, firmware: Option<&Path>) -> io::Result<Option<Own>> {
    let Some(disk) = disk.filter(|d| d.is_file()) else {
        // Nothing kept, so nothing to keep as it was: the newest hardware.
        return Ok(stealth.then(|| Own { seed: random(), chipset: true, hardware: newest(firmware) }));
    };
    let name = file_of(disk);
    let damaged = || io::Error::other(format!("{} is damaged", name.display()));
    match fs::read_to_string(&name) {
        Ok(text) => match parse(&text) {
            Some(w) => Ok((stealth || w.marked).then_some(Own {
                seed: w.seed,
                chipset: stealth || w.marked,
                hardware: w.hardware,
            })),
            None if stealth || text.lines().any(|line| line.trim() == MARK) => Err(damaged()),
            None => Ok(None),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if stealth {
                // A machine that has run, or one nothing says is new: the hardware v0.9.0 showed.
                return seed_unmarked(&name)
                    .map(|seed| Some(Own { seed, chipset: true, hardware: notvm_core::hardware::V0_9 }));
            }
            if !is_new(disk) {
                return Ok(None);
            }
            // Where the disk is kept cannot be written to: it stays as it is, with the default identity.
            if mark_new(disk, newest(firmware)).is_err() {
                return Ok(None);
            }
            let text = fs::read_to_string(&name)?;
            parse(&text).map(|w| Some(Own { seed: w.seed, chipset: true, hardware: w.hardware })).ok_or_else(damaged)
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
            parse(&text).map(|w| w.seed).ok_or_else(|| io::Error::other(format!("{} is damaged", name.display())))
        }
        Err(e) => Err(e),
    }
}

/// Give the machine on `disk` another identity, if it has one of its own: a copy that boots afresh is not to say it
/// is the machine it was copied from. What it is shown besides the serial numbers (the mark, the hardware) stays.
pub fn renew(disk: &Path) -> io::Result<()> {
    let name = file_of(disk);
    let kept = match fs::read_to_string(&name) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let mut file = File::options().write(true).truncate(true).open(&name)?;
    writeln!(file, "{:016x}", random())?;
    if kept.is_some_and(|w| w.marked) {
        writeln!(file, "{MARK}")?;
    }
    // The same hardware: the system on the disk has its drivers for it.
    if let Some(w) = kept.filter(|w| w.hardware > notvm_core::hardware::V0_9) {
        writeln!(file, "{HARDWARE} {}", w.hardware)?;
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

    /// The firmware of the newest hardware, by its own name, so that what is built in this checkout does not matter.
    fn new() -> Option<&'static Path> {
        Some(Path::new(notvm_core::hardware::FIRMWARE))
    }

    /// Only a machine whose firmware is there is made with it, and none is ever started with another than its own.
    #[test]
    fn a_machine_is_made_for_the_firmware_there_is_and_keeps_to_it() {
        use notvm_core::hardware::{CURRENT, FIRMWARE, OLDER_FIRMWARE, V1_5};
        let dir = folder("firmware");
        let (old, new) = (dir.join(OLDER_FIRMWARE), dir.join(FIRMWARE));
        fs::write(&old, "old").unwrap();
        let given = old.to_str().unwrap();
        let blank = |name: &str| {
            let disk = dir.join(name);
            File::create(&disk).unwrap().set_len(1 << 30).unwrap();
            disk
        };
        let hardware = |disk: &Path| identity(Some(disk), false, Some(&old)).unwrap().unwrap().hardware;
        // Missing, and a new machine: the one before, for good, and it starts with the older file.
        let early = blank("early.img");
        assert_eq!(hardware(&early), V1_5);
        assert_eq!(firmware(given, V1_5).unwrap(), given);
        // There: a new machine is the newest, and starts with the newer file. The other stays what it is.
        fs::write(&new, "new").unwrap();
        let late = blank("late.img");
        assert_eq!((hardware(&late), hardware(&early)), (CURRENT, V1_5));
        assert_eq!(firmware(given, CURRENT).unwrap(), new.to_str().unwrap());
        assert_eq!(firmware(given, V1_5).unwrap(), given);
        // Missing, and a machine that has it: not started, and it stays what it is.
        fs::remove_file(&new).unwrap();
        assert_eq!(hardware(&late), CURRENT);
        let why = firmware(given, CURRENT).unwrap_err();
        assert!(why.contains(FIRMWARE) && why.contains(dir.to_str().unwrap()), "{why}");
        assert!(why.contains("release") && why.contains("scripts/build-firmware.sh") && !why.contains('\n'), "{why}");
        // A file that is not ours is taken as it is.
        assert_eq!(firmware("QEMU_EFI.fd", CURRENT).unwrap(), "QEMU_EFI.fd");
        fs::remove_dir_all(dir).unwrap();
    }

    /// What `img create` goes by, which is told of no firmware: the app's own, or the checkout's.
    #[test]
    fn a_disk_is_made_for_the_firmware_of_the_program_that_makes_it() {
        use notvm_core::hardware::{CURRENT, FIRMWARE, V1_5};
        let dir = folder("beside");
        for (program, firmware) in [("Contents/Helpers", "Contents/Resources"), ("target/release", "artifacts")] {
            fs::create_dir_all(dir.join(program)).unwrap();
            fs::create_dir_all(dir.join(firmware)).unwrap();
            let program = dir.join(program).join("notvm");
            assert_eq!(newest_beside(&program), V1_5);
            fs::write(dir.join(firmware).join(FIRMWARE), "new").unwrap();
            assert_eq!(newest_beside(&program), CURRENT);
        }
        fs::remove_dir_all(dir).unwrap();
    }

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
        let first = identity(Some(&disk), true, new()).unwrap().unwrap();
        assert_eq!(identity(Some(&disk), true, new()).unwrap(), Some(first));
        let seed = first.seed;
        assert_eq!(lan(seed), lan(seed));
        assert_ne!(lan(seed), lan(seed ^ 1));
        // Over IPv6 too: a unique local network of its own, not the usual fd00:a::/64.
        let (router6, other) = (lan(seed).router6, lan(seed ^ 1).router6);
        assert_ne!(router6.segments()[..4], other.segments()[..4]);
        assert_eq!(router6.octets()[0], 0xfd);
        assert_ne!(router6.segments()[..4], notvm_net::nat::PREFIX6.segments()[..4]);
        let (a, b) = (identity(None, true, new()).unwrap().unwrap(), identity(None, true, new()).unwrap().unwrap());
        assert_ne!(a.seed, b.seed);
        assert_eq!(identity(None, false, new()).unwrap(), None);
        fs::write(identity_of(&disk), "not a number").unwrap();
        assert!(identity(Some(&disk), true, new()).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    /// The one that matters: a disk that was running before this, with no identity file, keeps the fixed default
    /// identity exactly, and nothing is written beside it.
    #[test]
    fn a_disk_that_already_exists_keeps_the_default_identity() {
        let dir = folder("existing");
        let disk = dir.join("disk.img");
        fs::write(&disk, vec![0x5a; 8192]).unwrap();
        assert_eq!(identity(Some(&disk), false, new()).unwrap(), None);
        assert!(!identity_of(&disk).exists());
        // Empty, but something has run on it: the UEFI variables, the TPM, a suspended machine or snapshots.
        let blank = dir.join("blank.img");
        for kind in ["nvram", "tpm", "suspend", "snapshots"] {
            File::create(&blank).unwrap();
            let state = dir.join(format!("blank.img.{kind}"));
            fs::write(&state, "x").unwrap();
            assert_eq!(identity(Some(&blank), false, new()).unwrap(), None, "{kind}");
            assert!(!identity_of(&blank).exists());
            fs::remove_file(state).unwrap();
        }
        // Another kind of image is told by its name and never taken for new.
        for name in ["a.ndisk", "a.nenc"] {
            File::create(dir.join(name)).unwrap();
            assert_eq!(identity(Some(&dir.join(name)), false, new()).unwrap(), None);
        }
        // What the profile would be: untouched.
        let mut profile = notvm_core::smbios::HardwareProfile::default();
        let before = profile.clone();
        if let Some(own) = identity(Some(&disk), false, new()).unwrap() {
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
        let first = identity(Some(&disk), false, new()).unwrap().expect("a disk nothing has run on is a new machine");
        assert!(first.chipset);
        assert_eq!(
            parse(&fs::read_to_string(identity_of(&disk)).unwrap()),
            Some(Written { seed: first.seed, marked: true, hardware: notvm_core::hardware::CURRENT })
        );
        // Written to now, and started again: the same machine, whether or not it is asked to be hidden.
        fs::write(&disk, vec![1; 4096]).unwrap();
        assert_eq!(identity(Some(&disk), false, new()).unwrap(), Some(first));
        assert_eq!(identity(Some(&disk), true, new()).unwrap(), Some(first));
        // One that `img create` made has its file from the start.
        let made = dir.join("made.img");
        fs::write(&made, vec![1; 4096]).unwrap();
        mark_new(&made, notvm_core::hardware::CURRENT).unwrap();
        let own = identity(Some(&made), false, new()).unwrap().unwrap();
        mark_new(&made, notvm_core::hardware::CURRENT).unwrap();
        assert_eq!(identity(Some(&made), false, new()).unwrap(), Some(own));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_machine_made_by_an_earlier_release_keeps_its_hardware() {
        let dir = folder("earlier");
        let disk = dir.join("disk.img");
        fs::write(&disk, "data").unwrap();
        // 1.0, 1.1, 1.2, and 1.3 with 1.4.
        for hardware in [2, 3, 4, 5] {
            let text = format!("00000000000000ab\ndefault\nhardware {hardware}\n");
            fs::write(identity_of(&disk), &text).unwrap();
            assert_eq!(identity(Some(&disk), false, new()).unwrap(), Some(Own { seed: 0xab, chipset: true, hardware }));
            assert_eq!(fs::read_to_string(identity_of(&disk)).unwrap(), text);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_identity_made_by_stealth_alone_stays_stealths() {
        let dir = folder("old");
        let disk = dir.join("disk.img");
        fs::write(&disk, "data").unwrap();
        // As every file was made before the mark: a seed and nothing else.
        fs::write(identity_of(&disk), "00000000000000ab\n").unwrap();
        assert_eq!(identity(Some(&disk), false, new()).unwrap(), None);
        assert_eq!(
            identity(Some(&disk), true, new()).unwrap(),
            Some(Own { seed: 0xab, chipset: true, hardware: notvm_core::hardware::V0_9 })
        );
        assert_eq!(fs::read_to_string(identity_of(&disk)).unwrap(), "00000000000000ab\n");
        // A damaged file is only a complaint where it is used.
        fs::write(identity_of(&disk), "not a number").unwrap();
        assert_eq!(identity(Some(&disk), false, new()).unwrap(), None);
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
        assert!(matches!(parse(&m), Some(Written { seed, marked: true, .. }) if seed != 1));
        assert!(matches!(parse(&p), Some(Written { seed, marked: false, .. }) if seed != 1));
        renew(&dir.join("none.img")).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_hardware_revision_is_a_line_of_the_file_and_a_missing_one_is_what_v0_9_0_showed() {
        use notvm_core::hardware::{CURRENT, V0_9, V1_0};
        let of = |text: &str| parse(text).unwrap().hardware;
        // Every file made before the line existed.
        assert_eq!(of("00000000000000ab\n"), V0_9);
        assert_eq!(of("00000000000000ab\ndefault\n"), V0_9);
        assert_eq!(of("00000000000000ab\ndefault\nhardware 2\n"), V1_0);
        assert_eq!(of("00000000000000ab\nhardware 2"), V1_0);
        assert_eq!(of("00000000000000ab\n\nhardware   2  \ndefault\n"), V1_0);
        // Opting in by appending to a file that has no end of line works too.
        assert_eq!(of("00000000000000ab\ndefault\n\nhardware 2\n"), V1_0);
        // A newer version's number is the newest this one has; anything that is not a number, or is 0, the oldest.
        assert_eq!(of("00000000000000ab\nhardware 99\n"), CURRENT);
        assert_eq!(of("00000000000000ab\nhardware x\n"), V0_9);
        assert_eq!(of("00000000000000ab\nhardware 0\n"), V0_9);
        assert_eq!(of("00000000000000ab\nhardware\n"), V0_9);
        assert_eq!(of("00000000000000ab\nhardware2\n"), V0_9);
        // What a version without the line reads of one with it: the seed and the mark, as they were.
        assert_eq!(parse("00000000000000ab\ndefault\nhardware 2\n").map(|w| (w.seed, w.marked)), Some((0xab, true)));
    }

    #[test]
    fn a_machine_has_the_hardware_its_file_says_and_the_old_ones_that_of_v0_9_0() {
        use notvm_core::hardware::{CURRENT, V0_9, V1_0};
        let dir = folder("hardware");
        let disk = |name: &str, text: Option<&str>| {
            let disk = dir.join(name);
            fs::write(&disk, "data").unwrap();
            if let Some(text) = text {
                fs::write(identity_of(&disk), text).unwrap();
            }
            disk
        };
        let hardware = |disk: &Path, stealth| identity(Some(disk), stealth, new()).unwrap().map(|own| own.hardware);
        // No file: no identity at all, and the same with --stealth, which makes a file of the old kind.
        let none = disk("none.img", None);
        assert_eq!(hardware(&none, false), None);
        assert_eq!(hardware(&none, true), Some(V0_9));
        assert_eq!(fs::read_to_string(identity_of(&none)).unwrap().lines().count(), 1);
        // Made by 0.8 with --stealth, by 0.9 as a new machine, and by this one.
        assert_eq!(hardware(&disk("a.img", Some("00000000000000ab\n")), true), Some(V0_9));
        assert_eq!(hardware(&disk("b.img", Some("00000000000000ab\ndefault\n")), false), Some(V0_9));
        assert_eq!(hardware(&disk("c.img", Some("00000000000000ab\ndefault\nhardware 2\n")), false), Some(V1_0));
        // A machine the file of which only says --stealth is not shown it without, whatever the revision.
        assert_eq!(hardware(&disk("d.img", Some("00000000000000ab\nhardware 2\n")), false), None);
        // A new disk gets the newest, and so does a machine with nothing kept.
        let made = disk("made.img", None);
        mark_new(&made, notvm_core::hardware::CURRENT).unwrap();
        assert_eq!(hardware(&made, false), Some(CURRENT));
        assert_eq!(identity(None, true, new()).unwrap().map(|own| own.hardware), Some(CURRENT));
        let new = dir.join("new.img");
        File::create(&new).unwrap().set_len(1 << 30).unwrap();
        assert_eq!(hardware(&new, false), Some(CURRENT));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_new_identity_keeps_the_hardware_of_the_machine() {
        let dir = folder("renew-hardware");
        let (new, old) = (dir.join("n.img"), dir.join("o.img"));
        fs::write(identity_of(&new), "0000000000000001\ndefault\nhardware 2\n").unwrap();
        fs::write(identity_of(&old), "0000000000000001\ndefault\n").unwrap();
        renew(&new).unwrap();
        renew(&old).unwrap();
        let (n, o) = (
            parse(&fs::read_to_string(identity_of(&new)).unwrap()),
            parse(&fs::read_to_string(identity_of(&old)).unwrap()),
        );
        assert_eq!(n.map(|w| w.hardware), Some(notvm_core::hardware::V1_0));
        assert_eq!(o.map(|w| w.hardware), Some(notvm_core::hardware::V0_9));
        assert!(!fs::read_to_string(identity_of(&old)).unwrap().contains(HARDWARE));
        fs::remove_dir_all(dir).unwrap();
    }
}
