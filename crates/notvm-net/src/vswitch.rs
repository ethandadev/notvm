//! A network between machines: a virtual switch with no process of its own. Each machine has a datagram socket in a
//! directory they share, and sends every Ethernet frame straight to the sockets of the others, only to one of them once
//! it has heard the address the frame is for from there. There is no way from it to the Mac or beyond.
//!
//! The directory is the user's alone, which is what keeps others out. What arrives is still the word of another guest:
//! only frames of an Ethernet's size are taken, from sockets of this directory, and what is remembered of them is
//! bounded.
use std::collections::HashMap;
use std::io::{self, Error, ErrorKind};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt};
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The sizes of an Ethernet frame: its header, and at most 1500 bytes behind that and a VLAN tag.
const FRAME: std::ops::RangeInclusive<usize> = 14..=1518;
/// The most addresses remembered, and the most machines sent to.
const ADDRESSES: usize = 256;
const PEERS: usize = 64;
/// How long the list of the others is taken to stay as it was last read.
const LISTED_FOR: Duration = Duration::from_millis(500);
/// How much may wait to be read. The system's usual room holds two frames.
const WAITING: libc::c_int = 1 << 20;

#[derive(Default)]
struct Known {
    /// Where each address was last heard from.
    addresses: HashMap<[u8; 6], PathBuf>,
    peers: Vec<PathBuf>,
    listed: Option<Instant>,
}

struct Shared {
    socket: UnixDatagram,
    directory: PathBuf,
    own: PathBuf,
    known: Mutex<Known>,
}

impl Drop for Shared {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.own);
    }
}

#[derive(Clone)]
pub struct VSwitch(Arc<Shared>);

/// Make `directory` if it is not there, and turn it down if anyone but this user could get into it.
fn private(directory: &Path) -> io::Result<PathBuf> {
    let made = std::fs::DirBuilder::new().mode(0o700).create(directory);
    if let Err(e) = made {
        if e.kind() != ErrorKind::AlreadyExists {
            return Err(e);
        }
    }
    let meta = std::fs::symlink_metadata(directory)?;
    // SAFETY: only reads who we are.
    let me = unsafe { libc::geteuid() };
    if !meta.is_dir() || meta.uid() != me || meta.mode() & 0o077 != 0 {
        return Err(Error::other("must be a directory of yours that no one else can get into (chmod 700)"));
    }
    directory.canonicalize()
}

fn unicast(address: &[u8; 6]) -> bool {
    address[0] & 1 == 0
}

impl VSwitch {
    /// Join the network at `directory`. `deliver` is given every frame of another machine's that arrives, until it
    /// answers that the machine is gone.
    pub fn join(directory: &Path, deliver: impl Fn(&[u8]) -> bool + Send + 'static) -> io::Result<VSwitch> {
        static JOINED: AtomicUsize = AtomicUsize::new(0);
        let directory = private(directory)?;
        let n = JOINED.fetch_add(1, Ordering::Relaxed);
        let own = directory.join(format!("{}-{n}.sock", std::process::id()));
        // One left by an earlier process of the same number.
        let _ = std::fs::remove_file(&own);
        let socket = UnixDatagram::bind(&own).map_err(|e| Error::new(e.kind(), format!("{}: {e}", own.display())))?;
        let room = WAITING;
        // SAFETY: sets an option of a socket that is open, from a value of the size said.
        unsafe {
            libc::setsockopt(
                socket.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_RCVBUF,
                (&raw const room).cast(),
                size_of::<libc::c_int>() as libc::socklen_t,
            );
        }
        let receiving = socket.try_clone()?;
        // Sending never waits: a machine that is not keeping up misses what it has no room for, as on any network.
        socket.set_nonblocking(true)?;
        // The two are one socket underneath, so the reader waits for itself.
        let shared = Arc::new(Shared { socket, directory, own, known: Mutex::default() });
        let weak = Arc::downgrade(&shared);
        std::thread::Builder::new().name("vswitch".into()).spawn(move || {
            // One byte more than a frame may have, to tell one that is too long.
            let mut buf = [0u8; 1519];
            loop {
                let (n, from) = match receiving.recv_from(&mut buf) {
                    Ok(got) => got,
                    Err(e) if matches!(e.kind(), ErrorKind::Interrupted) => continue,
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        wait_to_read(&receiving);
                        if weak.strong_count() == 0 {
                            return;
                        }
                        continue;
                    }
                    Err(_) => return,
                };
                let Some(shared) = weak.upgrade() else { return };
                let Some(from) = from.as_pathname() else { continue };
                if !FRAME.contains(&n) || from.parent() != Some(&shared.directory) || from == shared.own {
                    continue;
                }
                shared.learn(&buf[6..12].try_into().unwrap(), from);
                if !deliver(&buf[..n]) {
                    return;
                }
            }
        })?;
        Ok(VSwitch(shared))
    }

    /// Send one frame of the guest's to whom it is for, or to all.
    pub fn send(&self, frame: &[u8]) {
        if !FRAME.contains(&frame.len()) {
            return;
        }
        let to: [u8; 6] = frame[..6].try_into().unwrap();
        let shared = &self.0;
        let targets = {
            let mut known = shared.known.lock().unwrap();
            match known.addresses.get(&to).filter(|_| unicast(&to)) {
                Some(peer) => vec![peer.clone()],
                None => {
                    if known.listed.is_none_or(|at| at.elapsed() >= LISTED_FOR) {
                        known.peers = shared.list();
                        known.listed = Some(Instant::now());
                    }
                    known.peers.clone()
                }
            }
        };
        for peer in targets {
            // Refused: its machine has gone and left the socket behind. Anything else, such as no room, drops the
            // frame.
            if let Err(e) = shared.socket.send_to(frame, &peer) {
                if matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::NotFound) {
                    if e.kind() == ErrorKind::ConnectionRefused {
                        let _ = std::fs::remove_file(&peer);
                    }
                    let mut known = shared.known.lock().unwrap();
                    known.addresses.retain(|_, at| *at != peer);
                    known.peers.retain(|at| *at != peer);
                }
            }
        }
    }
}

