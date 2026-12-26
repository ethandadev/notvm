//! Packet building and parsing helpers.
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::{Duration, Instant};

pub const ETH_IPV4: u16 = 0x0800;
pub const ETH_ARP: u16 = 0x0806;
pub const ETH_IPV6: u16 = 0x86dd;
pub const PROTO_ICMP: u8 = 1;
pub const PROTO_ICMPV6: u8 = 58;
pub const PROTO_TCP: u8 = 6;
pub const PROTO_UDP: u8 = 17;

pub const TCP_FIN: u8 = 0x01;
pub const TCP_SYN: u8 = 0x02;
pub const TCP_RST: u8 = 0x04;
pub const TCP_PSH: u8 = 0x08;
pub const TCP_ACK: u8 = 0x10;

/// Internet checksum over `data`, continuing from partial sum `init`.
pub fn checksum(data: &[u8], init: u32) -> u16 {
    // Wide enough for any frame: a very large one would overflow 32 bits.
    let mut sum = init as u64;
    let (words, rest) = data.as_chunks::<2>();
    for w in words {
        sum += u16::from_be_bytes(*w) as u64;
    }
    if let [b] = rest {
        sum += (*b as u64) << 8;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

/// The sum of the pseudo-header that TCP, UDP and ICMPv6 checksums cover. The same words for either family: an IPv6
/// one's length is 32 bits wide, which comes to the same when it is folded.
pub(crate) fn pseudo_sum(src: IpAddr, dst: IpAddr, proto: u8, len: usize) -> u32 {
    let mut s = 0u32;
    for ip in [src, dst] {
        let o = match ip {
            IpAddr::V4(ip) => ip.octets().to_vec(),
            IpAddr::V6(ip) => ip.octets().to_vec(),
        };
        s += o.chunks(2).map(|w| u16::from_be_bytes([w[0], w[1]]) as u32).sum::<u32>();
    }
    s + proto as u32 + (len >> 16) as u32 + (len & 0xffff) as u32
}

pub fn eth_frame(dst: [u8; 6], src: [u8; 6], ethertype: u16, payload: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(14 + payload.len());
    f.extend_from_slice(&dst);
    f.extend_from_slice(&src);
    f.extend_from_slice(&ethertype.to_be_bytes());
    f.extend_from_slice(payload);
    f
}

/// IPv4 packet (header + l4 payload) with a valid header checksum.
pub fn ipv4_packet(src: Ipv4Addr, dst: Ipv4Addr, proto: u8, l4: &[u8]) -> Vec<u8> {
    let mut p = vec![0u8; 20];
    p[0] = 0x45;
    p[2..4].copy_from_slice(&((20 + l4.len()) as u16).to_be_bytes());
    p[6] = 0x40; // don't fragment
    p[8] = 64;
    p[9] = proto;
    p[12..16].copy_from_slice(&src.octets());
    p[16..20].copy_from_slice(&dst.octets());
    let c = checksum(&p, 0);
    p[10..12].copy_from_slice(&c.to_be_bytes());
    p.extend_from_slice(l4);
    p
}

pub fn udp_datagram(src: impl Into<IpAddr>, dst: impl Into<IpAddr>, sport: u16, dport: u16, payload: &[u8]) -> Vec<u8> {
    let len = 8 + payload.len();
    let mut u = Vec::with_capacity(len);
    u.extend_from_slice(&sport.to_be_bytes());
    u.extend_from_slice(&dport.to_be_bytes());
    u.extend_from_slice(&(len as u16).to_be_bytes());
    u.extend_from_slice(&[0, 0]);
    u.extend_from_slice(payload);
    let mut c = checksum(&u, pseudo_sum(src.into(), dst.into(), PROTO_UDP, len));
    if c == 0 {
        c = 0xffff;
    }
    u[6..8].copy_from_slice(&c.to_be_bytes());
    u
}

#[allow(clippy::too_many_arguments)]
pub fn tcp_segment(
    src: impl Into<IpAddr>,
    dst: impl Into<IpAddr>,
    sport: u16,
    dport: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    win: u16,
    opts: &[u8],
    payload: &[u8],
) -> Vec<u8> {
    let hlen = 20 + opts.len();
    let mut t = Vec::with_capacity(hlen + payload.len());
    t.extend_from_slice(&sport.to_be_bytes());
    t.extend_from_slice(&dport.to_be_bytes());
    t.extend_from_slice(&seq.to_be_bytes());
    t.extend_from_slice(&ack.to_be_bytes());
    t.push(((hlen / 4) as u8) << 4);
    t.push(flags);
    t.extend_from_slice(&win.to_be_bytes());
    t.extend_from_slice(&[0, 0, 0, 0]);
    t.extend_from_slice(opts);
    t.extend_from_slice(payload);
    let c = checksum(&t, pseudo_sum(src.into(), dst.into(), PROTO_TCP, t.len()));
    t[16..18].copy_from_slice(&c.to_be_bytes());
    t
}

/// A parsed IPv4 packet inside an Ethernet frame.
pub struct Ipv4<'a> {
    pub src: Ipv4Addr,
    pub dst: Ipv4Addr,
    pub proto: u8,
    pub payload: &'a [u8],
    /// Which datagram this is a piece of, where its payload belongs in it, and whether more follows.
    pub id: u16,
    pub offset: usize,
    pub more: bool,
}

impl<'a> Ipv4<'a> {
    /// Whether this is only a piece of a datagram.
    pub fn fragmented(&self) -> bool {
        self.more || self.offset != 0
    }

    pub fn fragment(&self) -> Fragment<'a> {
        let (src, dst) = (self.src.into(), self.dst.into());
        let (id, offset, more) = (self.id.into(), self.offset, self.more);
        Fragment { src, dst, id, proto: self.proto, offset, more, data: self.payload }
    }
}

