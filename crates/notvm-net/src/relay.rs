//! A bridge that needs root, split in two: a small process that keeps root and does nothing but vmnet, and the
//! machine's process, which does not have root and gets frames from it over a socket.
//!
//! vmnet starts only for root or a binary holding `com.apple.vm.networking`, which notvm does not. Run with `sudo`, the
//! whole VMM (device models, the C renderer, parsers of everything the guest sends) would be root for as long as the
//! machine runs. Whether a vmnet interface keeps working once its process has given up root is not something Apple
//! documents, and it cannot be found out without a sudo run, so the design does not lean on it: the process that
//! started vmnet is never asked to drop anything. It is a relay ([`serve`]) that moves Ethernet frames between vmnet and
//! a socketpair, and exits when the socket closes. The process the user started starts it first, then drops root
//! (`privileges` in the command line crate) and runs the machine; the machine's end is a [`Relay`], which is a
//! [`Link`] like the direct [`crate::bridge::Bridge`].
//!
//! The socket is a stream with a length in front of each frame, since a datagram socket on macOS carries 2 KiB by
//! default. Neither end takes a frame longer than the packet size vmnet reported, and a violation ends the relay.
//! Nothing here depends on vmnet, so the tests stand a fake [`Link`] in for it.
use crate::bridge::{Deliver, Link};
use std::io::{self, BufReader, Read, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The environment variable that tells the machine's process which descriptor holds its end of the socket, and what
/// the relay said about the interface (`<packet size> <MAC or ->`) in [`INFO_ENV`].
pub const FD_ENV: &str = "NOTVM_BRIDGE_FD";
pub const INFO_ENV: &str = "NOTVM_BRIDGE_INFO";

/// The frames waiting to go to the other end. A full queue drops: as a busy network does.
const QUEUE: usize = 512;
/// The longest the first line may be.
const HELLO_MOST: usize = 600;
/// How long a write may wait for the other end before the link is given up.
const STUCK: Duration = Duration::from_secs(10);
/// The packet size is at least an Ethernet frame with a VLAN tag, and vmnet's is not much more than a jumbo frame;
/// anything beyond this is not believed.
const PACKET_MOST: usize = 1 << 17;
const FRAME_LEAST: usize = 14;

/// What the relay says when it has started vmnet.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Hello {
    /// The longest frame either end may send.
    pub packet: usize,
    /// The address vmnet reports for the interface.
    pub mac: Option<String>,
}

/// The relay's first line: that vmnet has started, or why not.
pub fn hello_line(started: &Result<Hello, String>) -> String {
    match started {
        Ok(h) => format!("notvm-relay 1 ok {} {}\n", h.packet, h.mac.as_deref().unwrap_or("-")),
        Err(why) => {
            // One line, and not long.
            let why: String = why.chars().map(|c| if c.is_control() { ' ' } else { c }).take(500).collect();
            format!("notvm-relay 1 err {why}\n")
        }
    }
}

/// What a first line says: the [`Hello`], or the relay's own words for why vmnet did not start.
pub fn parse_hello(line: &str) -> Result<Hello, String> {
    let line = line.trim_end_matches(['\n', '\r']);
    let rest = line.strip_prefix("notvm-relay 1 ").ok_or("the bridge process answered in a way not understood")?;
    if let Some(why) = rest.strip_prefix("err ") {
        return Err(why.to_string());
    }
    let mut words = rest.strip_prefix("ok ").ok_or("the bridge process answered in a way not understood")?.split(' ');
    let packet: usize = words.next().and_then(|w| w.parse().ok()).ok_or("the bridge process gave no packet size")?;
    if !(1..=PACKET_MOST).contains(&packet) {
        return Err(format!("the bridge process gave a packet size of {packet}, which is not believed"));
    }
    let mac = match words.next() {
        None | Some("-") => None,
        Some(mac) if mac.len() <= 17 && mac.bytes().all(|b| b.is_ascii_hexdigit() || b == b':') => Some(mac.into()),
        Some(_) => return Err("the bridge process gave an address that is not a MAC".into()),
    };
    Ok(Hello { packet, mac })
}

/// Read the first line from `stream`, a byte at a time so that nothing after it is taken, for at most `wait`.
pub fn read_hello(stream: &mut UnixStream, wait: Duration) -> Result<Hello, String> {
    // macOS refuses a timeout on a socket whose other end has gone: the read below then says so.
    let _ = stream.set_read_timeout(Some(wait));
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(0) => return Err("the bridge process ended before it said whether vmnet started".into()),
            Ok(_) if byte[0] == b'\n' => break,
            Ok(_) if line.len() < HELLO_MOST => line.push(byte[0]),
            Ok(_) => return Err("the bridge process's first line is too long".into()),
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                return Err("the bridge process did not say whether vmnet started".into())
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    let _ = stream.set_read_timeout(None);
    parse_hello(&String::from_utf8_lossy(&line))
}

