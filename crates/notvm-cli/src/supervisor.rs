//! Guest reboot support.
//!
//! The process the user starts never creates a VM. It runs the VMM as a child process and starts a fresh one when
//! the guest asks for a reset, so RAM, vCPUs, the interrupt controller and devices come up in power-on state.
//! The old VM is always gone, through the ordinary process exit, before the next one is created. (Restarting a
//! process in place while it held a VM coincided with host kernel panics; do not do that.)
//!
//! It also holds the disk open and locked, so that nothing else can take it while the guest reboots, and the copy
//! that a disposable VM runs on, which has to outlive those reboots.

use crate::broker::Broker;
use crate::password;
use notvm_core::machine::{RESET_DEBUG_EXIT_CODE, RESET_EXIT_CODE, RESET_MUTED};
use notvm_devices::crypto::Secret;
use notvm_devices::encrypted::{self, DataKey, UNLOCKED};
use notvm_devices::{image, sealed};
use notvm_display::CommandKey;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Set for the child to the supervisor's process id.
const VMM_ENV: &str = "NOTVM_VMM";

/// Set for a child that follows a reset: "debug" or "normal", as the log of the one before it was when it ended. It
/// counts over how notvm was started, since the log can be switched while a machine runs.
const DEBUG_ENV: &str = "NOTVM_DEBUG_CARRIED";

/// Set for each child to the descriptor of a file without a name that holds the machine's volume, so that a reset
/// keeps it.
const VOLUME_ENV: &str = "NOTVM_VOLUME_FD";

/// The same for what Command was last made in the guest, which was not how notvm was started.
const COMMAND_KEY_ENV: &str = "NOTVM_COMMAND_KEY_FD";
static COMMAND_KEY: OnceLock<File> = OnceLock::new();

/// Set for a child that follows a reset of a muted machine.
const MUTED_ENV: &str = "NOTVM_MUTED_CARRIED";

/// What a run of the VMM hands on to the one after a reset.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Carried {
    debug: bool,
    muted: bool,
}

/// Set for the child to the descriptor of the disk it runs on.
const DISK_ENV: &str = "NOTVM_DISK_FD";

/// Set for the child of an encrypted disk to the descriptor the disk's key waits on: a pipe, which unlike an
/// argument or the environment no one else can read.
const KEY_ENV: &str = "NOTVM_KEY_FD";

/// Whether this process is a VMM that a supervisor started, as opposed to the one the user started.
pub fn is_vmm() -> bool {
    // SAFETY: only reads the parent's id.
    let parent = unsafe { libc::getppid() };
    std::env::var(VMM_ENV).ok().and_then(|v| v.parse().ok()) == Some(parent)
}

/// A pipe holding `key`, its end for reading left open for the next child.
fn key_pipe(key: &[u8]) -> io::Result<OwnedFd> {
    // Both ends are made to be closed by `exec`.
    let (reader, mut writer) = io::pipe()?;
    // Far less than a pipe holds, so this does not wait for anyone to read.
    writer.write_all(key)?;
    Ok(inheritable(File::from(OwnedFd::from(reader)))?.into())
}

/// The keys on the descriptor `fd`, which is closed.
fn read_keys(fd: OwnedFd, sealed: [bool; 2]) -> io::Result<[Option<DataKey>; 2]> {
    let mut pipe = File::from(fd);
    let mut keys = [None, None];
    for (key, _) in keys.iter_mut().zip(sealed).filter(|(_, sealed)| *sealed) {
        let mut bytes = vec![0; UNLOCKED];
        let read = pipe.read_exact(&mut bytes);
        let bytes = Secret::new(bytes);
        read?;
        *key = Some(bytes);
    }
    Ok(keys)
}