pub fn parse_ipv4(frame: &[u8]) -> Option<Ipv4<'_>> {
    if frame.len() < 34 || u16::from_be_bytes([frame[12], frame[13]]) != ETH_IPV4 {
        return None;
    }
    let ip = &frame[14..];
    let ihl = (ip[0] & 0xf) as usize * 4;
    if ip[0] >> 4 != 4 || ihl < 20 || ip.len() < ihl {
        return None;
    }
    let tot = u16::from_be_bytes([ip[2], ip[3]]) as usize;
    // TSO frames carry total length 0 (the NIC fills it in); trust the frame length then.
    let end = if tot >= ihl && tot <= ip.len() { tot } else { ip.len() };
    Some(Ipv4 {
        src: Ipv4Addr::new(ip[12], ip[13], ip[14], ip[15]),
        dst: Ipv4Addr::new(ip[16], ip[17], ip[18], ip[19]),
        proto: ip[9],
        payload: &ip[ihl..end],
        id: u16::from_be_bytes([ip[4], ip[5]]),
        offset: usize::from(u16::from_be_bytes([ip[6], ip[7]]) & 0x1fff) * 8,
        more: ip[6] & 0x20 != 0,
    })
}

/// An IPv4 packet made by [`ipv4_packet`] that is longer than [`MTU`], as fragments that are not.
pub fn ipv4_fragments(packet: &[u8], id: u16) -> Vec<Vec<u8>> {
    let size = (MTU - 20) & !7;
    let chunks = packet[20..].chunks(size);
    let last = chunks.len() - 1;
    chunks
        .enumerate()
        .map(|(i, part)| {
            let mut p = packet[..20].to_vec();
            p[2..4].copy_from_slice(&((20 + part.len()) as u16).to_be_bytes());
            p[4..6].copy_from_slice(&id.to_be_bytes());
            let more = if i < last { 0x2000 } else { 0 };
            p[6..8].copy_from_slice(&(more | (i * size / 8) as u16).to_be_bytes());
            p[10..12].fill(0);
            let sum = checksum(&p, 0);
            p[10..12].copy_from_slice(&sum.to_be_bytes());
            p.extend_from_slice(part);
            p
        })
        .collect()
}

/// IPv6 packet (fixed header + `l4`, no extension headers).
pub fn ipv6_packet(src: Ipv6Addr, dst: Ipv6Addr, next: u8, hop_limit: u8, l4: &[u8]) -> Vec<u8> {
    let mut p = vec![0u8; 40];
    p[0] = 0x60;
    p[4..6].copy_from_slice(&(l4.len() as u16).to_be_bytes());
    p[6] = next;
    p[7] = hop_limit;
    p[8..24].copy_from_slice(&src.octets());
    p[24..40].copy_from_slice(&dst.octets());
    p.extend_from_slice(l4);
    p
}

