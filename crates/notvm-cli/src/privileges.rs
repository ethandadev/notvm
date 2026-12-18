//! `--bridge` under `sudo`: vmnet needs root, the machine does not.
//!
//! The process the user started (the supervisor) starts a small relay as root (`notvm __bridge-relay`, which does
//! nothing but vmnet: see `notvm_net::relay`), waits for it to say that vmnet started, and then gives root up before
//! it has opened a disk or started a machine. The machine's processes it starts afterwards are the user's, and reach
//! the relay through the socket they inherit. Nothing here depends on whether vmnet keeps working in a process that
//! has given up root, because the process that holds vmnet never does.
//!
//! What is tried without root: choosing who to become ([`invoking_user`]), the checks after the drop ([`check_dropped`])
//! and the relay's protocol, with a fake vmnet (in `notvm_net::relay`). What only a `sudo` run shows is in
//! `docs/command-line.md`, "On your network".
use crate::Args;
use notvm_net::relay::{read_hello, FD_ENV, INFO_ENV};
use std::ffi::CStr;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::Duration;

/// The word that makes `notvm` the bridge process. Internal: it takes its socket from a descriptor.
pub const RELAY_COMMAND: &str = "__bridge-relay";

/// Longer than vmnet's own 30 seconds to start.
const START_WAIT: Duration = Duration::from_secs(40);

/// Who `sudo` says started this process, if this process is root and was started by someone else: the numbers
/// `SUDO_UID` and `SUDO_GID` hold. Never root itself (a `SUDO_UID` of 0 means there is no one to be).
pub fn invoking_user(euid: u32, uid: Option<&str>, gid: Option<&str>) -> Option<(u32, Option<u32>)> {
    if euid != 0 {
        return None;
    }
    let uid: u32 = uid?.trim().parse().ok().filter(|&uid| uid != 0)?;
    let gid = gid.and_then(|g| g.trim().parse::<u32>().ok()).filter(|&gid| gid != 0);
    Some((uid, gid))
}

/// What the passwd database says about `uid`: the name, the primary group and the home folder.
fn account(uid: u32) -> Option<(String, u32, String)> {
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buffer = vec![0 as libc::c_char; 8192];
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: fills `entry` from `buffer`, both ours; the strings are read before either goes out of scope.
    let status = unsafe { libc::getpwuid_r(uid, &mut entry, buffer.as_mut_ptr(), buffer.len(), &mut found) };
    if status != 0 || found.is_null() {
        return None;
    }
    // SAFETY: the strings are terminated and live in `buffer`.
    let (name, home) = unsafe {
        (
            CStr::from_ptr(entry.pw_name).to_string_lossy().into_owned(),
            CStr::from_ptr(entry.pw_dir).to_string_lossy().into_owned(),
        )
    };
    Some((name, entry.pw_gid, home))
}

/// Whether the ids a process has now are all `uid` and `gid`, and root cannot be taken back. `ids` is what
/// `getuid`, `geteuid`, `getgid` and `getegid` say; `regain` is whether `setuid(0)` worked.
pub fn check_dropped(ids: [u32; 4], uid: u32, gid: u32, regain: bool) -> Result<(), String> {
    if ids != [uid, uid, gid, gid] {
        return Err(format!("the process is still not only user {uid} and group {gid} (it is {ids:?})"));
    }
    if regain {
        return Err("root could be taken back after giving it up".into());
    }
    Ok(())
}

/// Become `uid` and `gid` for good, with the groups the account has. Checked afterwards: the ids are what was asked
/// for, and `setuid(0)` fails.
fn drop_to(uid: u32, gid: u32, name: &str) -> Result<(), String> {
    let name = std::ffi::CString::new(name).map_err(|_| "the account's name has a NUL in it".to_string())?;
    // SAFETY: plain system calls on the ids of this process; the order is groups first, then the group, then the user,
    // since after `setuid` the others would no longer be allowed.
    unsafe {
        if libc::initgroups(name.as_ptr(), gid as _) != 0 || libc::setgid(gid) != 0 || libc::setuid(uid) != 0 {
            return Err(format!("could not give up root: {}", std::io::Error::last_os_error()));
        }
        let ids = [libc::getuid(), libc::geteuid(), libc::getgid(), libc::getegid()];
        check_dropped(ids, uid, gid, libc::setuid(0) == 0)
    }
}