/// The keys of the encrypted disks that the supervisor unlocked for this process: the disk's and the second disk's,
/// where `sealed` says that each is encrypted.
pub fn inherited_keys(sealed: [bool; 2]) -> io::Result<[Option<DataKey>; 2]> {
    if sealed == [false; 2] {
        return Ok([None, None]);
    }
    let fd = left_open(KEY_ENV).ok_or_else(|| io::Error::other("the disk's key was not passed on"))?;
    // SAFETY: the supervisor left this descriptor open for us, and nothing else here takes it.
    read_keys(unsafe { OwnedFd::from_raw_fd(fd) }, sealed)
}

fn about(disk: &Path) -> impl Fn(io::Error) -> io::Error + '_ {
    move |e| io::Error::new(e.kind(), format!("{}: {e}", disk.display()))
}

/// What the supervisor needs to know of the machine besides its disk to unlock it.
pub struct Sealing<'a> {
    pub password: &'a password::From,
    /// The disk is encrypted.
    pub disk: bool,
    /// The second disk, if it is encrypted.
    pub second: Option<&'a Path>,
    /// The UEFI variables, the TPM's state and the fingerprint templates of an encrypted disk, and the flash's size.
    pub nvram: &'a Path,
    pub flash_size: usize,
    pub tpm: &'a Path,
    pub fingerprint: &'a Path,
}

/// Ask for the passwords and give the keys, one after the other. With `file`, the encrypted disk's, what lies beside
/// it in the clear is sealed first; without, nothing is written.
fn unlock(disk: Option<&Path>, file: Option<&File>, sealing: &Sealing, keep: bool) -> io::Result<Secret> {
    let mut keys = Vec::new();
    if let Some((disk, file)) = disk.zip(file).filter(|_| sealing.disk) {
        encrypted::size_of(file).map_err(about(disk))?;
        let password = sealing.password.existing()?;
        let key = encrypted::unlock(file, &password).map_err(about(disk))?;
        if keep {
            encrypted::repair_second_header(file, &password).map_err(about(disk))?;
        }
        let beside = [sealing.nvram, sealing.tpm, sealing.fingerprint];
        if keep && sealed::prepare(file, &key, &password, beside, sealing.flash_size, encrypted::rounds)? {
            // Read again: the header says more than it did.
            keys.extend_from_slice(&encrypted::unlock(file, &password).map_err(about(disk))?);
        } else {
            keys.extend_from_slice(&key);
        }
    }
    if let Some(second) = sealing.second {
        let file = File::open(second).map_err(about(second))?;
        encrypted::size_of(&file).map_err(about(second))?;
        let password = sealing.password.existing_second()?;
        keys.extend_from_slice(&encrypted::unlock(&file, &password).map_err(about(second))?);
        // If it can be written and nobody holds it; if not, it opens as it did and is repaired another time.
        if let Some(file) = crate::snapshot::open_locked(second).ok().filter(|_| keep) {
            let _ = encrypted::repair_second_header(&file, &password);
        }
    }
    Ok(Secret::new(keys))
}

/// A copy of `disk` that has no name, so it is gone when the last process holding it is, however that ends. On APFS
/// the copy takes no time and no space until it is written to.
fn disposable_copy(disk: &Path) -> io::Result<File> {
    // Not while a machine writes to it: the copy would have a part of that, and macOS can show old data of the drive
    // in the places that are being written.
    let source = File::open(disk)?;
    // Where files cannot be locked, nobody can tell.
    if let Err(std::fs::TryLockError::WouldBlock) = source.try_lock_shared() {
        return Err(io::Error::other("it is in use by a machine"));
    }
    let mut name = disk.as_os_str().to_owned();
    name.push(format!(".disposable-{}", std::process::id()));
    if let Err(e) = image::copy_file(disk, name.as_ref()) {
        // A half-made copy, on a full disk for one, is not left behind.
        let _ = std::fs::remove_file(&name);
        return Err(e);
    }
    let file = File::options().read(true).write(true).open(&name);
    std::fs::remove_file(&name)?;
    inheritable(file?)
}

