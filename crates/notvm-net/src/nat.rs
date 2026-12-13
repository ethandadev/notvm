//! User-mode NAT: answers ARP/DHCP locally and proxies ICMP/UDP/TCP through host sockets.
//!
//! Guest network: 10.0.2.0/24, guest 10.0.2.15, gateway 10.0.2.2 (also reaches the host's loopback),
//! DNS 10.0.2.3 (forwarded to the host's resolver). Host ports can be forwarded to the guest (e.g. for SSH); the
//! guest sees those connections coming from the gateway.
use crate::dav::Dav;
use crate::helper::{self, Helper};
use crate::limit::Limit;
use crate::pcap::Pcap;
use crate::pkt::*;
use crate::printing::{self, Printing};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, Sender, SyncSender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const GUEST_IP: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 15);
pub const GW_IP: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 2);
pub const DNS_IP: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 3);
pub const GW_MAC: [u8; 6] = [0x52, 0x55, 0x0a, 0x00, 0x02, 0x02];
const MSS: usize = 1460;
/// The most read from a host connection at once.
const READ_SIZE: usize = 64 << 10;

type TcpKey = (u16, Ipv4Addr, u16); // guest port, remote ip, remote port
type UdpKey = (u16, Ipv4Addr, u16);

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
}

struct Flow {
    st: Mutex<TcpState>,
    cv: Condvar,
    writer: Mutex<Option<TcpStream>>,
    /// What the guest sent and is still to be written to the host: each connection has a thread for that, so that
    /// one the other end is slow to read holds up nothing but itself.
    upload: Mutex<Option<Sender<Upload>>>,
    queued: Arc<AtomicUsize>,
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
    udp: Mutex<HashMap<UdpKey, Arc<UdpSocket>>>,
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
    later: OnceLock<Sender<(Instant, TcpKey, u32)>>,
    /// Frames from the guest, waiting for the thread that handles them.
    outbound: OnceLock<SyncSender<Vec<u8>>>,
}

#[derive(Clone)]
pub struct Nat(Arc<Inner>);

fn host_resolver() -> Ipv4Addr {
    std::fs::read_to_string("/etc/resolv.conf")
        .ok()
        .and_then(|s| {
            s.lines().find_map(|l| {
                let mut it = l.split_whitespace();
                (it.next() == Some("nameserver")).then(|| it.next()?.parse::<Ipv4Addr>().ok()).flatten()
            })
        })
        .unwrap_or(Ipv4Addr::new(1, 1, 1, 1))
}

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

/// How many routers away `ip` is made to seem.
fn hops(ip: Ipv4Addr) -> u8 {
    if ip.is_private() || ip.is_loopback() {
        return 2;
    }
    let [a, b, c, _] = ip.octets();
    8 + ((u32::from_be_bytes([0, a, b, c]).wrapping_mul(0x9e37_79b1) >> 24) % 9) as u8
}

/// The network the guest finds itself on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lan {
    pub guest: Ipv4Addr,
    pub gateway: Ipv4Addr,
    pub dns: Ipv4Addr,
    pub gateway_mac: [u8; 6],
}

/// The usual one. It is the one QEMU makes, address for address, and so is known by it.
const USUAL: Lan = Lan { guest: GUEST_IP, gateway: GW_IP, dns: DNS_IP, gateway_mac: GW_MAC };

impl Lan {
    /// One like a home router's: it hands out the addresses and answers for names itself.
    pub fn private(gateway_mac: [u8; 6], subnet: u8, host: u8) -> Lan {
        let gateway = Ipv4Addr::new(192, 168, subnet, 1);
        Lan { guest: Ipv4Addr::new(192, 168, subnet, host.max(2)), gateway, dns: gateway, gateway_mac }
    }

    /// Whether the gateway answers for `ip`: any address of its network but the guest's own.
    fn neighbour(&self, ip: Ipv4Addr) -> bool {
        ip.octets()[..3] == self.gateway.octets()[..3] && ip != self.guest
    }

