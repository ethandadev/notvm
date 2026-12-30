use std::os::fd::{FromRawFd, OwnedFd};

pub mod bridge;
pub mod dav;
mod folder;
pub mod helper;
mod limit;
pub mod nat;
pub mod pcap;
pub mod pkt;
pub mod printing;
pub mod relay;
pub mod routes;
mod vswitch;

/// A socket of a kind the standard library does not make. Like those that it does make, it is not for the programs
/// this one starts.
fn socket(domain: libc::c_int, kind: libc::c_int, protocol: libc::c_int) -> std::io::Result<OwnedFd> {
    // SAFETY: makes a descriptor, which nothing else owns, and sets a flag of it.
    unsafe {
        let fd = libc::socket(domain, kind, protocol);
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let socket = OwnedFd::from_raw_fd(fd);
        match libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) {
            -1 => Err(std::io::Error::last_os_error()),
            _ => Ok(socket),
        }
    }
}