/// What `open` gives, tried again for up to 2 s while somebody has the disk: a machine that was just cut off may have it
/// for half a second yet, until its process has noticed.
fn soon<T>(open: impl Fn() -> io::Result<T>) -> io::Result<T> {
    let begin = Instant::now();
    loop {
        match open() {
            Err(e) if e.kind() == io::ErrorKind::Other && begin.elapsed() < Duration::from_secs(2) => {
                std::thread::sleep(Duration::from_millis(50));
            }
            opened => return opened,
        }
    }
}

/// An empty file that only this process and its children can reach.
fn nameless_file(what: &str) -> io::Result<File> {
    let name = std::env::temp_dir().join(format!("notvm-{what}-{}", std::process::id()));
    let file = File::options().read(true).write(true).create_new(true).open(&name)?;
    std::fs::remove_file(&name)?;
    inheritable(file)
}

/// Have what Command is in the guest outlive a reset.
pub fn keep_command_key(way: CommandKey) {
    if let Some(file) = COMMAND_KEY.get() {
        leave_command_key(file, way);
    }
}

/// What it was changed to before the reset that this process follows, if it was.
pub fn kept_command_key() -> Option<CommandKey> {
    left_command_key(COMMAND_KEY.get()?)
}

/// One byte: which of [`CommandKey::ALL`].
fn leave_command_key(file: &File, way: CommandKey) {
    let at = CommandKey::ALL.iter().position(|&w| w == way).unwrap_or(0);
    // Without it the machine starts again with the one notvm was started with.
    let _ = file.write_all_at(&[at as u8], 0);
}

fn left_command_key(file: &File) -> Option<CommandKey> {
    let mut left = [0];
    let read = file.read_at(&mut left, 0).ok()?;
    CommandKey::ALL.get(usize::from(left[0])).copied().filter(|_| read == 1)
}

/// Let the children have the file too. A lock on it stays for as long as any of us has it open.
fn inheritable(file: File) -> io::Result<File> {
    // SAFETY: an open descriptor of ours.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETFD, 0) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(file)
}

/// The descriptor that the supervisor left open for this process and named in the variable `name`.
fn left_open(name: &str) -> Option<RawFd> {
    std::env::var(name).ok()?.parse().ok()
}

