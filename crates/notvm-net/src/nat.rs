//! User-mode NAT: answers ARP/DHCP locally and proxies ICMP/UDP/TCP through host sockets.
//!
//! Guest network: 10.0.2.0/24, guest 10.0.2.15, gateway 10.0.2.2 (which reaches the host's loopback only where the
//! machine was given leave: see [`HostAccess`]),
//! DNS 10.0.2.3 (forwarded to the host's resolver). Host ports can be forwarded to the guest (e.g. for SSH); the
//! guest sees those connections coming from the gateway.
//!
//! IPv6: the gateway advertises fd00:a::/64, from which the guest makes its own address (SLAAC), and itself at
//! fd00:a::2 as the name server (on a network of the guest's own, a random unique local prefix and its ::1). Over
//! IPv6 the gateway answers for names only, and the Mac itself is out of reach at any of its addresses.
//!
//! A host-only network ([`Nat::host_only`]) has nothing beyond the gateway: no address out in the world over either
//! IP, and no names, a name question being a way out. The gateway still reaches what of the Mac it was given leave
//! for, and forwarded ports still lead in.
use crate::bridge::Link;
use crate::dav::Dav;
use crate::helper::{self, Helper};
use crate::limit::{self, Limit};
use crate::pcap::Pcap;
use crate::pkt::*;
use crate::printing::{self, Printing};
use crate::vswitch::VSwitch;
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

pub const GUEST_IP: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 15);
pub const GW_IP: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 2);
pub const DNS_IP: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 3);
pub const GW_MAC: [u8; 6] = [0x52, 0x55, 0x0a, 0x00, 0x02, 0x02];
/// The guest's IPv6 network, a unique local one, fd00:a::/64.
pub const PREFIX6: Ipv6Addr = Ipv6Addr::new(0xfd00, 0xa, 0, 0, 0, 0, 0, 0);
/// The gateway's IPv6 address on it, which also answers for names.
pub const GW6: Ipv6Addr = Ipv6Addr::new(0xfd00, 0xa, 0, 0, 0, 0, 0, 2);
const MSS: usize = 1460;
/// The same over IPv6, whose header is 20 bytes longer.
const MSS6: usize = MSS - 20;
/// How long the guest may keep the gateway as its IPv6 router without hearing from it again, in seconds.
const ROUTER_LIFETIME: u16 = 1800;
/// How often the gateway says so again.
const ADVERTISE_EVERY: Duration = Duration::from_secs(600);
/// The most read from a host connection at once.
const READ_SIZE: usize = 64 << 10;

/// Guest port, remote ip, remote port, and the guest's own address: over IPv4 always the one it was given, over IPv6
/// whichever of its addresses it chose.
type TcpKey = (u16, IpAddr, u16, IpAddr);
type UdpKey = (u16, IpAddr, u16, IpAddr);

fn seq_lt(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) < 0
}

struct TcpState {
    g_next: u32,
    our_seq: u32,
    acked: u32,
    win: u32,
    /// How far the guest's window field is shifted: zero unless both ends agreed to scale.
    shift: u8,
    connected: bool,
    /// Opened from the host through a forwarded port, so the guest answers our SYN.
    inbound: bool,
    fin_sent: bool,
    fin_rcvd: bool,
    closed: bool,
    lost: Unacked,
    silence: Silence,
}

/// How long nothing has come from the guest, as [`Nat::sweep`] counts it: time the guest spends paused is left out.
#[derive(Default)]
struct Silence {
    /// Since the guest's last segment on this connection.
    quiet: Duration,
    /// How many times it has been asked since then whether it still has the connection.
    asked: u32,
    /// Since the host side ended, or the guest last sent anything after that.
    closing: Duration,
}

/// What has gone to the guest and not been acknowledged, to be sent again. The way to the guest loses nothing, but a
/// guest short of memory drops what it had said it had room for.
#[derive(Default)]
struct Unacked {
    data: VecDeque<u8>,
    /// Since when the guest has acknowledged nothing more.
    since: Option<Instant>,
    /// How often it has been sent again since then.
    tries: u32,
}

/// How long the guest has to acknowledge before data is sent again, at first: twice as long each time after.
const RESEND_AFTER: Duration = Duration::from_millis(200);

impl TcpState {
    /// Count what is about to be sent: `data`, or with none a FIN.
    fn sending(&mut self, data: &[u8]) {
        if self.our_seq == self.acked {
            (self.lost.since, self.lost.tries) = (Some(Instant::now()), 0);
        }
        self.our_seq = self.our_seq.wrapping_add(data.len().max(1) as u32);
        self.lost.data.extend(data);
    }

    /// The guest has everything before `ack`.
    fn acknowledged(&mut self, ack: u32) {
        let more = ack.wrapping_sub(self.acked) as usize;
        if more > 0 {
            self.lost.data.drain(..more.min(self.lost.data.len()));
            (self.lost.since, self.lost.tries) = (Some(Instant::now()), 0);
        }
        self.acked = ack;
    }

    /// For how long this connection has been about to end, or the guest has left something on it unanswered. None for
    /// one in use, however quiet it is.
    fn failing(&self) -> Option<Duration> {
        let silence = &self.silence;
        let unanswered = silence.asked > 0 || self.lost.tries > 0;
        let since = if self.fin_sent { silence.closing } else { silence.quiet };
        (!self.closed && (self.fin_sent || unanswered) && !since.is_zero()).then_some(since)
    }
}

struct Flow {
    st: Mutex<TcpState>,
    cv: Condvar,
    writer: Mutex<Option<TcpStream>>,
    /// What the guest sent and is still to be written to the host: each connection has a thread for that, so that
    /// one the other end is slow to read holds up nothing but itself.
    upload: Mutex<Option<Sender<Upload>>>,
    held: Arc<Held>,
}

/// What all connections together hold.
#[derive(Default)]
struct Totals {
    flows: AtomicUsize,
    queued: AtomicUsize,
}

/// What one connection holds, for as long as any thread still works for it: one that both ends have finished with is
/// forgotten at once, but what the guest sent may take the host much longer to accept.
struct Held {
    totals: Arc<Totals>,
    /// The uploads waiting to be written, as [`upload_cost`] counts them.
    queued: AtomicUsize,
}

impl Held {
    /// Another connection, unless there are `most`.
    fn new(totals: &Arc<Totals>, most: usize) -> Option<Arc<Held>> {
        let held = Arc::new(Held { totals: totals.clone(), queued: AtomicUsize::new(0) });
        (totals.flows.fetch_add(1, Ordering::AcqRel) < most).then_some(held)
    }

    /// Whether another `cost` may wait. A connection with nothing waiting always gets on.
    fn room(&self, cost: usize) -> bool {
        let queued = self.queued.load(Ordering::Acquire);
        queued == 0 || queued + cost <= UPLOAD_HELD && self.totals.queued.load(Ordering::Acquire) + cost <= UPLOADS_HELD
    }

    fn add(&self, cost: usize) {
        self.queued.fetch_add(cost, Ordering::AcqRel);
        self.totals.queued.fetch_add(cost, Ordering::AcqRel);
    }

    fn done(&self, cost: usize) {
        self.queued.fetch_sub(cost, Ordering::AcqRel);
        self.totals.queued.fetch_sub(cost, Ordering::AcqRel);
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.totals.queued.fetch_sub(*self.queued.get_mut(), Ordering::AcqRel);
        self.totals.flows.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Flow {
    fn new(st: TcpState, writer: Option<TcpStream>, held: Arc<Held>) -> Arc<Flow> {
        Arc::new(Flow {
            st: Mutex::new(st),
            cv: Condvar::new(),
            writer: Mutex::new(writer),
            upload: Mutex::new(None),
            held,
        })
    }
}

/// Part of what the guest sent, to be written and then acknowledged.
struct Upload {
    data: Vec<u8>,
    /// Nothing comes after this.
    fin: bool,
    /// The acknowledgement that writing it earns.
    ack: (u32, u32),
    need_ack: bool,
}

struct Inner {
    tx: SyncSender<Vec<u8>>,
    guest_mac: Mutex<[u8; 6]>,
    tcp: Mutex<HashMap<TcpKey, Arc<Flow>>>,
    totals: Arc<Totals>,
    udp: Mutex<HashMap<UdpKey, Arc<UdpSocket>>>,
    /// Datagrams from the guest still waiting for some of their fragments.
    fragments: Mutex<Reassembly>,
    fragment_id: AtomicU32,
    /// Where every frame in either direction is recorded, if anywhere.
    capture: Mutex<Option<Pcap>>,
    /// Speed limits towards the guest and from it.
    down: OnceLock<Limit>,
    up: OnceLock<Limit>,
    /// A folder served to the guest at port 80 of the gateway.
    share: OnceLock<Dav>,
    helper: OnceLock<Helper>,
    printing: OnceLock<Printing>,
    lan: OnceLock<Lan>,
    /// Acknowledgements held back to keep uploads to their speed: when each is due, whose, and up to where.
    later: OnceLock<SyncSender<(Instant, TcpKey, u32)>>,
    /// Frames from the guest, waiting for the thread that handles them.
    outbound: OnceLock<SyncSender<Vec<u8>>>,
    /// Whether the guest is held still, when it can be.
    paused: OnceLock<Box<dyn Fn() -> bool + Send + Sync>>,
    /// Set once router advertisements are sent every so often.
    advertising: OnceLock<()>,
    /// What of the Mac's own loopback the guest may reach at the gateway's address.
    host: OnceLock<HostAccess>,
    /// Set for a network with nothing beyond the gateway.
    host_only: OnceLock<()>,
    /// Set when the guest may not ask any time server the time (see [`Nat::block_time_sync`]).
    no_time: OnceLock<()>,
    /// The network of machines the guest is on, in place of all the above.
    switch: OnceLock<Box<dyn Wire>>,
    /// Set when the wire is a bridge to the Mac's own network (see [`Nat::bridge`]).
    bridged: OnceLock<()>,
    /// The ports forwarded in so far, as (host port, guest port), in the order they were opened.
    forwards: Mutex<Vec<(u16, u16)>>,
    /// How many pings are being waited for.
    pings: AtomicUsize,
    /// The address of the adapter as it was made, which the guest's DHCP messages name.
    adapter_mac: OnceLock<[u8; 6]>,
    /// The address a DHCP answer last gave the guest, until it says or asks something that means it is gone, and when
    /// its time is up if it has one.
    leased: Mutex<Option<(Ipv4Addr, Option<Instant>)>>,
    /// The number of the last DHCP request the guest sent over a wire, which the answer to it repeats.
    asked: Mutex<Option<[u8; 4]>>,
    /// Seconds from `born` to the first such answer.
    joined: OnceLock<u64>,
    born: Instant,
    /// Set for a guest that was carried on from where it was saved, whose answers do not date from a start.
    resumed: OnceLock<()>,
    /// The most flows of each kind at once.
    caps: Caps,
    /// Set once a thread looks after the connections (see [`Nat::sweep`]).
    swept: OnceLock<()>,
    /// Set once the log has said that connections are ended to make room.
    crowded: OnceLock<()>,
    /// Lets tests reach a listener on the Mac's IPv6 loopback, which the guest never may.
    #[cfg(test)]
    loopback6: std::sync::atomic::AtomicBool,
    /// Addresses tests have the Mac take as its own, besides those it has.
    #[cfg(test)]
    own6: Mutex<Vec<Ipv6Addr>>,
    #[cfg(test)]
    own4: Mutex<Vec<Ipv4Addr>>,
}

/// The most flows the guest may have open at once. Each takes a thread or two, and a socket. And how long one of them
/// may stall.
#[derive(Clone, Copy)]
struct Caps {
    tcp: usize,
    udp: usize,
    pings: usize,
    stalled: Duration,
}

const CAPS: Caps = Caps { tcp: 1024, udp: 256, pings: 16, stalled: STALLED };

/// How long a connection may be held up by a guest that will take nothing more, and say nothing, before it is cut; and
/// how long the guest may leave the end of one unacknowledged. Time the guest spends paused does not count.
const STALLED: Duration = Duration::from_secs(600);

/// A connection may be quiet for as long as its ends like, but each end has to be there still. One with nothing to say
/// for `KEEP_QUIET` is asked, every `KEEP_EVERY`, and cut only when `KEEP_ASKED` questions in a row had no answer. The
/// Mac asks the far end in the same way ([`keep_alive`]).
const KEEP_QUIET: Duration = Duration::from_secs(1800);
const KEEP_EVERY: Duration = Duration::from_secs(60);
const KEEP_ASKED: u32 = 10;
/// How often the connections are looked over.
const SWEEP_EVERY: Duration = Duration::from_secs(15);
/// How many connections past the most there may be for the moment that those ended to make room take to go.
const LEAVING: usize = 16;

/// What of the Mac the guest may reach at the gateway's address. The gateway is the Mac's loopback only for ports
/// the machine was given leave for: a guest that reached all of it would reach whatever listens there, such as the
/// debugger of the machine itself or a database. The folder, the helper and printing are the gateway's own, apart
/// from this.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum HostAccess {
    #[default]
    Nothing,
    Ports(Vec<u16>),
    Everything,
}

impl HostAccess {
    fn allows(&self, port: u16) -> bool {
        match self {
            HostAccess::Nothing => false,
            HostAccess::Ports(ports) => ports.contains(&port),
            HostAccess::Everything => true,
        }
    }
}

/// Where an address the guest was given is good.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reach {
    /// Behind the NAT: an address private to this machine.
    Nat,
    /// On the Mac's own network (see [`Nat::bridge`]).
    Bridged,
    /// On a network of machines (see [`Nat::join`]).
    Machines,
}

/// The guest's IPv4 address, as DHCP gave it (see [`Nat::lease`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lease {
    pub address: Ipv4Addr,
    pub reach: Reach,
    /// Seconds from the start of this run to the first answer; None for a guest that was resumed.
    pub joined: Option<u64>,
}

/// The network whose guest's address is asked for from outside (see [`Nat::report`]).
static REPORTED: OnceLock<Nat> = OnceLock::new();

/// The lease of the reported network: None for a machine with no network, `Some(None)` while its guest has none.
pub fn reported() -> Option<Option<Lease>> {
    REPORTED.get().map(Nat::lease)
}

/// Counts a ping while it lives, wherever its thread ends.
struct Ping(Arc<Inner>);

impl Drop for Ping {
    fn drop(&mut self) {
        self.0.pings.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Let `socket` send the longest datagrams there are: macOS refuses more than 9216 bytes unless asked.
fn roomy(socket: &UdpSocket) {
    let size: libc::c_int = 1 << 17;
    let length = std::mem::size_of_val(&size) as libc::socklen_t;
    // SAFETY: the option is an int, and `size` is one for as long as the call.
    unsafe {
        libc::setsockopt(socket.as_raw_fd(), libc::SOL_SOCKET, libc::SO_SNDBUF, (&raw const size).cast(), length);
    }
}

/// Have the Mac ask the far end of a quiet connection whether it is still there, and break the connection if not.
fn keep_alive(stream: &TcpStream) {
    let options = [
        (libc::SOL_SOCKET, libc::SO_KEEPALIVE, 1),
        (libc::IPPROTO_TCP, libc::TCP_KEEPALIVE, KEEP_QUIET.as_secs() as libc::c_int),
        (libc::IPPROTO_TCP, libc::TCP_KEEPINTVL, KEEP_EVERY.as_secs() as libc::c_int),
        (libc::IPPROTO_TCP, libc::TCP_KEEPCNT, KEEP_ASKED as libc::c_int),
    ];
    for (level, option, value) in options {
        let length = std::mem::size_of_val(&value) as libc::socklen_t;
        // SAFETY: each option is an int, and `value` is one for as long as the call.
        unsafe { libc::setsockopt(stream.as_raw_fd(), level, option, (&raw const value).cast(), length) };
    }
}

/// Whether a read only ran out of the time it was given. A far end that stopped answering is an error of its own
/// (`TimedOut`), and the end of the connection.
fn nothing_yet(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::WouldBlock
}

/// Start a thread, or say that it could not be, as a machine out of them cannot be allowed to stop the monitor.
fn spawn(name: &str, work: impl FnOnce() + Send + 'static) -> bool {
    std::thread::Builder::new().name(name.into()).spawn(work).is_ok()
}

/// Where the guest's frames go when they are not handled here: to other machines, or to the Mac's network.
trait Wire: Send + Sync {
    fn send(&self, frame: &[u8]);
}

impl Wire for VSwitch {
    fn send(&self, frame: &[u8]) {
        VSwitch::send(self, frame);
    }
}

impl Wire for Arc<dyn Link> {
    fn send(&self, frame: &[u8]) {
        Link::send(&**self, frame);
    }
}

/// One frame that comes in from the wire: take it if it is for the guest or for everyone, as an adapter does, and say
/// whether the guest is still there to take more. What a guest that is behind, or paused, has no room for is waited with
/// if `wait`, and dropped if not: the process that has a bridge gives up one that is held up for long.
fn from_wire(inner: &std::sync::Weak<Inner>, frame: &[u8], wait: bool) -> bool {
    let Some(inner) = inner.upgrade() else { return false };
    let nat = Nat(inner);
    if frame.len() < 14 {
        return true;
    }
    let own = *nat.0.guest_mac.lock().unwrap();
    if frame[0] & 1 == 0 && frame[..6] != own {
        return true;
    }
    nat.record(frame);
    nat.overhear(frame, false);
    // Waiting here holds back the wire's own thread, which is what a slow line does.
    nat.pace(frame.len());
    if wait {
        return nat.0.tx.send(frame.to_vec()).is_ok();
    }
    !matches!(nat.0.tx.try_send(frame.to_vec()), Err(TrySendError::Disconnected(_)))
}

/// How long the gateway's own answer lends the address for, in seconds.
const LEASE_SECONDS: u32 = 86400;

const DHCP_ACK: u8 = 5;
const DHCP_NAK: u8 = 6;
const DHCP_RELEASE: u8 = 7;

/// The type of the DHCP message `d`, the payload of its datagram: None if it is no such message.
fn dhcp_type(d: &[u8]) -> Option<u8> {
    dhcp_option(d, 53)?.first().copied()
}

/// What option `wanted` of the DHCP message `d` holds, the last one if it comes more than once.
fn dhcp_option(d: &[u8], wanted: u8) -> Option<&[u8]> {
    if d.len() < 241 || d[236..240] != [0x63, 0x82, 0x53, 0x63] {
        return None;
    }
    let mut found = None;
    let mut i = 240;
    while i + 1 < d.len() && d[i] != 255 {
        if d[i] == 0 {
            i += 1;
            continue;
        }
        let (code, len) = (d[i], d[i + 1] as usize);
        if code == wanted {
            found = d.get(i + 2..i + 2 + len).or(found);
        }
        i += 2 + len;
    }
    found
}

/// Whether `port` of `proto` (UDP or TCP) is where a time server answers: NTP and the time it sends under NTS (UDP 123),
/// NTS key exchange (TCP 4460), the Time Protocol of `rdate` (37), Daytime (13) and Roughtime (UDP 2002).
pub fn time_service(proto: u8, port: u16) -> bool {
    match proto {
        PROTO_UDP => matches!(port, 13 | 37 | 123 | 2002),
        PROTO_TCP => matches!(port, 13 | 37 | 4460),
        _ => false,
    }
}

#[derive(Clone)]
pub struct Nat(Arc<Inner>);

/// The name server to ask: the first IPv4 one the Mac lists, or if it lists none, Cloudflare's, which the log says.
fn host_resolver() -> Ipv4Addr {
    static KNOWN: Mutex<Option<(Instant, Ipv4Addr, bool)>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap();
    if let Some((at, server, _)) = known.as_ref() {
        if at.elapsed() < RESOLVER_FOR {
            return *server;
        }
    }
    let listed = std::fs::read_to_string("/etc/resolv.conf").ok().and_then(|s| {
        s.lines().find_map(|l| {
            let mut it = l.split_whitespace();
            (it.next() == Some("nameserver")).then(|| it.next()?.parse::<Ipv4Addr>().ok()).flatten()
        })
    });
    let fallback = listed.is_none();
    let was_fallback = known.as_ref().is_some_and(|(_, _, f)| *f);
    if fallback && !was_fallback {
        eprintln!("notvm: the Mac lists no IPv4 name server; names are asked of 1.1.1.1 instead");
    }
    let server = listed.unwrap_or(Ipv4Addr::new(1, 1, 1, 1));
    *known = Some((Instant::now(), server, fallback));
    server
}

/// How long the Mac's name server is taken to stay as it was last read. It is asked for with every datagram.
const RESOLVER_FOR: Duration = Duration::from_secs(5);

/// How many of the guest's frames may wait to be handled.
const OUTBOUND: usize = 1024;

const MSS_OPTION: [u8; 4] = [2, 4, (MSS >> 8) as u8, MSS as u8];
/// By how many bits our window is scaled, for a guest that offers to scale: about a megabyte.
const WINDOW_SHIFT: u8 = 4;
/// The most sent to the guest without its acknowledgement. Some adapters and drivers hold acknowledgements back, so
/// more than 64 KiB has to be on the way for a fast download.
const MAX_IN_FLIGHT: u32 = 512 << 10;
/// The most of one connection's upload held while the host has yet to take it. More than the guest's window.
const UPLOAD_HELD: usize = 2 << 20;
/// The same of all connections together.
const UPLOADS_HELD: usize = 256 << 20;

/// The most acknowledgements held back at once. A connection with one more to hold writes no further until there is
/// room: a guest that sends on without waiting for them is otherwise remembered for every segment.
const LATER: usize = 1024;
/// What a piece of an upload counts for against [`UPLOAD_HELD`] at the least. Each costs more than its bytes to keep,
/// and a guest may send them one byte at a time.
const UPLOAD_LEAST: usize = 512;

fn upload_cost(length: usize) -> usize {
    if length == 0 {
        0
    } else {
        length.max(UPLOAD_LEAST)
    }
}

/// The window scale a SYN offers, from its options.
fn offered_scale(mut options: &[u8]) -> Option<u8> {
    while let [kind, rest @ ..] = options {
        match (kind, rest) {
            (0, _) => break,
            (1, _) => options = rest,
            (_, [length, ..]) if (2..=options.len()).contains(&(*length as usize)) => {
                if let (3, 3) = (kind, length) {
                    return Some(options[2].min(14));
                }
                options = &options[*length as usize..];
            }
            _ => break,
        }
    }
    None
}

fn initial_seq() -> u32 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos()
}

/// Whether `data` is as its sender summed it. Over IPv4, UDP may go without a checksum.
fn intact(src: IpAddr, dst: IpAddr, proto: u8, data: &[u8]) -> bool {
    let sum = match proto {
        PROTO_UDP if src.is_ipv4() && data.get(6..8) == Some(&[0, 0]) => return true,
        PROTO_UDP | PROTO_TCP | PROTO_ICMPV6 => pseudo_sum(src, dst, proto, data.len()),
        PROTO_ICMP => 0,
        _ => return true,
    };
    checksum(data, sum) == 0
}

/// How many routers away `ip` is made to seem.
fn hops(ip: Ipv4Addr) -> u8 {
    if ip.is_private() || ip.is_loopback() {
        return 2;
    }
    let [a, b, c, _] = ip.octets();
    8 + ((u32::from_be_bytes([0, a, b, c]).wrapping_mul(0x9e37_79b1) >> 24) % 9) as u8
}

/// The same over IPv6, the same for every address of a site (its /48).
fn hops6(ip: Ipv6Addr) -> u8 {
    if ip.segments()[0] & 0xfe00 == 0xfc00 || ip.is_loopback() {
        return 2;
    }
    let o = ip.octets();
    let site = u64::from_be_bytes([0, 0, o[0], o[1], o[2], o[3], o[4], o[5]]);
    8 + ((site.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 56) % 9) as u8
}

/// The network the guest finds itself on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lan {
    pub guest: Ipv4Addr,
    pub gateway: Ipv4Addr,
    pub dns: Ipv4Addr,
    pub gateway_mac: [u8; 6],
    /// The gateway's IPv6 address, which also answers for names. Its /64 is the guest's IPv6 network.
    pub router6: Ipv6Addr,
}

/// The usual one. It is the one QEMU makes, address for address, and so is known by it.
const USUAL: Lan = Lan { guest: GUEST_IP, gateway: GW_IP, dns: DNS_IP, gateway_mac: GW_MAC, router6: GW6 };

