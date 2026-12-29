//! A virtio network card, wired to the user-mode NAT: the one many small systems have a driver for where they have
//! none for the Intel card or the USB adapter.
//!
//! A guest leaves checksums and the cutting into segments to it, which the NAT needs neither of. The other way, TCP
//! segments that follow each other are handed to a guest that takes it as one long frame.
//!
//! virtio is recognisably virtual hardware, so this card exists only when asked for (`--nic virtio`).
use crate::e1000::Cable;
use crate::e1000_offload as offload;
use crate::virtio::{Device, Doorbell, Shared, VirtioPci, Work};
use notvm_core::mem::GuestRam;
use notvm_net::nat::Nat;
use notvm_net::pkt::checksum;
use std::sync::mpsc::{sync_channel, Receiver};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const F_CSUM: u64 = 1 << 0;
const F_GUEST_CSUM: u64 = 1 << 1;
const F_MAC: u64 = 1 << 5;
const F_GUEST_TSO4: u64 = 1 << 7;
const F_GUEST_TSO6: u64 = 1 << 8;
const F_HOST_TSO4: u64 = 1 << 11;
const F_HOST_TSO6: u64 = 1 << 12;
const F_MRG_RXBUF: u64 = 1 << 15;
const F_STATUS: u64 = 1 << 16;
const FEATURES: u64 =
    F_CSUM | F_GUEST_CSUM | F_MAC | F_GUEST_TSO4 | F_GUEST_TSO6 | F_HOST_TSO4 | F_HOST_TSO6 | F_MRG_RXBUF | F_STATUS;

const RX: usize = 0;
const TX: usize = 1;
/// Where the link's state is in the configuration block, after the address.
const STATUS_AT: usize = 6;

/// The header before every frame: flags, kind of segmenting, header length, segment size, where to sum from, where
/// the sum goes, how many buffers.
const HEADER: usize = 12;
const NEEDS_CSUM: u8 = 1;
const DATA_VALID: u8 = 2;
const GSO_TCPV4: u8 = 1;
const GSO_TCPV6: u8 = 4;
const GSO_ECN: u8 = 0x80;

const TCP_PSH: u8 = 0x08;
const TCP_ACK: u8 = 0x10;

/// The longest frame taken from the guest, with its header: an IP packet of 64 KiB and what goes around it.
const MAX_REQUEST: usize = HEADER + 14 + 4 + 65535;
/// The most frames taken from the network at once.
const RX_BATCH: usize = 64;

/// What the header of a frame says, apart from the count of buffers.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Header {
    flags: u8,
    gso_type: u8,
    header_length: u16,
    gso_size: u16,
    csum_start: u16,
    csum_offset: u16,
}

impl Header {
    fn parse(b: &[u8]) -> Header {
        let half = |at: usize| u16::from_le_bytes([b[at], b[at + 1]]);
        Header {
            flags: b[0],
            gso_type: b[1],
            header_length: half(2),
            gso_size: half(4),
            csum_start: half(6),
            csum_offset: half(8),
        }
    }

    fn bytes(&self, buffers: u16) -> [u8; HEADER] {
        let mut b = [0; HEADER];
        (b[0], b[1]) = (self.flags, self.gso_type);
        let halves = [self.header_length, self.gso_size, self.csum_start, self.csum_offset, buffers];
        for (i, half) in halves.iter().enumerate() {
            b[2 + i * 2..4 + i * 2].copy_from_slice(&half.to_le_bytes());
        }
        b
    }
}