/// An IPv6 packet made by [`ipv6_packet`] that is longer than [`MTU`], as fragments that are not.
pub fn ipv6_fragments(packet: &[u8], id: u32) -> Vec<Vec<u8>> {
    let size = (MTU - 48) & !7;
    let chunks = packet[40..].chunks(size);
    let last = chunks.len() - 1;
    chunks
        .enumerate()
        .map(|(i, part)| {
            let mut p = packet[..40].to_vec();
            p[4..6].copy_from_slice(&((8 + part.len()) as u16).to_be_bytes());
            p[6] = PROTO_FRAGMENT6;
            p.extend_from_slice(&[packet[6], 0]);
            p.extend_from_slice(&((i * size) as u16 | u16::from(i < last)).to_be_bytes());
            p.extend_from_slice(&id.to_be_bytes());
            p.extend_from_slice(part);
            p
        })
        .collect()
}

/// An ICMPv6 message with its checksum filled in: `msg` starts with the type and code, then two bytes for the sum.
pub fn icmpv6_message(src: Ipv6Addr, dst: Ipv6Addr, msg: &[u8]) -> Vec<u8> {
    let mut m = msg.to_vec();
    if m.len() < 4 {
        m.resize(4, 0);
    }
    m[2..4].fill(0);
    let c = checksum(&m, pseudo_sum(src.into(), dst.into(), PROTO_ICMPV6, m.len()));
    m[2..4].copy_from_slice(&c.to_be_bytes());
    m
}

/// A parsed IPv6 packet inside an Ethernet frame.
pub struct Ipv6<'a> {
    pub src: Ipv6Addr,
    pub dst: Ipv6Addr,
    /// What the payload is, past any hop-by-hop options.
    pub next: u8,
    pub hop_limit: u8,
    pub payload: &'a [u8],
    /// The whole packet, header included.
    pub packet: &'a [u8],
}

impl<'a> Ipv6<'a> {
    /// The piece of a datagram this packet holds, if it begins with a fragment header.
    pub fn fragment(&self) -> Option<Fragment<'a>> {
        let (header, data) = self.payload.split_first_chunk::<8>().filter(|_| self.next == PROTO_FRAGMENT6)?;
        let place = u16::from_be_bytes([header[2], header[3]]);
        Some(Fragment {
            src: self.src.into(),
            dst: self.dst.into(),
            id: u32::from_be_bytes([header[4], header[5], header[6], header[7]]),
            proto: header[0],
            offset: usize::from(place & !7),
            more: place & 1 != 0,
            data,
        })
    }
}

pub fn parse_ipv6(frame: &[u8]) -> Option<Ipv6<'_>> {
    if frame.len() < 54 || u16::from_be_bytes([frame[12], frame[13]]) != ETH_IPV6 {
        return None;
    }
    let ip = &frame[14..];
    if ip[0] >> 4 != 6 {
        return None;
    }
    let len = u16::from_be_bytes([ip[4], ip[5]]) as usize;
    // As with IPv4, a segmented frame may leave its length for the card to fill in.
    let end = if len > 0 && 40 + len <= ip.len() { 40 + len } else { ip.len() };
    let (mut next, mut at) = (ip[6], 40);
    // Hop-by-hop options (as on a multicast listener report) are skipped; other extension headers are left as they are.
    if next == 0 {
        let header = ip.get(at..at + 2)?;
        (next, at) = (header[0], at + (header[1] as usize + 1) * 8);
        if at > end {
            return None;
        }
    }
    let addr = |at: usize| Ipv6Addr::from(<[u8; 16]>::try_from(&ip[at..at + 16]).unwrap());
    Some(Ipv6 { src: addr(8), dst: addr(24), next, hop_limit: ip[7], payload: &ip[at..end], packet: &ip[..end] })
}

/// The longest packet the guest's adapter takes: an Ethernet frame's payload.
pub const MTU: usize = 1500;

/// An IPv6 fragment header, as what comes next.
pub const PROTO_FRAGMENT6: u8 = 44;

/// One fragment of a datagram.
pub struct Fragment<'a> {
    pub src: IpAddr,
    pub dst: IpAddr,
    /// What tells the datagrams between the two apart: over IPv4 the protocol counts too.
    pub id: u32,
    /// What the datagram carries. Over IPv6 only the first fragment's word counts.
    pub proto: u8,
    /// Where `data` belongs in the datagram, and whether there is more after it.
    pub offset: usize,
    pub more: bool,
    pub data: &'a [u8],
}