impl Lan {
    /// One like a home router's: it hands out the addresses and answers for names itself. Over IPv6 it has a unique
    /// local network of its own, made from `global_id` as RFC 4193 says, and is the first address on it.
    pub fn private(gateway_mac: [u8; 6], subnet: u8, host: u8, global_id: [u8; 5]) -> Lan {
        let gateway = Ipv4Addr::new(192, 168, subnet, 1);
        let [a, b, c, d, e] = global_id;
        let router6 = Ipv6Addr::from([0xfd, a, b, c, d, e, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
        Lan { guest: Ipv4Addr::new(192, 168, subnet, host.max(2)), gateway, dns: gateway, gateway_mac, router6 }
    }

    /// The guest's IPv6 network, a /64.
    fn prefix6(&self) -> Ipv6Addr {
        Ipv6Addr::from(u128::from(self.router6) & !u128::from(u64::MAX))
    }

    /// Whether `ip` is on the guest's own link over IPv6, where nothing but the gateway answers.
    fn on_link6(&self, ip: Ipv6Addr) -> bool {
        ip.is_unicast_link_local() || ip.segments()[..4] == self.router6.segments()[..4]
    }

    /// Whether the gateway answers for `ip`: any address of its network but the guest's own.
    fn neighbour(&self, ip: Ipv4Addr) -> bool {
        ip.octets()[..3] == self.gateway.octets()[..3] && ip != self.guest
    }

    /// The gateway's IPv6 link-local address, made from its MAC address as SLAAC makes one (EUI-64).
    fn link_local(&self) -> Ipv6Addr {
        let m = self.gateway_mac;
        Ipv6Addr::from([0xfe, 0x80, 0, 0, 0, 0, 0, 0, m[0] ^ 2, m[1], m[2], 0xff, 0xfe, m[3], m[4], m[5]])
    }

    /// Whether `ip` is one of the gateway's IPv6 addresses.
    fn gateway6(&self, ip: Ipv6Addr) -> bool {
        ip == self.router6 || ip == self.link_local()
    }
}

impl Nat {
    /// `tx` receives Ethernet frames destined for the guest, whose adapter has the address `guest_mac`.
    ///
    /// The address is learned again from every frame the guest sends, but a resumed guest may send none for a long
    /// while, and a connection forwarded to it meanwhile must be addressed to it: TCP ignores what is broadcast.
    pub fn new(tx: SyncSender<Vec<u8>>, guest_mac: [u8; 6]) -> Nat {
        let nat = Nat::with_caps(tx, CAPS);
        *nat.0.guest_mac.lock().unwrap() = guest_mac;
        let _ = nat.0.adapter_mac.set(guest_mac);
        nat
    }

    fn with_caps(tx: SyncSender<Vec<u8>>, caps: Caps) -> Nat {
        limit::raise_file_limit();
        Nat(Arc::new(Inner {
            tx,
            guest_mac: Mutex::new([0xff; 6]),
            tcp: Mutex::new(HashMap::new()),
            totals: Arc::default(),
            udp: Mutex::new(HashMap::new()),
            fragments: Default::default(),
            fragment_id: Default::default(),
            capture: Mutex::new(None),
            down: OnceLock::new(),
            up: OnceLock::new(),
            share: OnceLock::new(),
            helper: OnceLock::new(),
            printing: OnceLock::new(),
            lan: OnceLock::new(),
            later: OnceLock::new(),
            outbound: OnceLock::new(),
            paused: OnceLock::new(),
            advertising: OnceLock::new(),
            host: OnceLock::new(),
            host_only: OnceLock::new(),
            no_time: OnceLock::new(),
            switch: OnceLock::new(),
            bridged: OnceLock::new(),
            forwards: Mutex::new(Vec::new()),
            pings: AtomicUsize::new(0),
            adapter_mac: OnceLock::new(),
            leased: Mutex::new(None),
            asked: Mutex::new(None),
            joined: OnceLock::new(),
            born: Instant::now(),
            resumed: OnceLock::new(),
            caps,
            swept: OnceLock::new(),
            crowded: OnceLock::new(),
            #[cfg(test)]
            loopback6: Default::default(),
            #[cfg(test)]
            own6: Default::default(),
            #[cfg(test)]
            own4: Default::default(),
        }))
    }

    /// Let the guest reach the Mac's own loopback at the gateway's address, as far as `access` says. By default it
    /// reaches none of it.
    pub fn host_access(&self, access: HostAccess) {
        let _ = self.0.host.set(access);
    }

    /// Let the guest reach nothing beyond the gateway: nothing out in the world over IPv4 or IPv6, and no names. What
    /// of the Mac it reaches is still up to [`Nat::host_access`]. Set before there is traffic.
    pub fn host_only(&self) {
        let _ = self.0.host_only.set(());
    }

    /// Let the guest ask no time server the time: datagrams and connections to the ports of the usual ways of setting a
    /// clock over the network ([`time_service`]) are dropped, anywhere, the gateway included. A guest can still learn
    /// the date in other ways, such as the `Date` of any web server's answer. Set before there is traffic.
    pub fn block_time_sync(&self) {
        let _ = self.0.no_time.set(());
    }

    fn time_blocked(&self, proto: u8, port: u16) -> bool {
        self.0.no_time.get().is_some() && time_service(proto, port)
    }

    fn closed_off(&self) -> bool {
        self.0.host_only.get().is_some()
    }

    /// Put the guest on the network of machines at `directory` instead: its frames go to the other machines there and
    /// theirs come to it. No gateway answers, so it reaches neither the Mac nor the internet. Before its first frame.
    pub fn join(&self, directory: &std::path::Path) -> std::io::Result<()> {
        let inner = Arc::downgrade(&self.0);
        let switch = VSwitch::join(directory, move |frame| from_wire(&inner, frame, true))?;
        let _ = self.0.switch.set(Box::new(switch));
        Ok(())
    }

    /// Put the guest on the Mac's own network through `link` (see [`crate::bridge`]) instead: its frames go out on the
    /// wire as they are, and what the wire brings for it comes in. No gateway answers and nothing is forwarded or
    /// served: the router and the other machines of the network are the guest's neighbours, and it has an address of
    /// its own. Before its first frame. The speed limits hold.
    pub fn bridge(&self, link: Arc<dyn Link>) {
        let inner = Arc::downgrade(&self.0);
        link.on_receive(Box::new(move |frame| from_wire(&inner, frame, false)));
        let _ = self.0.switch.set(Box::new(link));
        let _ = self.0.bridged.set(());
    }

    /// Whether the guest is on the Mac's network (see [`Nat::bridge`]).
    pub fn bridged(&self) -> bool {
        self.0.bridged.get().is_some()
    }

    /// Whether the guest's frames go to other machines (see [`Nat::join`]), who take only what a wire would carry:
    /// the adapter has to finish them first.
    pub fn switched(&self) -> bool {
        self.0.switch.get().is_some()
    }

    /// Serve `dav` to the guest as a web server on the gateway.
    pub fn share(&self, dav: Dav) {
        let _ = self.0.share.set(dav);
    }

    /// Serve the clipboard and files to a guest that asks for them on the gateway.
    pub fn helper(&self, helper: Helper) {
        let _ = self.0.helper.set(helper);
    }

    /// Offer the guest the Mac's printers, as a network printer on the gateway.
    pub fn printing(&self, printing: Printing) {
        let _ = self.0.printing.set(printing);
    }

    /// Ask `paused` whether the guest is held still: a guest that cannot run is not one that has gone.
    pub fn paused_when(&self, paused: impl Fn() -> bool + Send + Sync + 'static) {
        let _ = self.0.paused.set(Box::new(paused));
    }

    fn paused(&self) -> bool {
        self.0.paused.get().is_some_and(|paused| paused())
    }

    /// Put the guest on another network. Only before its first frame.
    pub fn set_lan(&self, lan: Lan) {
        let _ = self.0.lan.set(lan);
    }

    fn lan(&self) -> Lan {
        self.0.lan.get().copied().unwrap_or(USUAL)
    }

    /// Record the guest's traffic from now on.
    pub fn capture(&self, to: Pcap) {
        *self.0.capture.lock().unwrap() = Some(to);
    }

    /// Hold the guest to these speeds, in megabits a second. Set once, before there is traffic.
    pub fn limit(&self, down: Option<u32>, up: Option<u32>) {
        if let Some(speed) = down {
            let _ = self.0.down.set(Limit::new(speed));
        }
        if let Some(speed) = up {
            let _ = self.0.up.set(Limit::new(speed));
            let (later, held) = sync_channel::<(Instant, TcpKey, u32)>(LATER);
            if self.0.later.set(later).is_ok() {
                let inner = Arc::downgrade(&self.0);
                // They fall due in the order they are held, the line carrying one thing after another.
                std::thread::spawn(move || {
                    for (due, key, ack) in held {
                        std::thread::sleep(due.saturating_duration_since(Instant::now()));
                        let Some(inner) = inner.upgrade() else { return };
                        let nat = Nat(inner);
                        let flow = nat.0.tcp.lock().unwrap().get(&key).cloned();
                        if let Some(flow) = flow {
                            let seq = flow.st.lock().unwrap().our_seq;
                            nat.emit_tcp(&key, seq, ack, TCP_ACK, &[], &[]);
                        }
                    }
                });
            }
        }
    }

    /// Wait until `bytes` for the guest fit its download speed.
    fn pace(&self, bytes: usize) {
        if let Some(limit) = self.0.down.get() {
            limit.pace(bytes);
        }
    }

    /// Whether `bytes` from the guest fit its upload speed.
    fn admit(&self, bytes: usize) -> bool {
        self.0.up.get().is_none_or(|limit| limit.admit(bytes, Instant::now()))
    }

    fn record(&self, frame: &[u8]) {
        if let Some(capture) = self.0.capture.lock().unwrap().as_mut() {
            capture.record(frame);
        }
    }

    /// Forward connections to `host_port` on the host's loopback to `guest_port` in the guest. Returns the host
    /// port in use (useful when `host_port` is 0).
    pub fn forward(&self, host_port: u16, guest_port: u16) -> std::io::Result<u16> {
        if self.bridged() {
            return Err(std::io::Error::other(
                "a bridged guest has an address of its own on the network: connect to that, there is no port to forward",
            ));
        }
        if self.0.switch.get().is_some() {
            return Err(std::io::Error::other("a network between machines has no way in from the Mac"));
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, host_port))?;
        let port = listener.local_addr()?.port();
        self.0.forwards.lock().unwrap().push((port, guest_port));
        let me = self.clone();
        std::thread::spawn(move || {
            for stream in limit::accepted(listener.incoming()) {
                me.tcp_accept(stream, guest_port);
            }
        });
        Ok(port)
    }

    /// The ports forwarded in so far, as (port on the Mac's loopback, port in the guest). They stay open until the
    /// machine ends.
    pub fn forwards(&self) -> Vec<(u16, u16)> {
        self.0.forwards.lock().unwrap().clone()
    }

    /// Have [`reported`] tell of this network's guest. `resumed` for one carried on from where it was saved.
    pub fn report(&self, resumed: bool) {
        if resumed {
            let _ = self.0.resumed.set(());
        }
        let _ = REPORTED.set(self.clone());
    }

    /// The address DHCP has given the guest in this run, that it has not since let go of, and whose time is not up: one
    /// that leaves the network without a word renews it no more.
    pub fn lease(&self) -> Option<Lease> {
        let (address, until) = (*self.0.leased.lock().unwrap())?;
        if until.is_some_and(|until| Instant::now() >= until) {
            return None;
        }
        let reach = match () {
            _ if self.bridged() => Reach::Bridged,
            _ if self.switched() => Reach::Machines,
            _ => Reach::Nat,
        };
        Some(Lease { address, reach, joined: self.0.joined.get().copied() })
    }

    /// A DHCP answer has given the guest `address` for so many seconds; all ones, or no word of it, is for good.
    fn take_lease(&self, address: Ipv4Addr, seconds: Option<u32>) {
        if self.0.resumed.get().is_none() {
            self.0.joined.get_or_init(|| self.0.born.elapsed().as_secs());
        }
        let lasts = seconds.filter(|&seconds| seconds != u32::MAX);
        let until = lasts.and_then(|seconds| Instant::now().checked_add(Duration::from_secs(seconds.into())));
        *self.0.leased.lock().unwrap() = Some((address, until));
    }

    /// What the guest's own DHCP message says of the address it had: given back, or, asked for with none of its own
    /// filled in (as after a restart or on another network), not its to use until an answer comes.
    fn heard_from_guest(&self, kind: u8, message: &[u8]) {
        if self.its_own(message) && (kind == DHCP_RELEASE || message[12..16] == [0; 4]) {
            *self.0.leased.lock().unwrap() = None;
        }
    }

    /// Whether a DHCP message is about the adapter, and not another machine or one made up inside the guest.
    fn its_own(&self, message: &[u8]) -> bool {
        self.0.adapter_mac.get().is_some_and(|mac| message[28..34] == *mac)
    }

    /// What a frame that goes by on a wire, where the answers are not ours, says of the guest's address.
    fn overhear(&self, frame: &[u8], from_guest: bool) {
        let udp = parse_ipv4(frame).filter(|ip| ip.proto == PROTO_UDP && !ip.fragmented());
        let Some(udp) = udp.map(|ip| ip.payload).filter(|udp| udp.len() >= 8) else { return };
        let ports: [u8; 4] = if from_guest { [0, 68, 0, 67] } else { [0, 67, 0, 68] };
        let message = &udp[8..];
        let Some(kind) = (udp[..4] == ports).then(|| dhcp_type(message)).flatten() else { return };
        if from_guest {
            // A DISCOVER or a REQUEST.
            if matches!(kind, 1 | 3) && self.its_own(message) {
                *self.0.asked.lock().unwrap() = Some(message[4..8].try_into().unwrap());
            }
            self.heard_from_guest(kind, message);
        } else if message[0] == 2 && self.its_own(message) {
            // Any neighbour can see the adapter's address and send an answer no one asked for, which the guest ignores.
            if *self.0.asked.lock().unwrap() != Some(message[4..8].try_into().unwrap()) {
                return;
            }
            let given = Ipv4Addr::new(message[16], message[17], message[18], message[19]);
            match kind {
                // None is given in the answer to a guest that only asked what else there is to know. The rest are no
                // address a guest can have, and one that is copied from here is one that is connected to.
                DHCP_ACK
                    if !(given.is_unspecified()
                        || given.is_loopback()
                        || given.is_multicast()
                        || given.is_broadcast()) =>
                {
                    let seconds = dhcp_option(message, 51).and_then(|value| value.try_into().ok());
                    self.take_lease(given, seconds.map(u32::from_be_bytes))
                }
                DHCP_NAK => *self.0.leased.lock().unwrap() = None,
                _ => {}
            }
        }
    }

    fn send_frame(&self, ethertype: u16, payload: &[u8]) {
        let mac = *self.0.guest_mac.lock().unwrap();
        self.send_frame_to(mac, ethertype, payload);
    }

    fn send_frame_to(&self, mac: [u8; 6], ethertype: u16, payload: &[u8]) {
        let frame = eth_frame(mac, self.lan().gateway_mac, ethertype, payload);
        self.record(&frame);
        let _ = self.0.tx.send(frame);
    }

    fn send_ip6(&self, src: Ipv6Addr, dst: Ipv6Addr, next: u8, l4: &[u8]) {
        // As `send_ip`: on a network of the guest's own, what comes from beyond it has been through routers.
        let far = self.0.lan.get().is_some_and(|lan| !lan.on_link6(src));
        let hop_limit = if far { 64 - hops6(src) } else { 64 };
        // More than a packet can say the length of.
        if l4.len() > 65535 {
            return;
        }
        let packet = ipv6_packet(src, dst, next, hop_limit, l4);
        if packet.len() <= MTU {
            return self.send_frame(ETH_IPV6, &packet);
        }
        for fragment in ipv6_fragments(&packet, self.fragment_id()) {
            self.send_frame(ETH_IPV6, &fragment);
        }
    }

    /// Send `l4` from `src` to the guest at `to`, over whichever IP they are addresses of.
    fn send_l4(&self, src: IpAddr, to: IpAddr, proto: u8, l4: &[u8]) {
        match (src, to) {
            (IpAddr::V4(src), _) => self.send_ip(src, proto, l4),
            (IpAddr::V6(src), IpAddr::V6(to)) => self.send_ip6(src, to, proto, l4),
            _ => {}
        }
    }

    /// The guest's address that answers to what it sent from `src` go to, if any can.
    fn guest_addr(&self, src: IpAddr) -> Option<IpAddr> {
        match src {
            IpAddr::V4(_) => Some(IpAddr::V4(self.lan().guest)),
            IpAddr::V6(ip) if ip.is_unspecified() || ip.is_multicast() => None,
            IpAddr::V6(_) => Some(src),
        }
    }

    /// The real address to reach for `ip`, at `port`, or none if the guest may not reach it.
    fn destination(&self, ip: IpAddr, port: u16) -> Option<SocketAddr> {
        let lan = self.lan();
        match ip {
            IpAddr::V4(ip) => self.destination4(ip, port).map(|ip| SocketAddr::from((ip, port))),
            // Over IPv6 the gateway answers for names and nothing else.
            IpAddr::V6(ip) if lan.gateway6(ip) => {
                (port == 53 && !self.closed_off()).then(|| SocketAddr::from((host_resolver(), 53)))
            }
            IpAddr::V6(ip) => self.reachable6(ip).then(|| SocketAddr::from((ip, port))),
        }
    }

    /// The real address to reach for `ip`, at `port`, over IPv4. The Mac's resolver answers for names. The gateway is
    /// the Mac only as far as [`HostAccess`] says. Anything else is out in the world, never the Mac itself, nor
    /// anywhere that is no place to go to.
    fn destination4(&self, ip: Ipv4Addr, port: u16) -> Option<Ipv4Addr> {
        let lan = self.lan();
        if ip == lan.dns && port == 53 && !self.closed_off() {
            Some(host_resolver())
        } else if ip == lan.gateway {
            self.0.host.get().is_some_and(|host| host.allows(port)).then_some(Ipv4Addr::LOCALHOST)
        } else {
            self.reachable4(ip).then_some(ip)
        }
    }

    fn reachable4(&self, ip: Ipv4Addr) -> bool {
        // Not the guest's own network, where there is only the gateway, nor the Mac, which a connection to one of its
        // own addresses would reach from within, past any firewall.
        !self.closed_off() && reachable4(ip) && !self.lan().neighbour(ip) && !self.own4(ip)
    }

    /// Whether `ip` is one of the Mac's own addresses.
    fn own4(&self, ip: Ipv4Addr) -> bool {
        #[cfg(test)]
        if self.0.own4.lock().unwrap().contains(&ip) {
            return true;
        }
        own4(ip)
    }

    fn reachable6(&self, ip: Ipv6Addr) -> bool {
        if self.closed_off() {
            return false;
        }
        #[cfg(test)]
        if ip.is_loopback() && self.0.loopback6.load(Ordering::Relaxed) {
            return true;
        }
        // Not the guest's own network, where there is only the gateway, nor the Mac, which a connection to one of its
        // own addresses would reach from within, past any firewall.
        reachable6(ip)
            && !self.lan().on_link6(ip)
            && !self.own6(ip)
            && embedded4(ip).is_none_or(|v4| !self.own4(v4) && !self.lan().neighbour(v4))
    }

    /// Whether `ip` is one of the Mac's own addresses.
    fn own6(&self, ip: Ipv6Addr) -> bool {
        #[cfg(test)]
        if self.0.own6.lock().unwrap().contains(&ip) {
            return true;
        }
        own6(ip)
    }

    fn send_ip(&self, src: Ipv4Addr, proto: u8, l4: &[u8]) {
        // More than a packet can say the length of.
        if l4.len() > 65535 - 20 {
            return;
        }
        let lan = self.lan();
        let mut packet = ipv4_packet(src, lan.guest, proto, l4);
        // A network of the guest's own has the internet behind it, and every router on the way takes one off.
        if self.0.lan.get().is_some() && !lan.neighbour(src) {
            packet[8] = 64 - hops(src);
            packet[10..12].fill(0);
            let sum = checksum(&packet[..20], 0);
            packet[10..12].copy_from_slice(&sum.to_be_bytes());
        }
        if packet.len() <= MTU {
            return self.send_frame(ETH_IPV4, &packet);
        }
        for fragment in ipv4_fragments(&packet, self.fragment_id() as u16) {
            self.send_frame(ETH_IPV4, &fragment);
        }
    }

    /// A number of its own for the next datagram that goes to the guest in pieces.
    fn fragment_id(&self) -> u32 {
        self.0.fragment_id.fetch_add(1, Ordering::Relaxed)
    }

    /// Take one Ethernet frame transmitted by the guest. This never waits: it is called by the guest's processors,
    /// which the adapter may need in order to make room for the answers. With more waiting than [`OUTBOUND`], frames
    /// are dropped, as a busy network drops them.
    pub fn from_guest(&self, frame: &[u8]) {
        // Sending to other machines never waits, and one long frame arrives as more segments than the queue holds.
        if self.switched() {
            return self.handle(frame);
        }
        let queue = self.0.outbound.get_or_init(|| {
            let (queue, frames) = sync_channel::<Vec<u8>>(OUTBOUND);
            let inner = Arc::downgrade(&self.0);
            std::thread::spawn(move || {
                for frame in frames {
                    let Some(inner) = inner.upgrade() else { return };
                    Nat(inner).handle(&frame);
                }
            });
            queue
        });
        let _ = queue.try_send(frame.to_vec());
    }

    /// Handle one frame from the guest on this thread, at once: for the fuzz targets (see `fuzz/`), which have to see
    /// it handled. Only in a build for fuzzing.
    #[cfg(fuzzing)]
    pub fn handle_now(&self, frame: &[u8]) {
        self.handle(frame);
    }

    fn handle(&self, frame: &[u8]) {
        self.record(frame);
        if frame.len() < 14 {
            return;
        }
        let mut src_mac = [0u8; 6];
        src_mac.copy_from_slice(&frame[6..12]);
        *self.0.guest_mac.lock().unwrap() = src_mac;
        if let Some(switch) = self.0.switch.get() {
            self.overhear(frame, true);
            // As on a slow line, what is over the speed is dropped.
            if self.admit(frame.len()) {
                switch.send(frame);
            }
            return;
        }
        match u16::from_be_bytes([frame[12], frame[13]]) {
            ETH_ARP => self.arp(frame),
            ETH_IPV4 if self.expires(frame) => {}
            ETH_IPV4 => {
                if let Some(ip) = parse_ipv4(frame) {
                    if !ip.fragmented() {
                        return self.ipv4(&ip);
                    }
                    if let Some((proto, data)) = self.reassemble(&ip.fragment()) {
                        self.ipv4(&Ipv4 { proto, payload: &data, offset: 0, more: false, ..ip });
                    }
                }
            }
            ETH_IPV6 => {
                if let Some(ip) = parse_ipv6(frame) {
                    if self.expires6(&ip) {
                        return;
                    }
                    if ip.next != PROTO_FRAGMENT6 {
                        return self.ipv6(&ip);
                    }
                    if let Some((next, data)) = ip.fragment().and_then(|f| self.reassemble(&f)) {
                        let packet = ipv6_packet(ip.src, ip.dst, next, ip.hop_limit, &data);
                        self.ipv6(&Ipv6 { next, payload: &data, packet: &packet, ..ip });
                    }
                }
            }
            _ => {}
        }
    }

    fn ipv4(&self, ip: &Ipv4<'_>) {
        let (src, dst) = (IpAddr::V4(ip.src), IpAddr::V4(ip.dst));
        match ip.proto {
            PROTO_UDP => {
                self.udp(src, dst, ip.payload);
            }
            PROTO_ICMP => self.icmp(ip),
            PROTO_TCP => self.tcp(src, dst, ip.payload),
            _ => {}
        }
    }

    fn ipv6(&self, ip: &Ipv6<'_>) {
        let (src, dst) = (IpAddr::V6(ip.src), IpAddr::V6(ip.dst));
        match ip.next {
            PROTO_ICMPV6 => self.icmp6(ip),
            PROTO_UDP => {
                if let Some(code) = self.udp(src, dst, ip.payload) {
                    self.icmp6_error(ip, 1, code);
                }
            }
            PROTO_TCP if !ip.dst.is_multicast() => self.tcp(src, dst, ip.payload),
            _ => {}
        }
    }

    fn reassemble(&self, fragment: &Fragment<'_>) -> Option<(u8, Vec<u8>)> {
        let (proto, data) = self.0.fragments.lock().unwrap().add(Instant::now(), fragment)?;
        // Ids come round again and fragments get lost, so what was joined may be of two datagrams. Only the guest's
        // checksum can tell, as what goes on from here gets a new one.
        let joined = fragment.offset != 0 || fragment.more;
        (!joined || intact(fragment.src, fragment.dst, proto, &data)).then_some((proto, data))
    }

    // ---- ARP ----

    fn arp(&self, f: &[u8]) {
        if f.len() < 42 || u16::from_be_bytes([f[20], f[21]]) != 1 {
            return;
        }
        let target = Ipv4Addr::new(f[38], f[39], f[40], f[41]);
        let o = target.octets();
        if !self.lan().neighbour(target) {
            return;
        }
        let mut a = Vec::with_capacity(28);
        a.extend_from_slice(&[0, 1, 8, 0, 6, 4, 0, 2]);
        a.extend_from_slice(&self.lan().gateway_mac);
        a.extend_from_slice(&o);
        a.extend_from_slice(&f[22..28]); // target = requester
        a.extend_from_slice(&f[28..32]);
        self.send_frame(ETH_ARP, &a);
    }

    /// On a network of the guest's own, a packet with too little time to live stops on the way: the router says so
    /// for the first hop, and the rest keep quiet, as many do. True if this one stops.
    fn expires(&self, frame: &[u8]) -> bool {
        let lan = self.lan();
        if self.0.lan.get().is_none() || frame.len() < 34 || frame[12..14] != ETH_IPV4.to_be_bytes() {
            return false;
        }
        let dst = Ipv4Addr::new(frame[30], frame[31], frame[32], frame[33]);
        let (ttl, header) = (frame[22], usize::from(frame[14] & 15) * 4);
        if dst.is_broadcast() || dst.is_multicast() || lan.neighbour(dst) || ttl >= hops(dst) {
            return false;
        }
        if ttl == 1 {
            let mut reply = vec![11, 0, 0, 0, 0, 0, 0, 0];
            reply.extend_from_slice(&frame[14..frame.len().min(14 + header + 8)]);
            let sum = checksum(&reply, 0);
            reply[2..4].copy_from_slice(&sum.to_be_bytes());
            self.send_ip(lan.gateway, PROTO_ICMP, &reply);
        }
        true
    }

    /// As `expires`, over IPv6, where the router says so with an ICMPv6 time exceeded.
    fn expires6(&self, ip: &Ipv6<'_>) -> bool {
        let lan = self.lan();
        if self.0.lan.get().is_none() || ip.dst.is_multicast() || lan.on_link6(ip.dst) || ip.hop_limit >= hops6(ip.dst)
        {
            return false;
        }
        if ip.hop_limit == 1 {
            self.icmp6_error(ip, 3, 0);
        }
        true
    }

    // ---- ICMP ----

    fn icmp(&self, ip: &Ipv4<'_>) {
        let p = ip.payload;
        if p.len() < 8 || p[0] != 8 {
            return;
        }
        let (dst, req) = (ip.dst, p.to_vec());
        let me = self.clone();
        if dst == self.lan().gateway || dst == self.lan().dns {
            me.icmp_reply(dst, &req);
            return;
        }
        let Some(real) = self.destination4(dst, 0) else { return };
        let Some(ping) = self.ping() else { return };
        spawn("nat-ping", move || {
            let _ping = ping;
            if host_ping(real, &req) {
                me.icmp_reply(dst, &req);
            }
        });
    }

    /// Room for one more ping to be waited for, or none: the rest are not answered, as a busy network drops them.
    fn ping(&self) -> Option<Ping> {
        if self.0.pings.fetch_add(1, Ordering::AcqRel) >= self.0.caps.pings {
            self.0.pings.fetch_sub(1, Ordering::AcqRel);
            return None;
        }
        Some(Ping(self.0.clone()))
    }

    fn icmp_reply(&self, from: Ipv4Addr, req: &[u8]) {
        let mut r = req.to_vec();
        r[0] = 0;
        r[2] = 0;
        r[3] = 0;
        let c = checksum(&r, 0);
        r[2..4].copy_from_slice(&c.to_be_bytes());
        self.send_ip(from, PROTO_ICMP, &r);
    }

    // ---- ICMPv6: neighbours, the router, echo ----

    fn icmp6(&self, ip: &Ipv6<'_>) {
        let p = ip.payload;
        if p.len() < 8 {
            return;
        }
        match p[0] {
            // Neighbour discovery comes only from the link itself, which 255 hops left proves.
            133 if ip.hop_limit == 255 => self.solicited(),
            135 if ip.hop_limit == 255 && p.len() >= 24 => self.neighbour_advert(ip),
            128 => self.echo6(ip),
            _ => {}
        }
    }

    /// A router solicitation: advertise, and from then on every so often, as the router lifetime runs out.
    fn solicited(&self) {
        self.router_advert();
        if self.0.advertising.set(()).is_ok() {
            let inner = Arc::downgrade(&self.0);
            std::thread::spawn(move || loop {
                std::thread::sleep(ADVERTISE_EVERY);
                let Some(inner) = inner.upgrade() else { return };
                Nat(inner).router_advert();
            });
        }
    }

    /// Tell every node on the link that the gateway routes, the prefix to make addresses from, and the name server.
    fn router_advert(&self) {
        let lan = self.lan();
        // Hop limit 64, no DHCPv6, then reachable time and retransmission timer left to the guest.
        let mut m = vec![134, 0, 0, 0, 64, 0];
        // With nothing beyond it, not a default router: a lifetime of zero.
        let lifetime = if self.closed_off() { 0 } else { ROUTER_LIFETIME };
        m.extend_from_slice(&lifetime.to_be_bytes());
        m.extend_from_slice(&[0; 8]);
        // Source link-layer address.
        m.extend_from_slice(&[1, 1]);
        m.extend_from_slice(&lan.gateway_mac);
        // MTU.
        m.extend_from_slice(&[5, 1, 0, 0]);
        m.extend_from_slice(&1500u32.to_be_bytes());
        // Prefix information: on the link, and for addresses of the guest's own making, for good.
        m.extend_from_slice(&[3, 4, 64, 0xc0]);
        m.extend_from_slice(&u32::MAX.to_be_bytes());
        m.extend_from_slice(&u32::MAX.to_be_bytes());
        m.extend_from_slice(&[0; 4]);
        m.extend_from_slice(&lan.prefix6().octets());
        if !self.closed_off() {
            // Recursive DNS server (RFC 8106): the gateway, which passes questions to the Mac's resolver.
            m.extend_from_slice(&[25, 3, 0, 0]);
            m.extend_from_slice(&(3 * ROUTER_LIFETIME as u32).to_be_bytes());
            m.extend_from_slice(&lan.router6.octets());
        }
        let (src, all_nodes) = (lan.link_local(), Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 1));
        let msg = icmpv6_message(src, all_nodes, &m);
        self.send_frame_to([0x33, 0x33, 0, 0, 0, 1], ETH_IPV6, &ipv6_packet(src, all_nodes, PROTO_ICMPV6, 255, &msg));
    }