/// With `--bridge`, before the supervisor starts anything: if this is root under `sudo`, start the bridge process and
/// give root up; the machine's processes find the socket in their environment. In every other case nothing changes.
/// A process that is root with no user to become (`SUDO_UID` unset) stays root, and says so.
pub fn bridge(args: &Args) -> Result<(), String> {
    let Some(interface) = args.bridge.as_deref().filter(|_| args.net) else { return Ok(()) };
    // SAFETY: only reads who we are.
    let euid = unsafe { libc::geteuid() };
    // The machine's own processes are started by one that has done this, and are not root unless it stayed root.
    if euid != 0 || crate::supervisor::is_vmm() {
        return Ok(());
    }
    let (uid, gid) = (std::env::var("SUDO_UID").ok(), std::env::var("SUDO_GID").ok());
    let Some((uid, sudo_gid)) = invoking_user(euid, uid.as_deref(), gid.as_deref()) else {
        eprintln!("notvm: running as root with no SUDO_UID to become: the whole machine keeps root (start it with sudo from your own account, and it will not)");
        return Ok(());
    };
    notvm_net::bridge::validate_name(interface).map_err(|e| format!("--bridge: {e}"))?;
    let Some((name, account_gid, home)) = account(uid) else {
        return Err(format!("--bridge: no account has the user id {uid} that sudo reported"));
    };
    let gid = sudo_gid.unwrap_or(account_gid);

    let (ours, theirs) = UnixStream::pair().map_err(|e| e.to_string())?;
    let fd = theirs.as_raw_fd();
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut command = Command::new(exe);
    // Nothing of the environment: the relay is told the interface and the descriptor, and has nothing else to read.
    command
        .arg(RELAY_COMMAND)
        .arg(interface)
        .arg(fd.to_string())
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    // SAFETY: only calls that are safe between `fork` and `exec`, on a descriptor that stays open until then.
    unsafe {
        command.pre_exec(move || match libc::fcntl(fd, libc::F_SETFD, 0) {
            -1 => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        });
    }
    let mut relay = command.spawn().map_err(|e| format!("--bridge: cannot start the bridge process: {e}"))?;
    drop(theirs);
    let mut ours = ours;
    let hello = read_hello(&mut ours, START_WAIT);
    let hello = match hello {
        Ok(hello) => hello,
        Err(why) => {
            let _ = relay.kill();
            let _ = relay.wait();
            return Err(format!("--bridge {interface}: {why}"));
        }
    };
    // Whatever the machine's processes need of root is done: open files and sockets that were made as root are not
    // used again. The relay is not waited for: it ends when every holder of the socket has.
    std::mem::forget(relay);
    drop_to(uid, gid, &name).map_err(|e| format!("--bridge: {e}"))?;
    // The home folder and name are the user's now: what is looked up in them is not root's.
    std::env::set_var("HOME", &home);
    std::env::set_var("USER", &name);
    std::env::set_var("LOGNAME", &name);
    let socket = ours.as_raw_fd();
    // Left open for the machine's processes, which are started with this environment.
    // SAFETY: an open descriptor of ours.
    unsafe { libc::fcntl(socket, libc::F_SETFD, 0) };
    std::mem::forget(ours);
    std::env::set_var(FD_ENV, socket.to_string());
    std::env::set_var(INFO_ENV, format!("{} {}", hello.packet, hello.mac.as_deref().unwrap_or("-")));
    eprintln!("notvm: root is given up: vmnet runs in a process of its own, and the machine runs as {name}");
    Ok(())
}