/// One frame, a length (4 bytes, big endian) then the bytes.
fn write_frame(to: &mut impl Write, frame: &[u8]) -> io::Result<()> {
    to.write_all(&(frame.len() as u32).to_be_bytes())?;
    to.write_all(frame)
}

/// The next frame, or `None` at the end of the stream. A length over `most` is an error, said before anything that
/// size is made.
fn read_frame(from: &mut impl Read, buffer: &mut Vec<u8>, most: usize) -> io::Result<Option<()>> {
    let mut length = [0u8; 4];
    match from.read_exact(&mut length) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let length = u32::from_be_bytes(length) as usize;
    if length > most {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "a frame longer than the packet size"));
    }
    buffer.resize(length, 0);
    from.read_exact(buffer)?;
    Ok(Some(()))
}

/// A thread that writes what is queued to `stream`, and gives the link up (shuts the stream) at the first failure.
fn writer(stream: UnixStream, closed: Arc<AtomicBool>) -> io::Result<SyncSender<Vec<u8>>> {
    let (queue, waiting) = sync_channel::<Vec<u8>>(QUEUE);
    stream.set_write_timeout(Some(STUCK))?;
    let mut out = io::BufWriter::new(stream.try_clone()?);
    std::thread::Builder::new().name("bridge-write".into()).spawn(move || {
        while let Ok(frame) = waiting.recv() {
            // What is already waiting goes out together.
            let mut sent = write_frame(&mut out, &frame);
            while sent.is_ok() {
                match waiting.try_recv() {
                    Ok(next) => sent = write_frame(&mut out, &next),
                    Err(_) => break,
                }
            }
            if sent.and_then(|()| out.flush()).is_err() {
                break;
            }
        }
        closed.store(true, Ordering::SeqCst);
        let _ = stream.shutdown(std::net::Shutdown::Both);
    })?;
    Ok(queue)
}

/// The machine's end: a [`Link`] whose frames go to the relay and come from it.
pub struct Relay {
    hello: Hello,
    queue: SyncSender<Vec<u8>>,
    closed: Arc<AtomicBool>,
    deliver: Arc<Mutex<Option<Deliver>>>,
}

impl Relay {
    /// The machine's end of `stream`, to a relay that has said `hello`.
    pub fn new(stream: UnixStream, hello: Hello) -> io::Result<Relay> {
        let closed = Arc::new(AtomicBool::new(false));
        let queue = writer(stream.try_clone()?, closed.clone())?;
        let deliver: Arc<Mutex<Option<Deliver>>> = Arc::default();
        let (reading, gone, most) = (deliver.clone(), closed.clone(), hello.packet);
        std::thread::Builder::new().name("bridge-read".into()).spawn(move || {
            let mut from = BufReader::with_capacity(64 << 10, stream);
            let mut frame = Vec::new();
            while let Ok(Some(())) = read_frame(&mut from, &mut frame, most) {
                if let Some(deliver) = reading.lock().unwrap().as_ref() {
                    if !deliver(&frame) {
                        break;
                    }
                }
            }
            gone.store(true, Ordering::SeqCst);
        })?;
        Ok(Relay { hello, queue, closed, deliver })
    }

    /// The address vmnet reported for the interface, if it did.
    pub fn mac(&self) -> Option<&str> {
        self.hello.mac.as_deref()
    }

    /// Whether the relay is gone: the link was given up, or the other end ended.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// The end the process that started the relay passed on, with what the relay said, if it did.
    pub fn inherited() -> Result<Option<Relay>, String> {
        let Some(fd) = std::env::var(FD_ENV).ok().and_then(|v| v.parse::<i32>().ok()) else { return Ok(None) };
        let info = std::env::var(INFO_ENV).unwrap_or_default();
        let hello = parse_hello(&format!("notvm-relay 1 ok {info}"))?;
        // SAFETY: only asks whether the descriptor is open.
        if unsafe { libc::fcntl(fd, libc::F_GETFD) } < 0 {
            return Err("the descriptor of the bridge process is not open".into());
        }
        // SAFETY: the process that started this one left this descriptor open for it, and nothing else here owns it.
        let stream = UnixStream::from(unsafe { OwnedFd::from_raw_fd(fd) });
        // Not for the programs this one starts.
        // SAFETY: an open descriptor of ours.
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
        Relay::new(stream, hello).map(Some).map_err(|e| e.to_string())
    }
}