    /// Answer a neighbour solicitation for one of the gateway's addresses. Not one of a guest checking that an address
    /// is free (from the unspecified address): the guest's addresses are all its own to choose.
    fn neighbour_advert(&self, ip: &Ipv6<'_>) {
        let lan = self.lan();
        let target = Ipv6Addr::from(<[u8; 16]>::try_from(&ip.payload[8..24]).unwrap());
        if ip.src.is_unspecified() || ip.src.is_multicast() || !lan.gateway6(target) {
            return;
        }
        // Router, solicited, override.
        let mut m = vec![136, 0, 0, 0, 0xe0, 0, 0, 0];
        m.extend_from_slice(&target.octets());
        m.extend_from_slice(&[2, 1]);
        m.extend_from_slice(&lan.gateway_mac);
        let msg = icmpv6_message(target, ip.src, &m);
        self.send_frame(ETH_IPV6, &ipv6_packet(target, ip.src, PROTO_ICMPV6, 255, &msg));
    }

    fn echo6(&self, ip: &Ipv6<'_>) {
        let (dst, req) = (ip.dst, ip.payload.to_vec());
        let Some(IpAddr::V6(guest)) = self.guest_addr(IpAddr::V6(ip.src)) else { return };
        if dst.is_multicast() {
            return;
        }
        if self.lan().gateway6(dst) {
            return self.echo6_reply(dst, guest, &req);
        }
        if !self.reachable6(dst) {
            return self.icmp6_error(ip, 1, 1);
        }
        let me = self.clone();
        let Some(ping) = self.ping() else { return };
        spawn("nat-ping", move || {
            let _ping = ping;
            if host_ping6(dst, &req) {
                me.echo6_reply(dst, guest, &req);
            }
        });
    }

    fn echo6_reply(&self, from: Ipv6Addr, to: Ipv6Addr, req: &[u8]) {
        let mut r = req.to_vec();
        r[0] = 129;
        self.send_ip6(from, to, PROTO_ICMPV6, &icmpv6_message(from, to, &r));
    }

    /// Tell the guest, from the gateway, that what it sent in `ip` went no further: of `kind` 1 (unreachable), `code`
    /// 1 for somewhere it may not go and 0 for no route; of `kind` 3, its hop limit ran out.
    fn icmp6_error(&self, ip: &Ipv6<'_>, kind: u8, code: u8) {
        let Some(IpAddr::V6(guest)) = self.guest_addr(IpAddr::V6(ip.src)) else { return };
        if ip.dst.is_multicast() {
            return;
        }
        let lan = self.lan();
        let from = if guest.is_unicast_link_local() { lan.link_local() } else { lan.router6 };
        let mut m = vec![kind, code, 0, 0, 0, 0, 0, 0];
        // As much of it as fits in the smallest packet IPv6 allows.
        m.extend_from_slice(&ip.packet[..ip.packet.len().min(1280 - 48)]);
        self.send_ip6(from, guest, PROTO_ICMPV6, &icmpv6_message(from, guest, &m));
    }

    // ---- UDP ----

    /// If the datagram has nowhere to go, why, as an ICMPv6 unreachable code: 1 if the guest may not reach its
    /// destination, 0 if the Mac cannot.
    fn udp(&self, src: IpAddr, dst: IpAddr, p: &[u8]) -> Option<u8> {
        if p.len() < 8 {
            return None;
        }
        let (sport, dport) = (u16::from_be_bytes([p[0], p[1]]), u16::from_be_bytes([p[2], p[3]]));
        let data = &p[8..];
        if dport == 67 && dst.is_ipv4() {
            self.dhcp(data);
            return None;
        }
        let guest = self.guest_addr(src)?;
        if dst == IpAddr::V4(Ipv4Addr::BROADCAST) || dst.is_multicast() {
            return None;
        }
        if self.time_blocked(PROTO_UDP, dport) {
            // Dropped, not refused: a time client then waits, as for a server that is down, and tries no other way.
            notvm_core::debug_limited!(20, "net", "a datagram to a time server ({dst} port {dport}) dropped");
            return None;
        }
        let Some(to) = self.destination(dst, dport) else { return Some(1) };
        let key = (sport, dst, dport, guest);
        let sock = {
            let mut map = self.0.udp.lock().unwrap();
            match map.get(&key) {
                Some(s) => s.clone(),
                None => {
                    if map.len() >= self.0.caps.udp {
                        return None; // too many: dropped, as a busy network drops them
                    }
                    // Closed off, only the Mac's loopback is ever sent to, and nothing else may answer.
                    let any = match to {
                        _ if self.closed_off() => "127.0.0.1:0",
                        SocketAddr::V4(_) => "0.0.0.0:0",
                        SocketAddr::V6(_) => "[::]:0",
                    };
                    let Ok(s) = UdpSocket::bind(any) else { return None };
                    roomy(&s);
                    // A question for a name is answered at once or not at all; anything else may take longer.
                    let _ = s.set_read_timeout(Some(Duration::from_secs(if dport == 53 { 10 } else { 60 })));
                    let s = Arc::new(s);
                    map.insert(key, s.clone());
                    let (me, rs) = (self.clone(), s.clone());
                    let started = spawn("nat-udp", move || {
                        let mut buf = vec![0u8; 65536];
                        let same = |a: SocketAddr, b: SocketAddr| (a.ip(), a.port()) == (b.ip(), b.port());
                        while let Ok((n, from)) = rs.recv_from(&mut buf) {
                            // Anybody who finds the port can write to it, and the guest would take that for the answer
                            // of who it asked. The Mac's name server may have changed since the first question.
                            if !same(from, to) && !me.destination(dst, dport).is_some_and(|now| same(from, now)) {
                                continue;
                            }
                            me.pace(n);
                            let d = udp_datagram(dst, guest, dport, sport, &buf[..n]);
                            me.send_l4(dst, guest, PROTO_UDP, &d);
                        }
                        me.0.udp.lock().unwrap().remove(&key);
                    });
                    if !started {
                        map.remove(&key);
                        return None;
                    }
                    s
                }
            }
        };
        if !self.admit(data.len()) {
            return None;
        }
        sock.send_to(data, to).err().map(|_| 0)
    }

    // ---- DHCP ----

    fn dhcp(&self, d: &[u8]) {
        let Some(msg_type) = dhcp_type(d).filter(|_| d[0] == 1) else { return };
        self.heard_from_guest(msg_type, d);
        let reply_type = match msg_type {
            1 => 2,        // DISCOVER -> OFFER
            3 => DHCP_ACK, // REQUEST -> ACK
            _ => return,
        };
        let mut r = vec![0u8; 240];
        r[0] = 2;
        r[1] = 1;
        r[2] = 6;
        r[4..8].copy_from_slice(&d[4..8]); // xid
        r[10..12].copy_from_slice(&d[10..12]); // flags
        let lan = self.lan();
        r[16..20].copy_from_slice(&lan.guest.octets()); // yiaddr
        r[20..24].copy_from_slice(&lan.gateway.octets()); // siaddr
        r[28..44].copy_from_slice(&d[28..44]); // chaddr
        r[236..240].copy_from_slice(&[0x63, 0x82, 0x53, 0x63]);
        notvm_core::debug_limited!(5, "net", "DHCP: answered");
        // Before the answer goes, so that no one who has seen it asks and is told of no address.
        // Only the adapter's own request counts, as only its own messages take the address away again.
        if reply_type == DHCP_ACK && self.its_own(d) {
            self.take_lease(lan.guest, Some(LEASE_SECONDS));
        }
        let opt = |r: &mut Vec<u8>, code: u8, val: &[u8]| {
            r.push(code);
            r.push(val.len() as u8);
            r.extend_from_slice(val);
        };
        opt(&mut r, 53, &[reply_type]);
        opt(&mut r, 54, &lan.gateway.octets());
        opt(&mut r, 51, &LEASE_SECONDS.to_be_bytes());
        opt(&mut r, 1, &[255, 255, 255, 0]);
        // No default route and no name server where there is nothing to reach with them.
        if !self.closed_off() {
            opt(&mut r, 3, &lan.gateway.octets());
            opt(&mut r, 6, &lan.dns.octets());
        }
        let [a, b, c, _] = lan.gateway.octets();
        opt(&mut r, 28, &[a, b, c, 255]);
        r.push(255);
        let udp = udp_datagram(lan.gateway, Ipv4Addr::BROADCAST, 67, 68, &r);
        self.send_frame(ETH_IPV4, &ipv4_packet(lan.gateway, Ipv4Addr::BROADCAST, PROTO_UDP, &udp));
    }

    // ---- TCP ----

    fn emit_tcp(&self, key: &TcpKey, seq: u32, ack: u32, flags: u8, opts: &[u8], payload: &[u8]) {
        let seg = tcp_segment(key.1, key.3, key.2, key.0, seq, ack, flags, 65535, opts, payload);
        self.send_l4(key.1, key.3, PROTO_TCP, &seg);
    }

    fn tcp(&self, src: IpAddr, dst: IpAddr, p: &[u8]) {
        if p.len() < 20 {
            return;
        }
        let Some(guest) = self.guest_addr(src) else { return };
        let (sport, dport) = (u16::from_be_bytes([p[0], p[1]]), u16::from_be_bytes([p[2], p[3]]));
        let seq = u32::from_be_bytes(p[4..8].try_into().unwrap());
        let ack = u32::from_be_bytes(p[8..12].try_into().unwrap());
        let doff = (p[12] >> 4) as usize * 4;
        let flags = p[13];
        let win = u16::from_be_bytes([p[14], p[15]]) as u32;
        if doff < 20 || p.len() < doff {
            return;
        }
        let payload = &p[doff..];
        let key: TcpKey = (sport, dst, dport, guest);
        let flow = self.0.tcp.lock().unwrap().get(&key).cloned();

        let Some(flow) = flow else {
            if flags & TCP_SYN != 0 && flags & TCP_ACK == 0 {
                self.tcp_connect(key, seq, offered_scale(&p[20..doff]));
            } else if flags & TCP_RST == 0 {
                let adv = payload.len() as u32 + (flags & (TCP_SYN | TCP_FIN) != 0) as u32;
                self.emit_tcp(
                    &key,
                    if flags & TCP_ACK != 0 { ack } else { 0 },
                    seq.wrapping_add(adv),
                    TCP_RST | TCP_ACK,
                    &[],
                    &[],
                );
            }
            return;
        };

        let mut st = flow.st.lock().unwrap();
        (st.silence.quiet, st.silence.asked) = (Duration::ZERO, 0);
        // A SYN's own window is never scaled.
        let win = if flags & TCP_SYN == 0 { win << st.shift } else { win };
        if !st.connected {
            if !st.inbound {
                return; // SYN retransmit while connecting
            }
            if flags & TCP_ACK == 0 || ack != st.our_seq {
                return;
            }
            if flags & TCP_RST != 0 {
                st.closed = true; // nothing listens on that guest port
                flow.cv.notify_all();
                drop(st);
                self.0.tcp.lock().unwrap().remove(&key);
            } else if flags & TCP_SYN != 0 {
                st.g_next = seq.wrapping_add(1);
                st.acked = ack;
                st.win = win;
                st.connected = true;
                self.emit_tcp(&key, st.our_seq, st.g_next, TCP_ACK, &[], &[]);
                flow.cv.notify_all();
            }
            return;
        }
        if flags & TCP_RST != 0 {
            st.closed = true;
            flow.cv.notify_all();
            drop(st);
            if let Some(w) = flow.writer.lock().unwrap().take() {
                let _ = w.shutdown(Shutdown::Both);
            }
            self.0.tcp.lock().unwrap().remove(&key);
            return;
        }
        if flags & TCP_ACK != 0 && !seq_lt(ack, st.acked) && !seq_lt(st.our_seq, ack) {
            st.acknowledged(ack);
        }
        st.win = win;
        flow.cv.notify_all();

        // New in-order payload (trim any already-received prefix).
        let mut data: &[u8] = &[];
        let mut in_order = seq == st.g_next;
        if !payload.is_empty() {
            let skip = st.g_next.wrapping_sub(seq) as usize;
            if (seq_lt(seq, st.g_next) || seq == st.g_next) && skip < payload.len() {
                data = &payload[skip..];
                in_order = true;
            } else if seq_lt(st.g_next, seq) {
                in_order = false;
            }
        }
        // One with nothing in it from before what has come asks whether this end is still there (a keepalive).
        let mut need_ack = !payload.is_empty() || seq_lt(seq, st.g_next);
        if in_order && !flow.held.room(upload_cost(data.len())) {
            // No room: it is as if this had not arrived, and the guest will send it again. An acknowledgement of what
            // came before, repeated for every segment, would make it send all the faster.
            (data, in_order, need_ack) = (&[], false, false);
        }
        if !data.is_empty() {
            st.silence.closing = Duration::ZERO;
        }
        if in_order && !data.is_empty() {
            st.g_next = st.g_next.wrapping_add(data.len() as u32);
        }
        let fin_in_order = flags & TCP_FIN != 0 && seq.wrapping_add(payload.len() as u32) == st.g_next;
        // Only the first counts: a guest may say it over and over, and each would wait its turn to be written.
        let fin_rcvd_now = fin_in_order && !st.fin_rcvd;
        if fin_rcvd_now {
            st.g_next = st.g_next.wrapping_add(1);
            st.fin_rcvd = true;
            need_ack = true;
        } else if flags & TCP_FIN != 0 {
            need_ack = true;
        }
        let (our_seq, g_next) = (st.our_seq, st.g_next);
        let done = st.fin_sent && st.fin_rcvd && st.acked == st.our_seq;
        drop(st);

        if !data.is_empty() || fin_rcvd_now {
            let upload = Upload { data: data.to_vec(), fin: fin_rcvd_now, ack: (our_seq, g_next), need_ack };
            self.upload(key, &flow, upload);
        } else if need_ack {
            self.emit_tcp(&key, our_seq, g_next, TCP_ACK, &[], &[]);
        }
        if done {
            self.0.tcp.lock().unwrap().remove(&key);
        }
    }

    /// Hand `upload` to the connection's writer, starting one with the first.
    fn upload(&self, key: TcpKey, flow: &Flow, upload: Upload) {
        let mut slot = flow.upload.lock().unwrap();
        if slot.is_none() {
            let (queue, uploads) = channel::<Upload>();
            let stream = flow.writer.lock().unwrap().as_ref().and_then(|s| s.try_clone().ok());
            let (me, held) = (self.clone(), flow.held.clone());
            if !spawn("nat-write", move || me.tcp_writer(key, stream, uploads, &held)) {
                // No thread to write it: the bytes are lost, and the guest has to hear that.
                drop(slot);
                return self.abort(&key, upload.ack.0, upload.ack.1);
            }
            *slot = Some(queue);
        }
        flow.held.add(upload_cost(upload.data.len()));
        if let Some(queue) = slot.as_ref() {
            let _ = queue.send(upload);
        }
    }

    /// Break a connection the guest has bytes in that cannot be written: tell the guest, and let the host side go.
    fn abort(&self, key: &TcpKey, seq: u32, g_next: u32) {
        let Some(flow) = self.0.tcp.lock().unwrap().remove(key) else { return };
        self.cut(key, &flow, seq, g_next);
    }

    /// Break this connection, unless it is over already and another may have its ports.
    fn give_up(&self, key: &TcpKey, flow: &Arc<Flow>) -> bool {
        let mut flows = self.0.tcp.lock().unwrap();
        if !flows.get(key).is_some_and(|now| Arc::ptr_eq(now, flow)) {
            return false;
        }
        flows.remove(key);
        drop(flows);
        let st = flow.st.lock().unwrap();
        let (seq, g_next) = (st.our_seq, st.g_next);
        drop(st);
        self.cut(key, flow, seq, g_next);
        true
    }

    /// End a connection that has been taken out of the map: its threads, both sockets, and the guest's side.
    fn cut(&self, key: &TcpKey, flow: &Flow, seq: u32, g_next: u32) {
        flow.st.lock().unwrap().closed = true;
        flow.cv.notify_all();
        if let Some(w) = flow.writer.lock().unwrap().take() {
            let _ = w.shutdown(Shutdown::Both);
        }
        self.emit_tcp(key, seq, g_next, TCP_RST | TCP_ACK, &[], &[]);
    }

    /// Room for one more connection. With as many as there may be, the one that has been ending or unanswered longest
    /// makes way; there is none only if all are in use.
    fn room(&self) -> Option<Arc<Held>> {
        let (totals, most) = (&self.0.totals, self.0.caps.tcp);
        let held = match Held::new(totals, most) {
            Some(held) => held,
            None if self.end_longest_failing() => Held::new(totals, most + LEAVING)?,
            None => return None,
        };
        if self.0.swept.set(()).is_ok() {
            let inner = Arc::downgrade(&self.0);
            spawn("nat-sweep", move || loop {
                std::thread::sleep(SWEEP_EVERY);
                let Some(inner) = inner.upgrade() else { return };
                Nat(inner).sweep(SWEEP_EVERY);
            });
        }
        Some(held)
    }

    /// The connections there are now. The map is not held while they are looked at.
    fn flows(&self) -> Vec<(TcpKey, Arc<Flow>)> {
        self.0.tcp.lock().unwrap().iter().map(|(key, flow)| (*key, flow.clone())).collect()
    }

    fn end_longest_failing(&self) -> bool {
        // A guest that is held still answers nothing, and that says nothing about it.
        if self.paused() {
            return false;
        }
        let failing = |(key, flow): (TcpKey, Arc<Flow>)| {
            let since = flow.st.lock().unwrap().failing()?;
            Some((since, key, flow))
        };
        let longest = self.flows().into_iter().filter_map(failing).max_by_key(|(since, ..)| *since);
        let ended = longest.is_some_and(|(_, key, flow)| self.give_up(&key, &flow));
        if ended && self.0.crowded.set(()).is_ok() {
            eprintln!(
                "notvm: the guest has all {} network connections it may have: those that are ending or no longer \
                 answered make way for new ones",
                self.0.caps.tcp
            );
        }
        ended
    }

    /// Look over the connections, `passed` after the last time: ask on the quiet ones whether the guest is still there,
    /// and cut those where it is not. One that the host has ended is no different once the guest has that end: it may
    /// be at work on its answer.
    fn sweep(&self, passed: Duration) {
        if self.paused() {
            return;
        }
        for (key, flow) in self.flows() {
            let mut st = flow.st.lock().unwrap();
            // One not open yet has a time limit of its own.
            if !st.connected || st.closed {
                continue;
            }
            st.silence.quiet += passed;
            if st.fin_sent {
                // Only for who makes way when there is no room: the host may have ended its side and be waiting for an
                // answer that takes the guest long. What the guest sent may take the host a while to accept, too.
                let writing = flow.held.queued.load(Ordering::Acquire) > 0;
                st.silence.closing = if writing { Duration::ZERO } else { st.silence.closing + passed };
            }
            if st.silence.quiet < KEEP_QUIET + KEEP_EVERY * st.silence.asked {
                continue;
            }
            st.silence.asked += 1;
            let over = st.silence.asked > KEEP_ASKED;
            // Nothing in it, and from before what the guest has: it answers with where it is, or with a reset if it
            // knows nothing of the connection.
            let (seq, g_next) = (st.acked.wrapping_sub(1), st.g_next);
            drop(st);
            if over {
                notvm_core::debug_limited!(20, "net", "a TCP connection (port {}) nobody answers on: cut", key.2);
                self.give_up(&key, &flow);
            } else {
                self.emit_tcp(&key, seq, g_next, TCP_ACK, &[], &[]);
            }
        }
    }