/// The frames that go on a wire to another machine for one the guest handed over with `header`: summed, and cut into
/// segments if it is longer than the wire takes. A frame whose header makes no sense is left out.
fn for_the_wire(mut frame: Vec<u8>, header: Header) -> Vec<Vec<u8>> {
    let (start, at) =
        (usize::from(header.csum_start), usize::from(header.csum_start) + usize::from(header.csum_offset));
    let kind = header.gso_type & !GSO_ECN;
    if kind == 0 {
        if header.flags & NEEDS_CSUM != 0 {
            let udp = header.csum_offset == 6;
            offload::insert(&mut frame, start, at, 0, udp);
        }
        return vec![frame];
    }
    let ipv4 = kind == GSO_TCPV4;
    let ip = 14;
    let (addresses, length) = if ipv4 { (ip + 12..ip + 20, ip + 20) } else { (ip + 8..ip + 40, ip + 40) };
    let tcp_header = frame.get(start + 12).map(|&b| usize::from(b >> 4) * 4);
    let Some(header_length) = tcp_header.map(|h| start + h) else { return Vec::new() };
    let sane = matches!(kind, GSO_TCPV4 | GSO_TCPV6) && start >= length && header_length <= frame.len();
    if !sane || start > 255 - 18 || header_length > 255 {
        return Vec::new();
    }
    // The pseudo-header's sum without the length, which is what the cutting wants to find in the checksum's place.
    let seed = !checksum(&frame[addresses], 6);
    let Some(field) = frame.get_mut(start + 16..start + 18) else { return Vec::new() };
    field.copy_from_slice(&seed.to_be_bytes());
    let mut context = [0u8; 16];
    context[..3].copy_from_slice(&[ip as u8, ip as u8 + 10, (start - 1) as u8]);
    (context[4], context[5]) = (start as u8, start as u8 + 16);
    context[11] = 1 | if ipv4 { 2 } else { 0 };
    context[13] = header_length as u8;
    context[14..].copy_from_slice(&header.gso_size.to_le_bytes());
    let wanted = offload::Wanted { ip: ipv4, tcp_udp: true, segment: true };
    offload::finish(frame, &offload::Context::parse(&context), wanted)
}

/// Where the parts of a TCP segment are, in a frame that may be joined with others: nothing but data and perhaps a
/// push, and no options.
#[derive(Clone, Copy)]
struct Segment {
    ipv4: bool,
    /// Where the TCP header starts.
    tcp: usize,
    /// Where the data starts and ends; a frame may go on past that.
    data: usize,
    end: usize,
}

fn joinable(f: &[u8]) -> Option<Segment> {
    let word = |at: usize| Some(u16::from_be_bytes(f.get(at..at + 2)?.try_into().ok()?));
    let (ipv4, tcp, end) = match word(12)? {
        // No options in the IP header, and not a fragment.
        0x0800 if f.get(14) == Some(&0x45) && f.get(23) == Some(&6) && word(20)? & 0x3fff == 0 => {
            (true, 34, 14 + usize::from(word(16)?))
        }
        0x86dd if f.get(20) == Some(&6) => (false, 54, 54 + usize::from(word(18)?)),
        _ => return None,
    };
    let data = tcp + 20;
    let flags = *f.get(tcp + 13)?;
    let plain = f.get(tcp + 12) == Some(&0x50) && flags & !TCP_PSH == TCP_ACK;
    (plain && end > data && end <= f.len()).then_some(Segment { ipv4, tcp, data, end })
}

/// Whether `next` carries on where `held`, built of segments of `size` bytes, left off.
fn follows(held: &[u8], h: Segment, size: usize, next: &[u8], n: Segment) -> bool {
    let sequence = |f: &[u8], s: Segment| u32::from_be_bytes(f[s.tcp + 4..s.tcp + 8].try_into().unwrap());
    let addresses = if h.ipv4 { 26..34 } else { 22..54 };
    let length = h.data_length();
    h.ipv4 == n.ipv4
        && held[..12] == next[..12]
        && held[addresses.clone()] == next[addresses]
        // The ports, the acknowledgement and the window.
        && held[h.tcp..h.tcp + 4] == next[n.tcp..n.tcp + 4]
        && held[h.tcp + 8..h.tcp + 12] == next[n.tcp + 8..n.tcp + 12]
        && held[h.tcp + 14..h.tcp + 16] == next[n.tcp + 14..n.tcp + 16]
        && sequence(next, n) == sequence(held, h).wrapping_add(length as u32)
        // Only the last may be short, and nothing comes after a push.
        && length.is_multiple_of(size)
        && n.data_length() <= size
        && held[h.tcp + 13] & TCP_PSH == 0
        && h.end - 14 + n.data_length() <= 65535
}

impl Segment {
    fn data_length(&self) -> usize {
        self.end - self.data
    }
}

