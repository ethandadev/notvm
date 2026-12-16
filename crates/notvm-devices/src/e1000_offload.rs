//! What the card does to a frame as it sends it: fills in the checksums the guest left out, and cuts one long TCP
//! frame into segments that fit the wire (TSO).
//!
//! The NAT takes a guest's frames as they are, long and unsummed, and needs none of this. Another machine on a
//! `--vm-network` does: it drops a frame longer than an Ethernet's, and a datagram whose checksum is wrong.
use notvm_net::pkt::checksum;

const TCP_FIN: u8 = 0x01;
const TCP_PSH: u8 = 0x08;
const TCP_CWR: u8 = 0x80;

/// A context descriptor: where the headers of the frames that follow are.
#[derive(Clone, Copy, Default)]
pub struct Context {
    /// Where the IP header starts, where its checksum goes, and the last byte summed.
    ipcss: usize,
    ipcso: usize,
    ipcse: usize,
    /// The same for TCP or UDP. A last byte of 0 means the end of the frame.
    tucss: usize,
    tucso: usize,
    tucse: usize,
    tcp: bool,
    ipv4: bool,
    header: usize,
    mss: usize,
}

impl Context {
    pub fn parse(d: &[u8; 16]) -> Context {
        let half = |at: usize| usize::from(u16::from_le_bytes([d[at], d[at + 1]]));
        Context {
            ipcss: d[0].into(),
            ipcso: d[1].into(),
            ipcse: half(2),
            tucss: d[4].into(),
            tucso: d[5].into(),
            tucse: half(6),
            tcp: d[11] & 1 != 0,
            ipv4: d[11] & 2 != 0,
            header: d[13].into(),
            mss: half(14),
        }
    }
}

/// What one frame's descriptors ask for.
#[derive(Clone, Copy, Default)]
pub struct Wanted {
    pub ip: bool,
    pub tcp_udp: bool,
    pub segment: bool,
}

/// Sum `frame` from `from` to `last` (the end, if 0) and store the checksum at `at`. What is there beforehand is
/// summed too, which is where a driver leaves the sum of the pseudo-header. Offsets outside the frame do nothing.
pub fn insert(frame: &mut [u8], from: usize, at: usize, last: usize, udp: bool) {
    let end = if last == 0 { frame.len() } else { frame.len().min(last + 1) };
    if from >= end || at + 2 > end || at < from {
        return;
    }
    let mut sum = checksum(&frame[from..end], 0);
    // Zero says a UDP datagram has no checksum; its complement is the same number.
    if udp && sum == 0 {
        sum = 0xffff;
    }
    frame[at..at + 2].copy_from_slice(&sum.to_be_bytes());
}

/// The frames that go on the wire for one the guest handed over.
pub fn finish(mut frame: Vec<u8>, context: &Context, wanted: Wanted) -> Vec<Vec<u8>> {
    let c = *context;
    if wanted.segment {
        return segments(&frame, c);
    }
    if wanted.ip {
        sum_ip(&mut frame, c);
    }
    if wanted.tcp_udp {
        insert(&mut frame, c.tucss, c.tucso, c.tucse, !c.tcp);
    }
    vec![frame]
}

fn sum_ip(frame: &mut [u8], c: Context) {
    if let Some(field) = frame.get_mut(c.ipcso..c.ipcso + 2) {
        field.fill(0);
        insert(frame, c.ipcss, c.ipcso, c.ipcse, false);
    }
}