    /// Guest -> host direction. Ends when the connection is forgotten and everything it sent is written.
    fn tcp_writer(&self, key: TcpKey, mut stream: Option<TcpStream>, uploads: Receiver<Upload>, held: &Held) {
        for Upload { data, fin, ack: (seq, g_next), need_ack } in uploads {
            if !data.is_empty() && stream.as_mut().is_some_and(|w| w.write_all(&data).is_err()) {
                // The bytes are lost: the guest has to hear that the connection is broken, not that all is well.
                return self.abort(&key, seq, g_next);
            }
            held.done(upload_cost(data.len()));
            if fin {
                if let Some(w) = &stream {
                    let _ = w.shutdown(Shutdown::Write);
                }
            }
            // Over the upload speed the acknowledgement waits, and the guest, with only so much it may send ahead of
            // it, slows to match.
            let wait = match self.0.up.get() {
                Some(limit) if !data.is_empty() => limit.reserve(data.len(), Instant::now()),
                _ => Duration::ZERO,
            };
            match self.0.later.get() {
                Some(later) if !wait.is_zero() && !fin => {
                    let _ = later.send((Instant::now() + wait, key, g_next));
                }
                _ if need_ack => self.emit_tcp(&key, seq, g_next, TCP_ACK, &[], &[]),
                _ => {}
            }
        }
    }

    fn tcp_connect(&self, key: TcpKey, guest_isn: u32, scale: Option<u8>) {
        let g_next = guest_isn.wrapping_add(1);
        if self.time_blocked(PROTO_TCP, key.2) {
            notvm_core::debug_limited!(20, "net", "a connection to a time server ({} port {}) refused", key.1, key.2);
            return self.emit_tcp(&key, 0, g_next, TCP_RST | TCP_ACK, &[], &[]);
        }
        let Some(held) = self.room() else {
            notvm_core::debug_limited!(20, "net", "too many TCP connections: one refused");
            return self.emit_tcp(&key, 0, g_next, TCP_RST | TCP_ACK, &[], &[]);
        };
        let flow = Flow::new(
            TcpState {
                g_next,
                our_seq: 0,
                acked: 0,
                win: 65535,
                shift: scale.unwrap_or(0),
                connected: false,
                inbound: false,
                fin_sent: false,
                fin_rcvd: false,
                closed: false,
                lost: Unacked::default(),
                silence: Silence::default(),
            },
            None,
            held,
        );
        self.0.tcp.lock().unwrap().insert(key, flow.clone());
        let me = self.clone();
        let started = spawn("nat-tcp", move || {
            let gateway = key.1 == IpAddr::V4(me.lan().gateway);
            let share = me.0.share.get().filter(|_| gateway && key.2 == 80);
            let help = me.0.helper.get().filter(|_| gateway && key.2 == helper::PORT);
            let print = me.0.printing.get().filter(|_| gateway && key.2 == printing::PORT);
            let addr = share
                .map(Dav::address)
                .or_else(|| help.map(Helper::address))
                .or_else(|| print.map(Printing::address))
                .or_else(|| me.destination(key.1, key.2));
            // Somewhere the guest may not go is answered as one where nothing listens.
            let stream = match addr.map(|addr| TcpStream::connect_timeout(&addr, Duration::from_secs(8))) {
                Some(Ok(s)) => {
                    // The shared folder answers only connections it knows to be the guest's.
                    if let (Some(dav), Ok(from)) = (share, s.local_addr()) {
                        dav.admit(from.port());
                    }
                    if let (Some(helper), Ok(from)) = (help, s.local_addr()) {
                        helper.admit(from.port());
                    }
                    if let (Some(print), Ok(from)) = (print, s.local_addr()) {
                        print.admit(from.port());
                    }
                    s
                }
                refused => {
                    // The port and why, never where to.
                    let why = match &refused {
                        Some(Err(e)) => e.kind().to_string(),
                        _ => "not allowed".to_string(),
                    };
                    notvm_core::debug_limited!(20, "net", "no TCP connection to port {}: {why}", key.2);
                    let g_next = flow.st.lock().unwrap().g_next;
                    me.emit_tcp(&key, 0, g_next, TCP_RST | TCP_ACK, &[], &[]);
                    me.0.tcp.lock().unwrap().remove(&key);
                    return;
                }
            };
            // Asked for now: a connection that was reset does not say any more.
            let from = stream.local_addr().ok();
            let _ = stream.set_nodelay(true);
            keep_alive(&stream);
            let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
            *flow.writer.lock().unwrap() = stream.try_clone().ok();
            let isn = initial_seq();
            {
                let mut st = flow.st.lock().unwrap();
                st.our_seq = isn.wrapping_add(1);
                st.acked = st.our_seq;
                st.connected = true;
                let mss = if key.1.is_ipv4() { MSS } else { MSS6 };
                let mut options = vec![2, 4, (mss >> 8) as u8, mss as u8];
                if scale.is_some() {
                    options.extend_from_slice(&[1, 3, 3, WINDOW_SHIFT]);
                }
                me.emit_tcp(&key, isn, st.g_next, TCP_SYN | TCP_ACK, &options, &[]);
            }
            me.tcp_reader(key, flow, &stream);
            // While the port is still held, so that nobody else has it yet.
            if let Some(from) = from {
                share.inspect(|dav| dav.forget(from.port()));
                help.inspect(|helper| helper.forget(from.port()));
                print.inspect(|print| print.forget(from.port()));
            }
        });
        if !started {
            // No thread for it: as if nothing listened.
            self.0.tcp.lock().unwrap().remove(&key);
            self.emit_tcp(&key, 0, g_next, TCP_RST | TCP_ACK, &[], &[]);
        }
    }

    /// Open a connection into the guest for one accepted on a forwarded port.
    fn tcp_accept(&self, stream: TcpStream, guest_port: u16) {
        let Some(held) = self.room() else {
            return; // too many: the connection is closed
        };
        let Ok(peer) = stream.peer_addr() else { return };
        let lan = self.lan();
        let key: TcpKey = (guest_port, IpAddr::V4(lan.gateway), peer.port(), IpAddr::V4(lan.guest));
        let _ = stream.set_nodelay(true);
        keep_alive(&stream);
        let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
        let isn = initial_seq();
        let flow = Flow::new(
            TcpState {
                g_next: 0,
                our_seq: isn.wrapping_add(1),
                acked: isn,
                win: 0,
                shift: 0,
                connected: false,
                inbound: true,
                fin_sent: false,
                fin_rcvd: false,
                closed: false,
                lost: Unacked::default(),
                silence: Silence::default(),
            },
            stream.try_clone().ok(),
            held,
        );
        self.0.tcp.lock().unwrap().insert(key, flow.clone());
        let me = self.clone();
        let started = spawn("nat-tcp", move || {
            let mut st = flow.st.lock().unwrap();
            // Repeat the SYN a few times: the guest may be busy, or still bringing its network up.
            for _ in 0..4 {
                if st.connected || st.closed {
                    break;
                }
                me.emit_tcp(&key, isn, 0, TCP_SYN, &MSS_OPTION, &[]);
                st = flow.cv.wait_timeout_while(st, Duration::from_secs(1), |s| !s.connected && !s.closed).unwrap().0;
            }
            let open = st.connected && !st.closed;
            drop(st);
            if open {
                me.tcp_reader(key, flow, &stream);
            } else {
                // Dropping `flow` and `stream` closes the host side.
                me.0.tcp.lock().unwrap().remove(&key);
            }
        });
        if !started {
            self.0.tcp.lock().unwrap().remove(&key);
        }
    }

    /// Host -> guest direction: read from the host socket and segment into the guest's window.
    fn tcp_reader(&self, key: TcpKey, flow: Arc<Flow>, mut stream: &TcpStream) {
        // As much as the Mac has ready, in one call; it is cut into segments here.
        let mut buf = vec![0u8; READ_SIZE];
        let mss = if key.1.is_ipv4() { MSS } else { MSS6 };
        let mut timed = false;
        loop {
            // Reading wakes up to send again only while there is something the guest may have to be sent again.
            let st = flow.st.lock().unwrap();
            let waiting = st.our_seq != st.acked;
            drop(st);
            if waiting != timed {
                let _ = stream.set_read_timeout(waiting.then_some(RESEND_AFTER));
                timed = waiting;
            }
            let n = match stream.read(&mut buf) {
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) if nothing_yet(&e) => {
                    let st = self.send_again(&key, &flow, flow.st.lock().unwrap());
                    if st.closed {
                        return;
                    }
                    continue;
                }
                // Reset, or otherwise broken. A clean end would tell the guest it had been sent everything.
                Err(_) => {
                    let st = flow.st.lock().unwrap();
                    if st.closed {
                        return;
                    }
                    let (seq, g_next) = (st.our_seq, st.g_next);
                    drop(st);
                    return self.abort(&key, seq, g_next);
                }
            };
            let mut st = flow.st.lock().unwrap();
            if n > 0 {
                // Never send beyond the guest's receive window: it would drop the data, and nothing sends it again.
                let mut data = &buf[..n];
                // Waited in slices, so that time the guest spends paused can be left out.
                let stalled = self.0.caps.stalled;
                let slice = (stalled / 10).min(RESEND_AFTER);
                let mut idle = Duration::ZERO;
                while !data.is_empty() {
                    if st.closed {
                        return;
                    }
                    let in_flight = st.our_seq.wrapping_sub(st.acked);
                    let room = st.win.min(MAX_IN_FLIGHT).saturating_sub(in_flight) as usize;
                    if room == 0 {
                        let (waited, timeout) = flow.cv.wait_timeout(st, slice).unwrap();
                        st = waited;
                        if !timeout.timed_out() {
                            idle = Duration::ZERO;
                        } else if !self.paused() {
                            idle += slice;
                        }
                        st = self.send_again(&key, &flow, st);
                        if idle >= stalled && !st.closed {
                            // The guest has taken nothing and said nothing for a long while: it is gone.
                            let (seq, g_next) = (st.our_seq, st.g_next);
                            drop(st);
                            return self.abort(&key, seq, g_next);
                        }
                        continue;
                    }
                    let (now, later) = data.split_at(room.min(data.len()).min(mss));
                    let (seq, g_next) = (st.our_seq, st.g_next);
                    st.sending(now);
                    data = later;
                    // Sending can wait for the adapter, which can wait for the guest, whose acknowledgements need
                    // this lock.
                    drop(st);
                    self.pace(now.len());
                    // "Push" only where what was read ends. On every segment it has the guest take them one by one,
                    // not several as one.
                    let push = if data.is_empty() { TCP_PSH } else { 0 };
                    self.emit_tcp(&key, seq, g_next, push | TCP_ACK, &[], now);
                    st = flow.st.lock().unwrap();
                }
            } else {
                if !st.closed {
                    self.emit_tcp(&key, st.our_seq, st.g_next, TCP_FIN | TCP_ACK, &[], &[]);
                    st.sending(&[]);
                    st.fin_sent = true;
                }
                // Nothing more to read, but the end of it may still have to be sent again.
                let mut idle = Duration::ZERO;
                while !st.closed && st.our_seq != st.acked && idle < self.0.caps.stalled {
                    let acked = st.acked;
                    let (waited, _) = flow.cv.wait_timeout(st, RESEND_AFTER).unwrap();
                    st = self.send_again(&key, &flow, waited);
                    if st.acked != acked {
                        idle = Duration::ZERO;
                    } else if !self.paused() {
                        idle += RESEND_AFTER;
                    }
                }
                let unheard = !st.closed && st.our_seq != st.acked;
                drop(st);
                if unheard {
                    // The guest never said that it has the end: it is gone. One that has it may still have something
                    // to send, and is left to `sweep`.
                    self.give_up(&key, &flow);
                }
                return;
            }
        }
    }

    /// Send again what the guest was sent a while ago and has not acknowledged, as far as its window goes.
    fn send_again<'a>(
        &self,
        key: &TcpKey,
        flow: &'a Flow,
        mut st: MutexGuard<'a, TcpState>,
    ) -> MutexGuard<'a, TcpState> {
        let wait = RESEND_AFTER * (1 << st.lost.tries.min(4));
        let due = st.our_seq != st.acked && st.lost.since.is_some_and(|since| since.elapsed() >= wait);
        if st.closed || !due || self.paused() {
            return st;
        }
        let length = st.lost.data.len().min(st.win as usize);
        // The FIN, if one was sent, comes after all of the data.
        let fin = st.fin_sent && length == st.lost.data.len();
        if length == 0 && !fin {
            return st;
        }
        let data: Vec<u8> = st.lost.data.range(..length).copied().collect();
        (st.lost.since, st.lost.tries) = (Some(Instant::now()), st.lost.tries.saturating_add(1));
        let (mut seq, g_next) = (st.acked, st.g_next);
        drop(st);
        for piece in data.chunks(if key.1.is_ipv4() { MSS } else { MSS6 }) {
            self.pace(piece.len());
            self.emit_tcp(key, seq, g_next, TCP_PSH | TCP_ACK, &[], piece);
            seq = seq.wrapping_add(piece.len() as u32);
        }
        if fin {
            self.emit_tcp(key, seq, g_next, TCP_FIN | TCP_ACK, &[], &[]);
        }
        flow.st.lock().unwrap()
    }
}

/// The IPv4 address written into a 6to4 (2002::/16) or NAT64 (64:ff9b::/96) address, which is where such a packet
/// really goes.
fn embedded4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    let s = ip.segments();
    let v4 = |hi: u16, lo: u16| Ipv4Addr::from((u32::from(hi) << 16) | u32::from(lo));
    match s[0] {
        0x2002 => Some(v4(s[1], s[2])),
        _ if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] => Some(v4(s[6], s[7])),
        _ => None,
    }
}

/// Whether the guest may be put through to `ip` over IPv6: addresses out in the world (global, unique local, and
/// NAT64), never the Mac itself through its loopback or link-local addresses or an IPv4 address written as IPv6. The
/// Mac's other addresses are left to [`own6`], and the IPv4 address written into a 6to4 or NAT64 address to
/// [`Nat::reachable6`], which also has the Mac's own.
fn reachable6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    let global = s[0] & 0xe000 == 0x2000;
    let unique_local = s[0] & 0xfe00 == 0xfc00;
    let nat64 = s[..6] == [0x64, 0xff9b, 0, 0, 0, 0];
    // The IPv4 address written into it must be one that is out in the world: neither the Mac's loopback, nor a
    // private or link-local address (which a translator for the well-known prefix is not to be given, RFC 6052), nor
    // one that is no place to go to.
    let local = embedded4(ip).is_some_and(|v4| !reachable4(v4) || v4.is_private());
    (global || unique_local || nat64) && !local
}

/// Whether the guest may be put through to `ip` over IPv4 at all: not the Mac's loopback, "this host" (0.0.0.0/8, which
/// reaches the Mac itself), a link-local address, which is no place beyond the guest's own link, nor a broadcast or
/// multicast address.
fn reachable4(ip: Ipv4Addr) -> bool {
    !(ip.is_loopback()
        || ip.is_unspecified()
        || ip.octets()[0] == 0
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast())
}

/// The IPv4 addresses the Mac's network interfaces have now, or none if they cannot be listed.
fn own_addresses4() -> Option<Vec<Ipv4Addr>> {
    let mut found = Vec::new();
    // SAFETY: the list getifaddrs makes is read while it is there, then freed once.
    unsafe {
        let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut list) != 0 {
            return None;
        }
        let mut at = list;
        while !at.is_null() {
            let addr = (*at).ifa_addr;
            if !addr.is_null() && i32::from((*addr).sa_family) == libc::AF_INET {
                let raw = (*addr.cast::<libc::sockaddr_in>()).sin_addr.s_addr;
                found.push(Ipv4Addr::from(raw.to_ne_bytes()));
            }
            at = (*at).ifa_next;
        }
        libc::freeifaddrs(list);
    }
    Some(found)
}

/// Whether `ip` is one of the Mac's own addresses.
fn own4(ip: Ipv4Addr) -> bool {
    static OWN: Mutex<Option<(Instant, Vec<Ipv4Addr>)>> = Mutex::new(None);
    let mut own = OWN.lock().unwrap();
    if own.as_ref().is_none_or(|(at, _)| at.elapsed() >= OWN_FOR) {
        if let Some(now) = own_addresses4() {
            *own = Some((Instant::now(), now));
        }
    }
    own.as_ref().is_some_and(|(_, addresses)| addresses.contains(&ip))
}

/// The IPv6 addresses the Mac's network interfaces have now, or none if they cannot be listed.
fn own_addresses6() -> Option<Vec<Ipv6Addr>> {
    let mut found = Vec::new();
    // SAFETY: the list getifaddrs makes is read while it is there, then freed once.
    unsafe {
        let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut list) != 0 {
            return None;
        }
        let mut at = list;
        while !at.is_null() {
            let addr = (*at).ifa_addr;
            if !addr.is_null() && i32::from((*addr).sa_family) == libc::AF_INET6 {
                found.push(Ipv6Addr::from((*addr.cast::<libc::sockaddr_in6>()).sin6_addr.s6_addr));
            }
            at = (*at).ifa_next;
        }
        libc::freeifaddrs(list);
    }
    Some(found)
}

/// How long the Mac's addresses are taken to stay as they were last listed. They are asked about for every datagram.
const OWN_FOR: Duration = Duration::from_secs(1);

/// Whether `ip` is one of the Mac's own addresses.
fn own6(ip: Ipv6Addr) -> bool {
    static OWN: Mutex<Option<(Instant, Vec<Ipv6Addr>)>> = Mutex::new(None);
    let mut own = OWN.lock().unwrap();
    if own.as_ref().is_none_or(|(at, _)| at.elapsed() >= OWN_FOR) {
        if let Some(now) = own_addresses6() {
            *own = Some((Instant::now(), now));
        }
    }
    own.as_ref().is_some_and(|(_, addresses)| addresses.contains(&ip))
}

/// Send one ICMPv6 echo through an unprivileged datagram socket; true if its reply arrived.
fn host_ping6(dst: Ipv6Addr, req: &[u8]) -> bool {
    unsafe {
        let Ok(socket) = crate::socket(libc::AF_INET6, libc::SOCK_DGRAM, libc::IPPROTO_ICMPV6) else { return false };
        let fd = socket.as_raw_fd();
        let tv = libc::timeval { tv_sec: 1, tv_usec: 0 };
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_RCVTIMEO,
            &tv as *const _ as *const _,
            std::mem::size_of::<libc::timeval>() as u32,
        );
        let mut addr: libc::sockaddr_in6 = std::mem::zeroed();
        addr.sin6_len = std::mem::size_of::<libc::sockaddr_in6>() as u8;
        addr.sin6_family = libc::AF_INET6 as u8;
        addr.sin6_addr.s6_addr = dst.octets();
        let sent = libc::sendto(
            fd,
            req.as_ptr() as *const _,
            req.len(),
            0,
            &addr as *const _ as *const _,
            std::mem::size_of::<libc::sockaddr_in6>() as u32,
        );
        let mut ok = false;
        let deadline = Instant::now() + Duration::from_secs(3);
        // Other messages may come to the socket too: only the reply to this one counts.
        while sent >= 0 && !ok && Instant::now() < deadline {
            let mut buf = [0u8; 2048];
            let n = libc::recv(fd, buf.as_mut_ptr() as *mut _, buf.len(), 0);
            if n <= 0 {
                use std::io::ErrorKind::{Interrupted, WouldBlock};
                if matches!(std::io::Error::last_os_error().kind(), Interrupted | WouldBlock) {
                    continue;
                }
                break;
            }
            let m = &buf[..n as usize];
            let m = if m[0] >> 4 == 6 && m.len() >= 40 { &m[40..] } else { m };
            ok = m.len() >= 8 && m[0] == 129 && m[4..8] == req[4..8];
        }
        ok
    }
}