/// Make the headers of a frame joined from several right, and say how to cut it again: the guest takes it as a card's
/// own joining, with the checksum of the pseudo-header where the real one goes.
fn finish_joined(frame: &mut [u8], s: Segment, size: usize) -> Header {
    let length = frame.len() - s.tcp;
    let (addresses, kind) = if s.ipv4 { (26..34, GSO_TCPV4) } else { (22..54, GSO_TCPV6) };
    let mut sum = !checksum(&frame[addresses], 6 + length as u32);
    if s.ipv4 {
        let total = (frame.len() - 14) as u16;
        frame[16..18].copy_from_slice(&total.to_be_bytes());
        frame[24..26].fill(0);
        let header = checksum(&frame[14..34], 0);
        frame[24..26].copy_from_slice(&header.to_be_bytes());
    } else {
        frame[18..20].copy_from_slice(&(length as u16).to_be_bytes());
    }
    // Zero and all ones are the same number in this sum.
    if sum == 0 {
        sum = 0xffff;
    }
    frame[s.tcp + 16..s.tcp + 18].copy_from_slice(&sum.to_be_bytes());
    Header {
        flags: NEEDS_CSUM,
        gso_type: kind,
        header_length: s.data as u16,
        gso_size: size as u16,
        csum_start: s.tcp as u16,
        csum_offset: 16,
    }
}

/// What to hand the guest for `frames`, with `accepted` the features its driver took. `made_here`: the NAT made them,
/// and so their checksums are right.
fn prepare(frames: impl Iterator<Item = Vec<u8>>, accepted: u64, made_here: bool) -> Vec<(Header, Vec<u8>)> {
    let checked = made_here && accepted & F_GUEST_CSUM != 0;
    let plain = Header { flags: if checked { DATA_VALID } else { 0 }, ..Header::default() };
    let mut out: Vec<(Header, Vec<u8>)> = Vec::new();
    // The frame still being added to: where its parts are, and the size of its segments.
    let mut open: Option<(Segment, usize)> = None;
    let close = |out: &mut Vec<(Header, Vec<u8>)>, open: &mut Option<(Segment, usize)>| {
        if let (Some((segment, size)), Some((header, frame))) = (open.take(), out.last_mut()) {
            if segment.data_length() > size {
                *header = finish_joined(frame, segment, size);
            }
        }
    };
    for mut frame in frames {
        let segment =
            joinable(&frame).filter(|s| checked && accepted & if s.ipv4 { F_GUEST_TSO4 } else { F_GUEST_TSO6 } != 0);
        let Some(n) = segment else {
            close(&mut out, &mut open);
            out.push((plain, frame));
            continue;
        };
        if let (Some((h, size)), Some((_, held))) = (&mut open, out.last_mut()) {
            if follows(held, *h, *size, &frame, n) {
                held.extend_from_slice(&frame[n.data..n.end]);
                h.end = held.len();
                held[h.tcp + 13] |= frame[n.tcp + 13];
                continue;
            }
        }
        close(&mut out, &mut open);
        frame.truncate(n.end);
        open = Some((n, n.data_length()));
        out.push((plain, frame));
    }
    close(&mut out, &mut open);
    out
}

/// What became of a frame for the guest.
#[derive(Debug, PartialEq)]
enum Given {
    Delivered,
    /// The guest has no room for it yet.
    Full,
    Dropped,
}

/// Put a frame into the buffers the guest has set out.
fn give(shared: &mut Shared, header: Header, frame: &[u8]) -> Given {
    if !shared.serving(RX) {
        return Given::Dropped;
    }
    let merge = shared.accepted() & F_MRG_RXBUF != 0;
    let total = HEADER + frame.len();
    let mut buffers = Vec::new();
    let mut room = 0;
    while room < total {
        // A ring's worth and still not enough will never be. Asked before the next is taken, as the guest may announce
        // more buffers than its ring holds.
        if buffers.len() >= shared.pass_limit(RX) {
            shared.untake(RX, buffers.len());
            return Given::Dropped;
        }
        let Some(request) = shared.take(RX) else {
            shared.untake(RX, buffers.len());
            return Given::Full;
        };
        room += request.reply.iter().map(|&(_, len)| len as usize).sum::<usize>();
        buffers.push(request);
        if !merge {
            break;
        }
    }
    if room < total {
        // Without merging a frame has one buffer. It is handed back empty, as a driver expects of a card that drops.
        let done: Vec<_> = buffers.into_iter().map(|request| (request, 0)).collect();
        shared.publish(RX, &done);
        return Given::Dropped;
    }
    let head = header.bytes(buffers.len() as u16);
    let mut parts: [&[u8]; 2] = [&head, frame];
    let done: Vec<_> = buffers
        .into_iter()
        .map(|request| {
            let mut written = 0;
            for &(mut address, len) in &request.reply {
                let mut len = len as usize;
                for part in &mut parts {
                    let n = len.min(part.len());
                    if n > 0 && shared.ram.contains(address, n) {
                        shared.ram.write(address, &part[..n]);
                    }
                    *part = &part[n..];
                    address = address.wrapping_add(n as u64);
                    len -= n;
                    written += n as u32;
                }
            }
            (request, written)
        })
        .collect();
    shared.publish(RX, &done);
    Given::Delivered
}

