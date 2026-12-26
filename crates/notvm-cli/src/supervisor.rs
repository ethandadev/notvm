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
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// Set for the child to the supervisor's process id.
const VMM_ENV: &str = "NOTVM_VMM";

/// Set for a child that follows a reset: "debug" or "normal", as the log of the one before it was when it ended. It
/// counts over how notvm was started, since the log can be switched while a machine runs.
const DEBUG_ENV: &str = "NOTVM_DEBUG_CARRIED";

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

/// The key on the descriptor `fd`, which is closed.
fn read_key(fd: OwnedFd) -> io::Result<DataKey> {
    let mut key = vec![0; UNLOCKED];
    let read = File::from(fd).read_exact(&mut key);
    let key = Secret::new(key);
    read.map(|()| key)
}

/// The key of the encrypted disk that the supervisor unlocked for this process.
pub fn inherited_key() -> io::Result<DataKey> {
    let fd = std::env::var(KEY_ENV).ok().and_then(|v| v.parse().ok());
    let fd = fd.ok_or_else(|| io::Error::other("the disk's key was not passed on"))?;
    // SAFETY: the supervisor left this descriptor open for us, and nothing else here takes it.
    read_key(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Ask for the password of the encrypted disk in `file` and give its key.
fn unlock(disk: &Path, file: &File, password: &password::From) -> io::Result<DataKey> {
    let about = |e: io::Error| io::Error::new(e.kind(), format!("{}: {e}", disk.display()));
    encrypted::size_of(file).map_err(about)?;
    encrypted::unlock(file, &password.existing()?).map_err(about)
}

/// A copy of `disk` that has no name, so it is gone when the last process holding it is, however that ends. On APFS
/// the copy takes no time and no space until it is written to.
fn disposable_copy(disk: &Path) -> io::Result<File> {
    let mut name = disk.as_os_str().to_owned();
    name.push(format!(".disposable-{}", std::process::id()));
    if let Err(e) = std::fs::copy(disk, &name) {
        // A half-made copy, on a full disk for one, is not left behind.
        let _ = std::fs::remove_file(&name);
        return Err(e);
    }
    let file = File::options().read(true).write(true).open(&name);
    std::fs::remove_file(&name)?;
    inheritable(file?)
}

/// Let the children have the file too. A lock on it stays for as long as any of us has it open.
fn inheritable(file: File) -> io::Result<File> {
    // SAFETY: an open descriptor of ours.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETFD, 0) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(file)
}

/// The disk the supervisor prepared for this process.
pub fn inherited_disk() -> io::Result<File> {
    let fd = std::env::var(DISK_ENV).ok().and_then(|v| v.parse().ok());
    let fd = fd.ok_or_else(|| io::Error::other("the disk was not passed on"))?;
    // SAFETY: the supervisor left this descriptor open for us, and nothing else here takes it.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// In the supervising process, run the VMM children and exit with the last one's status. In a child, return.
/// The children get `disk` already open: locked, or if `disposable`, a throwaway copy of it. An encrypted disk is
/// unlocked here, once, with the password from where `password` says, and the children get its key.
///
/// `sandboxed` is the machine's name if the children are to confine themselves: they are then given a temporary
/// directory of their own, and what they cannot do is done here (see `broker`).
pub fn enter(disk: Option<&Path>, disposable: bool, password: Option<&password::From>, sandboxed: Option<&str>) {
    let parent = unsafe { libc::getppid() };
    if std::env::var(VMM_ENV).ok().and_then(|v| v.parse().ok()) == Some(parent) {
        exit_with(parent);
        if let Ok(level) = std::env::var(DEBUG_ENV) {
            notvm_core::log::set_debug(level == "debug");
        }
        notvm_core::sound::set_muted(std::env::var_os(MUTED_ENV).is_some());
        return;
    }
    let held = disk.map(|disk| {
        let opened = if disposable {
            disposable_copy(disk).map_err(|e| io::Error::other(format!("cannot copy {}: {e}", disk.display())))
        } else {
            crate::snapshot::open_locked(disk).and_then(inheritable)
        };
        opened.unwrap_or_else(|e| {
            eprintln!("notvm: {e}");
            std::process::exit(1);
        })
    });
    let key = password.zip(disk.zip(held.as_ref())).map(|(password, (disk, file))| {
        unlock(disk, file, password).unwrap_or_else(|e| {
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
    fn the_key_goes_through_a_pipe() {
        let key: Vec<u8> = (0..UNLOCKED as u8).collect();
        assert_eq!(&*read_key(key_pipe(&key).unwrap()).unwrap(), key);
        assert!(read_key(key_pipe(b"short").unwrap()).is_err());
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
        std::fs::remove_dir_all(dir).unwrap();
    }
}