/// Send one ICMP echo through an unprivileged datagram socket; true if a reply arrived.
fn host_ping(dst: Ipv4Addr, req: &[u8]) -> bool {
    unsafe {
        let Ok(socket) = crate::socket(libc::AF_INET, libc::SOCK_DGRAM, libc::IPPROTO_ICMP) else { return false };
        let fd = socket.as_raw_fd();
        let tv = libc::timeval { tv_sec: 3, tv_usec: 0 };
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_RCVTIMEO,
            &tv as *const _ as *const _,
            std::mem::size_of::<libc::timeval>() as u32,
        );
        let mut addr: libc::sockaddr_in = std::mem::zeroed();
        addr.sin_len = std::mem::size_of::<libc::sockaddr_in>() as u8;
        addr.sin_family = libc::AF_INET as u8;
        addr.sin_addr.s_addr = u32::from_ne_bytes(dst.octets());
        let sent = libc::sendto(
            fd,
            req.as_ptr() as *const _,
            req.len(),
            0,
            &addr as *const _ as *const _,
            std::mem::size_of::<libc::sockaddr_in>() as u32,
        );
        let mut ok = false;
        if sent >= 0 {
            let mut buf = [0u8; 2048];
            let n = libc::recv(fd, buf.as_mut_ptr() as *mut _, buf.len(), 0);
            if n > 0 {
                let m = &buf[..n as usize];
                let off = if m[0] >> 4 == 4 { (m[0] & 0xf) as usize * 4 } else { 0 };
                ok = m.len() > off && m[off] == 0;
            }
        }
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::mpsc::{sync_channel, Receiver};

    const GMAC: [u8; 6] = [0x00, 0x1b, 0x21, 0x3a, 0x5c, 0x7e];

    /// A network whose guest may reach the Mac's loopback at the gateway, for tests that serve from it.
    fn setup() -> (Nat, Receiver<Vec<u8>>) {
        let (nat, rx) = setup_closed();
        nat.host_access(HostAccess::Everything);
        (nat, rx)
    }

    /// As it is made: the gateway is not the Mac's loopback.
    fn setup_closed() -> (Nat, Receiver<Vec<u8>>) {
        let (tx, rx) = sync_channel(256);
        (Nat::new(tx, GMAC), rx)
    }

    fn guest_ip_frame(dst: Ipv4Addr, proto: u8, l4: &[u8]) -> Vec<u8> {
        eth_frame(GW_MAC, GMAC, ETH_IPV4, &ipv4_packet(GUEST_IP, dst, proto, l4))
    }

    fn tcp_from_guest(dst: Ipv4Addr, dport: u16, seq: u32, ack: u32, flags: u8, payload: &[u8]) -> Vec<u8> {
        let seg = tcp_segment(GUEST_IP, dst, 40000, dport, seq, ack, flags, 65535, &[], payload);
        guest_ip_frame(dst, PROTO_TCP, &seg)
    }

    /// Pull the next TCP segment (flags, seq, ack, payload) for the guest.
    fn next_tcp(rx: &Receiver<Vec<u8>>) -> (u8, u32, u32, Vec<u8>) {
        loop {
            let f = rx.recv_timeout(Duration::from_secs(5)).expect("no frame");
            let ip = parse_ipv4(&f).unwrap();
            if ip.proto == PROTO_TCP {
                let p = ip.payload;
                let doff = (p[12] >> 4) as usize * 4;
                return (
                    p[13],
                    u32::from_be_bytes(p[4..8].try_into().unwrap()),
                    u32::from_be_bytes(p[8..12].try_into().unwrap()),
                    p[doff..].to_vec(),
                );
            }
        }
    }

    #[test]
    fn arp_for_gateway() {
        let (nat, rx) = setup();
        let mut a = vec![0, 1, 8, 0, 6, 4, 0, 1];
        a.extend_from_slice(&GMAC);
        a.extend_from_slice(&GUEST_IP.octets());
        a.extend_from_slice(&[0; 6]);
        a.extend_from_slice(&GW_IP.octets());
        nat.handle(&eth_frame([0xff; 6], GMAC, ETH_ARP, &a));
        let r = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(&r[0..6], &GMAC);
        assert_eq!(&r[22..28], &GW_MAC); // sender hardware address in the ARP reply
    }

    #[test]
    fn dhcp_discover_gets_offer() {
        let (nat, rx) = setup();
        let mut d = vec![0u8; 240];
        d[0] = 1;
        d[1] = 1;
        d[2] = 6;
        d[4..8].copy_from_slice(&[1, 2, 3, 4]);
        d[28..34].copy_from_slice(&GMAC);
        d[236..240].copy_from_slice(&[0x63, 0x82, 0x53, 0x63]);
        d.extend_from_slice(&[53, 1, 1, 255]);
        let udp = udp_datagram(Ipv4Addr::UNSPECIFIED, Ipv4Addr::BROADCAST, 68, 67, &d);
        nat.handle(&eth_frame(
            [0xff; 6],
            GMAC,
            ETH_IPV4,
            &ipv4_packet(Ipv4Addr::UNSPECIFIED, Ipv4Addr::BROADCAST, PROTO_UDP, &udp),
        ));
        let r = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        let ip = parse_ipv4(&r).unwrap();
        let b = &ip.payload[8..];
        assert_eq!(b[0], 2);
        assert_eq!(&b[16..20], &GUEST_IP.octets());
        assert_eq!(&b[4..8], &[1, 2, 3, 4]);
    }

    /// A DHCP message of this type about `mac`, holding `has` and given `given`, in a frame between these ports.
    fn dhcp_frame(kind: u8, mac: [u8; 6], has: [u8; 4], given: [u8; 4], ports: (u16, u16)) -> Vec<u8> {
        let mut d = vec![0u8; 240];
        d[0] = if ports.0 == 67 { 2 } else { 1 };
        d[12..16].copy_from_slice(&has);
        d[16..20].copy_from_slice(&given);
        d[28..34].copy_from_slice(&mac);
        d[236..240].copy_from_slice(&[0x63, 0x82, 0x53, 0x63]);
        d.extend_from_slice(&[53, 1, kind, 255]);
        let udp = udp_datagram(Ipv4Addr::UNSPECIFIED, Ipv4Addr::BROADCAST, ports.0, ports.1, &d);
        let packet = ipv4_packet(Ipv4Addr::UNSPECIFIED, Ipv4Addr::BROADCAST, PROTO_UDP, &udp);
        eth_frame([0xff; 6], mac, ETH_IPV4, &packet)
    }

    fn asks(kind: u8, has: [u8; 4]) -> Vec<u8> {
        dhcp_frame(kind, GMAC, has, [0; 4], (68, 67))
    }

    fn answers(kind: u8, mac: [u8; 6], given: [u8; 4]) -> Vec<u8> {
        dhcp_frame(kind, mac, [0; 4], given, (67, 68))
    }

    /// The same frame as part of the exchange with this number, which [`dhcp_frame`] leaves at zero.
    fn numbered(mut frame: Vec<u8>, xid: u8) -> Vec<u8> {
        // Past the Ethernet, IPv4 and UDP headers. The datagram goes unsummed, as IPv4 lets it.
        frame[14 + 20 + 6..14 + 20 + 8].fill(0);
        frame[14 + 20 + 8 + 4] = xid;
        frame
    }

    /// An answer that lends the address for so many seconds.
    fn lends(given: [u8; 4], seconds: u32) -> Vec<u8> {
        let mut frame = numbered(answers(5, GMAC, given), 0);
        frame.pop(); // the end option
        frame.extend_from_slice(&[51, 4]);
        frame.extend_from_slice(&seconds.to_be_bytes());
        frame.push(255);
        // The IPv4 and UDP lengths take the six bytes more.
        for at in [14 + 2, 14 + 20 + 4] {
            let length = u16::from_be_bytes([frame[at], frame[at + 1]]) + 6;
            frame[at..at + 2].copy_from_slice(&length.to_be_bytes());
        }
        frame[14 + 10..14 + 12].fill(0);
        let sum = checksum(&frame[14..14 + 20], 0);
        frame[14 + 10..14 + 12].copy_from_slice(&sum.to_be_bytes());
        frame
    }

    fn address(nat: &Nat) -> Option<Ipv4Addr> {
        nat.lease().map(|lease| lease.address)
    }

    #[test]
    fn the_address_is_known_from_the_answer_to_a_request_and_not_from_an_offer() {
        let (nat, _rx) = setup();
        nat.handle(&asks(1, [0; 4]));
        assert_eq!(nat.lease(), None);
        nat.handle(&asks(3, [0; 4]));
        let lease = nat.lease().unwrap();
        assert_eq!((lease.address, lease.reach), (GUEST_IP, Reach::Nat));
        assert!(lease.joined.is_some_and(|seconds| seconds < 5));
        // A renewal keeps it; asking afresh, giving it back and declining it do not.
        nat.handle(&asks(8, GUEST_IP.octets()));
        assert_eq!(address(&nat), Some(GUEST_IP));
        for gone in [asks(1, [0; 4]), asks(7, GUEST_IP.octets()), asks(4, [0; 4])] {
            nat.handle(&asks(3, GUEST_IP.octets()));
            assert_eq!(address(&nat), Some(GUEST_IP));
            nat.handle(&gone);
            assert_eq!(address(&nat), None);
        }
    }

    #[test]
    fn behind_the_nat_only_the_adapters_own_request_gives_an_address() {
        let (nat, _rx) = setup();
        let other = [2, 9, 9, 9, 9, 9];
        nat.handle(&dhcp_frame(3, other, [0; 4], [0; 4], (68, 67)));
        assert_eq!(nat.lease(), None);
    }

    #[test]
    fn a_resumed_guest_has_an_address_but_no_time_to_it() {
        let (nat, _rx) = setup();
        nat.0.resumed.set(()).unwrap();
        nat.handle(&asks(3, [0; 4]));
        assert_eq!(nat.lease(), Some(Lease { address: GUEST_IP, reach: Reach::Nat, joined: None }));
    }

    #[test]
    fn a_bridged_guests_address_is_the_one_the_network_gave_it_last() {
        let (nat, _rx) = setup_closed();
        let link = Arc::new(FakeLink::default());
        nat.bridge(link.clone());
        link.arrives(&answers(5, GMAC, [192, 168, 1, 66]));
        assert_eq!(nat.lease(), None, "nothing has been asked");
        nat.handle(&asks(3, [0; 4]));
        assert_eq!(nat.lease(), None, "nothing has answered");
        link.arrives(&numbered(answers(5, GMAC, [192, 168, 1, 66]), 9));
        assert_eq!(nat.lease(), None, "that answers someone else's question");
        // Offers, another machine's answer, and one that gives nothing.
        link.arrives(&answers(2, GMAC, [192, 168, 1, 40]));
        link.arrives(&answers(5, ROUTER, [192, 168, 1, 41]));
        link.arrives(&answers(5, GMAC, [0; 4]));
        for no_guests in [[127, 0, 0, 1], [224, 0, 0, 1], [255; 4]] {
            link.arrives(&answers(5, GMAC, no_guests));
        }
        assert_eq!(nat.lease(), None);
        link.arrives(&answers(5, GMAC, [192, 168, 1, 42]));
        let lease = nat.lease().unwrap();
        assert_eq!((lease.address, lease.reach), (Ipv4Addr::new(192, 168, 1, 42), Reach::Bridged));
        // A second lease takes its place, and the time to the first stays.
        link.arrives(&answers(5, GMAC, [192, 168, 7, 3]));
        assert_eq!(nat.lease(), Some(Lease { address: Ipv4Addr::new(192, 168, 7, 3), ..lease }));
        link.arrives(&numbered(answers(6, GMAC, [0; 4]), 9));
        assert_eq!(address(&nat), Some(Ipv4Addr::new(192, 168, 7, 3)), "nor is a refusal of another question");
        // Refused on another network, or asking there with no answer: the old address is not kept.
        link.arrives(&answers(6, GMAC, [0; 4]));
        assert_eq!(nat.lease(), None);
        link.arrives(&answers(5, GMAC, [192, 168, 1, 42]));
        nat.handle(&asks(3, [0; 4]));
        assert_eq!(nat.lease(), None);
    }

    #[test]
    fn an_address_is_not_kept_past_the_time_it_was_lent_for() {
        let (nat, _rx) = setup_closed();
        let link = Arc::new(FakeLink::default());
        nat.bridge(link.clone());
        nat.handle(&asks(3, [0; 4]));
        let given = Ipv4Addr::new(192, 168, 1, 42);
        for (seconds, kept) in [(0, None), (3600, Some(given)), (0, None), (u32::MAX, Some(given))] {
            link.arrives(&lends(given.octets(), seconds));
            assert_eq!(address(&nat), kept, "{seconds}");
        }
    }

    #[test]
    fn window_scale_is_read_from_the_options() {
        assert_eq!(offered_scale(&[2, 4, 5, 0xb4, 1, 3, 3, 7]), Some(7));
        assert_eq!(offered_scale(&[3, 3, 20]), Some(14));
        for none in [&[][..], &[2, 4, 5, 0xb4], &[0, 3, 3, 7], &[3, 3], &[8, 0, 3, 3, 7], &[8, 200]] {
            assert_eq!(offered_scale(none), None, "{none:?}");
        }
    }

    #[test]
    fn tcp_echo_through_nat() {
        // Host-side echo server on loopback; the guest reaches it as the gateway address.
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut b = [0u8; 64];
            let n = s.read(&mut b).unwrap();
            s.write_all(&b[..n]).unwrap();
        });
        let (nat, rx) = setup();
        let isn = 1000u32;
        nat.handle(&tcp_from_guest(GW_IP, port, isn, 0, TCP_SYN, &[]));
        let (flags, srv_isn, ack, _) = next_tcp(&rx);
        assert_eq!(flags, TCP_SYN | TCP_ACK);
        assert_eq!(ack, isn + 1);
        nat.handle(&tcp_from_guest(GW_IP, port, isn + 1, srv_isn + 1, TCP_ACK | TCP_PSH, b"ping"));
        let mut got = Vec::new();
        while got.len() < 4 {
            let (_, _, _, data) = next_tcp(&rx);
            got.extend(data);
        }
        assert_eq!(got, b"ping");
    }

    /// A segment the guest sends back on a forwarded connection (guest port 22 -> `host_port`).
    fn reply_from_guest(host_port: u16, seq: u32, ack: u32, flags: u8, win: u16, payload: &[u8]) -> Vec<u8> {
        let seg = tcp_segment(GUEST_IP, GW_IP, 22, host_port, seq, ack, flags, win, &[], payload);
        guest_ip_frame(GW_IP, PROTO_TCP, &seg)
    }

    #[test]
    fn a_guest_that_has_said_nothing_is_still_spoken_to_by_name() {
        let (nat, rx) = setup();
        let port = nat.forward(0, 22).unwrap();
        let _client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let frame = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(frame[..6], GMAC, "the SYN goes to the adapter, not to everyone");
    }

    #[test]
    fn forwarded_ports_are_listed_as_opened_with_the_port_in_use() {
        let (nat, _rx) = setup();
        assert!(nat.forwards().is_empty());
        let first = nat.forward(0, 22).unwrap();
        let second = nat.forward(0, 8080).unwrap();
        assert_eq!(nat.forwards(), [(first, 22), (second, 8080)]);
        let (bridged, _rx) = setup();
        bridged.bridge(Arc::new(FakeLink::default()));
        assert!(bridged.forward(0, 22).is_err());
        assert!(bridged.forwards().is_empty(), "a refused forward is not listed");
    }

    #[test]
    fn forwarded_port_reaches_the_guest() {
        let (nat, rx) = setup();
        let port = nat.forward(0, 22).unwrap();
        let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let peer = client.local_addr().unwrap().port();

        let (flags, isn, _, _) = next_tcp(&rx);
        assert_eq!(flags, TCP_SYN);
        nat.handle(&reply_from_guest(peer, 500, isn + 1, TCP_SYN | TCP_ACK, 65535, &[]));
        let (flags, _, ack, _) = next_tcp(&rx);
        assert_eq!((flags, ack), (TCP_ACK, 501));

        // Guest speaks first, as an SSH server does.
        nat.handle(&reply_from_guest(peer, 501, isn + 1, TCP_ACK | TCP_PSH, 65535, b"SSH-2.0"));
        let mut banner = [0u8; 7];
        client.read_exact(&mut banner).unwrap();
        assert_eq!(&banner, b"SSH-2.0");

        client.write_all(b"hello").unwrap();
        let data = std::iter::repeat_with(|| next_tcp(&rx).3).find(|d| !d.is_empty()).unwrap();
        assert_eq!(data, b"hello");
    }

    #[test]
    fn nothing_is_sent_beyond_the_guests_window() {
        let (nat, rx) = setup();
        let port = nat.forward(0, 22).unwrap();
        let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let peer = client.local_addr().unwrap().port();
        let (_, isn, _, _) = next_tcp(&rx);
        nat.handle(&reply_from_guest(peer, 500, isn + 1, TCP_SYN | TCP_ACK, 0, &[]));
        next_tcp(&rx); // our ACK

        client.write_all(b"abcdef").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "sent into a closed window");
        nat.handle(&reply_from_guest(peer, 501, isn + 1, TCP_ACK, 4, &[]));
        assert_eq!(next_tcp(&rx).3, b"abcd");
        nat.handle(&reply_from_guest(peer, 501, isn + 5, TCP_ACK, 4, &[]));
        assert_eq!(next_tcp(&rx).3, b"ef");
    }

    #[test]
    fn what_the_guest_does_not_acknowledge_is_sent_again() {
        let (nat, rx) = setup();
        let port = nat.forward(0, 22).unwrap();
        let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let peer = client.local_addr().unwrap().port();
        let (_, isn, _, _) = next_tcp(&rx);
        nat.handle(&reply_from_guest(peer, 500, isn + 1, TCP_SYN | TCP_ACK, 100, &[]));
        next_tcp(&rx); // our ACK

        client.write_all(b"abcdef").unwrap();
        let sent = next_tcp(&rx);
        assert_eq!((sent.1, &sent.3[..]), (isn + 1, &b"abcdef"[..]));
        // Dropped by the guest: it comes again, and from where the guest says it is.
        let again = next_tcp(&rx);
        assert_eq!((again.1, &again.3[..]), (isn + 1, &b"abcdef"[..]));
        nat.handle(&reply_from_guest(peer, 501, isn + 3, TCP_ACK, 100, &[]));
        let rest = next_tcp(&rx);
        assert_eq!((rest.1, &rest.3[..]), (isn + 3, &b"cdef"[..]));

        // The end too, after the host has no more to say.
        drop(client);
        assert_ne!(next_tcp(&rx).0 & TCP_FIN, 0);
        nat.handle(&reply_from_guest(peer, 501, isn + 7, TCP_ACK, 100, &[]));
        let fin = next_tcp(&rx);
        assert_eq!((fin.0 & TCP_FIN, fin.1), (TCP_FIN, isn + 7));
        nat.handle(&reply_from_guest(peer, 501, isn + 8, TCP_ACK, 100, &[]));
        assert!(rx.recv_timeout(Duration::from_millis(900)).is_err(), "sent what was acknowledged");
    }

    #[test]
    fn a_stalled_connection_is_cut_but_not_for_time_spent_paused() {
        let (tx, rx) = sync_channel(256);
        let nat = Nat::with_caps(tx, Caps { stalled: Duration::from_millis(200), ..CAPS });
        nat.host_access(HostAccess::Everything);
        let paused = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let asked = paused.clone();
        nat.paused_when(move || asked.load(Ordering::SeqCst));
        let port = nat.forward(0, 22).unwrap();
        let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let peer = client.local_addr().unwrap().port();
        let (_, isn, _, _) = next_tcp(&rx);
        nat.handle(&reply_from_guest(peer, 500, isn + 1, TCP_SYN | TCP_ACK, 0, &[]));
        // Our ACK. A test that was held up for a second gets the SYN once more before it.
        while next_tcp(&rx).0 & TCP_SYN != 0 {}

        client.write_all(b"abc").unwrap();
        // Only what is about this connection: any program on the Mac can connect to the forwarded port.
        let sent = |wait: Duration| {
            let until = Instant::now() + wait;
            std::iter::from_fn(|| rx.recv_timeout(until.saturating_duration_since(Instant::now())).ok())
                .find(|frame| frame[34..36] == peer.to_be_bytes())
                .map(|frame| frame[34..].to_vec())
        };
        assert_eq!(sent(Duration::from_millis(600)), None, "sent while paused");
        paused.store(false, Ordering::SeqCst);
        assert_ne!(sent(Duration::from_secs(5)).expect("not cut")[13] & TCP_RST, 0);
    }

    /// A connection forwarded into the guest and open: the Mac's end, its port, and the sequence number the guest is at
    /// in what comes to it. The guest's own is 501.
    fn open_forwarded(nat: &Nat, rx: &Receiver<Vec<u8>>) -> (TcpStream, u16, u32) {
        let port = nat.forward(0, 22).unwrap();
        let client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let peer = client.local_addr().unwrap().port();
        let (_, isn, _, _) = next_tcp(rx);
        nat.handle(&reply_from_guest(peer, 500, isn + 1, TCP_SYN | TCP_ACK, 65535, &[]));
        while next_tcp(rx).0 & TCP_SYN != 0 {} // our ACK, after any repeated SYN
        (client, peer, isn + 1)
    }

    /// Whether no connection is left in the map, nor any thread that still holds one, within a few seconds.
    fn all_let_go(nat: &Nat) -> bool {
        (0..500).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            nat.0.tcp.lock().unwrap().is_empty() && nat.0.totals.flows.load(Ordering::Acquire) == 0
        })
    }

    #[test]
    fn a_connection_whose_end_the_guest_never_acknowledges_is_let_go() {
        let (tx, rx) = sync_channel(256);
        let nat = Nat::with_caps(tx, Caps { stalled: Duration::from_millis(200), ..CAPS });
        let (mut client, peer, ack) = open_forwarded(&nat, &rx);
        // With a thread that writes, which has to go too. Read, or the end would be a reset.
        nat.handle(&reply_from_guest(peer, 501, ack, TCP_ACK | TCP_PSH, 65535, b"x"));
        client.read_exact(&mut [0]).unwrap();
        drop(client);
        while next_tcp(&rx).0 & TCP_FIN == 0 {}
        let end = std::iter::repeat_with(|| next_tcp(&rx).0).find(|f| f & TCP_RST != 0);
        assert_eq!(end, Some(TCP_RST | TCP_ACK));
        assert!(all_let_go(&nat));
    }

    /// A client that asks, ends its side and waits, while a program in the guest takes hours over the answer.
    #[test]
    fn a_connection_ended_on_one_side_lives_while_the_guest_answers_and_is_cut_when_it_does_not() {
        let (nat, rx) = setup();
        let (mut client, peer, ack) = open_forwarded(&nat, &rx);
        client.shutdown(Shutdown::Write).unwrap();
        while next_tcp(&rx).0 & TCP_FIN == 0 {}
        nat.handle(&reply_from_guest(peer, 501, ack + 1, TCP_ACK, 65535, &[]));
        // Its end may have been sent twice, but nothing else has.
        let asked = || std::iter::repeat_with(|| next_tcp(&rx)).find(|s| s.0 & TCP_FIN == 0).unwrap();
        for _ in 0..20 {
            // Far past what an end left unacknowledged is given.
            nat.sweep(STALLED * 3);
            assert_eq!((asked().0, nat.0.tcp.lock().unwrap().len()), (TCP_ACK, 1));
            nat.handle(&reply_from_guest(peer, 501, ack + 1, TCP_ACK, 65535, &[]));
        }
        // The answer comes at last.
        nat.handle(&reply_from_guest(peer, 501, ack + 1, TCP_ACK | TCP_PSH, 65535, b"done"));
        let mut answer = [0; 4];
        client.read_exact(&mut answer).unwrap();
        assert_eq!(&answer, b"done");
        assert_eq!(asked().2, 505);
        // And then the guest is gone.
        nat.sweep(KEEP_QUIET - KEEP_EVERY);
        for _ in 0..KEEP_ASKED {
            nat.sweep(KEEP_EVERY);
            assert_eq!(asked().0, TCP_ACK);
        }
        nat.sweep(KEEP_EVERY);
        assert_eq!(asked().0, TCP_RST | TCP_ACK);
        assert_eq!(client.read(&mut [0]).unwrap_or(0), 0);
        assert!(all_let_go(&nat));
    }

    /// Quiet for days, as a session somebody left open: it lives for as long as the guest answers.
    #[test]
    fn a_quiet_connection_lives_while_the_guest_answers_and_is_cut_when_it_does_not() {
        let (nat, rx) = setup();
        let (mut client, peer, ack) = open_forwarded(&nat, &rx);
        for _ in 0..100 {
            nat.sweep(KEEP_QUIET);
            let (flags, seq, _, data) = next_tcp(&rx);
            assert_eq!((flags, seq, data.len()), (TCP_ACK, ack.wrapping_sub(1), 0));
            nat.handle(&reply_from_guest(peer, 501, ack, TCP_ACK, 65535, &[]));
            assert!(rx.try_recv().is_err(), "an answer was answered");
        }
        client.write_all(b"still here").unwrap();
        assert_eq!(next_tcp(&rx).3, b"still here");
        nat.handle(&reply_from_guest(peer, 501, ack + 10, TCP_ACK, 65535, &[]));
        // Now it says nothing more. Not asked before its time.
        nat.sweep(KEEP_QUIET - KEEP_EVERY);
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
        for _ in 0..KEEP_ASKED {
            nat.sweep(KEEP_EVERY);
            assert_eq!(next_tcp(&rx).0, TCP_ACK);
        }
        nat.sweep(KEEP_EVERY);
        assert_eq!(next_tcp(&rx).0, TCP_RST | TCP_ACK);
        assert_eq!(client.read(&mut [0]).unwrap_or(0), 0);
        assert!(all_let_go(&nat));
    }

    #[test]
    fn a_paused_guest_is_not_taken_for_gone() {
        let (nat, rx) = setup();
        nat.paused_when(|| true);
        let (_client, ..) = open_forwarded(&nat, &rx);
        for _ in 0..=KEEP_ASKED + 1 {
            nat.sweep(KEEP_QUIET * 2);
        }
        assert!(rx.try_recv().is_err());
        assert_eq!(nat.0.tcp.lock().unwrap().len(), 1);
    }

    /// The guest asks in the same way, and gives the connection up if nobody answers.
    #[test]
    fn the_guest_is_answered_when_it_asks_whether_the_other_end_is_there() {
        let (nat, rx) = setup();
        let (_client, peer, ack) = open_forwarded(&nat, &rx);
        nat.handle(&reply_from_guest(peer, 500, ack, TCP_ACK, 65535, &[]));
        let (flags, seq, acked, data) = next_tcp(&rx);
        assert_eq!((flags, seq, acked, data.len()), (TCP_ACK, ack, 501, 0));
    }

    #[test]
    fn the_mac_asks_the_far_end_of_a_quiet_connection() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let stream = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        keep_alive(&stream);
        let get = |level, option| {
            let (mut value, mut length) = (0 as libc::c_int, std::mem::size_of::<libc::c_int>() as libc::socklen_t);
            // SAFETY: the options are ints, and `value` has room for one.
            let got = unsafe {
                libc::getsockopt(stream.as_raw_fd(), level, option, (&raw mut value).cast(), &raw mut length)
            };
            assert_eq!(got, 0);
            value
        };
        assert_ne!(get(libc::SOL_SOCKET, libc::SO_KEEPALIVE), 0);
        assert_eq!(get(libc::IPPROTO_TCP, libc::TCP_KEEPALIVE), 1800);
        assert_eq!(get(libc::IPPROTO_TCP, libc::TCP_KEEPINTVL), 60);
        assert_eq!(get(libc::IPPROTO_TCP, libc::TCP_KEEPCNT), 10);
        // A far end that no longer answers breaks the connection; it is not a read that found nothing yet.
        assert!(nothing_yet(&std::io::Error::from_raw_os_error(libc::EAGAIN)));
        assert!(!nothing_yet(&std::io::Error::from_raw_os_error(libc::ETIMEDOUT)));
    }

    #[test]
    fn with_no_room_left_the_connection_unanswered_longest_makes_way() {
        let (nat, rx) = small_caps();
        let (_first, one, ack_one) = open_forwarded(&nat, &rx);
        let (_second, two, _) = open_forwarded(&nat, &rx);
        let ports = || {
            let mut ports: Vec<u16> = nat.0.tcp.lock().unwrap().keys().map(|key| key.2).collect();
            ports.sort_unstable();
            ports
        };
        let sorted = |mut ports: Vec<u16>| {
            ports.sort_unstable();
            ports
        };
        // Both are asked, and only the first answers.
        nat.sweep(KEEP_QUIET);
        next_tcp(&rx);
        next_tcp(&rx);
        nat.handle(&reply_from_guest(one, 501, ack_one, TCP_ACK, 65535, &[]));
        nat.sweep(Duration::from_secs(1));
        let port = nat.forward(0, 22).unwrap();
        let third = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let (flags, isn, _, _) = std::iter::repeat_with(|| next_tcp(&rx)).find(|s| s.0 == TCP_SYN).unwrap();
        assert_eq!(flags, TCP_SYN);
        let three = third.local_addr().unwrap().port();
        assert_eq!(ports(), sorted(vec![one, three]), "{two} was the one to go");
        nat.handle(&reply_from_guest(three, 500, isn + 1, TCP_SYN | TCP_ACK, 65535, &[]));
        // Both of these are in use, quiet as they are: a fourth is refused, once the second has gone.
        let settled = (0..500).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            nat.0.totals.flows.load(Ordering::Acquire) == 2
        });
        assert!(settled);
        assert!(nat.room().is_none());
        assert_eq!(ports(), sorted(vec![one, three]));
    }

    #[test]
    fn a_reset_from_the_other_end_reaches_the_guest_as_a_reset() {
        let (nat, rx) = setup();
        let port = nat.forward(0, 22).unwrap();
        let client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let peer = client.local_addr().unwrap().port();
        let (_, isn, _, _) = next_tcp(&rx);
        nat.handle(&reply_from_guest(peer, 500, isn + 1, TCP_SYN | TCP_ACK, 65535, &[]));
        next_tcp(&rx); // our ACK

        // A socket closed with bytes it has not read is reset, not finished.
        nat.handle(&reply_from_guest(peer, 501, isn + 1, TCP_ACK | TCP_PSH, 65535, b"unread"));
        client.peek(&mut [0u8]).unwrap();
        drop(client);
        let end = std::iter::repeat_with(|| next_tcp(&rx).0).find(|f| f & (TCP_FIN | TCP_RST) != 0).unwrap();
        assert_eq!(end, TCP_RST | TCP_ACK);
    }

    #[test]
    fn refused_forward_closes_the_host_connection() {
        let (nat, rx) = setup();
        let port = nat.forward(0, 22).unwrap();
        let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let peer = client.local_addr().unwrap().port();
        let (_, isn, _, _) = next_tcp(&rx);
        nat.handle(&reply_from_guest(peer, 0, isn + 1, TCP_RST | TCP_ACK, 0, &[]));
        assert_eq!(client.read(&mut [0u8; 1]).unwrap(), 0);
    }

    /// Frames of every shape that the translator answers by itself, so that nothing leaves this machine.
    #[test]
    fn survives_anything_the_guest_sends() {
        let (nat, rx) = setup();
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % n
        };
        for _ in 0..20_000 {
            let mut f: Vec<u8> = (0..next(400)).map(|_| next(256) as u8).collect();
            if f.len() >= 14 {
                let kind = if next(4) == 0 { ETH_ARP } else { ETH_IPV4 };
                f[12..14].copy_from_slice(&kind.to_be_bytes());
            }
            if f.len() >= 34 && f[12..14] == ETH_IPV4.to_be_bytes() {
                if next(8) != 0 {
                    f[14] = 0x40 | (5 + next(3)) as u8;
                }
                f[30..34].copy_from_slice(&GW_IP.octets());
                let l4 = 14 + (f[14] & 0xf) as usize * 4;
                f[23] = [PROTO_ICMP, PROTO_UDP, PROTO_TCP, 99][next(4) as usize];
                match f[23] {
                    // DHCP only: other datagrams would go out through a socket.
                    PROTO_UDP if f.len() >= l4 + 4 => f[l4 + 2..l4 + 4].copy_from_slice(&67u16.to_be_bytes()),
                    PROTO_UDP => f.truncate(14),
                    // Never a SYN, which would open a connection.
                    PROTO_TCP if f.len() > l4 + 13 => f[l4 + 13] &= !TCP_SYN,
                    _ => {}
                }
            }
            nat.handle(&f);
            while rx.try_recv().is_ok() {}
        }
        // A frame longer than any IP packet has no answer.
        let mut long = guest_ip_frame(GW_IP, PROTO_ICMP, &[]);
        long[16..18].copy_from_slice(&[0, 0]);
        long.extend_from_slice(&[8, 0]);
        long.resize(256 << 10, 0xff);
        nat.handle(&long);
        assert!(rx.try_recv().is_err());
        // The longest ping there is.
        let mut ping = vec![0xff; 65535 - 20];
        (ping[0], ping[1]) = (8, 0);
        let mut f = guest_ip_frame(GW_IP, PROTO_ICMP, &[]);
        f[16..18].copy_from_slice(&[0, 0]);
        f.extend_from_slice(&ping);
        nat.handle(&f);
        assert!(rx.try_recv().is_ok());
    }

    /// A repeatable random number generator (xorshift), for the tests that throw anything at the translator.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }

        fn bytes(&mut self, n: usize) -> Vec<u8> {
            (0..n).map(|_| self.below(256) as u8).collect()
        }

        /// Fewer than `n` of them.
        fn some(&mut self, n: u64) -> Vec<u8> {
            let n = self.below(n) as usize;
            self.bytes(n)
        }
    }

    /// On a network of its own, where packets can run out of time to live, and with DHCP requests whose options are
    /// anything. Only what the translator answers by itself: to the gateway, or dying on the way to anywhere else.
    #[test]
    fn survives_anything_the_guest_sends_on_a_network_of_its_own() {
        let (nat, rx) = setup();
        let lan = Lan::private([0x50, 0xc7, 0xbf, 1, 2, 3], 137, 23, [0x2c, 0x51, 0x07, 0x9e, 0x13]);
        nat.set_lan(lan);
        let mut rng = Rng(0x2545_f491_4f6c_dd1d);
        for _ in 0..20_000 {
            let proto = [PROTO_ICMP, PROTO_UDP, PROTO_TCP, 99][rng.below(4) as usize];
            let far = rng.below(2) == 0;
            let dst = if far {
                // Anywhere, except where the translator would let it through: it dies on the way.
                let o = rng.bytes(4);
                Ipv4Addr::new(o[0].clamp(1, 223), o[1], o[2], o[3])
            } else {
                lan.gateway
            };
            let mut l4 = rng.some(600);
            match proto {
                PROTO_UDP if l4.len() >= 8 => {
                    l4[2..4].copy_from_slice(&67u16.to_be_bytes());
                    // A DHCP message with its header in place, and options of any kind and length.
                    if l4.len() >= 8 + 241 && rng.below(2) == 0 {
                        let d = &mut l4[8..];
                        d[0] = 1;
                        d[236..240].copy_from_slice(&[0x63, 0x82, 0x53, 0x63]);
                        let mut i = 240;
                        while i + 3 < d.len() {
                            let len = if rng.below(4) == 0 { rng.below(256) } else { 1 } as u8;
                            d[i..i + 3].copy_from_slice(&[53, len, 1 + rng.below(8) as u8]);
                            i += 2 + rng.below(8) as usize;
                        }
                    }
                }
                PROTO_UDP => l4.clear(),
                PROTO_TCP if l4.len() > 13 => l4[13] &= !TCP_SYN,
                _ => {}
            }
            let mut packet = ipv4_packet(lan.guest, dst, proto, &l4);
            packet[8] = if far { rng.below(2) as u8 } else { rng.below(256) as u8 };
            if rng.below(8) == 0 {
                // A header of the wrong length, or a total length that is not the packet's.
                packet[0] = 0x40 | rng.below(16) as u8;
                packet[2..4].copy_from_slice(&(rng.below(1 << 16) as u16).to_be_bytes());
                packet.truncate(rng.below(packet.len() as u64 + 1) as usize);
            }
            if far && packet.len() > 8 && packet[8] > 1 {
                continue;
            }
            nat.handle(&eth_frame(lan.gateway_mac, GMAC, ETH_IPV4, &packet));
            while rx.try_recv().is_ok() {}
        }
    }

    /// A connection forwarded into the guest, and segments of every kind on it: out of order, overlapping, beyond
    /// the window, acknowledging what was never sent, closing, resetting.
    #[test]
    fn survives_anything_the_guest_sends_on_a_connection() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for _ in 0..20 {
            let (nat, rx) = setup();
            let port = nat.forward(0, 22).unwrap();
            let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
            let peer = client.local_addr().unwrap().port();
            let (_, isn, _, _) = next_tcp(&rx);
            nat.handle(&reply_from_guest(peer, 500, isn + 1, TCP_SYN | TCP_ACK, 65535, &[]));
            // The host reads all it is sent and writes now and then, until it is done.
            let mut reader = client.try_clone().unwrap();
            let drain = std::thread::spawn(move || while reader.read(&mut [0; 4096]).is_ok_and(|n| n > 0) {});
            let (mut seq, mut ack) = (501u32, isn + 1);
            for _ in 0..500 {
                let near = |rng: &mut Rng, at: u32| at.wrapping_add(rng.below(4096) as u32).wrapping_sub(2048);
                // Mostly where the conversation is, sometimes near it, sometimes anywhere.
                let at = |rng: &mut Rng, now: u32| match rng.below(8) {
                    0 => rng.below(1 << 32) as u32,
                    1..=3 => near(rng, now),
                    _ => now,
                };
                let (s, a) = (at(&mut rng, seq), at(&mut rng, ack));
                let flags = rng.below(64) as u8 & !TCP_SYN;
                // The end now and then, and a reset once in a long while, so that the connection lasts.
                let flags = if rng.below(256) == 0 { flags } else { flags & !TCP_FIN };
                let flags = if rng.below(1024) == 0 { flags } else { flags & !TCP_RST };
                let payload = if rng.below(4) == 0 { rng.some(3000) } else { rng.some(100) };
                let win = rng.below(1 << 16) as u16;
                nat.handle(&reply_from_guest(peer, s, a, flags, win, &payload));
                if s == seq {
                    seq = seq.wrapping_add(payload.len() as u32);
                }
                if rng.below(16) == 0 {
                    let _ = client.write_all(&rng.some(5000));
                }
                while let Ok(f) = rx.try_recv() {
                    if let Some(ip) = parse_ipv4(&f).filter(|ip| ip.proto == PROTO_TCP && ip.payload.len() >= 20) {
                        let p = ip.payload;
                        let doff = (p[12] >> 4) as usize * 4;
                        let end = u32::from_be_bytes(p[4..8].try_into().unwrap()).wrapping_add((p.len() - doff) as u32);
                        if seq_lt(ack, end) {
                            ack = end;
                        }
                    }
                }
            }
            let _ = client.shutdown(Shutdown::Both);
            drain.join().unwrap();
        }
        // The window scale of any options at all.
        let mut rng = Rng(7);
        for _ in 0..100_000 {
            let options = rng.some(48);
            assert!(offered_scale(&options).is_none_or(|shift| shift <= 14));
        }
    }

    /// A connection to the gateway as if it were open, with what the guest sends left for the test to take.
    fn connection(nat: &Nat) -> Receiver<Upload> {
        let st = TcpState {
            g_next: 1,
            our_seq: 1,
            acked: 1,
            win: 65535,
            shift: 0,
            connected: true,
            inbound: false,
            fin_sent: false,
            fin_rcvd: false,
            closed: false,
            lost: Unacked::default(),
            silence: Silence::default(),
        };
        let flow = Flow::new(st, None, Held::new(&nat.0.totals, CAPS.tcp).unwrap());
        let (queue, uploads) = std::sync::mpsc::channel();
        *flow.upload.lock().unwrap() = Some(queue);
        nat.0.tcp.lock().unwrap().insert((40000, GW_IP.into(), 80, GUEST_IP.into()), flow);
        uploads
    }

    /// A guest that sends far over its upload speed, not waiting to be acknowledged.
    #[test]
    fn acknowledgements_held_back_do_not_pile_up() {
        let (nat, rx) = setup();
        nat.limit(None, Some(1));
        std::thread::spawn(move || for _ in rx {});
        let (queue, uploads) = std::sync::mpsc::channel();
        for n in 0..LATER as u32 * 4 {
            queue.send(Upload { data: vec![0; MSS], fin: false, ack: (1, n), need_ack: true }).unwrap();
        }
        drop(queue);
        let me = nat.clone();
        let held = Held::new(&nat.0.totals, 1).unwrap();
        held.add(LATER * 4 * MSS);
        let key: TcpKey = (40000, GW_IP.into(), 80, GUEST_IP.into());
        // Left waiting when the test ends: at this speed it would take most of a minute.
        let writer = std::thread::spawn(move || me.tcp_writer(key, None, uploads, &held));
        std::thread::sleep(Duration::from_millis(500));
        assert!(!writer.is_finished(), "all of it was taken in at once");
    }

    /// While the host takes nothing, what the guest sends a byte at a time is held to a number of pieces too.
    #[test]
    fn tiny_segments_do_not_pile_up() {
        // Room for an acknowledgement of each segment past the limit, which arrives out of order.
        let (tx, _rx) = sync_channel(10_000);
        let nat = Nat::new(tx, GMAC);
        let uploads = connection(&nat);
        for seq in 1..=10_000 {
            nat.handle(&tcp_from_guest(GW_IP, 80, seq, 1, TCP_ACK, b"x"));
        }
        assert_eq!(uploads.try_iter().count(), UPLOAD_HELD / UPLOAD_LEAST);
    }

    /// The end of a connection, said again and again while the host takes nothing, is kept once.
    #[test]
    fn an_end_said_again_and_again_is_kept_once() {
        let (tx, _rx) = sync_channel(10_000);
        let nat = Nat::new(tx, GMAC);
        let uploads = connection(&nat);
        nat.handle(&tcp_from_guest(GW_IP, 80, 1, 1, TCP_ACK | TCP_FIN, b"x"));
        for _ in 0..1000 {
            nat.handle(&tcp_from_guest(GW_IP, 80, 3, 1, TCP_ACK | TCP_FIN, &[]));
            nat.handle(&tcp_from_guest(GW_IP, 80, 2, 1, TCP_ACK | TCP_FIN, &[]));
        }
        assert_eq!(uploads.try_iter().filter(|upload| upload.fin).count(), 1);
    }

    /// A connection both ends have finished with is still one while the host has yet to take what the guest sent.
    #[test]
    fn a_connection_still_being_written_counts_against_the_cap() {
        let (nat, rx) = small_caps();
        let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        let chunk = vec![7u8; 32 << 10];
        let from = |sport: u16, seq: u32, ack: u32, flags: u8, payload: &[u8]| {
            let seg = tcp_segment(GUEST_IP, GW_IP, sport, port, seq, ack, flags, 65535, &[], payload);
            guest_ip_frame(GW_IP, PROTO_TCP, &seg)
        };
        let mut quiet = Vec::new();
        for sport in [40000, 40001] {
            nat.handle(&from(sport, 1000, 0, TCP_SYN, &[]));
            let isn = next_tcp(&rx).1;
            // The other end has said all it will, and takes nothing.
            let (held, _) = server.accept().unwrap();
            held.shutdown(Shutdown::Write).unwrap();
            quiet.push(held);
            while next_tcp(&rx).0 & TCP_FIN == 0 {}
            let mut seq = 1001u32;
            // Until the writer is stuck. The Mac lets a socket nobody reads from grow, by more at some times than at
            // others.
            let waiting = || nat.0.tcp.lock().unwrap().values().next().unwrap().held.queued.load(Ordering::Acquire);
            loop {
                assert!(seq < 64 << 20, "the Mac took all of it");
                if waiting() >= UPLOAD_HELD / 2 {
                    let before = waiting();
                    std::thread::sleep(Duration::from_millis(100));
                    if waiting() == before {
                        break;
                    }
                    continue;
                }
                nat.handle(&from(sport, seq, isn + 2, TCP_ACK, &chunk));
                seq += chunk.len() as u32;
                while rx.try_recv().is_ok() {}
            }
            nat.handle(&from(sport, seq, isn + 2, TCP_ACK | TCP_FIN, &[]));
            while rx.recv_timeout(Duration::from_millis(100)).is_ok() {}
            assert!(nat.0.tcp.lock().unwrap().is_empty(), "both ends have finished");
        }
        nat.handle(&from(40002, 1000, 0, TCP_SYN, &[]));
        assert_eq!(next_tcp(&rx).0, TCP_RST | TCP_ACK, "a third was opened with two still writing");
        // Once nobody is there to take it, there is room again.
        drop(quiet);
        let opened = (0..50).any(|n| {
            std::thread::sleep(Duration::from_millis(100));
            nat.handle(&from(41000 + n, 1000, 0, TCP_SYN, &[]));
            next_tcp(&rx).0 == TCP_SYN | TCP_ACK
        });
        assert!(opened);
    }

    #[test]
    fn what_all_connections_hold_together_is_bounded_and_let_go_with_them() {
        let totals = Arc::default();
        let flows: Vec<_> = (0..CAPS.tcp).map(|_| Held::new(&totals, CAPS.tcp).unwrap()).collect();
        assert!(Held::new(&totals, CAPS.tcp).is_none());
        for held in &flows {
            while held.room(MSS) {
                held.add(MSS);
            }
        }
        // Each gets one piece on its way, however much the others hold.
        assert!(flows.iter().all(|held| held.queued.load(Ordering::Acquire) >= MSS));
        assert!(totals.queued.load(Ordering::Acquire) <= UPLOADS_HELD + CAPS.tcp * MSS);
        drop(flows);
        assert_eq!((totals.flows.load(Ordering::Acquire), totals.queued.load(Ordering::Acquire)), (0, 0));
    }

    /// A connection that the folder or the printer turned down, as there were too many, leaves no port behind that
    /// another program on the Mac could then come from.
    #[test]
    fn a_port_is_not_the_guests_any_more_once_its_connection_is_gone() {
        let (nat, rx) = setup_closed();
        let dir = std::env::temp_dir().join(format!("notvm-nat-ports-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dav = Dav::start_with(&dir, false, 0).unwrap();
        nat.share(dav.clone());
        nat.handle(&tcp_from_guest(GW_IP, 80, 1000, 0, TCP_SYN, &[]));
        let isn = next_tcp(&rx).1;
        while next_tcp(&rx).0 & (TCP_FIN | TCP_RST) == 0 {}
        nat.handle(&tcp_from_guest(GW_IP, 80, 1001, isn + 2, TCP_ACK | TCP_FIN, &[]));
        let forgotten = (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            dav.admitted() == 0
        });
        assert!(forgotten, "{} left", dav.admitted());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The same of the helper: what it turns down never reaches the thread that answers.
    #[test]
    fn a_port_the_helper_turned_down_is_not_left_behind() {
        let (nat, rx) = setup_closed();
        let helper = Helper::start(GW_IP, Box::new(helper::Pasteboard), std::env::temp_dir()).unwrap();
        helper.turn_everyone_away();
        nat.helper(helper.clone());
        nat.handle(&tcp_from_guest(GW_IP, helper::PORT, 1000, 0, TCP_SYN, &[]));
        let isn = next_tcp(&rx).1;
        while next_tcp(&rx).0 & (TCP_FIN | TCP_RST) == 0 {}
        nat.handle(&tcp_from_guest(GW_IP, helper::PORT, 1001, isn + 2, TCP_ACK | TCP_FIN, &[]));
        let forgotten = (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            helper.admitted() == 0
        });
        assert!(forgotten, "{} left", helper.admitted());
    }

    #[test]
    fn another_network_is_offered_when_asked_for() {
        let (nat, rx) = setup();
        let lan = Lan::private([0x50, 0xc7, 0xbf, 1, 2, 3], 137, 23, [0x3c, 0x91, 0x07, 0xd2, 0x5e]);
        nat.set_lan(lan);
        let mut d = vec![0u8; 240];
        (d[0], d[1], d[2]) = (1, 1, 6);
        d[236..240].copy_from_slice(&[0x63, 0x82, 0x53, 0x63]);
        d.extend_from_slice(&[53, 1, 1, 255]);
        let udp = udp_datagram(Ipv4Addr::UNSPECIFIED, Ipv4Addr::BROADCAST, 68, 67, &d);
        let ip = ipv4_packet(Ipv4Addr::UNSPECIFIED, Ipv4Addr::BROADCAST, PROTO_UDP, &udp);
        nat.handle(&eth_frame([0xff; 6], GMAC, ETH_IPV4, &ip));
        let offer = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(&offer[6..12], &[0x50, 0xc7, 0xbf, 1, 2, 3]);
        let b = &offer[14 + 20 + 8..];
        assert_eq!(b[16..20], [192, 168, 137, 23]);
        assert_eq!(b[20..24], [192, 168, 137, 1]);
        // Nothing of the usual network is left in it.
        assert!(!offer.windows(3).any(|w| w == [10, 0, 2]));
    }

    #[test]
    fn the_internet_is_some_routers_away_on_a_network_of_its_own() {
        let (nat, rx) = setup();
        let lan = Lan::private([0x50, 0xc7, 0xbf, 1, 2, 3], 137, 23, [0x3c, 0x91, 0x07, 0xd2, 0x5e]);
        nat.set_lan(lan);
        let far = Ipv4Addr::new(93, 184, 215, 14);
        // The first hop of a traceroute is the router.
        let mut probe =
            eth_frame(GW_MAC, GMAC, ETH_IPV4, &ipv4_packet(lan.guest, far, PROTO_ICMP, &[8, 0, 0, 0, 0, 1, 0, 1]));
        probe[22] = 1;
        nat.handle(&probe);
        let answer = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(answer[26..30], lan.gateway.octets());
        assert_eq!(answer[34..36], [11, 0]);
        assert_eq!(&answer[42..], &probe[14..42]);
        assert_eq!(checksum(&answer[34..], 0), 0);
        // What comes from far away has been through them; what comes from the router has not.
        let hops = hops(far);
        assert!((8..=16).contains(&hops));
        nat.send_ip(far, PROTO_ICMP, &[0; 8]);
        let from_far = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(from_far[22], 64 - hops);
        assert_eq!(checksum(&from_far[14..34], 0), 0);
        nat.send_ip(lan.gateway, PROTO_ICMP, &[0; 8]);
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap()[22], 64);
    }

    #[test]
    fn over_ipv6_too_a_network_of_its_own_has_the_internet_some_routers_away() {
        let (nat, rx) = setup();
        let lan = Lan::private([0x50, 0xc7, 0xbf, 1, 2, 3], 137, 23, [0x3c, 0x91, 0x07, 0xd2, 0x5e]);
        nat.set_lan(lan);
        // Its own prefix, not the one every machine has, with the router first on it and answering for names.
        let router6: Ipv6Addr = "fd3c:9107:d25e::1".parse().unwrap();
        assert_eq!(lan.router6, router6);
        let all_routers = Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 2);
        nat.handle(&icmp6_from_guest(GUEST_LL, all_routers, 255, &[133, 0, 0, 0, 0, 0, 0, 0]));
        let (_, ra) = next_ip6_from(&rx, lan.gateway_mac);
        let ra = ra.payload;
        let at = |kind: u8| {
            let mut at = 16;
            while ra[at] != kind {
                at += ra[at + 1] as usize * 8;
            }
            at
        };
        let prefix = at(3);
        assert_eq!(&ra[prefix + 16..prefix + 32], &"fd3c:9107:d25e::".parse::<Ipv6Addr>().unwrap().octets());
        assert_eq!(&ra[at(25) + 8..at(25) + 24], &router6.octets());
        assert!(!ra.windows(4).any(|w| w == [0xfd, 0, 0, 0xa]));
        let guest = Ipv6Addr::new(0xfd3c, 0x9107, 0xd25e, 0, 0x021b, 0x21ff, 0xfe3a, 0x5c7e);
        // The router is the first hop of a traceroute, and the rest keep quiet.
        let far: Ipv6Addr = "2606:4700::1111".parse().unwrap();
        let probe = icmp6_from_guest(guest, far, 1, &[128, 0, 0, 0, 0, 1, 0, 1]);
        nat.handle(&probe);
        let (_, ip) = next_ip6_from(&rx, lan.gateway_mac);
        assert_eq!((ip.src, ip.dst, ip.next), (router6, guest, PROTO_ICMPV6));
        assert_eq!(&ip.payload[..2], &[3, 0]);
        assert_eq!(&ip.payload[8..], &probe[14..]);
        let hops = hops6(far);
        assert!((8..=16).contains(&hops));
        for (hop_limit, stops) in [(2, true), (hops - 1, true), (hops, false), (64, false)] {
            let probe = icmp6_from_guest(guest, far, hop_limit, &[128, 0, 0, 0, 0, 1, 0, 1]);
            assert_eq!(nat.expires6(&parse_ipv6(&probe).unwrap()), stops, "{hop_limit}");
        }
        // Not on the way to the router itself.
        assert!(!nat.expires6(&parse_ipv6(&icmp6_from_guest(guest, router6, 1, &[128, 0, 0, 0, 0, 1, 0, 1])).unwrap()));
        // What comes from far away has been through them; what comes from the router has not.
        nat.send_ip6(far, guest, PROTO_ICMPV6, &icmpv6_message(far, guest, &[129, 0, 0, 0]));
        assert_eq!(next_ip6_from(&rx, lan.gateway_mac).1.hop_limit, 64 - hops);
        nat.send_ip6(router6, guest, PROTO_ICMPV6, &icmpv6_message(router6, guest, &[129, 0, 0, 0]));
        assert_eq!(next_ip6_from(&rx, lan.gateway_mac).1.hop_limit, 64);
        // Its own network is the router's alone; the usual one is somewhere else now.
        assert!(!nat.reachable6("fd3c:9107:d25e::9".parse().unwrap()));
        assert!(nat.reachable6(PREFIX6));
        assert_eq!(nat.destination(IpAddr::V6(router6), 53), Some(SocketAddr::from((host_resolver(), 53))));
    }

    #[test]
    fn the_usual_network_keeps_its_ipv6_hop_limits() {
        let (nat, rx) = setup();
        let far: Ipv6Addr = "2606:4700::1111".parse().unwrap();
        let probe = icmp6_from_guest(GUEST6, far, 1, &[128, 0, 0, 0, 0, 1, 0, 1]);
        assert!(!nat.expires6(&parse_ipv6(&probe).unwrap()));
        nat.send_ip6(far, GUEST6, PROTO_ICMPV6, &icmpv6_message(far, GUEST6, &[129, 0, 0, 0]));
        assert_eq!(next_ip6(&rx).1.hop_limit, 64);
    }

    #[test]
    fn a_server_that_reads_nothing_does_not_hold_up_the_network() {
        let (nat, rx) = setup();
        let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        nat.handle(&tcp_from_guest(GW_IP, port, 1000, 0, TCP_SYN, &[]));
        let (quiet, _) = server.accept().unwrap();
        let syn_ack = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let isn = u32::from_be_bytes(syn_ack[38..42].try_into().unwrap());
        std::thread::spawn(move || rx.into_iter().for_each(drop));
        // Far more than the Mac's socket will hold.
        let (chunk, started) = (vec![7u8; 32 << 10], Instant::now());
        for n in 0..400u32 {
            let seq = 1001 + n * chunk.len() as u32;
            nat.handle(&tcp_from_guest(GW_IP, port, seq, isn + 1, TCP_ACK, &chunk));
        }
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
        drop(quiet);
    }

    #[test]
    fn taking_a_frame_from_the_guest_never_waits_for_the_guest() {
        let (tx, rx) = sync_channel(1);
        let nat = Nat::new(tx, GMAC);
        let mut arp = [0u8; 42];
        arp[12..14].copy_from_slice(&ETH_ARP.to_be_bytes());
        arp[20..22].copy_from_slice(&1u16.to_be_bytes());
        arp[38..42].copy_from_slice(&GW_IP.octets());
        // Far more requests than the queues hold, with nothing taking the answers.
        for _ in 0..OUTBOUND * 4 {
            nat.from_guest(&arp);
        }
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok(), "they are handled all the same");
    }

    // ---- Limits on what the guest may open, and where it may go ----

    #[test]
    fn a_network_raises_the_limit_on_open_files() {
        let _network = setup();
        let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        // SAFETY: `limit` is writable.
        assert_eq!(unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) }, 0);
        assert!(limit.rlim_cur >= limit.rlim_max.min(10240), "{}", limit.rlim_cur);
    }

    fn small_caps() -> (Nat, Receiver<Vec<u8>>) {
        let (tx, rx) = sync_channel(256);
        let nat = Nat::with_caps(tx, Caps { tcp: 2, udp: 2, pings: 1, ..CAPS });
        nat.host_access(HostAccess::Everything);
        (nat, rx)
    }

    #[test]
    fn a_guest_cannot_open_more_connections_than_the_cap() {
        let (nat, rx) = small_caps();
        let blank = || {
            let st = TcpState {
                g_next: 0,
                our_seq: 0,
                acked: 0,
                win: 0,
                shift: 0,
                connected: true,
                inbound: false,
                fin_sent: false,
                fin_rcvd: false,
                closed: false,
                lost: Unacked::default(),
                silence: Silence::default(),
            };
            Flow::new(st, None, Held::new(&nat.0.totals, 2).unwrap())
        };
        for n in 0..2u16 {
            let key = (1000 + n, IpAddr::V4(GW_IP), 80, IpAddr::V4(GUEST_IP));
            nat.0.tcp.lock().unwrap().insert(key, blank());
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        nat.handle(&tcp_from_guest(GW_IP, port, 1000, 0, TCP_SYN, &[]));
        assert_eq!(next_tcp(&rx).0, TCP_RST | TCP_ACK);
        assert!(listener.accept().is_err(), "a connection was made past the cap");
        assert_eq!(nat.0.tcp.lock().unwrap().len(), 2);
        // A forwarded connection is refused too, without a thread.
        let port = nat.forward(0, 22).unwrap();
        drop(TcpStream::connect(("127.0.0.1", port)).unwrap());
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(nat.0.tcp.lock().unwrap().len(), 2);
    }

    #[test]
    fn the_ports_of_time_servers_are_known() {
        for (proto, port) in [(PROTO_UDP, 123), (PROTO_TCP, 4460), (PROTO_UDP, 37), (PROTO_TCP, 37), (PROTO_UDP, 2002)]
        {
            assert!(time_service(proto, port), "{proto} {port}");
        }
        for (proto, port) in [(PROTO_UDP, 53), (PROTO_TCP, 443), (PROTO_TCP, 123), (PROTO_UDP, 4460), (PROTO_ICMP, 123)]
        {
            assert!(!time_service(proto, port), "{proto} {port}");
        }
    }

    /// A guest that may not set its clock over the network asks no time server, over either IP, while the rest of the
    /// network works as before.
    #[test]
    fn time_servers_are_out_of_reach_when_blocked() {
        let (nat, rx) = setup();
        nat.block_time_sync();
        for port in [123, 37, 13, 2002] {
            nat.handle(&udp_from_guest(GUEST_IP.into(), GW_IP.into(), port, b"what time is it"));
            nat.handle(&udp_from_guest(GUEST_IP.into(), Ipv4Addr::new(162, 159, 200, 1).into(), port, b"what time"));
            nat.handle(&udp_from_guest(GUEST6.into(), "2606:4700:f1::1".parse().unwrap(), port, b"what time"));
        }
        assert!(nat.0.udp.lock().unwrap().is_empty(), "a question for a time server went out");
        // Dropped, not answered: nothing comes back, not even an unreachable.
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
        for port in [4460, 37, 13] {
            nat.handle(&tcp_from_guest(GW_IP, port, 1000, 0, TCP_SYN, &[]));
            assert_eq!(next_tcp(&rx).0, TCP_RST | TCP_ACK, "port {port}");
        }
        assert!(nat.0.tcp.lock().unwrap().is_empty());
        // Anything else still goes.
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        server.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let port = server.local_addr().unwrap().port();
        nat.handle(&udp_from_guest(GUEST_IP.into(), GW_IP.into(), port, b"hi"));
        assert_eq!(server.recv_from(&mut [0u8; 16]).unwrap().0, 2);
        // And without the block the same datagram to port 123 would have gone.
        let (open, _rx) = setup();
        open.handle(&udp_from_guest(GUEST_IP.into(), GW_IP.into(), 123, b"what time is it"));
        assert_eq!(open.0.udp.lock().unwrap().len(), 1);
    }

    /// The Mac's socket takes datagrams from anybody who finds its port. Only what the guest wrote to has its answer.
    #[test]
    fn a_datagram_from_a_stranger_is_no_answer() {
        let (nat, rx) = setup();
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        server.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let port = server.local_addr().unwrap().port();
        nat.handle(&udp_from_guest(GUEST_IP.into(), GW_IP.into(), port, b"question"));
        let (_, asked_from) = server.recv_from(&mut [0u8; 16]).unwrap();
        let stranger = UdpSocket::bind("127.0.0.1:0").unwrap();
        stranger.send_to(b"a lie", ("127.0.0.1", asked_from.port())).unwrap();
        server.send_to(b"the truth", asked_from).unwrap();
        let frame = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(&parse_ipv4(&frame).unwrap().payload[8..], b"the truth");
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
    }

    #[test]
    fn a_guest_cannot_open_more_datagram_flows_than_the_cap() {
        let (nat, _rx) = small_caps();
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        server.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        let port = server.local_addr().unwrap().port();
        for sport in 5000..5010u16 {
            let d = udp_datagram(GUEST_IP, GW_IP, sport, port, b"hi");
            nat.handle(&guest_ip_frame(GW_IP, PROTO_UDP, &d));
        }
        assert_eq!(nat.0.udp.lock().unwrap().len(), 2);
        let mut got = 0;
        while server.recv_from(&mut [0u8; 16]).is_ok() {
            got += 1;
        }
        assert_eq!(got, 2);
    }

    #[test]
    fn a_guest_cannot_wait_for_more_pings_than_the_cap() {
        let (nat, _rx) = small_caps();
        let first = nat.ping().expect("room for one");
        assert!(nat.ping().is_none(), "a second at once");
        assert_eq!(nat.0.pings.load(Ordering::Relaxed), 1);
        drop(first);
        assert!(nat.ping().is_some(), "room again once it is done");
    }

    #[test]
    fn the_macs_own_addresses_are_out_of_reach_over_ipv4() {
        let (nat, rx) = setup();
        let own = Ipv4Addr::new(192, 0, 2, 77);
        nat.0.own4.lock().unwrap().push(own);
        let out_of_reach = [
            Ipv4Addr::LOCALHOST,
            Ipv4Addr::new(127, 8, 8, 8),
            Ipv4Addr::UNSPECIFIED,
            Ipv4Addr::new(0, 1, 2, 3),
            Ipv4Addr::new(169, 254, 1, 1),
            Ipv4Addr::BROADCAST,
            Ipv4Addr::new(224, 0, 0, 251),
            // The guest's own network, where there is only the gateway.
            Ipv4Addr::new(10, 0, 2, 99),
            own,
        ];
        for ip in out_of_reach {
            assert!(nat.destination(IpAddr::V4(ip), 22).is_none(), "{ip}");
        }
        // Listening on loopback, as a debugger or a database does.
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let port = l.local_addr().unwrap().port();
        nat.handle(&tcp_from_guest(Ipv4Addr::LOCALHOST, port, 1000, 0, TCP_SYN, &[]));
        assert_eq!(next_tcp(&rx).0, TCP_RST | TCP_ACK);
        assert!(l.accept().is_err(), "the guest reached the Mac's loopback");
        // Out in the world, and the machines of a home network, are not.
        for ip in [Ipv4Addr::new(8, 8, 8, 8), Ipv4Addr::new(192, 168, 1, 1)] {
            assert_eq!(nat.destination(IpAddr::V4(ip), 443), Some(SocketAddr::from((ip, 443))), "{ip}");
        }
    }

    #[test]
    fn the_gateway_is_the_mac_only_where_it_was_allowed() {
        let (nat, _rx) = setup_closed();
        assert_eq!(nat.destination(IpAddr::V4(GW_IP), 80), None);
        let (nat, _rx) = setup_closed();
        nat.host_access(HostAccess::Ports(vec![8080]));
        assert_eq!(nat.destination(IpAddr::V4(GW_IP), 8080), Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 8080))));
        assert_eq!(nat.destination(IpAddr::V4(GW_IP), 5555), None);
        // Names are asked of the Mac's resolver all the same.
        assert_eq!(nat.destination(IpAddr::V4(DNS_IP), 53), Some(SocketAddr::from((host_resolver(), 53))));
    }

    /// Only port 53 of the resolver's address is the resolver: any other would reach, say, every port of a loopback
    /// resolver, past the rule that the guest may not reach the Mac.
    #[test]
    fn only_port_53_of_the_dns_address_is_the_resolver() {
        let (nat, rx) = setup_closed();
        for port in [22, 80, 5353, 8080] {
            assert_eq!(nat.destination(IpAddr::V4(DNS_IP), port), None, "{port}");
        }
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let port = l.local_addr().unwrap().port();
        nat.handle(&tcp_from_guest(DNS_IP, port, 1000, 0, TCP_SYN, &[]));
        assert_eq!(next_tcp(&rx).0, TCP_RST | TCP_ACK);
        assert!(l.accept().is_err(), "the guest reached the Mac through the DNS address");
    }

    // ---- IPv6 ----

    /// The guest's addresses, made from its MAC address: link-local, and on the gateway's prefix.
    const GUEST_LL: Ipv6Addr = Ipv6Addr::new(0xfe80, 0, 0, 0, 0x021b, 0x21ff, 0xfe3a, 0x5c7e);
    const GUEST6: Ipv6Addr = Ipv6Addr::new(0xfd00, 0xa, 0, 0, 0x021b, 0x21ff, 0xfe3a, 0x5c7e);

    fn udp_from_guest(src: IpAddr, dst: IpAddr, dport: u16, data: &[u8]) -> Vec<u8> {
        let udp = udp_datagram(src, dst, 40000, dport, data);
        match (src, dst) {
            (IpAddr::V4(_), IpAddr::V4(dst)) => guest_ip_frame(dst, PROTO_UDP, &udp),
            (IpAddr::V6(src), IpAddr::V6(dst)) => guest_ip6_frame(src, dst, PROTO_UDP, 64, &udp),
            _ => unreachable!(),
        }
    }

    /// Every way out, on a host-only network: none leads anywhere, and no socket is made towards any.
    #[test]
    fn a_host_only_network_lets_nothing_out() {
        let (nat, rx) = setup();
        nat.host_only();
        let outside4 = [Ipv4Addr::new(93, 184, 215, 14), Ipv4Addr::new(192, 168, 1, 1), Ipv4Addr::new(10, 1, 2, 3)];
        let outside6: [Ipv6Addr; 3] =
            ["2606:4700:4700::1111", "fd12:3456::1", "64:ff9b::808:808"].map(|a| a.parse().unwrap());
        for port in [53, 80, 443] {
            for ip in outside4.into_iter().chain([DNS_IP]) {
                assert_eq!(nat.destination(IpAddr::V4(ip), port), None, "{ip}:{port}");
            }
            for ip in outside6.into_iter().chain([GW6, USUAL.link_local()]) {
                assert_eq!(nat.destination(IpAddr::V6(ip), port), None, "{ip}:{port}");
            }
        }
        // As the guest sends them: names and datagrams.
        let guest6 = GUEST6;
        for dst in outside4.into_iter().chain([DNS_IP]) {
            nat.handle(&udp_from_guest(GUEST_IP.into(), dst.into(), 53, b"question"));
        }
        for dst in outside6.into_iter().chain([GW6]) {
            nat.handle(&udp_from_guest(guest6.into(), dst.into(), 53, b"question"));
        }
        assert!(nat.0.udp.lock().unwrap().is_empty(), "a datagram found a way out");
        while rx.try_recv().is_ok() {} // the unreachables over IPv6
                                       // TCP, to the resolver too: refused.
        for dst in outside4.into_iter().chain([DNS_IP]) {
            nat.handle(&tcp_from_guest(dst, 53, 1000, 0, TCP_SYN, &[]));
            let (flags, ..) = next_tcp(&rx);
            assert_eq!(flags & TCP_RST, TCP_RST, "{dst}");
        }
        for dst in outside6.into_iter().chain([GW6]) {
            nat.handle(&guest_ip6_frame(
                guest6,
                dst,
                PROTO_TCP,
                64,
                &tcp_segment(IpAddr::V6(guest6), IpAddr::V6(dst), 40000, 53, 1000, 0, TCP_SYN, 65535, &[], &[]),
            ));
            let (flags, ..) = next_tcp6(&rx);
            assert_eq!(flags & TCP_RST, TCP_RST, "{dst}");
        }
        // Pings out wait for nothing, so none is sent.
        for dst in outside4 {
            let mut echo = vec![8, 0, 0, 0, 0, 1, 0, 1];
            let sum = checksum(&echo, 0);
            echo[2..4].copy_from_slice(&sum.to_be_bytes());
            nat.handle(&guest_ip_frame(dst, PROTO_ICMP, &echo));
        }
        for dst in outside6 {
            nat.handle(&icmp6_from_guest(guest6, dst, 64, &[128, 0, 0, 0, 0, 1, 0, 1]));
            let (_, ip) = next_ip6(&rx);
            assert_eq!(ip.payload[..2], [1, 1], "{dst}: not unreachable");
        }
        assert_eq!(nat.0.pings.load(Ordering::Acquire), 0);
    }

    #[test]
    fn a_host_only_network_offers_no_way_out() {
        let (nat, rx) = setup_closed();
        nat.host_only();
        let mut discover = vec![0u8; 240];
        discover[0] = 1;
        discover[236..240].copy_from_slice(&[0x63, 0x82, 0x53, 0x63]);
        discover.extend_from_slice(&[53, 1, 1, 255]);
        nat.handle(&udp_from_guest(Ipv4Addr::UNSPECIFIED.into(), Ipv4Addr::BROADCAST.into(), 67, &discover));
        let offer = rx.try_recv().unwrap();
        let mut options = &offer[14 + 20 + 8 + 240..];
        let mut codes = Vec::new();
        while options[0] != 255 {
            codes.push(options[0]);
            options = &options[2 + options[1] as usize..];
        }
        assert!(codes.contains(&53) && !codes.contains(&3) && !codes.contains(&6), "{codes:?}");

        nat.router_advert();
        let (_, ip) = next_ip6(&rx);
        assert_eq!(ip.payload[0], 134);
        assert_eq!(ip.payload[6..8], [0, 0], "not a default router");
        let mut options = &ip.payload[16..];
        while !options.is_empty() {
            assert_ne!(options[0], 25, "a name server was offered");
            options = &options[usize::from(options[1]) * 8..];
        }
    }

    /// What it does keep: the ports of the Mac it was given leave for, and ports forwarded in.
    #[test]
    fn a_host_only_network_still_reaches_the_mac_and_is_reached() {
        let (nat, rx) = setup_closed();
        nat.host_only();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        nat.host_access(HostAccess::Ports(vec![port]));
        nat.handle(&tcp_from_guest(GW_IP, port, 1000, 0, TCP_SYN, &[]));
        let (flags, ..) = next_tcp(&rx);
        assert_eq!(flags & (TCP_SYN | TCP_ACK), TCP_SYN | TCP_ACK);
        assert_eq!(nat.destination(IpAddr::V4(GW_IP), port.wrapping_add(1)), None, "only the ports allowed");

        let forwarded = nat.forward(0, 22).unwrap();
        let _client = std::net::TcpStream::connect(("127.0.0.1", forwarded)).unwrap();
        let (flags, ..) = next_tcp(&rx);
        assert_eq!(flags, TCP_SYN);
    }

    #[test]
    fn machines_on_their_own_network_hear_each_other_and_no_gateway() {
        let dir = std::env::temp_dir().join(format!("nvs-{}-nat", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (a, at_a) = setup();
        let (b, at_b) = setup();
        a.join(&dir).unwrap();
        b.join(&dir).unwrap();
        assert!(a.forward(0, 22).is_err());
        let mut arp = [[0xff; 6], GMAC].concat();
        arp.extend_from_slice(&[0x08, 0x06, 0, 1, 8, 0, 6, 4, 0, 1]);
        arp.extend_from_slice(&GMAC);
        arp.extend_from_slice(&GUEST_IP.octets());
        arp.extend_from_slice(&[0; 6]);
        arp.extend_from_slice(&GW_IP.octets());
        a.handle(&arp);
        assert_eq!(at_b.recv_timeout(Duration::from_secs(5)).unwrap(), arp);
        assert!(at_a.recv_timeout(Duration::from_millis(200)).is_err(), "something answered");
        // A frame for someone else's address is not handed to the guest.
        b.handle(&[&[2, 9, 9, 9, 9, 9][..], &[2, 0, 0, 0, 0, 2], &[0x08, 0, 1, 2]].concat());
        assert!(at_a.recv_timeout(Duration::from_millis(200)).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A wire that keeps what the guest sends and lets the test play what the network brings.
    #[derive(Default)]
    struct FakeLink {
        sent: Mutex<Vec<Vec<u8>>>,
        deliver: Mutex<Option<crate::bridge::Deliver>>,
    }

    impl Link for FakeLink {
        fn send(&self, frame: &[u8]) {
            self.sent.lock().unwrap().push(frame.to_vec());
        }
        fn on_receive(&self, deliver: crate::bridge::Deliver) {
            *self.deliver.lock().unwrap() = Some(deliver);
        }
    }

    impl FakeLink {
        fn arrives(&self, frame: &[u8]) -> bool {
            (self.deliver.lock().unwrap().as_ref().expect("no receiver"))(frame)
        }
    }

    const ROUTER: [u8; 6] = [0x3c, 0x22, 0xfb, 1, 2, 3];

    #[test]
    fn a_bridged_guest_that_takes_nothing_does_not_hold_up_the_wire() {
        let (nat, rx) = setup_closed();
        let link = Arc::new(FakeLink::default());
        nat.bridge(link.clone());
        // More than waits for a guest that is paused. The bridge process gives up a wire that is held up for long.
        let (told, done) = channel();
        std::thread::spawn(move || {
            let mut frame = [0u8; 60];
            frame[..6].fill(0xff);
            told.send((0..2000).all(|_| link.arrives(&frame)))
        });
        assert!(done.recv_timeout(Duration::from_secs(10)).expect("the wire was held up"));
        assert!(rx.try_iter().count() > 100);
    }

    #[test]
    fn a_bridged_guest_frames_go_out_whole_and_nothing_answers_for_a_gateway() {
        let (nat, rx) = setup_closed();
        let link = Arc::new(FakeLink::default());
        assert!(!nat.switched() && !nat.bridged());
        nat.bridge(link.clone());
        assert!(nat.switched() && nat.bridged(), "the card has to finish its frames");
        // The same frame that the usual network would answer (a DHCP discover for the gateway) goes to the wire as it is.
        let dhcp = guest_ip_frame(Ipv4Addr::BROADCAST, PROTO_UDP, &[0; 8]);
        let arp = [[0xff; 6].as_slice(), &GMAC, &[0x08, 0x06, 0, 1]].concat();
        nat.from_guest(&dhcp);
        nat.from_guest(&arp);
        assert_eq!(*link.sent.lock().unwrap(), vec![dhcp, arp]);
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err(), "something answered");
    }

    #[test]
    fn a_bridged_guest_takes_what_is_for_it_and_for_everyone() {
        let (nat, rx) = setup_closed();
        let link = Arc::new(FakeLink::default());
        nat.bridge(link.clone());
        let to = |to: [u8; 6]| [to.as_slice(), &ROUTER, &[0x08, 0, 1, 2]].concat();
        // Its own address, broadcast and multicast: taken.
        for address in [GMAC, [0xff; 6], [0x33, 0x33, 0, 0, 0, 1]] {
            assert!(link.arrives(&to(address)));
            assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap()[..6], address[..]);
        }
        // Someone else's: not handed to the guest, and the wire is not told to stop.
        assert!(link.arrives(&to([2, 9, 9, 9, 9, 9])));
        // Not a frame at all.
        assert!(link.arrives(&[1, 2, 3]));
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn a_bridged_guest_that_has_gone_stops_the_wire() {
        let (tx, rx) = sync_channel(4);
        let nat = Nat::new(tx, GMAC);
        let link = Arc::new(FakeLink::default());
        nat.bridge(link.clone());
        drop(rx);
        assert!(!link.arrives(&[&GMAC[..], &ROUTER, &[8, 0]].concat()), "the adapter is gone");
        drop(nat);
        assert!(!link.arrives(&[&GMAC[..], &ROUTER, &[8, 0]].concat()), "the machine is gone");
    }

    #[test]
    fn a_bridged_guest_has_no_ports_to_forward_and_is_told_so() {
        let (nat, _rx) = setup_closed();
        nat.bridge(Arc::new(FakeLink::default()));
        let e = nat.forward(0, 22).unwrap_err().to_string();
        assert!(e.contains("bridged") && e.contains("address of its own"), "{e}");
    }

    #[test]
    fn a_bridged_guest_is_held_to_its_speeds_and_recorded() {
        // 1 Mbit/s up: the first 50 ms of it go at once (6 kB), then what is over is dropped.
        let (nat, _rx) = setup_closed();
        nat.limit(None, Some(1));
        let link = Arc::new(FakeLink::default());
        nat.bridge(link.clone());
        let frame = [[2, 0, 0, 0, 0, 9].as_slice(), &GMAC, &[0x08, 0]].concat();
        let mut big = frame.clone();
        big.resize(1514, 0);
        for _ in 0..20 {
            nat.from_guest(&big);
        }
        let sent = link.sent.lock().unwrap().len();
        assert!((1..20).contains(&sent), "{sent} of 20 frames went");
        // The guest's address is learned from what it sends, as on the usual network.
        assert_eq!(*nat.0.guest_mac.lock().unwrap(), GMAC);
    }

    #[test]
    fn a_bridged_guest_is_held_to_its_download_speed() {
        // 8 Mbit/s down is a megabyte a second: 100 frames of 1514 bytes take about a tenth of a second past the burst.
        let (nat, rx) = setup_closed();
        nat.limit(Some(8), None);
        let link = Arc::new(FakeLink::default());
        nat.bridge(link.clone());
        let mut frame = [GMAC.as_slice(), &ROUTER, &[0x08, 0]].concat();
        frame.resize(1514, 0);
        let start = Instant::now();
        for _ in 0..200 {
            assert!(link.arrives(&frame));
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        assert!(start.elapsed() >= Duration::from_millis(150), "{:?}", start.elapsed());
    }

    fn guest_ip6_frame(src: Ipv6Addr, dst: Ipv6Addr, next: u8, hop_limit: u8, l4: &[u8]) -> Vec<u8> {
        eth_frame(GW_MAC, GMAC, ETH_IPV6, &ipv6_packet(src, dst, next, hop_limit, l4))
    }

    fn icmp6_from_guest(src: Ipv6Addr, dst: Ipv6Addr, hop_limit: u8, msg: &[u8]) -> Vec<u8> {
        guest_ip6_frame(src, dst, PROTO_ICMPV6, hop_limit, &icmpv6_message(src, dst, msg))
    }

    /// The next IPv6 frame for the guest: its Ethernet destination and the packet, whose checksum is checked.
    fn next_ip6(rx: &Receiver<Vec<u8>>) -> ([u8; 6], Ipv6<'static>) {
        next_ip6_from(rx, GW_MAC)
    }

    /// As `next_ip6`, from a gateway whose MAC address is `gateway_mac`.
    fn next_ip6_from(rx: &Receiver<Vec<u8>>, gateway_mac: [u8; 6]) -> ([u8; 6], Ipv6<'static>) {
        let f: &'static [u8] = rx.recv_timeout(Duration::from_secs(5)).expect("no frame").leak();
        let ip = parse_ipv6(f).expect("not IPv6");
        assert_eq!(&f[6..12], &gateway_mac);
        let sum = checksum(ip.payload, pseudo_sum(ip.src.into(), ip.dst.into(), ip.next, ip.payload.len()));
        assert_eq!(sum, 0, "bad checksum");
        (f[..6].try_into().unwrap(), ip)
    }

    fn tcp6_from_guest(dst: Ipv6Addr, dport: u16, seq: u32, ack: u32, flags: u8, payload: &[u8]) -> Vec<u8> {
        let seg = tcp_segment(GUEST6, dst, 40000, dport, seq, ack, flags, 65535, &[], payload);
        guest_ip6_frame(GUEST6, dst, PROTO_TCP, 64, &seg)
    }

    /// The next TCP segment for the guest over IPv6: flags, seq, ack, options and payload.
    fn next_tcp6(rx: &Receiver<Vec<u8>>) -> (u8, u32, u32, Vec<u8>, Vec<u8>) {
        let (_, ip) = next_ip6(rx);
        assert_eq!((ip.next, ip.dst), (PROTO_TCP, GUEST6));
        let p = ip.payload;
        let doff = (p[12] >> 4) as usize * 4;
        let word = |at: usize| u32::from_be_bytes(p[at..at + 4].try_into().unwrap());
        (p[13], word(4), word(8), p[20..doff].to_vec(), p[doff..].to_vec())
    }

    #[test]
    fn a_router_solicitation_is_answered_with_the_prefix_and_name_server() {
        let (nat, rx) = setup();
        let all_routers = Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 2);
        let mut rs = vec![133, 0, 0, 0, 0, 0, 0, 0, 1, 1];
        rs.extend_from_slice(&GMAC);
        // Only from the link itself.
        nat.handle(&icmp6_from_guest(GUEST_LL, all_routers, 64, &rs));
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        nat.handle(&icmp6_from_guest(GUEST_LL, all_routers, 255, &rs));
        let (mac, ip) = next_ip6(&rx);
        assert_eq!(mac, [0x33, 0x33, 0, 0, 0, 1]);
        assert_eq!(ip.src, Ipv6Addr::new(0xfe80, 0, 0, 0, 0x5055, 0x0aff, 0xfe00, 0x0202));
        assert_eq!((ip.dst, ip.next, ip.hop_limit), ("ff02::1".parse().unwrap(), PROTO_ICMPV6, 255));
        let ra = ip.payload;
        assert_eq!((ra[0], ra[1]), (134, 0));
        assert_eq!(u16::from_be_bytes([ra[6], ra[7]]), ROUTER_LIFETIME);
        // Walk the options.
        let (mut at, mut prefix, mut dns, mut lladdr) = (16, None, None, None);
        while at + 8 <= ra.len() {
            let (kind, len) = (ra[at], ra[at + 1] as usize * 8);
            assert!(len > 0 && at + len <= ra.len());
            let o = &ra[at..at + len];
            match kind {
                1 => lladdr = Some(o[2..8].to_vec()),
                3 => prefix = Some((o[2], o[3], Ipv6Addr::from(<[u8; 16]>::try_from(&o[16..32]).unwrap()))),
                25 => dns = Some(Ipv6Addr::from(<[u8; 16]>::try_from(&o[8..24]).unwrap())),
                _ => {}
            }
            at += len;
        }
        assert_eq!(lladdr.as_deref(), Some(&GW_MAC[..]));
        assert_eq!(prefix, Some((64, 0xc0, PREFIX6)));
        assert_eq!(dns, Some(GW6));
    }

    #[test]
    fn neighbour_solicitations_for_the_gateway_are_answered() {
        let (nat, rx) = setup();
        let solicit = |target: Ipv6Addr| {
            let mut ns = vec![135, 0, 0, 0, 0, 0, 0, 0];
            ns.extend_from_slice(&target.octets());
            ns
        };
        let link_local = USUAL.link_local();
        for target in [GW6, link_local] {
            nat.handle(&icmp6_from_guest(GUEST6, target, 255, &solicit(target)));
            let (mac, ip) = next_ip6(&rx);
            assert_eq!(mac, GMAC);
            assert_eq!((ip.src, ip.dst, ip.hop_limit), (target, GUEST6, 255));
            let na = ip.payload;
            assert_eq!((na[0], na[4]), (136, 0xe0));
            assert_eq!(&na[8..24], &target.octets());
            assert_eq!(&na[24..32], &[2, 1, 0x52, 0x55, 0x0a, 0x00, 0x02, 0x02]);
        }
        // Not for the guest's own addresses, nor for one it is checking is free, nor for anyone else's.
        let solicited_node = |a: Ipv6Addr| {
            let s = a.segments();
            Ipv6Addr::new(0xff02, 0, 0, 0, 0, 1, 0xff00 | (s[6] & 0xff), s[7])
        };
        nat.handle(&icmp6_from_guest(Ipv6Addr::UNSPECIFIED, solicited_node(GUEST6), 255, &solicit(GUEST6)));
        nat.handle(&icmp6_from_guest(Ipv6Addr::UNSPECIFIED, solicited_node(GW6), 255, &solicit(GW6)));
        let other = Ipv6Addr::new(0xfd00, 0xa, 0, 0, 0, 0, 0, 9);
        nat.handle(&icmp6_from_guest(GUEST6, solicited_node(other), 255, &solicit(other)));
        nat.handle(&icmp6_from_guest(GUEST6, GW6, 64, &solicit(GW6)));
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn the_gateway_answers_pings_over_ipv6() {
        let (nat, rx) = setup();
        for (from, to) in [(GUEST6, GW6), (GUEST_LL, USUAL.link_local())] {
            nat.handle(&icmp6_from_guest(from, to, 64, &[128, 0, 0, 0, 0x12, 0x34, 0, 7, b'h', b'i']));
            let (_, ip) = next_ip6(&rx);
            assert_eq!((ip.src, ip.dst, ip.next), (to, from, PROTO_ICMPV6));
            assert_eq!(ip.payload[0], 129);
            assert_eq!(&ip.payload[4..], &[0x12, 0x34, 0, 7, b'h', b'i']);
        }
    }

    #[test]
    fn tcp_echo_through_nat_over_ipv6() {
        let l = TcpListener::bind("[::1]:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut b = [0u8; 64];
            let n = s.read(&mut b).unwrap();
            s.write_all(&b[..n]).unwrap();
        });
        let (nat, rx) = setup();
        // The guest itself never reaches the Mac's loopback: see `the_macs_loopback_is_out_of_reach_over_ipv6`.
        nat.0.loopback6.store(true, Ordering::Relaxed);
        nat.handle(&tcp6_from_guest(Ipv6Addr::LOCALHOST, port, 1000, 0, TCP_SYN, &[]));
        let (flags, isn, ack, options, _) = next_tcp6(&rx);
        assert_eq!((flags, ack), (TCP_SYN | TCP_ACK, 1001));
        // Segments that fit a 1500-byte frame under the longer header.
        assert_eq!(options, [2, 4, 0x05, 0xa0]);
        nat.handle(&tcp6_from_guest(Ipv6Addr::LOCALHOST, port, 1001, isn + 1, TCP_ACK | TCP_PSH, b"ping"));
        let mut got = Vec::new();
        while got.len() < 4 {
            got.extend(next_tcp6(&rx).4);
        }
        assert_eq!(got, b"ping");
    }

    #[test]
    fn the_macs_loopback_is_out_of_reach_over_ipv6() {
        let l = TcpListener::bind("[::]:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let port = l.local_addr().unwrap().port();
        let (nat, rx) = setup();
        let link_local = Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 1);
        let mapped = Ipv4Addr::LOCALHOST.to_ipv6_mapped();
        let compatible = Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0x7f00, 1);
        let our_net = Ipv6Addr::new(0xfd00, 0xa, 0, 0, 0, 0, 0, 1);
        let six_to_four = Ipv6Addr::new(0x2002, 0x7f00, 1, 0, 0, 0, 0, 1);
        let nat64 = Ipv6Addr::new(0x64, 0xff9b, 0, 0, 0, 0, 0x7f00, 1);
        for dst in
            [Ipv6Addr::LOCALHOST, Ipv6Addr::UNSPECIFIED, mapped, compatible, link_local, our_net, six_to_four, nat64]
        {
            nat.handle(&tcp6_from_guest(dst, port, 1000, 0, TCP_SYN, &[]));
            let (flags, _, ack, _, _) = next_tcp6(&rx);
            assert_eq!((flags, ack), (TCP_RST | TCP_ACK, 1001), "{dst}");
        }
        // Nor the gateway, but for names.
        nat.handle(&tcp6_from_guest(GW6, port, 1000, 0, TCP_SYN, &[]));
        assert_eq!(next_tcp6(&rx).0, TCP_RST | TCP_ACK);
        assert!(l.accept().is_err(), "the guest reached the Mac");
        // A datagram there is told it may not go.
        let udp = udp_datagram(GUEST6, Ipv6Addr::LOCALHOST, 40000, port, b"hello");
        let sent = ipv6_packet(GUEST6, Ipv6Addr::LOCALHOST, PROTO_UDP, 64, &udp);
        nat.handle(&eth_frame(GW_MAC, GMAC, ETH_IPV6, &sent));
        let (_, ip) = next_ip6(&rx);
        assert_eq!((ip.src, ip.dst, ip.next), (GW6, GUEST6, PROTO_ICMPV6));
        assert_eq!(&ip.payload[..2], &[1, 1]);
        assert_eq!(&ip.payload[8..], &sent[..]);
        // The world beyond is not.
        for open in ["2606:4700::1111", "2001:db8::1", "fd12:3456::1", "64:ff9b::1.1.1.1", "2002:0101:0101::1"] {
            assert!(reachable6(open.parse().unwrap()), "{open}");
        }
        assert!(!reachable6("ff02::1".parse().unwrap()));
        assert!(!reachable6("fec0::1".parse().unwrap()));
    }

    #[test]
    fn nat64_and_6to4_addresses_that_hold_a_private_link_local_or_own_ipv4_address_are_refused() {
        let (nat, _rx) = setup();
        for shut in [
            // Private, link-local, loopback, "this host", multicast and broadcast, in NAT64 and in 6to4.
            "64:ff9b::10.0.0.1",
            "64:ff9b::192.168.1.1",
            "64:ff9b::172.16.0.9",
            "64:ff9b::169.254.1.1",
            "64:ff9b::127.0.0.1",
            "64:ff9b::0.0.0.0",
            "64:ff9b::224.0.0.1",
            "64:ff9b::255.255.255.255",
            "2002:0a00:0001::1",
            "2002:c0a8:0101::1",
            "2002:a9fe:0101::1",
            "2002:7f00:0001::1",
        ] {
            let ip: Ipv6Addr = shut.parse().unwrap();
            assert!(!reachable6(ip), "{shut}");
            assert!(!nat.reachable6(ip), "{shut}");
            assert!(nat.destination(IpAddr::V6(ip), 80).is_none(), "{shut}");
        }
        // The Mac's own IPv4 address, whatever it is (here: one it is lent).
        let own: Ipv4Addr = "203.0.113.77".parse().unwrap();
        let written = "64:ff9b::cb00:714d".parse::<Ipv6Addr>().unwrap();
        assert!(nat.reachable6(written));
        nat.0.own4.lock().unwrap().push(own);
        assert!(!nat.reachable6(written));
        assert!(!nat.reachable6("2002:cb00:714d::1".parse().unwrap()));
        // An address out in the world stays reachable.
        assert!(nat.reachable6("64:ff9b::1.1.1.1".parse().unwrap()));
        assert!(nat.reachable6("2002:0101:0101::1".parse().unwrap()));
    }

    #[test]
    fn the_mac_is_out_of_reach_at_its_own_addresses_over_ipv6() {
        let own = own_addresses6().expect("the Mac's addresses");
        assert!(own.contains(&Ipv6Addr::LOCALHOST), "{own:?}");
        let (nat, rx) = setup();
        for ip in &own {
            assert!(!nat.reachable6(*ip), "{ip}");
            assert!(nat.destination(IpAddr::V6(*ip), 22).is_none(), "{ip}");
        }
        // One out in the world as reachable6 sees it, as a Mac on a network with IPv6 has, cannot be connected to. A
        // Mac without one is lent one, which it is not.
        let outward = own.iter().copied().find(|ip| reachable6(*ip)).unwrap_or_else(|| {
            let lent: Ipv6Addr = "2001:db8::abcd".parse().unwrap();
            nat.0.own6.lock().unwrap().push(lent);
            lent
        });
        assert!(!nat.reachable6(outward), "{outward}");
        assert!(nat.destination(IpAddr::V6(outward), 22).is_none(), "{outward}");
        let l = TcpListener::bind("[::]:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let port = l.local_addr().unwrap().port();
        nat.handle(&tcp6_from_guest(outward, port, 1000, 0, TCP_SYN, &[]));
        assert_eq!(next_tcp6(&rx).0, TCP_RST | TCP_ACK, "{outward}");
        assert!(l.accept().is_err(), "the guest reached the Mac at {outward}");
    }

    #[test]
    fn names_are_asked_of_the_macs_resolver_over_ipv6() {
        let (nat, _rx) = setup();
        assert_eq!(nat.destination(IpAddr::V6(GW6), 53), Some(SocketAddr::from((host_resolver(), 53))));
        assert_eq!(nat.destination(IpAddr::V6(USUAL.link_local()), 53), Some(SocketAddr::from((host_resolver(), 53))));
        assert_eq!(nat.destination(IpAddr::V6(GW6), 80), None);
        let far: Ipv6Addr = "2606:4700::1111".parse().unwrap();
        assert_eq!(nat.destination(IpAddr::V6(far), 443), Some(SocketAddr::from((far, 443))));
        // IPv4 is as it was: the gateway is the Mac.
        assert_eq!(nat.destination(IpAddr::V4(GW_IP), 80), Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 80))));
    }

    #[test]
    fn the_macs_ipv6_loopback_answers_pings() {
        // The socket behind pings to the world beyond, tried where it is always there.
        assert!(host_ping6(Ipv6Addr::LOCALHOST, &[128, 0, 0, 0, 0x12, 0x34, 0, 1, 1, 2, 3]));
    }

    /// As `survives_anything_the_guest_sends`, over IPv6, at the gateway, which answers it all itself.
    #[test]
    fn survives_anything_the_guest_sends_over_ipv6() {
        let (nat, rx) = setup();
        let mut x = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % n
        };
        for _ in 0..20_000 {
            let mut f: Vec<u8> = (0..next(400)).map(|_| next(256) as u8).collect();
            if f.len() >= 14 {
                f[12..14].copy_from_slice(&ETH_IPV6.to_be_bytes());
            }
            if f.len() >= 54 {
                if next(8) != 0 {
                    f[14] = 0x60;
                }
                f[38..54].copy_from_slice(&[GW6, USUAL.link_local()][next(2) as usize].octets());
                f[20] = [PROTO_ICMPV6, PROTO_UDP, PROTO_TCP, 99][next(4) as usize];
                // Never port 53, the one that goes out to the Mac's resolver.
                if f[20] != PROTO_ICMPV6 && f.len() >= 58 && f[56..58] == [0, 53] {
                    f[57] = 54;
                }
            }
            nat.handle(&f);
            while rx.try_recv().is_ok() {}
        }
    }

    // ---- Datagrams longer than a packet ----

    /// `packet`'s payload as the guest sends it over IPv4, in fragments of at most `size` bytes.
    fn fragments4(dst: Ipv4Addr, proto: u8, id: u16, l4: &[u8], size: usize) -> Vec<Vec<u8>> {
        let chunks = l4.chunks(size).enumerate();
        chunks
            .map(|(i, part)| {
                let mut p = ipv4_packet(GUEST_IP, dst, proto, part);
                p[4..6].copy_from_slice(&id.to_be_bytes());
                let more = if i * size + part.len() < l4.len() { 0x2000 } else { 0 };
                p[6..8].copy_from_slice(&(more | (i * size / 8) as u16).to_be_bytes());
                p[10..12].fill(0);
                let sum = checksum(&p[..20], 0);
                p[10..12].copy_from_slice(&sum.to_be_bytes());
                eth_frame(GW_MAC, GMAC, ETH_IPV4, &p)
            })
            .collect()
    }

    /// The next datagram for the guest over IPv4, put together: how many frames it took, and what it carried.
    fn next_whole4(rx: &Receiver<Vec<u8>>) -> (usize, Vec<u8>) {
        let mut r = Reassembly::default();
        for frames in 1.. {
            let f = rx.recv_timeout(Duration::from_secs(5)).expect("no frame");
            assert!(f.len() <= 14 + MTU, "a frame of {} bytes", f.len());
            assert_eq!(checksum(&f[14..34], 0), 0, "bad header checksum");
            let ip = parse_ipv4(&f).unwrap();
            if !ip.fragmented() {
                return (frames, ip.payload.to_vec());
            }
            assert_eq!(f[20] & 0x40, 0, "a fragment marked don't-fragment");
            if let Some((_, data)) = r.add(Instant::now(), &ip.fragment()) {
                return (frames, data);
            }
        }
        unreachable!()
    }

    /// A UDP server on the Mac's loopback that sends one datagram back as it came.
    fn echo_server(at: &str) -> u16 {
        let server = UdpSocket::bind(at).unwrap();
        roomy(&server);
        server.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let mut buf = vec![0; 65536];
            if let Ok((n, from)) = server.recv_from(&mut buf) {
                server.send_to(&buf[..n], from).unwrap();
            }
        });
        port
    }

    fn pattern(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i % 251) as u8).collect()
    }

    #[test]
    fn a_long_datagram_goes_both_ways_over_ipv4() {
        for (n, frames) in [(1472, 1), (1473, 2), (4000, 3), (20_000, 14), (65_507, 45)] {
            let (nat, rx) = setup();
            let port = echo_server("127.0.0.1:0");
            let data = pattern(n);
            let udp = udp_datagram(GUEST_IP, GW_IP, 40000, port, &data);
            for f in fragments4(GW_IP, PROTO_UDP, 7, &udp, 1480) {
                nat.handle(&f);
            }
            let (took, got) = next_whole4(&rx);
            assert_eq!((took, &got[8..]), (frames, &data[..]), "{n} bytes");
            assert_eq!(checksum(&got, pseudo_sum(GW_IP.into(), GUEST_IP.into(), PROTO_UDP, got.len())), 0);
        }
    }

    #[test]
    fn a_long_ping_of_the_gateway_is_answered_in_fragments() {
        let (nat, rx) = setup();
        let mut echo = vec![8, 0, 0, 0, 0, 1, 0, 1];
        echo.extend(pattern(4000));
        let sum = checksum(&echo, 0);
        echo[2..4].copy_from_slice(&sum.to_be_bytes());
        for f in fragments4(GW_IP, PROTO_ICMP, 8, &echo, 1480) {
            nat.handle(&f);
        }
        let (frames, got) = next_whole4(&rx);
        assert_eq!((frames, got[0], &got[8..]), (3, 0, &echo[8..]));
        assert_eq!(checksum(&got, 0), 0);
    }

    #[test]
    fn hostile_fragments_get_nowhere() {
        let (nat, rx) = setup();
        let port = echo_server("127.0.0.1:0");
        let udp = udp_datagram(GUEST_IP, GW_IP, 40000, port, &pattern(4000));
        let parts = fragments4(GW_IP, PROTO_UDP, 9, &udp, 1480);
        // Thousands of first fragments of datagrams that never end, then one with a hole, then one that overlaps.
        for id in 0..5000 {
            nat.handle(&fragments4(GW_IP, PROTO_UDP, 100 + id, &udp, 1480)[0]);
        }
        nat.handle(&parts[0]);
        nat.handle(&parts[2]);
        nat.handle(&parts[0]);
        nat.handle(&parts[1]);
        // A last fragment that would end past 65535.
        let mut far = parts[2].clone();
        far[20..22].copy_from_slice(&0x1fff_u16.to_be_bytes());
        nat.handle(&far);
        assert!(nat.0.udp.lock().unwrap().is_empty(), "a datagram was made of them");
        assert!(rx.try_recv().is_err());
        // And the network goes on.
        for f in &fragments4(GW_IP, PROTO_UDP, 10, &udp, 1480) {
            nat.handle(f);
        }
        assert_eq!(next_whole4(&rx).1.len(), udp.len());
    }

    #[test]
    fn pieces_of_two_datagrams_with_one_id_are_not_sent_on() {
        let (nat, rx) = setup();
        let port = echo_server("127.0.0.1:0");
        let parts = |byte: u8| {
            let udp = udp_datagram(GUEST_IP, GW_IP, 40000, port, &vec![byte; 2000]);
            fragments4(GW_IP, PROTO_UDP, 7, &udp, 1480)
        };
        // The first one's start is lost, so its end is still waiting when the next with that id comes.
        nat.handle(&parts(0xaa)[1]);
        for f in &parts(0xbb) {
            nat.handle(f);
        }
        assert!(nat.0.udp.lock().unwrap().is_empty(), "a datagram was made of them");
        assert!(rx.try_recv().is_err());
    }

    /// `l4` as the guest sends it over IPv6, in fragments of at most `size` bytes.
    fn fragments6(dst: Ipv6Addr, proto: u8, id: u32, l4: &[u8], size: usize) -> Vec<Vec<u8>> {
        let chunks = l4.chunks(size).enumerate();
        chunks
            .map(|(i, part)| {
                let mut p = vec![proto, 0];
                let more = u16::from(i * size + part.len() < l4.len());
                p.extend_from_slice(&((i * size) as u16 | more).to_be_bytes());
                p.extend_from_slice(&id.to_be_bytes());
                p.extend_from_slice(part);
                guest_ip6_frame(GUEST6, dst, PROTO_FRAGMENT6, 64, &p)
            })
            .collect()
    }

    /// The next datagram for the guest over IPv6, put together and its checksum checked.
    fn next_whole6(rx: &Receiver<Vec<u8>>) -> (usize, u8, Vec<u8>) {
        let mut r = Reassembly::default();
        for frames in 1.. {
            let f = rx.recv_timeout(Duration::from_secs(5)).expect("no frame");
            assert!(f.len() <= 14 + MTU, "a frame of {} bytes", f.len());
            let ip = parse_ipv6(&f).unwrap();
            let whole = match ip.fragment() {
                Some(fragment) => r.add(Instant::now(), &fragment),
                None => Some((ip.next, ip.payload.to_vec())),
            };
            if let Some((next, data)) = whole {
                let sum = checksum(&data, pseudo_sum(ip.src.into(), ip.dst.into(), next, data.len()));
                assert_eq!(sum, 0, "bad checksum");
                return (frames, next, data);
            }
        }
        unreachable!()
    }

    #[test]
    fn a_long_datagram_goes_both_ways_over_ipv6() {
        for (n, frames) in [(1452, 1), (1453, 2), (4000, 3), (65_527, 46)] {
            let (nat, rx) = setup();
            nat.0.loopback6.store(true, Ordering::Relaxed);
            let port = echo_server("[::1]:0");
            let data = pattern(n);
            let udp = udp_datagram(GUEST6, Ipv6Addr::LOCALHOST, 40000, port, &data);
            for f in fragments6(Ipv6Addr::LOCALHOST, PROTO_UDP, 7, &udp, 1448) {
                nat.handle(&f);
            }
            let (took, next, got) = next_whole6(&rx);
            assert_eq!((took, next, &got[8..]), (frames, PROTO_UDP, &data[..]), "{n} bytes");
        }
    }

    #[test]
    fn a_long_ping_over_ipv6_is_answered_in_fragments() {
        let (nat, rx) = setup();
        let mut echo = vec![128, 0, 0, 0, 0, 1, 0, 1];
        echo.extend(pattern(4000));
        let echo = icmpv6_message(GUEST6, GW6, &echo);
        for f in fragments6(GW6, PROTO_ICMPV6, 8, &echo, 1448) {
            nat.handle(&f);
        }
        let (frames, _, got) = next_whole6(&rx);
        assert_eq!((frames, got[0], &got[8..]), (3, 129, &echo[8..]));
    }
}