struct Card {
    shared: Arc<Mutex<Shared>>,
    /// The guest has set out more buffers.
    room: Condvar,
}

/// Hand what the network sends to the guest, waiting for buffers rather than dropping.
fn receive(card: Arc<Card>, frames: Receiver<Vec<u8>>, nat: Nat) {
    let mut cores = notvm_core::cores::Follow::new(notvm_core::cores::Role::Worker);
    while let Ok(first) = frames.recv() {
        cores.keep_up();
        let batch = std::iter::once(first).chain(frames.try_iter().take(RX_BATCH));
        let made_here = !nat.switched();
        let mut shared = card.shared.lock().unwrap();
        let ready = prepare(batch, shared.accepted(), made_here);
        for (header, frame) in ready {
            while give(&mut shared, header, &frame) == Given::Full {
                // Ask to be told of new buffers, and look once more: they may have come before the asking.
                shared.wants_kicks(RX, true);
                if give(&mut shared, header, &frame) != Given::Full {
                    break;
                }
                shared.signal(RX);
                shared = card.room.wait_timeout(shared, Duration::from_millis(5)).unwrap().0;
            }
        }
        shared.wants_kicks(RX, false);
        shared.signal(RX);
    }
}

/// Take frames off the transmit queue, at most a ring's worth, and send them. True if there may be more.
fn transmit(shared: &Mutex<Shared>, nat: &Nat) -> bool {
    let limit = shared.lock().unwrap().pass_limit(TX);
    let mut sent = 0;
    while sent < limit {
        let requests = {
            let mut shared = shared.lock().unwrap();
            shared.wants_kicks(TX, false);
            let mut done = Vec::new();
            while done.len() < 32 {
                let Some(request) = shared.take(TX) else { break };
                done.push((request, 0));
            }
            if done.is_empty() {
                // Ask to be rung again, and look once more: a frame may have come before the asking.
                shared.wants_kicks(TX, true);
                let Some(request) = shared.take(TX) else { return false };
                done.push((request, 0));
            }
            shared.publish(TX, &done);
            shared.signal(TX);
            done
        };
        sent += requests.len();
        for (request, _) in requests {
            let mut frame = request.bytes;
            if frame.len() <= HEADER {
                continue;
            }
            let header = Header::parse(&frame);
            frame.drain(..HEADER);
            if nat.switched() {
                for frame in for_the_wire(frame, header) {
                    nat.from_guest(&frame);
                }
            } else {
                nat.from_guest(&frame);
            }
        }
    }
    true
}

fn serve(card: Arc<Card>, doorbell: Doorbell, nat: Nat) {
    while let Ok(work) = doorbell.recv() {
        match work {
            Work::Queue(RX) => card.room.notify_all(),
            Work::Queue(q) => {
                if transmit(&card.shared, &nat) {
                    doorbell.again(q);
                }
            }
            Work::Reset => card.room.notify_all(),
        }
    }
}

fn device(mac: [u8; 6]) -> Device {
    let mut config = mac.to_vec();
    config.extend_from_slice(&1u16.to_le_bytes()); // the link is up
    Device {
        pci_device: 0x1041,
        class: 0x020000,
        features: FEATURES,
        queues: 2,
        max_request: MAX_REQUEST,
        config,
        extra: None,
    }
}

