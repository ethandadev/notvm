//! Packet building and parsing helpers.
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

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
    })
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
}