fn wait_to_read(socket: &UnixDatagram) {
    let mut fd = libc::pollfd { fd: socket.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    // SAFETY: one descriptor, and a count of one.
    unsafe { libc::poll(&raw mut fd, 1, 500) };
}

impl Shared {
    fn learn(&self, address: &[u8; 6], from: &Path) {
        if !unicast(address) {
            return;
        }
        let mut known = self.known.lock().unwrap();
        if known.addresses.len() >= ADDRESSES && !known.addresses.contains_key(address) {
            known.addresses.clear();
        }
        known.addresses.insert(*address, from.to_path_buf());
    }

    /// The sockets of the other machines.
    fn list(&self) -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(&self.directory) else { return Vec::new() };
        entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_socket()))
            .map(|e| e.path())
            .filter(|p| *p != self.own && p.extension().is_some_and(|e| e == "sock"))
            .take(PEERS)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{channel, Receiver};

    const A: [u8; 6] = [2, 0, 0, 0, 0, 0xa];
    const B: [u8; 6] = [2, 0, 0, 0, 0, 0xb];
    const ALL: [u8; 6] = [0xff; 6];

    fn frame(to: [u8; 6], from: [u8; 6], length: usize) -> Vec<u8> {
        let mut f = [to, from].concat();
        f.resize(length, 7);
        f
    }

    fn directory(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("nvs-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        path
    }

    fn join(directory: &Path) -> (VSwitch, Receiver<Vec<u8>>) {
        let (tx, rx) = channel();
        (VSwitch::join(directory, move |f| tx.send(f.to_vec()).is_ok()).unwrap(), rx)
    }

    fn next(rx: &Receiver<Vec<u8>>) -> Vec<u8> {
        rx.recv_timeout(Duration::from_secs(5)).expect("no frame")
    }

    fn quiet(rx: &Receiver<Vec<u8>>) {
        assert_eq!(rx.recv_timeout(Duration::from_millis(200)).ok(), None);
    }

    #[test]
    fn frames_go_to_all_until_it_is_known_where_an_address_is() {
        let dir = directory("learn");
        let (a, at_a) = join(&dir);
        let (b, at_b) = join(&dir);
        let (_c, at_c) = join(&dir);
        a.send(&frame(ALL, A, 60));
        assert_eq!(next(&at_b), frame(ALL, A, 60));
        next(&at_c);
        quiet(&at_a);
        b.send(&frame(A, B, 1514));
        assert_eq!(next(&at_a).len(), 1514);
        quiet(&at_c);
        a.send(&frame(B, A, 60));
        next(&at_b);
        quiet(&at_c);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn what_is_not_a_frame_is_not_taken_and_what_is_remembered_is_bounded() {
        let dir = directory("hostile");
        let (a, at_a) = join(&dir);
        let other = UnixDatagram::bind(a.0.directory.join("other.sock")).unwrap();
        let to = a.0.own.clone();
        for length in [0, 1, 13, 1519, 2000] {
            let _ = other.send_to(&vec![0xff; length], &to);
        }
        quiet(&at_a);
        // Nor from a socket that is not in the directory, or has no name.
        let outside = dir.with_extension("outside");
        let _ = std::fs::remove_file(&outside);
        UnixDatagram::bind(&outside).unwrap().send_to(&frame(ALL, B, 60), &to).unwrap();
        UnixDatagram::unbound().unwrap().send_to(&frame(ALL, B, 60), &to).unwrap();
        quiet(&at_a);
        for n in 0..1000u16 {
            let [x, y] = n.to_be_bytes();
            while other.send_to(&frame(ALL, [2, 0, 0, 0, x, y], 60), &to).is_err() {
                std::thread::sleep(Duration::from_millis(1));
            }
            next(&at_a);
        }
        assert!(a.0.known.lock().unwrap().addresses.len() <= ADDRESSES);
        // Sending what is not a frame goes nowhere either.
        a.send(&[0xff; 13]);
        a.send(&[0xff; 4000]);
        other.set_nonblocking(true).unwrap();
        assert!(other.recv(&mut [0; 16]).is_err());
        std::fs::remove_file(outside).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_socket_left_behind_is_cleared_away() {
        let dir = directory("stale");
        let (a, _at_a) = join(&dir);
        let gone = dir.join("gone.sock");
        drop(UnixDatagram::bind(&gone).unwrap());
        a.send(&frame(ALL, A, 60));
        assert!(!gone.exists());
        let own = a.0.own.clone();
        drop(a);
        // The reader may hold it a moment longer.
        for _ in 0..100 {
            if !own.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!own.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_directory_others_can_get_into_is_turned_down() {
        use std::os::unix::fs::PermissionsExt;
        let dir = directory("open");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(VSwitch::join(&dir, |_| true).is_err());
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let link = dir.with_extension("link");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        assert!(VSwitch::join(&link, |_| true).is_err());
        std::fs::remove_file(link).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