/// The most datagrams waiting to be completed, their most bytes, the most gaps one may have, and how long one waits.
const WAITING: usize = 64;
const WAITING_BYTES: usize = 1 << 20;
const PIECES: usize = 64;
const WAIT: Duration = Duration::from_secs(30);

type FragmentKey = (IpAddr, IpAddr, u32, u8);

struct Waiting {
    since: Instant,
    proto: u8,
    data: Vec<u8>,
    /// The parts of `data` that have come, in order, none touching another.
    have: Vec<(usize, usize)>,
    /// How long it is, once the last fragment has said.
    length: Option<usize>,
}

/// Datagrams being put together from their fragments. The oldest give way when there are too many.
#[derive(Default)]
pub struct Reassembly {
    waiting: HashMap<FragmentKey, Waiting>,
    bytes: usize,
}

impl Reassembly {
    /// Take one fragment. When it completes its datagram, that is what it carries (its protocol) and all of it.
    /// A datagram whose fragments overlap, or disagree about where it ends, is dropped whole.
    pub fn add(&mut self, now: Instant, f: &Fragment<'_>) -> Option<(u8, Vec<u8>)> {
        let bytes = &mut self.bytes;
        self.waiting.retain(|_, w| {
            let keep = now.saturating_duration_since(w.since) < WAIT;
            if !keep {
                *bytes -= w.data.len();
            }
            keep
        });
        // The length of an IPv4 packet counts its header.
        let longest = if f.src.is_ipv4() { 65535 - 20 } else { 65535 };
        let end = f.offset + f.data.len();
        // All but the last come in eights, as offsets are counted in them.
        if f.data.is_empty() || end > longest || (f.more && !f.data.len().is_multiple_of(8)) {
            return None;
        }
        // One that is the whole of its datagram has nothing to do with any that wait (RFC 6946).
        if f.offset == 0 && !f.more {
            return Some((f.proto, f.data.to_vec()));
        }
        let key = (f.src, f.dst, f.id, if f.src.is_ipv4() { f.proto } else { 0 });
        let mut w = self.remove(&key).unwrap_or(Waiting {
            since: now,
            proto: f.proto,
            data: Vec::new(),
            have: Vec::new(),
            length: None,
        });
        let at = w.have.partition_point(|&(from, _)| from < f.offset);
        let overlaps = (at > 0 && w.have[at - 1].1 > f.offset) || w.have.get(at).is_some_and(|&(from, _)| from < end);
        let beyond = w.length.is_some_and(|length| end > length || (!f.more && end != length));
        if overlaps || beyond || (!f.more && w.data.len() > end) {
            return None;
        }
        if !f.more {
            w.length = Some(end);
        }
        if f.offset == 0 {
            w.proto = f.proto;
        }
        if end > w.data.len() {
            w.data.reserve_exact(end - w.data.len());
            w.data.resize(end, 0);
        }
        w.data[f.offset..end].copy_from_slice(f.data);
        w.have.insert(at, (f.offset, end));
        // Join it to what it touches.
        if w.have.get(at + 1).is_some_and(|&(from, _)| from == end) {
            w.have[at].1 = w.have.remove(at + 1).1;
        }
        if at > 0 && w.have[at - 1].1 == f.offset {
            w.have[at - 1].1 = w.have.remove(at).1;
        }
        if w.length.is_some_and(|length| w.have == [(0, length)]) {
            return Some((w.proto, w.data));
        }
        if w.have.len() > PIECES {
            return None;
        }
        while self.waiting.len() >= WAITING || self.bytes + w.data.len() > WAITING_BYTES {
            let Some(oldest) = self.waiting.iter().min_by_key(|(_, w)| w.since).map(|(key, _)| *key) else { break };
            self.remove(&oldest);
        }
        self.bytes += w.data.len();
        self.waiting.insert(key, w);
        None
    }