/// The card, the network behind it and its cable. `line` drives the interrupt of a driver that takes no messages, and
/// `send` delivers a message.
pub fn new(
    ram: Arc<GuestRam>,
    line: Box<dyn Fn(bool) + Send>,
    send: impl Fn(u64, u32) + Send + 'static,
    mac: [u8; 6],
) -> (VirtioPci, Nat, Cable) {
    let (mut pci, shared, doorbell) = VirtioPci::new(device(mac), ram, line);
    pci.with_msix(send);
    let (tx, rx) = sync_channel::<Vec<u8>>(1024);
    let nat = Nat::new(tx, mac);
    let card = Arc::new(Card { shared: shared.clone(), room: Condvar::new() });
    let (receiver, of_receiver) = (card.clone(), nat.clone());
    std::thread::spawn(move || receive(receiver, rx, of_receiver));
    let of_sender = nat.clone();
    std::thread::spawn(move || serve(card, doorbell, of_sender));
    let cable = Cable::new(move |out| {
        shared.lock().unwrap().set_config(STATUS_AT, &u16::from(!out).to_le_bytes());
    });
    (pci, nat, cable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fuzz::Rng;
    use crate::pci::PciFunction;
    use crate::virtio::driver;
    use notvm_net::pkt::{eth_frame, ipv4_packet, ipv6_packet, tcp_segment};
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    const A: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 2);
    const B: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 15);
    const ALL: u64 = F_GUEST_CSUM | F_GUEST_TSO4 | F_GUEST_TSO6 | F_MRG_RXBUF;

    /// What the pseudo-header of a datagram between `A` and `B` adds to a sum.
    fn pseudo(proto: u32, length: u32) -> u32 {
        u32::from(!checksum(&[A.octets(), B.octets()].concat(), proto + length))
    }

    fn data(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 7 + i / 251) as u8).collect()
    }

    fn tcp4(seq: u32, flags: u8, payload: &[u8]) -> Vec<u8> {
        let segment = tcp_segment(IpAddr::V4(A), IpAddr::V4(B), 80, 5000, seq, 9, flags, 65535, &[], payload);
        eth_frame([2; 6], [4; 6], 0x0800, &ipv4_packet(A, B, 6, &segment))
    }

    fn tcp6(seq: u32, payload: &[u8]) -> Vec<u8> {
        let (a, b) = (Ipv6Addr::from(1u128), Ipv6Addr::from(2u128));
        let segment = tcp_segment(IpAddr::V6(a), IpAddr::V6(b), 80, 5000, seq, 9, TCP_ACK, 65535, &[], payload);
        eth_frame([2; 6], [4; 6], 0x86dd, &ipv6_packet(a, b, 6, 64, &segment))
    }

    #[test]
    fn stops_when_the_guest_clears_bus_master() {
        let ram = Rng::new(1).ram();
        let frame = ram.base + 0x8000;
        // An empty frame, which goes nowhere.
        ram.write(frame, &[0; HEADER]);
        driver::stops_without_bus_master(
            || new(ram.clone(), Box::new(|_| {}), |_, _| {}, [2; 6]).0,
            &ram,
            TX as u16,
            |ring| ring.put(frame, HEADER as u32, false),
        );
    }

    /// What the network sends while the bit is off is dropped, and its buffers stay for what comes after.
    #[test]
    fn receives_nothing_with_bus_master_cleared() {
        let ram = Rng::new(1).ram();
        let (mut pci, shared, _doorbell) = VirtioPci::new(device([2; 6]), ram.clone(), Box::new(|_| {}));
        driver::bus_master(&mut pci, true);
        let mut ring = driver::Ring::new(&mut pci, &ram, RX as u16, ram.base);
        ring.put(ram.base + 0x4000, 2048, true);
        driver::bus_master(&mut pci, false);
        let then = ring.bytes();
        let arrive = || {
            let mut shared = shared.lock().unwrap();
            let given = give(&mut shared, Header::default(), &data(60));
            shared.wants_kicks(RX, false);
            shared.signal(RX);
            given
        };
        assert_eq!(arrive(), Given::Dropped);
        assert!(ring.bytes() == then);
        driver::bus_master(&mut pci, true);
        assert_eq!(arrive(), Given::Delivered);
        assert_eq!(ring.used(), 1);
    }

    /// A message is a write to memory: one that falls due while the bit is off is sent once it is on again.
    #[test]
    fn sends_no_message_with_bus_master_cleared() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let log = sent.clone();
        let ram = Rng::new(1).ram();
        let (mut pci, shared, _doorbell) = VirtioPci::new(device([2; 6]), ram, Box::new(|_| {}));
        pci.with_msix(move |address, data| log.lock().unwrap().push((address, data)));
        let link = |up: u16| shared.lock().unwrap().set_config(STATUS_AT, &up.to_le_bytes());
        // Message 1 for the configuration.
        pci.bar_write(0, 0x10, 2, 1);
        pci.bar_write(2, 16, 8, 0x40);
        pci.bar_write(2, 16 + 8, 4, 129);
        pci.bar_write(2, 16 + 12, 4, 0);
        let mut at = pci.config().read(0x34, 1) as usize;
        while pci.config().read(at, 1) != 0x11 {
            at = pci.config().read(at + 1, 1) as usize;
        }
        pci.config().write(at + 2, 2, 0x8000);
        driver::bus_master(&mut pci, true);
        link(0);
        assert_eq!(*sent.lock().unwrap(), [(0x40, 129)]);
        driver::bus_master(&mut pci, false);
        link(1);
        // Nor by unmasking it.
        pci.bar_write(2, 16 + 12, 4, 0);
        assert_eq!(sent.lock().unwrap().len(), 1);
        driver::bus_master(&mut pci, true);
        assert_eq!(sent.lock().unwrap().len(), 2);
    }

    /// The segments a joined frame is cut into again are the ones it was made of.
    #[test]
    fn joined_segments_are_cut_again_into_what_they_were() {
        let all = data(4000);
        for v6 in [false, true] {
            let size = if v6 { 1440 } else { 1460 };
            let pieces: Vec<_> = all.chunks(size).collect();
            let frames: Vec<_> = pieces
                .iter()
                .enumerate()
                .map(|(i, piece)| {
                    let seq = 1000 + (i * size) as u32;
                    if v6 {
                        tcp6(seq, piece)
                    } else {
                        tcp4(seq, if i + 1 == pieces.len() { TCP_ACK | TCP_PSH } else { TCP_ACK }, piece)
                    }
                })
                .collect();
            let out = prepare(frames.clone().into_iter(), ALL, true);
            assert_eq!(out.len(), 1, "v6 {v6}");
            let (header, joined) = &out[0];
            assert_eq!(header.gso_type, if v6 { GSO_TCPV6 } else { GSO_TCPV4 });
            assert_eq!((header.gso_size as usize, header.flags), (size, NEEDS_CSUM));
            // As the guest would send it on to another machine: the cutting done for the wire.
            let mut again = for_the_wire(joined.clone(), *header);
            assert_eq!(again.len(), frames.len());
            for (mine, theirs) in again.iter_mut().zip(&frames) {
                // The IPv4 identification is the cutter's own.
                if !v6 {
                    mine[18..20].copy_from_slice(&theirs[18..20]);
                    mine[24..26].copy_from_slice(&theirs[24..26]);
                }
                assert_eq!(mine, theirs);
            }
        }
    }

    #[test]
    fn only_what_carries_on_is_joined_and_only_for_a_guest_that_takes_it() {
        let full = data(1460);
        let next = || [tcp4(1000, TCP_ACK, &full), tcp4(2460, TCP_ACK, &full)].into_iter();
        assert_eq!(prepare(next(), ALL, true).len(), 1);
        assert_eq!(prepare(next(), ALL & !F_GUEST_TSO4, true).len(), 2);
        assert_eq!(prepare(next(), ALL & !F_GUEST_CSUM, true).len(), 2);
        // Another machine's frames are passed on as they are, and not called checked.
        let other = prepare(next(), ALL, false);
        assert_eq!((other.len(), other[0].0), (2, Header::default()));
        let gap = [tcp4(1000, TCP_ACK, &full), tcp4(2461, TCP_ACK, &full)];
        assert_eq!(prepare(gap.into_iter(), ALL, true).len(), 2);
        // Nothing comes after a push or a short one.
        let pushed = [tcp4(1000, TCP_ACK | TCP_PSH, &full), tcp4(2460, TCP_ACK, &full)];
        assert_eq!(prepare(pushed.into_iter(), ALL, true).len(), 2);
        let short = [tcp4(1000, TCP_ACK, &full), tcp4(2460, TCP_ACK, &full[..10]), tcp4(2470, TCP_ACK, &full)];
        assert_eq!(prepare(short.into_iter(), ALL, true).len(), 2);
        // No more than one IP packet holds.
        let many = (0..100).map(|i| tcp4(i * 1460, TCP_ACK, &full));
        let out = prepare(many, ALL, true);
        assert_eq!(out.len(), 3);
        assert!(out.iter().all(|(_, f)| f.len() <= 14 + 65535));
        let single = prepare([tcp4(1, TCP_ACK, &full)].into_iter(), ALL, true);
        assert_eq!(single[0].0, Header { flags: DATA_VALID, ..Header::default() });
    }

    #[test]
    fn a_datagram_for_the_wire_gets_the_checksum_the_guest_left_out() {
        let mut udp = vec![0x27, 0x0f, 0x27, 0x0f, 0, 14, 0, 0];
        udp.extend_from_slice(b"ko-pdu");
        let mut frame = eth_frame([2; 6], [4; 6], 0x0800, &ipv4_packet(A, B, 17, &udp));
        let seed = !checksum(&[], pseudo(17, 14));
        frame[40..42].copy_from_slice(&seed.to_be_bytes());
        let header = Header { flags: NEEDS_CSUM, csum_start: 34, csum_offset: 6, ..Header::default() };
        let sent = for_the_wire(frame, header);
        assert_eq!(checksum(&sent[0][34..], pseudo(17, 14)), 0);
    }

    /// Set up queue `q` of `size` entries at `at`, descriptors first.
    fn set_up(pci: &mut VirtioPci, q: u64, size: u64, at: u64) {
        pci.bar_write(0, 0x16, 2, q);
        pci.bar_write(0, 0x18, 2, size);
        for (register, address) in [(0x20, at), (0x28, at + 0x1000), (0x30, at + 0x2000)] {
            pci.bar_write(0, register, 8, address);
        }
        pci.bar_write(0, 0x1c, 2, 1);
    }

    fn u16_at(shared: &Shared, at: u64) -> u16 {
        let mut b = [0; 2];
        shared.ram.read(at, &mut b);
        u16::from_le_bytes(b)
    }

    /// A frame over several of the guest's buffers: all are handed back at once, the first says how many.
    #[test]
    fn a_long_frame_is_spread_over_buffers() {
        let (mut pci, shared, _doorbell) = VirtioPci::new(device([2; 6]), Rng::new(1).ram(), Box::new(|_| {}));
        pci.bar_write(0, 0x08, 4, 0);
        pci.bar_write(0, 0x0c, 4, F_MRG_RXBUF);
        let mut shared_now = shared.lock().unwrap();
        assert_eq!(shared_now.accepted(), F_MRG_RXBUF);
        let base = shared_now.ram.base;
        shared_now.ram.write(base, &vec![0; 0x8000]);
        drop(shared_now);
        set_up(&mut pci, RX as u64, 8, base);
        shared_now = shared.lock().unwrap();
        // Eight buffers of 100 bytes, three of them set out.
        for i in 0..8u64 {
            let mut d = [0u8; 16];
            d[..8].copy_from_slice(&(base + 0x4000 + i * 100).to_le_bytes());
            d[8..12].copy_from_slice(&100u32.to_le_bytes());
            d[12] = 2; // the device writes it
            shared_now.ram.write(base + i * 16, &d);
            shared_now.ram.write(base + 0x1004 + i * 2, &(i as u16).to_le_bytes());
        }
        shared_now.ram.write(base + 0x1002, &2u16.to_le_bytes());
        let frame = data(250);
        assert_eq!(give(&mut shared_now, Header::default(), &frame), Given::Full);
        assert_eq!(u16_at(&shared_now, base + 0x2002), 0);
        shared_now.ram.write(base + 0x1002, &3u16.to_le_bytes());
        assert_eq!(give(&mut shared_now, Header::default(), &frame), Given::Delivered);
        assert_eq!(u16_at(&shared_now, base + 0x2002), 3);
        let mut got = vec![0; 262];
        shared_now.ram.read(base + 0x4000, &mut got);
        assert_eq!(u16::from_le_bytes([got[10], got[11]]), 3);
        assert_eq!(got[HEADER..], frame);
        let used: Vec<_> = (0..3).map(|i| u16_at(&shared_now, base + 0x2004 + i * 8 + 4)).collect();
        assert_eq!(used, [100, 100, 62]);
    }

    /// An index far past what the ring holds does not make the card collect buffers past a ring's worth.
    #[test]
    fn a_ring_announced_many_times_over_is_looked_at_once() {
        let (mut pci, shared, _doorbell) = VirtioPci::new(device([2; 6]), Rng::new(1).ram(), Box::new(|_| {}));
        pci.bar_write(0, 0x08, 4, 0);
        pci.bar_write(0, 0x0c, 4, F_MRG_RXBUF);
        let base = shared.lock().unwrap().ram.base;
        shared.lock().unwrap().ram.write(base, &vec![0; 0x8000]);
        set_up(&mut pci, RX as u64, 8, base);
        let mut shared = shared.lock().unwrap();
        // Eight buffers of one byte, all the same place in the ring over and over.
        let mut d = [0u8; 16];
        d[..8].copy_from_slice(&(base + 0x4000).to_le_bytes());
        d[8] = 1;
        d[12] = 2; // the device writes it
        for i in 0..8u64 {
            shared.ram.write(base + i * 16, &d);
            shared.ram.write(base + 0x1004 + i * 2, &(i as u16).to_le_bytes());
        }
        shared.ram.write(base + 0x1002, &5000u16.to_le_bytes());
        assert_eq!(give(&mut shared, Header::default(), &data(60)), Given::Dropped);
        assert_eq!(u16_at(&shared, base + 0x2002), 0);
        // Nothing was taken: the first buffer is still the next one.
        d[8] = 100;
        shared.ram.write(base, &d);
        shared.ram.write(base + 0x1002, &1u16.to_le_bytes());
        assert_eq!(give(&mut shared, Header::default(), &data(60)), Given::Delivered);
        assert_eq!(u16_at(&shared, base + 0x2004 + 4), 72);
    }

    /// Rings of any shape, naming any memory, and whatever is in them.
    #[test]
    fn survives_any_rings() {
        for seed in crate::fuzz::seeds("virtio net", 100) {
            let mut rng = Rng::new(seed);
            let (mut pci, shared, _doorbell) = VirtioPci::new(device([2; 6]), rng.ram(), Box::new(|_| {}));
            let (tx, _rx) = sync_channel(1024);
            let nat = Nat::new(tx, [2; 6]);
            pci.bar_write(0, 0x0c, 4, rng.value());
            for _ in 0..8 {
                for q in [RX, TX] {
                    pci.bar_write(0, 0x16, 2, q as u64);
                    pci.bar_write(0, 0x18, 2, 1 << rng.below(11));
                    for register in [0x20, 0x28, 0x30] {
                        pci.bar_write(0, register, 8, rng.value());
                    }
                    pci.bar_write(0, 0x1c, 2, 1);
                }
                transmit(&shared, &nat);
                let n = rng.below(3000) as usize;
                give(&mut shared.lock().unwrap(), Header::default(), &rng.bytes(n));
                let header = Header::parse(&rng.bytes(HEADER));
                for_the_wire(rng.bytes(n), header);
                prepare([rng.bytes(n)].into_iter(), ALL, true);
            }
        }
    }

    #[test]
    fn the_link_goes_and_comes_and_the_driver_is_told() {
        let (mut pci, shared, _doorbell) =
            VirtioPci::new(device([2, 3, 4, 5, 6, 7]), Rng::new(1).ram(), Box::new(|_| {}));
        assert_eq!(pci.bar_read(0, 0x2000, 4), 0x05040302);
        assert_eq!(pci.bar_read(0, 0x2006, 2), 1);
        let generation = pci.bar_read(0, 0x15, 1);
        shared.lock().unwrap().set_config(STATUS_AT, &0u16.to_le_bytes());
        assert_eq!(pci.bar_read(0, 0x2006, 2), 0);
        assert_ne!(pci.bar_read(0, 0x15, 1), generation);
        // Bit 1 says the configuration changed.
        assert_eq!(pci.bar_read(0, 0x1000, 1), 2);
    }
}