/// Cut a TCP frame into segments of at most `mss` bytes of data each, with the headers made right for each. A frame
/// whose context makes no sense is left out.
fn segments(frame: &[u8], c: Context) -> Vec<Vec<u8>> {
    let ip_fields = if c.ipv4 { 6 } else { 40 };
    let sane = c.tcp
        // No stack sends smaller ones, and one byte to a segment would make millions of them.
        && c.mss >= 48
        && c.header <= frame.len()
        && c.ipcss + ip_fields <= c.tucss
        && c.tucss + 20 <= c.header
        && c.tucso >= c.tucss
        && c.tucso + 2 <= c.header;
    if !sane {
        return Vec::new();
    }
    let (header, data) = frame.split_at(c.header);
    let count = data.len().div_ceil(c.mss).max(1);
    let word = |f: &[u8], at: usize| u16::from_be_bytes([f[at], f[at + 1]]);
    (0..count)
        .map(|n| {
            let from = n * c.mss;
            let piece = &data[from.min(data.len())..(from + c.mss).min(data.len())];
            let mut f = [header, piece].concat();
            let ip_length = f.len() - c.ipcss;
            if c.ipv4 {
                f[c.ipcss + 2..c.ipcss + 4].copy_from_slice(&(ip_length as u16).to_be_bytes());
                let id = word(&f, c.ipcss + 4).wrapping_add(n as u16);
                f[c.ipcss + 4..c.ipcss + 6].copy_from_slice(&id.to_be_bytes());
                sum_ip(&mut f, c);
            } else {
                f[c.ipcss + 4..c.ipcss + 6].copy_from_slice(&((ip_length - 40) as u16).to_be_bytes());
            }
            let seq = u32::from_be_bytes(f[c.tucss + 4..c.tucss + 8].try_into().unwrap()).wrapping_add(from as u32);
            f[c.tucss + 4..c.tucss + 8].copy_from_slice(&seq.to_be_bytes());
            if n + 1 < count {
                f[c.tucss + 13] &= !(TCP_FIN | TCP_PSH);
            }
            if n > 0 {
                f[c.tucss + 13] &= !TCP_CWR;
            }
            // For a segmented frame the driver's sum of the pseudo-header leaves the length out: each has its own.
            let length = (f.len() - c.tucss) as u32;
            let seed = u32::from(word(&f, c.tucso)) + length;
            let seed = ((seed & 0xffff) + (seed >> 16)) as u16;
            f[c.tucso..c.tucso + 2].copy_from_slice(&seed.to_be_bytes());
            insert(&mut f, c.tucss, c.tucso, c.tucse, false);
            f
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use notvm_net::pkt::{eth_frame, ipv4_packet, parse_ipv4, tcp_segment, TCP_ACK};
    use std::net::{IpAddr, Ipv4Addr};

    const SRC: Ipv4Addr = Ipv4Addr::new(192, 168, 50, 1);
    const DST: Ipv4Addr = Ipv4Addr::new(192, 168, 50, 2);

    /// The one's-complement sum of the pseudo-header, not complemented, as a Linux driver stores it.
    fn pseudo(proto: u8, length: usize) -> u16 {
        let mut bytes = [SRC.octets(), DST.octets()].concat();
        bytes.extend_from_slice(&[0, proto]);
        bytes.extend_from_slice(&(length as u16).to_be_bytes());
        !checksum(&bytes, 0)
    }

    /// Whether the TCP or UDP checksum of an IPv4 frame is right, and the IP header's too.
    fn right(frame: &[u8], proto: u8) -> bool {
        let l4 = &frame[34..];
        checksum(&frame[14..34], 0) == 0 && checksum(l4, u32::from(pseudo(proto, l4.len()))) == 0
    }

    fn context(tcp: bool, header: usize, mss: usize) -> Context {
        let mut d = [0u8; 16];
        d[..4].copy_from_slice(&[14, 24, 33, 0]);
        d[4] = 34;
        d[5] = 34 + if tcp { 16 } else { 6 };
        d[11] = 2 | u8::from(tcp);
        d[13] = header as u8;
        d[14..].copy_from_slice(&(mss as u16).to_le_bytes());
        Context::parse(&d)
    }

    #[test]
    fn a_long_frame_is_cut_into_segments_the_wire_takes() {
        let data: Vec<u8> = (0..4000u32).map(|i| (i * 7) as u8).collect();
        let segment = tcp_segment(IpAddr::V4(SRC), IpAddr::V4(DST), 1, 2, 1000, 5, TCP_ACK | TCP_PSH, 100, &[], &data);
        let mut frame = eth_frame([2; 6], [4; 6], 0x0800, &ipv4_packet(SRC, DST, 6, &segment));
        // As the guest leaves it: no lengths, and only the pseudo-header's sum without the length.
        frame[16..18].fill(0);
        frame[24..26].fill(0);
        frame[50..52].copy_from_slice(&pseudo(6, 0).to_be_bytes());
        let wanted = Wanted { ip: true, tcp_udp: true, segment: true };
        let sent = finish(frame, &context(true, 54, 1460), wanted);
        assert_eq!(sent.iter().map(Vec::len).collect::<Vec<_>>(), [1514, 1514, 54 + 1080]);
        let mut joined = Vec::new();
        for (n, f) in sent.iter().enumerate() {
            assert!(right(f, 6), "segment {n}");
            assert_eq!(parse_ipv4(f).unwrap().payload.len(), f.len() - 34);
            assert_eq!(u32::from_be_bytes(f[38..42].try_into().unwrap()), 1000 + n as u32 * 1460);
            assert_eq!(f[47] & TCP_PSH != 0, n == 2);
            joined.extend_from_slice(&f[54..]);
        }
        assert_eq!(joined, data);
    }

    #[test]
    fn a_datagram_gets_the_checksum_the_guest_left_out() {
        let mut udp = vec![0x27, 0x0f, 0x27, 0x0f, 0, 14, 0, 0];
        udp.extend_from_slice(b"ko-pdu");
        let mut frame = eth_frame([2; 6], [4; 6], 0x0800, &ipv4_packet(SRC, DST, 17, &udp));
        frame[40..42].copy_from_slice(&pseudo(17, 14).to_be_bytes());
        assert!(!right(&frame, 17));
        let sent = finish(frame, &context(false, 42, 0), Wanted { tcp_udp: true, ..Wanted::default() });
        assert!(sent.len() == 1 && right(&sent[0], 17));
    }

    #[test]
    fn a_context_that_points_outside_the_frame_does_no_harm() {
        let mut rng = crate::fuzz::Rng::new(7);
        for _ in 0..20_000 {
            let d: [u8; 16] = rng.bytes(16).try_into().unwrap();
            let length = rng.below(200) as usize;
            let frame = rng.bytes(length);
            let wanted = Wanted { ip: true, tcp_udp: true, segment: rng.below(2) == 0 };
            finish(frame, &Context::parse(&d), wanted);
        }
    }
}