    fn remove(&mut self, key: &FragmentKey) -> Option<Waiting> {
        let w = self.waiting.remove(key)?;
        self.bytes -= w.data.len();
        Some(w)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_known_vector() {
        // Example IPv4 header from RFC 1071-style references.
        let h = [0x45, 0, 0, 0x73, 0, 0, 0x40, 0, 0x40, 0x11, 0, 0, 0xc0, 0xa8, 0, 1, 0xc0, 0xa8, 0, 0xc7];
        assert_eq!(checksum(&h, 0), 0xb861);
    }

    #[test]
    fn ipv4_roundtrip_and_valid_header() {
        let (s, d) = (Ipv4Addr::new(10, 0, 2, 15), Ipv4Addr::new(1, 1, 1, 1));
        let udp = udp_datagram(s, d, 1234, 53, b"hello");
        let ip = ipv4_packet(s, d, PROTO_UDP, &udp);
        assert_eq!(checksum(&ip[..20], 0), 0); // header checksum verifies
        let f = eth_frame([1; 6], [2; 6], ETH_IPV4, &ip);
        let p = parse_ipv4(&f).unwrap();
        assert_eq!((p.src, p.dst, p.proto), (s, d, PROTO_UDP));
        assert_eq!(&p.payload[8..], b"hello");
    }

    #[test]
    fn tso_zero_total_length_uses_frame_length() {
        let (s, d) = (Ipv4Addr::new(10, 0, 2, 15), Ipv4Addr::new(1, 1, 1, 1));
        let mut ip = ipv4_packet(s, d, PROTO_TCP, &[0u8; 100]);
        ip[2] = 0;
        ip[3] = 0;
        let f = eth_frame([1; 6], [2; 6], ETH_IPV4, &ip);
        assert_eq!(parse_ipv4(&f).unwrap().payload.len(), 100);
    }

    #[test]
    fn ipv6_roundtrip_and_valid_checksums() {
        let (s, d): (Ipv6Addr, Ipv6Addr) = ("fd00:a::1234".parse().unwrap(), "2001:db8::1".parse().unwrap());
        let udp = udp_datagram(s, d, 1234, 53, b"hello");
        let f = eth_frame([1; 6], [2; 6], ETH_IPV6, &ipv6_packet(s, d, PROTO_UDP, 64, &udp));
        let p = parse_ipv6(&f).unwrap();
        assert_eq!((p.src, p.dst, p.next, p.hop_limit), (s, d, PROTO_UDP, 64));
        assert_eq!(&p.payload[8..], b"hello");
        // Summed with its pseudo-header, a right checksum comes to nothing.
        let sum = |l4: &[u8], proto| checksum(l4, pseudo_sum(s.into(), d.into(), proto, l4.len()));
        assert_eq!(sum(p.payload, PROTO_UDP), 0);
        let tcp = tcp_segment(s, d, 1, 2, 3, 4, TCP_ACK, 100, &[], b"abc");
        assert_eq!(sum(&tcp, PROTO_TCP), 0);
        let echo = icmpv6_message(s, d, &[128, 0, 0, 0, 0, 1, 0, 1, 9]);
        assert_eq!(sum(&echo, PROTO_ICMPV6), 0);
        // An IPv4 one is unchanged by the wider sum.
        let (s4, d4) = (Ipv4Addr::new(10, 0, 2, 15), Ipv4Addr::new(1, 1, 1, 1));
        let udp4 = udp_datagram(s4, d4, 1234, 53, b"hello");
        assert_eq!(checksum(&udp4, pseudo_sum(s4.into(), d4.into(), PROTO_UDP, udp4.len())), 0);
    }

    #[test]
    fn ipv6_hop_by_hop_options_are_skipped() {
        let (s, d) = (Ipv6Addr::UNSPECIFIED, "ff02::16".parse().unwrap());
        let mut l4 = vec![PROTO_ICMPV6, 0, 5, 2, 0, 0, 1, 0];
        l4.extend_from_slice(&[143, 0, 0, 0]);
        let f = eth_frame([1; 6], [2; 6], ETH_IPV6, &ipv6_packet(s, d, 0, 1, &l4));
        let p = parse_ipv6(&f).unwrap();
        assert_eq!((p.next, p.payload), (PROTO_ICMPV6, &[143, 0, 0, 0][..]));
        assert!(parse_ipv6(&f[..60]).is_none());
    }

    fn fragment(id: u32, offset: usize, more: bool, data: &[u8]) -> Fragment<'_> {
        let (src, dst) = (Ipv4Addr::new(10, 0, 2, 15).into(), Ipv4Addr::new(10, 0, 2, 2).into());
        Fragment { src, dst, id, proto: PROTO_UDP, offset, more, data }
    }