impl Link for Relay {
    fn send(&self, frame: &[u8]) {
        if frame.len() < FRAME_LEAST || frame.len() > self.hello.packet || self.is_closed() {
            return;
        }
        // Never waits: the guest's processor is the caller. A frame that does not fit the queue is dropped.
        let _ = self.queue.try_send(frame.to_vec());
    }

    fn on_receive(&self, deliver: Deliver) {
        *self.deliver.lock().unwrap() = Some(deliver);
    }
}

/// The relay's end: move frames between `backend` (vmnet) and `stream` until the machine's side closes it, or breaks
/// the rules (a frame longer than `packet`). Returns why it ended.
pub fn serve(stream: UnixStream, backend: &dyn Link, packet: usize) -> io::Result<()> {
    let closed = Arc::new(AtomicBool::new(false));
    let queue = writer(stream.try_clone()?, closed.clone())?;
    let gone = closed.clone();
    backend.on_receive(Box::new(move |frame| {
        if !gone.load(Ordering::SeqCst) && frame.len() <= packet {
            let _ = queue.try_send(frame.to_vec());
        }
        !gone.load(Ordering::SeqCst)
    }));
    let mut from = BufReader::with_capacity(64 << 10, stream);
    let mut frame = Vec::new();
    let result = loop {
        match read_frame(&mut from, &mut frame, packet) {
            Ok(Some(())) => backend.send(&frame),
            Ok(None) => break Ok(()),
            Err(e) => break Err(e),
        }
    };
    closed.store(true, Ordering::SeqCst);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    /// A stand-in for vmnet: what is sent to it is recorded, and what it is told to `receive` goes to the machine.
    #[derive(Default)]
    struct Fake {
        sent: Mutex<Vec<Vec<u8>>>,
        deliver: Mutex<Option<Deliver>>,
    }

    impl Fake {
        fn receive(&self, frame: &[u8]) -> bool {
            self.deliver.lock().unwrap().as_ref().is_some_and(|d| d(frame))
        }
    }

    impl Link for Fake {
        fn send(&self, frame: &[u8]) {
            self.sent.lock().unwrap().push(frame.to_vec());
        }
        fn on_receive(&self, deliver: Deliver) {
            *self.deliver.lock().unwrap() = Some(deliver);
        }
    }

    fn frame(first: u8, length: usize) -> Vec<u8> {
        let mut f = vec![first; length];
        f[..6].copy_from_slice(&[0xff; 6]);
        f
    }

    fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
        for _ in 0..500 {
            if done() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out waiting for {what}");
    }

    fn joined(packet: usize) -> (Relay, Arc<Fake>, std::thread::JoinHandle<io::Result<()>>) {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let fake = Arc::new(Fake::default());
        let backend = fake.clone();
        let relaying = std::thread::spawn(move || serve(theirs, backend.as_ref(), packet));
        let relay = Relay::new(ours, Hello { packet, mac: Some("aa:bb:cc:dd:ee:ff".into()) }).unwrap();
        (relay, fake, relaying)
    }

    #[test]
    fn frames_go_both_ways_whole_and_in_order() {
        let (relay, fake, _relaying) = joined(1518);
        let (arrived, seen) = channel();
        relay.on_receive(Box::new(move |f| arrived.send(f.to_vec()).is_ok()));
        for n in 0..50u8 {
            relay.send(&frame(n, 60 + n as usize));
        }
        wait_for("the frames to reach vmnet", || fake.sent.lock().unwrap().len() == 50);
        for (n, got) in fake.sent.lock().unwrap().iter().enumerate() {
            assert_eq!(got, &frame(n as u8, 60 + n));
        }
        // The other way, up to the packet size.
        assert!(fake.receive(&frame(7, 1518)));
        assert!(fake.receive(&frame(8, 14)));
        assert_eq!(seen.recv_timeout(Duration::from_secs(5)).unwrap(), frame(7, 1518));
        assert_eq!(seen.recv_timeout(Duration::from_secs(5)).unwrap(), frame(8, 14));
        assert_eq!(relay.mac(), Some("aa:bb:cc:dd:ee:ff"));
    }

    #[test]
    fn a_frame_too_short_or_too_long_does_not_leave_the_machine() {
        let (relay, fake, _relaying) = joined(1518);
        relay.send(&[0; 13]);
        relay.send(&frame(1, 1519));
        relay.send(&frame(2, 100));
        wait_for("the one good frame", || !fake.sent.lock().unwrap().is_empty());
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(fake.sent.lock().unwrap().len(), 1);
        assert!(!relay.is_closed());
    }

    #[test]
    fn a_machine_that_sends_a_frame_over_the_size_ends_the_relay_before_anything_is_made() {
        let (mut ours, theirs) = UnixStream::pair().unwrap();
        let fake = Arc::new(Fake::default());
        let backend = fake.clone();
        let relaying = std::thread::spawn(move || serve(theirs, backend.as_ref(), 1518));
        write_frame(&mut ours, &frame(1, 100)).unwrap();
        // A length of 4 GiB less one, and no bytes: nothing of that size is allocated.
        ours.write_all(&u32::MAX.to_be_bytes()).unwrap();
        let ended = relaying.join().unwrap();
        assert_eq!(ended.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(fake.sent.lock().unwrap().len(), 1, "what came before it was passed on");
    }

    #[test]
    fn the_relay_ends_when_the_machine_does_and_vmnet_is_told_the_machine_is_gone() {
        let (relay, fake, relaying) = joined(1518);
        relay.send(&frame(1, 60));
        wait_for("the frame to reach vmnet", || !fake.sent.lock().unwrap().is_empty());
        drop(relay);
        // The relay's reader sees the end once every holder of the machine's end has let go.
        relay_ended(relaying);
        wait_for("vmnet to be told", || !fake.receive(&frame(2, 60)));
    }

    fn relay_ended(relaying: std::thread::JoinHandle<io::Result<()>>) {
        assert!(relaying.join().unwrap().is_ok());
    }

    #[test]
    fn a_full_queue_drops_frames_and_never_waits() {
        // Nobody reads the other end, so the writer's socket fills.
        let (ours, theirs) = UnixStream::pair().unwrap();
        let relay = Relay::new(ours, Hello { packet: 1518, mac: None }).unwrap();
        let start = std::time::Instant::now();
        for n in 0..200_000u32 {
            relay.send(&frame(n as u8, 1500));
        }
        assert!(start.elapsed() < Duration::from_secs(5), "sending waited for a reader that was not there");
        drop(theirs);
    }

    #[test]
    fn the_first_line_says_whether_vmnet_started() {
        let ok = Hello { packet: 1518, mac: Some("0a:00:27:00:00:01".into()) };
        assert_eq!(parse_hello(&hello_line(&Ok(ok.clone()))).unwrap(), ok);
        let none = Hello { packet: 65536, mac: None };
        assert_eq!(parse_hello(&hello_line(&Ok(none.clone()))).unwrap(), none);
        let said = hello_line(&Err("vmnet refused\nto start".into()));
        assert_eq!(said.matches('\n').count(), 1);
        assert_eq!(parse_hello(&said).unwrap_err(), "vmnet refused to start");
        for bad in [
            "",
            "hello",
            "notvm-relay 2 ok 1518 -",
            "notvm-relay 1 ok",
            "notvm-relay 1 ok 0 -",
            "notvm-relay 1 ok 99999999 -",
            "notvm-relay 1 ok 1518 not-a-mac",
            "notvm-relay 1 ok x -",
        ] {
            assert!(parse_hello(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_first_line_is_read_without_taking_what_follows() {
        let (mut reader, mut writer) = UnixStream::pair().unwrap();
        writer.write_all(hello_line(&Ok(Hello { packet: 1518, mac: None })).as_bytes()).unwrap();
        write_frame(&mut writer, &frame(3, 64)).unwrap();
        assert_eq!(read_hello(&mut reader, Duration::from_secs(2)).unwrap().packet, 1518);
        let mut buffer = Vec::new();
        assert!(read_frame(&mut reader, &mut buffer, 1518).unwrap().is_some());
        assert_eq!(buffer, frame(3, 64));
        // A relay that says nothing is waited for only so long, and one that ends is said to have ended.
        let (mut quiet, _held) = UnixStream::pair().unwrap();
        assert!(read_hello(&mut quiet, Duration::from_millis(50)).unwrap_err().contains("did not say"));
        let (mut ended, other) = UnixStream::pair().unwrap();
        drop(other);
        let said = read_hello(&mut ended, Duration::from_secs(1)).unwrap_err();
        assert!(said.contains("ended"), "{said}");
        let (mut long, mut other) = UnixStream::pair().unwrap();
        other.write_all(&[b'x'; 700]).unwrap();
        assert!(read_hello(&mut long, Duration::from_secs(1)).unwrap_err().contains("too long"));
    }
}