/// The bridge process: `notvm __bridge-relay <interface> <descriptor>`. Runs as root and does nothing but vmnet.
pub fn relay(arguments: &[String]) -> Result<(), String> {
    let [interface, fd] = arguments else { return Err("__bridge-relay takes an interface and a descriptor".into()) };
    let fd: i32 = fd.parse().map_err(|_| "__bridge-relay: the descriptor is not a number".to_string())?;
    // SAFETY: only asks whether the descriptor is open.
    if unsafe { libc::fcntl(fd, libc::F_GETFD) } < 0 {
        return Err("__bridge-relay: that descriptor is not open".into());
    }
    // SAFETY: the process that started this one passed this descriptor and nothing else here owns it.
    let stream = UnixStream::from(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) });
    // A ^C meant for the machine does not end the wire under it: it ends when the machine's side closes.
    // SAFETY: ignoring signals is always allowed.
    unsafe {
        libc::signal(libc::SIGINT, libc::SIG_IGN);
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
    }
    notvm_net::bridge::run_relay(interface, stream)
}

use std::os::fd::FromRawFd;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_root_started_by_sudo_has_someone_to_become() {
        assert_eq!(invoking_user(0, Some("501"), Some("20")), Some((501, Some(20))));
        assert_eq!(invoking_user(0, Some("501"), None), Some((501, None)));
        assert_eq!(invoking_user(0, Some(" 501\n"), Some("x")), Some((501, None)));
        // A user's own run needs no change, and no one is root's own SUDO_UID.
        assert_eq!(invoking_user(501, Some("501"), Some("20")), None);
        assert_eq!(invoking_user(0, Some("0"), Some("0")), None);
        assert_eq!(invoking_user(0, None, Some("20")), None);
        assert_eq!(invoking_user(0, Some("-1"), Some("20")), None);
        assert_eq!(invoking_user(0, Some("501; id"), None), None);
        assert_eq!(invoking_user(0, Some("99999999999"), None), None);
        // Root's group is not taken for the user's.
        assert_eq!(invoking_user(0, Some("501"), Some("0")), Some((501, None)));
    }

    #[test]
    fn the_drop_is_checked_on_every_id_and_on_getting_root_back() {
        assert!(check_dropped([501, 501, 20, 20], 501, 20, false).is_ok());
        // An effective id left behind, or a real one.
        assert!(check_dropped([501, 0, 20, 20], 501, 20, false).is_err());
        assert!(check_dropped([0, 501, 20, 20], 501, 20, false).is_err());
        assert!(check_dropped([501, 501, 0, 20], 501, 20, false).is_err());
        assert!(check_dropped([501, 501, 20, 0], 501, 20, false).is_err());
        assert!(check_dropped([501, 501, 20, 20], 501, 20, true).unwrap_err().contains("taken back"));
    }

    #[test]
    fn a_process_that_is_not_root_changes_nothing() {
        // SAFETY: only reads who we are.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let args = crate::parse_args(["--kernel", "k", "--bridge", "en0"].map(String::from).to_vec());
        assert!(bridge(&args).is_ok());
        assert!(std::env::var(FD_ENV).is_err());
        let none = crate::parse_args(["--kernel", "k"].map(String::from).to_vec());
        assert!(bridge(&none).is_ok());
    }

    #[test]
    fn the_account_of_this_user_is_found() {
        // SAFETY: only reads who we are.
        let uid = unsafe { libc::getuid() };
        let (name, _gid, home) = account(uid).expect("the account of whoever runs the tests");
        assert!(!name.is_empty() && home.starts_with('/'), "{name} {home}");
        assert!(account(4_000_000_000).is_none());
    }

    #[test]
    fn the_bridge_process_refuses_what_is_not_an_interface_and_a_descriptor() {
        assert!(relay(&[]).is_err());
        assert!(relay(&["en0".into(), "x".into()]).is_err());
        assert!(relay(&["en0".into(), "9999".into()]).unwrap_err().contains("not open"));
    }
}