    /// The real address to reach for `ip`, at `port`. The gateway is this Mac, and names are asked of its resolver.
    fn real_dst(&self, ip: Ipv4Addr, port: u16) -> Ipv4Addr {
        if ip == self.dns && (port == 53 || self.dns != self.gateway) {
            host_resolver()
        } else if ip == self.gateway {
            Ipv4Addr::LOCALHOST
        } else {
            ip
        }
    }
}

impl Nat {
    /// `tx` receives Ethernet frames destined for the guest.
    pub fn new(tx: SyncSender<Vec<u8>>) -> Nat {
        Nat(Arc::new(Inner {
            tx,
            guest_mac: Mutex::new([0xff; 6]),
            tcp: Mutex::new(HashMap::new()),
            udp: Mutex::new(HashMap::new()),
            capture: Mutex::new(None),
            down: OnceLock::new(),
            up: OnceLock::new(),
            share: OnceLock::new(),
            helper: OnceLock::new(),
            printing: OnceLock::new(),
            lan: OnceLock::new(),
            later: OnceLock::new(),
            outbound: OnceLock::new(),
        }))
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
            let (later, held) = channel::<(Instant, TcpKey, u32)>();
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
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, host_port))?;
        let port = listener.local_addr()?.port();
        let me = self.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                me.tcp_accept(stream, guest_port);
            }
        });
        Ok(port)
    }

    fn send_frame(&self, ethertype: u16, payload: &[u8]) {
        let mac = *self.0.guest_mac.lock().unwrap();
        let frame = eth_frame(mac, self.lan().gateway_mac, ethertype, payload);
        self.record(&frame);
        let _ = self.0.tx.send(frame);
    }

    fn send_ip(&self, src: Ipv4Addr, proto: u8, l4: &[u8]) {
        let lan = self.lan();
        let mut packet = ipv4_packet(src, lan.guest, proto, l4);
        // A network of the guest's own has the internet behind it, and every router on the way takes one off.
        if self.0.lan.get().is_some() && !lan.neighbour(src) {
            packet[8] = 64 - hops(src);
            packet[10..12].fill(0);
            let sum = checksum(&packet[..20], 0);
            packet[10..12].copy_from_slice(&sum.to_be_bytes());
        }
        self.send_frame(ETH_IPV4, &packet);
    }

    /// Take one Ethernet frame transmitted by the guest. This never waits: it is called by the guest's processors,
    /// which the adapter may need in order to make room for the answers. With more waiting than [`OUTBOUND`], frames
    /// are dropped, as a busy network drops them.
    pub fn from_guest(&self, frame: &[u8]) {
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
        match u16::from_be_bytes([frame[12], frame[13]]) {
            ETH_ARP => self.arp(frame),
            ETH_IPV4 if self.expires(frame) => {}
            ETH_IPV4 => {
                if let Some(ip) = parse_ipv4(frame) {
                    match ip.proto {
                        PROTO_UDP => self.udp(&ip),
                        PROTO_ICMP => self.icmp(&ip),
                        PROTO_TCP => self.tcp(&ip),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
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
        std::thread::spawn(move || {
            if host_ping(me.lan().real_dst(dst, 0), &req) {
                me.icmp_reply(dst, &req);
            }
        });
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

    // ---- UDP ----

    fn udp(&self, ip: &Ipv4<'_>) {
        let p = ip.payload;
        if p.len() < 8 {
            return;
        }
        let (sport, dport) = (u16::from_be_bytes([p[0], p[1]]), u16::from_be_bytes([p[2], p[3]]));
        let data = &p[8..];
        if dport == 67 {
            return self.dhcp(data);
        }
        if ip.dst.is_broadcast() || ip.dst.is_multicast() {
            return;
        }
        let key = (sport, ip.dst, dport);
        let sock = {
            let mut map = self.0.udp.lock().unwrap();
            match map.get(&key) {
                Some(s) => s.clone(),
                None => {
                    let Ok(s) = UdpSocket::bind("0.0.0.0:0") else { return };
                    let _ = s.set_read_timeout(Some(Duration::from_secs(60)));
                    let s = Arc::new(s);
                    map.insert(key, s.clone());
                    let (me, rs, dst, guest) = (self.clone(), s.clone(), ip.dst, self.lan().guest);
                    std::thread::spawn(move || {
                        let mut buf = vec![0u8; 65536];
                        while let Ok((n, _)) = rs.recv_from(&mut buf) {
                            me.pace(n);
                            let d = udp_datagram(dst, guest, dport, sport, &buf[..n]);
                            me.send_ip(dst, PROTO_UDP, &d);
                        }
                        me.0.udp.lock().unwrap().remove(&key);
                    });
                    s
                }
            }
        };
        if !self.admit(data.len()) {
            return;
        }
        let _ = sock.send_to(data, SocketAddr::V4(SocketAddrV4::new(self.lan().real_dst(ip.dst, dport), dport)));
    }

    // ---- DHCP ----

    fn dhcp(&self, d: &[u8]) {
        if d.len() < 241 || d[0] != 1 || d[236..240] != [0x63, 0x82, 0x53, 0x63] {
            return;
        }
        let mut msg_type = 0;
        let mut i = 240;
        while i + 1 < d.len() && d[i] != 255 {
            if d[i] == 0 {
                i += 1;
                continue;
            }
            let (code, len) = (d[i], d[i + 1] as usize);
            if code == 53 && len >= 1 && i + 2 < d.len() {
                msg_type = d[i + 2];
            }
            i += 2 + len;
        }
        let reply_type = match msg_type {
            1 => 2, // DISCOVER -> OFFER
            3 => 5, // REQUEST -> ACK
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
        let opt = |r: &mut Vec<u8>, code: u8, val: &[u8]| {
            r.push(code);
            r.push(val.len() as u8);
            r.extend_from_slice(val);
        };
        opt(&mut r, 53, &[reply_type]);
        opt(&mut r, 54, &lan.gateway.octets());
        opt(&mut r, 51, &86400u32.to_be_bytes());
        opt(&mut r, 1, &[255, 255, 255, 0]);
        opt(&mut r, 3, &lan.gateway.octets());
        opt(&mut r, 6, &lan.dns.octets());
        let [a, b, c, _] = lan.gateway.octets();
        opt(&mut r, 28, &[a, b, c, 255]);
        r.push(255);
        let udp = udp_datagram(lan.gateway, Ipv4Addr::BROADCAST, 67, 68, &r);
        self.send_frame(ETH_IPV4, &ipv4_packet(lan.gateway, Ipv4Addr::BROADCAST, PROTO_UDP, &udp));
    }

    // ---- TCP ----

    fn emit_tcp(&self, key: &TcpKey, seq: u32, ack: u32, flags: u8, opts: &[u8], payload: &[u8]) {
        let seg = tcp_segment(key.1, self.lan().guest, key.2, key.0, seq, ack, flags, 65535, opts, payload);
        self.send_ip(key.1, PROTO_TCP, &seg);
    }

    fn tcp(&self, ip: &Ipv4<'_>) {
        let p = ip.payload;
        if p.len() < 20 {
            return;
        }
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
        let key: TcpKey = (sport, ip.dst, dport);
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
            st.acked = ack;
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
        let mut need_ack = !payload.is_empty();
        let held = flow.queued.load(Ordering::Acquire);
        if in_order && held > 0 && held + data.len() > UPLOAD_HELD {
            // No room: it is as if this had not arrived, and the guest will send it again. An acknowledgement of what
            // came before, repeated for every segment, would make it send all the faster.
            (data, in_order, need_ack) = (&[], false, false);
        }
        if in_order && !data.is_empty() {
            st.g_next = st.g_next.wrapping_add(data.len() as u32);
        }
        let fin_in_order = flags & TCP_FIN != 0 && seq.wrapping_add(payload.len() as u32) == st.g_next;
        if fin_in_order && !st.fin_rcvd {
            st.g_next = st.g_next.wrapping_add(1);
            st.fin_rcvd = true;
            need_ack = true;
        } else if flags & TCP_FIN != 0 {
            need_ack = true;
        }
        let (our_seq, g_next) = (st.our_seq, st.g_next);
        let done = st.fin_sent && st.fin_rcvd && st.acked == st.our_seq;
        let fin_rcvd_now = fin_in_order;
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
        let mut queue = flow.upload.lock().unwrap();
        let queue = queue.get_or_insert_with(|| {
            let (queue, uploads) = channel::<Upload>();
            let stream = flow.writer.lock().unwrap().as_ref().and_then(|s| s.try_clone().ok());
            let (me, queued) = (self.clone(), flow.queued.clone());
            std::thread::spawn(move || me.tcp_writer(key, stream, uploads, &queued));
            queue
        });
        flow.queued.fetch_add(upload.data.len(), Ordering::AcqRel);
        let _ = queue.send(upload);
    }

    /// Guest -> host direction. Ends when the connection is forgotten and everything it sent is written.
    fn tcp_writer(&self, key: TcpKey, mut stream: Option<TcpStream>, uploads: Receiver<Upload>, queued: &AtomicUsize) {
        for Upload { data, fin, ack: (seq, g_next), need_ack } in uploads {
            if !data.is_empty() && stream.as_mut().is_some_and(|w| w.write_all(&data).is_err()) {
                // The bytes are lost: the guest has to hear that the connection is broken, not that all is well.
                let Some(flow) = self.0.tcp.lock().unwrap().remove(&key) else { return };
                flow.st.lock().unwrap().closed = true;
                flow.cv.notify_all();
                if let Some(w) = flow.writer.lock().unwrap().take() {
                    let _ = w.shutdown(Shutdown::Both);
                }
                self.emit_tcp(&key, seq, g_next, TCP_RST | TCP_ACK, &[], &[]);
                return;
            }
            queued.fetch_sub(data.len(), Ordering::AcqRel);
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
        let flow = Arc::new(Flow {
            st: Mutex::new(TcpState {
                g_next: guest_isn.wrapping_add(1),
                our_seq: 0,
                acked: 0,
                win: 65535,
                shift: scale.unwrap_or(0),
                connected: false,
                inbound: false,
                fin_sent: false,
                fin_rcvd: false,
                closed: false,
            }),
            cv: Condvar::new(),
            writer: Mutex::new(None),
            upload: Mutex::new(None),
            queued: Arc::default(),
        });
        self.0.tcp.lock().unwrap().insert(key, flow.clone());
        let me = self.clone();
        std::thread::spawn(move || {
            let share = me.0.share.get().filter(|_| key.1 == me.lan().gateway && key.2 == 80);
            let help = me.0.helper.get().filter(|_| key.1 == me.lan().gateway && key.2 == helper::PORT);
            let print = me.0.printing.get().filter(|_| key.1 == me.lan().gateway && key.2 == printing::PORT);
            let addr = share
                .map(Dav::address)
                .or_else(|| help.map(Helper::address))
                .or_else(|| print.map(Printing::address))
                .unwrap_or_else(|| SocketAddr::V4(SocketAddrV4::new(me.lan().real_dst(key.1, key.2), key.2)));
            let stream = match TcpStream::connect_timeout(&addr, Duration::from_secs(8)) {
                Ok(s) => {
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
                Err(_) => {
                    let g_next = flow.st.lock().unwrap().g_next;
                    me.emit_tcp(&key, 0, g_next, TCP_RST | TCP_ACK, &[], &[]);
                    me.0.tcp.lock().unwrap().remove(&key);
                    return;
                }
            };
            let _ = stream.set_nodelay(true);
            let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
            *flow.writer.lock().unwrap() = stream.try_clone().ok();
            let isn = initial_seq();
            {
                let mut st = flow.st.lock().unwrap();
                st.our_seq = isn.wrapping_add(1);
                st.acked = st.our_seq;
                st.connected = true;
                let mut options = MSS_OPTION.to_vec();
                if scale.is_some() {
                    options.extend_from_slice(&[1, 3, 3, WINDOW_SHIFT]);
                }
                me.emit_tcp(&key, isn, st.g_next, TCP_SYN | TCP_ACK, &options, &[]);
            }
            me.tcp_reader(key, flow, stream);
        });
    }

    /// Open a connection into the guest for one accepted on a forwarded port.
    fn tcp_accept(&self, stream: TcpStream, guest_port: u16) {
        let Ok(peer) = stream.peer_addr() else { return };
        let key: TcpKey = (guest_port, self.lan().gateway, peer.port());
        let _ = stream.set_nodelay(true);
        let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
        let isn = initial_seq();
        let flow = Arc::new(Flow {
            st: Mutex::new(TcpState {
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
            }),
            cv: Condvar::new(),
            writer: Mutex::new(stream.try_clone().ok()),
            upload: Mutex::new(None),
            queued: Arc::default(),
        });
        self.0.tcp.lock().unwrap().insert(key, flow.clone());
        let me = self.clone();
        std::thread::spawn(move || {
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
                me.tcp_reader(key, flow, stream);
            } else {
                // Dropping `flow` and `stream` closes the host side.
                me.0.tcp.lock().unwrap().remove(&key);
            }
        });
    }

    /// Host -> guest direction: read from the host socket and segment into the guest's window.
    fn tcp_reader(&self, key: TcpKey, flow: Arc<Flow>, mut stream: TcpStream) {
        // As much as the Mac has ready, in one call; it is cut into segments here.
        let mut buf = vec![0u8; READ_SIZE];
        loop {
            let n = match stream.read(&mut buf) {
                Ok(0) | Err(_) => 0,
                Ok(n) => n,
            };
            let mut st = flow.st.lock().unwrap();
            if n > 0 {
                // Never send beyond the guest's receive window: it would drop the data, and nothing sends it again.
                let mut data = &buf[..n];
                while !data.is_empty() {
                    if st.closed {
                        return;
                    }
                    let in_flight = st.our_seq.wrapping_sub(st.acked);
                    let room = st.win.min(MAX_IN_FLIGHT).saturating_sub(in_flight) as usize;
                    if room == 0 {
                        st = flow.cv.wait(st).unwrap();
                        continue;
                    }
                    let (now, later) = data.split_at(room.min(data.len()).min(MSS));
                    let (seq, g_next) = (st.our_seq, st.g_next);
                    st.our_seq = seq.wrapping_add(now.len() as u32);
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
                    st.our_seq = st.our_seq.wrapping_add(1);
                    st.fin_sent = true;
                }
                return;
            }
        }
    }
}

/// Send one ICMP echo through an unprivileged datagram socket; true if a reply arrived.
fn host_ping(dst: Ipv4Addr, req: &[u8]) -> bool {
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, libc::IPPROTO_ICMP);
        if fd < 0 {
            return false;
        }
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
        libc::close(fd);
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::mpsc::{sync_channel, Receiver};

    const GMAC: [u8; 6] = [0x00, 0x1b, 0x21, 0x3a, 0x5c, 0x7e];

    fn setup() -> (Nat, Receiver<Vec<u8>>) {
        let (tx, rx) = sync_channel(256);
        (Nat::new(tx), rx)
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
        // The largest ping the network card passes on.
        let mut ping = vec![0xff; 256 << 10];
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
        let lan = Lan::private([0x50, 0xc7, 0xbf, 1, 2, 3], 137, 23);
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

    #[test]
    fn another_network_is_offered_when_asked_for() {
        let (nat, rx) = setup();
        let lan = Lan::private([0x50, 0xc7, 0xbf, 1, 2, 3], 137, 23);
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
        let lan = Lan::private([0x50, 0xc7, 0xbf, 1, 2, 3], 137, 23);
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
        let nat = Nat::new(tx);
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
}