    fn whole(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i % 251) as u8).collect()
    }

    #[test]
    fn fragments_are_put_together_in_any_order() {
        let data = whole(4000);
        let now = Instant::now();
        for order in [[0, 1, 2], [2, 1, 0], [1, 2, 0], [2, 0, 1]] {
            let mut r = Reassembly::default();
            let mut out = None;
            for i in order {
                let (from, to) = (i * 1480, ((i + 1) * 1480).min(data.len()));
                assert!(out.is_none());
                out = r.add(now, &fragment(1, from, to < data.len(), &data[from..to]));
            }
            assert_eq!(out, Some((PROTO_UDP, data.clone())));
            assert!(r.waiting.is_empty() && r.bytes == 0);
        }
    }

    #[test]
    fn a_fragment_that_is_all_of_its_datagram_disturbs_no_other() {
        let data = whole(32);
        let now = Instant::now();
        let mut r = Reassembly::default();
        assert!(r.add(now, &fragment(1, 0, true, &data[..16])).is_none());
        assert_eq!(r.add(now, &fragment(1, 0, false, &data[..8])), Some((PROTO_UDP, data[..8].to_vec())));
        assert_eq!(r.add(now, &fragment(1, 16, false, &data[16..])), Some((PROTO_UDP, data.clone())));
    }

    #[test]
    fn a_datagram_with_a_hole_waits_and_no_longer_than_thirty_seconds() {
        let data = whole(64);
        let now = Instant::now();
        let mut r = Reassembly::default();
        assert!(r.add(now, &fragment(1, 0, true, &data[..16])).is_none());
        assert!(r.add(now, &fragment(1, 32, false, &data[32..])).is_none());
        let late = now + Duration::from_secs(30);
        assert!(r.add(late, &fragment(1, 16, true, &data[16..32])).is_none());
        assert_eq!((r.waiting.len(), r.bytes), (1, 32));
    }

    #[test]
    fn overlapping_and_contradicting_fragments_drop_the_datagram() {
        let data = whole(64);
        let now = Instant::now();
        let first = fragment(1, 0, true, &data[..32]);
        for bad in [
            fragment(1, 0, true, &data[..32]),
            fragment(1, 24, true, &data[..16]),
            fragment(1, 8, true, &data[..8]),
            fragment(1, 8, false, &data[..56]),
        ] {
            let mut r = Reassembly::default();
            assert!(r.add(now, &first).is_none());
            assert!(r.add(now, &bad).is_none());
            assert_eq!((r.waiting.len(), r.bytes), (0, 0));
        }
        // Two ends, and data past the end.
        for bad in [fragment(1, 48, false, &data[..8]), fragment(1, 64, true, &data[..8])] {
            let mut r = Reassembly::default();
            assert!(r.add(now, &fragment(1, 32, false, &data[32..])).is_none());
            assert!(r.add(now, &bad).is_none());
            assert_eq!((r.waiting.len(), r.bytes), (0, 0));
        }
    }

    #[test]
    fn fragments_past_the_longest_datagram_or_of_odd_lengths_are_refused() {
        let data = whole(1480);
        let now = Instant::now();
        let mut r = Reassembly::default();
        assert!(r.add(now, &fragment(1, 65528, false, &data[..8])).is_none());
        assert!(r.add(now, &fragment(1, 64040, true, &data)).is_none());
        assert!(r.add(now, &fragment(1, 0, true, &data[..7])).is_none());
        assert!(r.add(now, &fragment(1, 8, false, &[])).is_none());
        assert_eq!((r.waiting.len(), r.bytes), (0, 0));
    }

    #[test]
    fn what_waits_is_bounded_and_the_oldest_gives_way() {
        let data = whole(1480);
        let start = Instant::now();
        let mut r = Reassembly::default();
        for id in 0..5000u32 {
            let now = start + Duration::from_micros(id.into());
            assert!(r.add(now, &fragment(id, 0, true, &data)).is_none());
        }
        assert_eq!(r.waiting.len(), WAITING);
        // The newest is still there to be completed.
        assert!(r.add(start + Duration::from_secs(1), &fragment(4999, 1480, false, &data)).is_some());
        // Each as long as can be: the bytes are what stops them.
        for id in 0..5000u32 {
            r.add(start + Duration::from_secs(2), &fragment(id, 65504, false, &data[..8]));
            assert!(r.bytes <= WAITING_BYTES);
        }
        // Many small pieces of one with holes between.
        let mut r = Reassembly::default();
        for i in 0..4000 {
            r.add(start, &fragment(1, i * 16, true, &data[..8]));
            assert!(r.waiting.values().all(|w| w.have.len() <= PIECES));
        }
    }
}