/// What the supervisor left open is for this process alone, not for the programs it starts in turn. The renderer of
/// the guest's Vulkan commands is one of those: it confines itself, but a sandbox does not close what is open, and with
/// the disk's descriptor whoever took that process over could write to the whole disk of the machine.
fn keep_from_children() {
    for fd in [DISK_ENV, KEY_ENV, VOLUME_ENV, COMMAND_KEY_ENV].into_iter().filter_map(left_open) {
        // SAFETY: changes a flag of a descriptor, or fails if there is none.
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
}

/// The disk the supervisor prepared for this process.
pub fn inherited_disk() -> io::Result<File> {
    let fd = left_open(DISK_ENV).ok_or_else(|| io::Error::other("the disk was not passed on"))?;
    // SAFETY: the supervisor left this descriptor open for us, and nothing else here takes it.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// In the supervising process, run the VMM children and exit with the last one's status. In a child, return.
/// The children get `disk` already open: locked, or if `disposable`, a throwaway copy of it. An encrypted disk is
/// unlocked here, once, with the password from where `password` says, and the children get its key.
///
/// `sandboxed` is the machine's name if the children are to confine themselves: they are then given a temporary
/// directory of their own, and what they cannot do is done here (see `broker`).
pub fn enter(disk: Option<&Path>, disposable: bool, sealing: Option<Sealing>, sandboxed: Option<&str>) {
    let parent = unsafe { libc::getppid() };
    if std::env::var(VMM_ENV).ok().and_then(|v| v.parse().ok()) == Some(parent) {
        keep_from_children();
        exit_with(parent);
        if let Ok(level) = std::env::var(DEBUG_ENV) {
            notvm_core::log::set_debug(level == "debug");
        }
        notvm_core::sound::set_muted(std::env::var_os(MUTED_ENV).is_some());
        if let Some(fd) = left_open(VOLUME_ENV) {
            // SAFETY: the supervisor left this descriptor open for us, and nothing else here takes it.
            notvm_core::sound::keep_volume_in(unsafe { File::from_raw_fd(fd) });
        }
        if let Some(fd) = left_open(COMMAND_KEY_ENV) {
            // SAFETY: as above.
            let _ = COMMAND_KEY.set(unsafe { File::from_raw_fd(fd) });
        }
        return;
    }
    let held = disk.map(|disk| {
        let opened = if disposable {
            soon(|| disposable_copy(disk)).map_err(|e| io::Error::other(format!("cannot copy {}: {e}", disk.display())))
        } else {
            soon(|| crate::snapshot::open_locked(disk)).and_then(inheritable)
        };
        opened.unwrap_or_else(|e| {
            eprintln!("notvm: {e}");
            std::process::exit(1);
        })
    });
    let key = sealing.map(|sealing| {
        // A throwaway machine leaves what is beside its disk as it is.
        unlock(disk, held.as_ref(), &sealing, !disposable).unwrap_or_else(|e| {
            eprintln!("notvm: {e}");
            std::process::exit(1);
        })
    });
    let broker = sandboxed.map(|name| {
        Broker::start(disk, disposable, name).unwrap_or_else(|e| {
            eprintln!("notvm: cannot prepare the sandbox: {e}");
            std::process::exit(1);
        })
    });
    // Without it a reset starts at full volume, which is no reason not to run.
    let volume = nameless_file("volume").ok();
    let command_key = nameless_file("command-key").ok();
    let code = supervise(|carried| {
        let debug = carried.map(|c| c.debug);
        // The supervisor's own lines follow the switch too.
        if let Some(on) = debug {
            notvm_core::log::set_debug(on);
            notvm_core::debug!("supervisor", "the machine reset; starting it again");
        }
        // A VMM that writes a crash report says where on the console it shares with this process.
        let status = std::env::current_exe().and_then(|exe| {
            let mut child = Command::new(exe);
            child.args(std::env::args_os().skip(1)).env(VMM_ENV, std::process::id().to_string());
            match debug {
                Some(on) => child.env(DEBUG_ENV, if on { "debug" } else { "normal" }),
                None => child.env_remove(DEBUG_ENV),
            };
            match carried {
                Some(Carried { muted: true, .. }) => child.env(MUTED_ENV, "1"),
                _ => child.env_remove(MUTED_ENV),
            };
            for (name, file) in [(VOLUME_ENV, &volume), (COMMAND_KEY_ENV, &command_key)] {
                match file {
                    Some(file) => child.env(name, file.as_raw_fd().to_string()),
                    None => child.env_remove(name),
                };
            }
            if let Some(disk) = &held {
                child.env(DISK_ENV, disk.as_raw_fd().to_string());
            }
            // Open until the child has been waited for, which is after it has read it.
            let pipe = key.as_deref().map(key_pipe).transpose()?;
            if let Some(pipe) = &pipe {
                child.env(KEY_ENV, pipe.as_raw_fd().to_string());
            }
            // Both ends are held until the child is started.
            let channel = broker.as_ref().map(|broker| broker.prepare(&mut child)).transpose()?;
            let mut running = child.spawn()?;
            if let (Some(broker), Some(channel)) = (&broker, channel) {
                broker.serve(channel, running.id());
            }
            running.wait()
        });
        match status {
            // A crash would otherwise end notvm without a word.
            Ok(s) => s.code().unwrap_or_else(|| {
                eprintln!("notvm: the machine's process crashed ({s})");
                1
            }),
            Err(e) => {
                eprintln!("notvm: cannot start the VMM process: {e}");
                1
            }
        }
    });
    drop(broker);
    std::process::exit(code);
}

/// Run `vmm` again for as long as it reports a guest reset, telling each run after one what the run before it was
/// like when it ended.
fn supervise(mut vmm: impl FnMut(Option<Carried>) -> i32) -> i32 {
    let mut carried = None;
    loop {
        let code = vmm(carried);
        let more = code - RESET_EXIT_CODE;
        let (debug, muted) = (RESET_DEBUG_EXIT_CODE - RESET_EXIT_CODE, RESET_MUTED);
        if !(0..=debug + muted).contains(&more) {
            return code;
        }
        carried = Some(Carried { debug: more & debug != 0, muted: more & muted != 0 });
        // Give the kernel a moment to finish releasing the previous VM.
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Make the child exit if the supervisor is killed, so no VM is left running in the background.
fn exit_with(parent: libc::pid_t) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(500));
        if unsafe { libc::getppid() } != parent {
            crate::restore_terminal();
            std::process::exit(1);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restarts_only_on_guest_reset() {
        let mut codes = [RESET_EXIT_CODE, RESET_EXIT_CODE, 0].into_iter();
        assert_eq!(supervise(|_| codes.next().unwrap()), 0);
        assert!(codes.next().is_none());
        assert_eq!(supervise(|_| 2), 2);
    }

    #[test]
    fn the_debug_log_stays_as_it_was_through_a_reset() {
        let mut codes = [RESET_DEBUG_EXIT_CODE, RESET_EXIT_CODE, RESET_DEBUG_EXIT_CODE, 0].into_iter();
        let mut told = Vec::new();
        let code = supervise(|carried| {
            told.push(carried.map(|c| c.debug));
            codes.next().unwrap()
        });
        assert_eq!(code, 0);
        // The first run goes by how notvm was started.
        assert_eq!(told, [None, Some(true), Some(false), Some(true)]);
    }

    #[test]
    fn a_muted_machine_stays_muted_through_a_reset() {
        let mut codes =
            [RESET_EXIT_CODE + RESET_MUTED, RESET_DEBUG_EXIT_CODE + RESET_MUTED, RESET_EXIT_CODE, 0].into_iter();
        let mut told = Vec::new();
        let code = supervise(|carried| {
            told.push(carried.map(|c| (c.debug, c.muted)));
            codes.next().unwrap()
        });
        assert_eq!(code, 0);
        assert_eq!(told, [None, Some((false, true)), Some((true, true)), Some((false, false))]);
    }

    #[test]
    fn a_wrong_password_stops_the_start_before_the_fingerprints_are_touched() {
        let dir = std::env::temp_dir().join(format!("notvm-wrong-password-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let [disk, nvram, tpm, finger] =
            ["d.nenc", "d.nenc.nvram", "d.nenc.tpm", "d.nenc.fingerprint"].map(|n| dir.join(n));
        encrypted::create(&disk, 1 << 20, b"a password", 1000).unwrap();
        std::fs::write(&finger, b"damaged").unwrap();
        let password = password::From::Given(b"another password".to_vec());
        let sealing = Sealing {
            password: &password,
            disk: true,
            second: None,
            nvram: &nvram,
            flash_size: 256,
            tpm: &tpm,
            fingerprint: &finger,
        };
        let file = File::options().read(true).write(true).open(&disk).unwrap();
        let refused = unlock(Some(&disk), Some(&file), &sealing, true).err().unwrap();
        assert!(refused.to_string().to_lowercase().contains("wrong password"), "{refused}");
        assert_eq!(std::fs::read(&finger).unwrap(), b"damaged");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "nothing was made or put aside");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_command_key_is_left_for_the_process_after_a_reset() {
        let file = nameless_file("command-key-test").unwrap();
        // Not changed while the machine ran: it is as notvm was started.
        assert_eq!(left_command_key(&file), None);
        for way in CommandKey::ALL {
            leave_command_key(&file, way);
            assert_eq!(left_command_key(&file.try_clone().unwrap()), Some(way));
        }
    }

    #[test]
    fn the_keys_go_through_a_pipe() {
        let key: Vec<u8> = (0..UNLOCKED as u8).collect();
        let [first, second] = read_keys(key_pipe(&key).unwrap(), [true, false]).unwrap();
        assert_eq!((&*first.unwrap(), second.is_none()), (&key[..], true));
        let other: Vec<u8> = key.iter().rev().copied().collect();
        let [first, second] = read_keys(key_pipe(&[&key[..], &other].concat()).unwrap(), [true, true]).unwrap();
        assert_eq!((&*first.unwrap(), &*second.unwrap()), (&key[..], &other[..]));
        let [first, second] = read_keys(key_pipe(&other).unwrap(), [false, true]).unwrap();
        assert_eq!((first.is_none(), &*second.unwrap()), (true, &other[..]));
        assert!(read_keys(key_pipe(b"short").unwrap(), [true, false]).is_err());
    }

    /// Whether a program that this process starts now holds the descriptor `fd` of this process.
    fn child_holds(fd: RawFd) -> bool {
        // SAFETY: only asks whether the descriptor is open here; if not, the child says nothing about it.
        assert!(unsafe { libc::fcntl(fd, libc::F_GETFD) } >= 0, "{fd} is not open");
        Command::new("/bin/test").arg("-e").arg(format!("/dev/fd/{fd}")).status().unwrap().success()
    }

    /// Not a test of its own: the VMM's part in the next one.
    #[test]
    #[ignore = "is run by what_the_supervisor_hands_over_goes_no_further"]
    fn take_over() {
        assert!(is_vmm(), "not started by the test it belongs to");
        let names = [DISK_ENV, KEY_ENV, VOLUME_ENV, COMMAND_KEY_ENV];
        let before = names.map(|name| child_holds(left_open(name).unwrap()));
        enter(None, false, None, None);
        let after = names.map(|name| child_holds(left_open(name).unwrap()));
        assert_eq!((before, after), ([true; 4], [false; 4]));
        // It is still this process's to use.
        let mut said = String::new();
        inherited_disk().unwrap().read_to_string(&mut said).unwrap();
        assert_eq!(said, "the disk");
        println!("taken over");
    }

    #[test]
    fn what_the_supervisor_hands_over_goes_no_further() {
        let (disk, volume) = (nameless_file("disk-test").unwrap(), nameless_file("volume-test").unwrap());
        let (command_key, key) = (nameless_file("command-key-over-test").unwrap(), key_pipe(b"key").unwrap());
        disk.write_all_at(b"the disk", 0).unwrap();
        let out = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "supervisor::tests::take_over", "--ignored", "--nocapture"])
            .env(VMM_ENV, std::process::id().to_string())
            .env(DISK_ENV, disk.as_raw_fd().to_string())
            .env(KEY_ENV, key.as_raw_fd().to_string())
            .env(VOLUME_ENV, volume.as_raw_fd().to_string())
            .env(COMMAND_KEY_ENV, command_key.as_raw_fd().to_string())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        // Without the word no test was run at all, which is a success too.
        assert!(out.status.success() && said.contains("taken over"), "{said}{}", String::from_utf8_lossy(&out.stderr));
    }

    #[test]
    fn a_disposable_copy_leaves_nothing_behind() {
        let dir = std::env::temp_dir().join(format!("notvm-disposable-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let disk = dir.join("disk.img");
        std::fs::write(&disk, "original").unwrap();
        let mut copy = disposable_copy(&disk).unwrap();
        let mut text = String::new();
        copy.read_to_string(&mut text).unwrap();
        copy.write_all(b", then changed").unwrap();
        assert_eq!(text, "original");
        assert_eq!(std::fs::read(&disk).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        // As at a start: a program that another test starts at this moment has what is open here until it runs, a lock too.
        let running = soon(|| crate::snapshot::open_locked(&disk)).unwrap();
        assert!(disposable_copy(&disk).is_err(), "a machine writes to it");
        // Cut off, and noticed a little later.
        let noticed = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            drop(running);
        });
        assert!(soon(|| disposable_copy(&disk)).is_ok());
        noticed.join().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
