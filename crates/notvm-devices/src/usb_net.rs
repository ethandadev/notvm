//! A USB network adapter of the standard CDC-NCM class, wired to the user-mode NAT. Windows 11, macOS and Linux
//! drive it with their own drivers, also on arm64, where Windows has none for the Intel card.
use crate::xhci::host::{HostDevice, Outcome, Speed};
use notvm_core::state::{Reader, Writer};
use notvm_net::nat::Nat;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError};
use std::sync::Mutex;
use std::time::Duration;

/// Endpoints, as the descriptors name them.
const EP_NOTIFY: u8 = 0x81;
const EP_IN: u8 = 0x82;
const EP_OUT: u8 = 0x02;

/// The largest block of frames, in either direction.
const NTB_MAX: usize = 16 << 10;
const NTB_MIN: usize = 2048;
const NTH_LEN: usize = 12;
/// A datagram pointer table without entries: its header and the closing pair of zeros.
const NDP_LEN: usize = 12;
/// An Ethernet frame without its checksum.
const MAX_FRAME: usize = 1514;
/// Most datagrams in one block, in either direction.
const MAX_DATAGRAMS: usize = 40;

struct Down {
    frames: Receiver<Vec<u8>>,
    /// A frame that did not fit into the last block.
    held: Option<Vec<u8>>,
}

struct Control {
    /// The most the host takes in one block.
    ntb_in: usize,
    /// What to tell the host on the interrupt endpoint.
    notices: VecDeque<Vec<u8>>,
}

pub struct UsbNet {
    nat: Nat,
    mac: [u8; 6],
    down: Mutex<Down>,
    control: Mutex<Control>,
    /// The number of the next block to the host. Apart from `down`, which is held while waiting for the network.
    sequence: AtomicU16,
}

fn le16(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().unwrap()) as usize)
}

fn string_desc(s: &str) -> Vec<u8> {
    let mut d = vec![0, 3];
    d.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
    d[0] = d.len() as u8;
    d
}

/// The frames in a block the host sent. Anything that points outside the block is left out.
fn unpack(block: &[u8]) -> Vec<&[u8]> {
    let mut frames = Vec::new();
    if block.get(..4) != Some(b"NCMH") {
        return frames;
    }
    let mut table = le16(block, 10).unwrap_or(0);
    // A chain of tables; the bound stops one that loops.
    for _ in 0..4 {
        if table < NTH_LEN || block.get(table..table + 4) != Some(b"NCM0") {
            break;
        }
        let length = le16(block, table + 4).unwrap_or(0);
        let mut entry = table + 8;
        while entry + 4 <= table + length && frames.len() < MAX_DATAGRAMS {
            let (Some(at), Some(len)) = (le16(block, entry), le16(block, entry + 2)) else { break };
            if at == 0 || len == 0 {
                break;
            }
            if let Some(frame) = block.get(at..at + len).filter(|f| f.len() <= MAX_FRAME) {
                frames.push(frame);
            }
            entry += 4;
        }
        table = le16(block, table + 6).unwrap_or(0);
    }
    frames
}

/// Put `frames` into one block: header, frames aligned to four bytes, then the table that points at them.
fn pack(frames: &[Vec<u8>], sequence: u16) -> Vec<u8> {
    let mut block = vec![0; NTH_LEN];
    let mut table = Vec::new();
    for frame in frames {
        block.resize(block.len().next_multiple_of(4), 0);
        table.push((block.len() as u16, frame.len() as u16));
        block.extend_from_slice(frame);
    }
    block.resize(block.len().next_multiple_of(4), 0);
    let ndp = block.len();
    block.extend_from_slice(b"NCM0");
    block.extend_from_slice(&((NDP_LEN + 4 * table.len()) as u16).to_le_bytes());
    block.extend_from_slice(&[0, 0]);
    for (at, len) in table.into_iter().chain([(0, 0)]) {
        block.extend_from_slice(&at.to_le_bytes());
        block.extend_from_slice(&len.to_le_bytes());
    }
    block[..4].copy_from_slice(b"NCMH");
    block[4..6].copy_from_slice(&(NTH_LEN as u16).to_le_bytes());
    block[6..8].copy_from_slice(&sequence.to_le_bytes());
    let total = block.len() as u16;
    block[8..10].copy_from_slice(&total.to_le_bytes());
    block[10..12].copy_from_slice(&(ndp as u16).to_le_bytes());
    block
}

/// The room a block of these frame lengths takes.
fn packed_len(lengths: impl Iterator<Item = usize>) -> usize {
    let (end, count) = lengths.fold((NTH_LEN, 0), |(end, n), len| (end.next_multiple_of(4) + len, n + 1));
    end.next_multiple_of(4) + NDP_LEN + 4 * count
}

impl UsbNet {
    pub fn new(mac: [u8; 6]) -> UsbNet {
        let (tx, frames) = sync_channel(1024);
        let down = Down { frames, held: None };
        let control = Control { ntb_in: NTB_MAX, notices: VecDeque::new() };
        let (down, control, sequence) = (Mutex::new(down), Mutex::new(control), AtomicU16::new(0));
        UsbNet { nat: Nat::new(tx, mac), mac, down, control, sequence }
    }

    /// The network behind the adapter, to forward ports or record traffic.
    pub fn nat(&self) -> &Nat {
        &self.nat
    }

    fn descriptor(&self, kind: u8, index: u8) -> Option<Vec<u8>> {
        match kind {
            // The device: one function of several interfaces, so Windows loads its composite driver first.
            1 => Some(vec![18, 1, 0, 2, 0xef, 2, 1, 64, 0x57, 0x23, 0x02, 0x06, 0, 1, 1, 2, 3, 1]),
            6 => Some(vec![10, 6, 0, 2, 0xef, 2, 1, 64, 1, 0]),
            2 => Some(vec![
                9, 2, 94, 0, 2, 1, 0, 0x80, 100, //
                // Interfaces 0 and 1 make one network function.
                8, 11, 0, 2, 2, 0x0d, 0, 0, //
                // Communications interface, with its notification endpoint.
                9, 4, 0, 0, 1, 2, 0x0d, 0, 0, //
                5, 0x24, 0, 0x10, 1, // header, CDC 1.10
                5, 0x24, 6, 0, 1, // union of interfaces 0 and 1
                13, 0x24, 0x0f, 4, 0, 0, 0, 0, 0xea, 0x05, 0, 0, 0, // Ethernet: MAC in string 4, 1514 bytes
                6, 0x24, 0x1a, 0, 1, 0, // NCM 1.00, nothing optional
                7, 5, EP_NOTIFY, 3, 16, 0, 9, //
                // Data interface: no endpoints until the host selects the second setting.
                9, 4, 1, 0, 0, 0x0a, 0, 1, 0, //
                9, 4, 1, 1, 2, 0x0a, 0, 1, 0, //
                7, 5, EP_IN, 2, 0, 2, 0, //
                7, 5, EP_OUT, 2, 0, 2, 0,
            ]),
            3 => match index {
                0 => Some(vec![4, 3, 9, 4]),
                1 => Some(string_desc("TP-Link")),
                2 => Some(string_desc("USB 10/100/1000 LAN")),
                3 => Some(string_desc("000001")),
                4 => Some(string_desc(&self.mac.map(|b| format!("{b:02X}")).concat())),
                _ => None,
            },
            _ => None,
        }
    }

    /// Say that the cable is in, and how fast the link is.
    fn announce(&self) {
        let mut speed = vec![0xa1, 0x2a, 0, 0, 0, 0, 8, 0];
        speed.extend_from_slice(&1_000_000_000u32.to_le_bytes());
        speed.extend_from_slice(&1_000_000_000u32.to_le_bytes());
        let notices = &mut self.control.lock().unwrap().notices;
        notices.clear();
        notices.push_back(speed);
        notices.push_back(vec![0xa1, 0x00, 1, 0, 0, 0, 0, 0]);
    }

    fn notify(&self, data: &mut [u8], cancelled: &dyn Fn() -> bool) -> Outcome {
        loop {
            if let Some(notice) = self.control.lock().unwrap().notices.pop_front() {
                let n = notice.len().min(data.len());
                data[..n].copy_from_slice(&notice[..n]);
                return Outcome::Done(n);
            }
            if cancelled() {
                return Outcome::Failed;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Wait for frames from the network and hand over as many as fit in one block.
    fn receive(&self, data: &mut [u8], cancelled: &dyn Fn() -> bool) -> Outcome {
        let mut down = self.down.lock().unwrap();
        let first = loop {
            if let Some(frame) = down.held.take() {
                break frame;
            }
            match down.frames.recv_timeout(Duration::from_millis(20)) {
                Ok(frame) => break frame,
                Err(RecvTimeoutError::Timeout) if !cancelled() => {}
                Err(_) => return Outcome::Failed,
            }
        };
        let room = self.control.lock().unwrap().ntb_in.min(data.len());
        if packed_len([first.len()].into_iter()) > room {
            return Outcome::Done(0); // a buffer too small for it: dropped
        }
        let mut frames = vec![first];
        while frames.len() < MAX_DATAGRAMS {
            let Ok(next) = down.frames.try_recv() else { break };
            if packed_len(frames.iter().chain([&next]).map(Vec::len)) > room {
                down.held = Some(next);
                break;
            }
            frames.push(next);
        }
        let block = pack(&frames, self.sequence.fetch_add(1, Ordering::Relaxed));
        data[..block.len()].copy_from_slice(&block);
        Outcome::Done(block.len())
    }
}

impl HostDevice for UsbNet {
    fn speed(&self) -> Speed {
        Speed::High
    }

    // The settings, and what is still to be told. Frames on their way are lost, and connections with them.
    fn save(&self) -> Option<Vec<u8>> {
        let control = self.control.lock().unwrap();
        let mut w = Writer::default();
        w.bytes(b"ncm");
        w.u64(control.ntb_in as u64);
        w.u16(self.sequence.load(Ordering::Relaxed));
        w.u32(control.notices.len() as u32);
        control.notices.iter().for_each(|notice| w.bytes(notice));
        Some(w.0)
    }

    fn restore(&self, state: &[u8]) -> Result<(), String> {
        let mut r = Reader::new(state);
        if r.bytes()? != b"ncm" {
            return Err("this is not a network adapter's state".into());
        }
        let mut control = self.control.lock().unwrap();
        control.ntb_in = (r.u64()? as usize).clamp(NTB_MIN, NTB_MAX);
        self.sequence.store(r.u16()?, Ordering::Relaxed);
        control.notices = (0..r.u32()?).map(|_| Ok(r.bytes()?.to_vec())).collect::<Result<_, String>>()?;
        r.finish()
    }

    fn control(&self, setup: [u8; 8], data: &mut [u8]) -> Outcome {
        let reply = |bytes: &[u8], data: &mut [u8]| {
            let n = bytes.len().min(data.len());
            data[..n].copy_from_slice(&bytes[..n]);
            Outcome::Done(n)
        };
        let value = u16::from_le_bytes([setup[2], setup[3]]);
        match (setup[0], setup[1]) {
            (0x80, 6) => match self.descriptor(setup[3], setup[2]) {
                Some(d) => reply(&d, data),
                None => Outcome::Stall,
            },
            (0x80..=0x82, 0) => reply(&[0, 0], data),
            (0x80, 8) => reply(&[1], data),
            // GET_INTERFACE.
            (0x81, 10) => reply(&[0], data),
            // SET_INTERFACE: the second setting of the data interface starts the traffic.
            (0x01, 11) => {
                if setup[4] == 1 && value == 1 {
                    self.announce();
                }
                Outcome::Done(0)
            }
            // SET_ADDRESS, SET_CONFIGURATION, CLEAR_FEATURE.
            (0x00, 5) | (0x00, 9) | (0x00..=0x02, 1) => Outcome::Done(0),
            // GET_NTB_PARAMETERS.
            (0xa1, 0x80) => {
                let mut p = Vec::with_capacity(28);
                p.extend_from_slice(&28u16.to_le_bytes());
                p.extend_from_slice(&1u16.to_le_bytes()); // 16-bit blocks only
                for _ in 0..2 {
                    // Each direction: block size, then datagram divisor, remainder and table alignment.
                    p.extend_from_slice(&(NTB_MAX as u32).to_le_bytes());
                    p.extend_from_slice(&[4, 0, 0, 0, 4, 0, 0, 0]);
                }
                p[26..28].copy_from_slice(&(MAX_DATAGRAMS as u16).to_le_bytes());
                reply(&p, data)
            }
            // GET_NTB_INPUT_SIZE.
            (0xa1, 0x85) => reply(&(self.control.lock().unwrap().ntb_in as u32).to_le_bytes(), data),
            // SET_NTB_INPUT_SIZE.
            (0x21, 0x86) => match data.get(..4) {
                Some(size) => {
                    let size = u32::from_le_bytes(size.try_into().unwrap()) as usize;
                    self.control.lock().unwrap().ntb_in = size.clamp(NTB_MIN, NTB_MAX);
                    Outcome::Done(data.len())
                }
                None => Outcome::Stall,
            },
            // Which frames to pass on (multicast filter, packet filter): everything is.
            (0x21, 0x40 | 0x43) => Outcome::Done(data.len()),
            _ => Outcome::Stall,
        }
    }

    fn transfer(&self, endpoint: u8, _interrupt: bool, data: &mut [u8], cancelled: &dyn Fn() -> bool) -> Outcome {
        match endpoint {
            EP_NOTIFY => self.notify(data, cancelled),
            EP_IN => self.receive(data, cancelled),
            EP_OUT => {
                for frame in unpack(data) {
                    self.nat.from_guest(frame);
                }
                Outcome::Done(data.len())
            }
            _ => Outcome::Stall,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_is_pinned() {
        let card = UsbNet::new([2, 0, 0, 0, 0, 1]);
        *card.control.lock().unwrap() = Control { ntb_in: 4096, notices: [vec![1, 2], vec![3]].into() };
        card.sequence.store(4, Ordering::Relaxed);
        crate::pci::saved::pinned("the USB network adapter", &card.save().unwrap(), (44, 0x23cb_2c5a_086a_b723));
    }

    fn get(net: &UsbNet, kind: u8, index: u8) -> Vec<u8> {
        let mut data = [0; 255];
        let Outcome::Done(n) = net.control([0x80, 6, index, kind, 0, 0, 255, 0], &mut data) else { panic!() };
        data[..n].to_vec()
    }

    #[test]
    fn descriptors_add_up() {
        let net = UsbNet::new([0, 0x1b, 0x21, 0x3a, 0x5c, 0x7e]);
        let config = get(&net, 2, 0);
        assert_eq!(u16::from_le_bytes([config[2], config[3]]) as usize, config.len());
        let mut at = 0;
        while at < config.len() {
            at += config[at] as usize;
        }
        assert_eq!(at, config.len());
        assert_eq!(get(&net, 1, 0).len(), 18);
        let mac: String = char::decode_utf16(get(&net, 3, 4)[2..].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])))
            .map(Result::unwrap)
            .collect();
        assert_eq!(mac, "001B213A5C7E");
        let mut parameters = [0; 28];
        assert_eq!(net.control([0xa1, 0x80, 0, 0, 0, 0, 28, 0], &mut parameters), Outcome::Done(28));
        assert_eq!(le16(&parameters, 4), Some(NTB_MAX));
        assert_eq!(le16(&parameters, 16), Some(NTB_MAX));
    }

    #[test]
    fn the_settings_survive_a_suspend() {
        let before = UsbNet::new([0, 0x1b, 0x21, 0x3a, 0x5c, 0x7e]);
        before.control([0x21, 0x86, 0, 0, 0, 0, 4, 0], &mut 4096u32.to_le_bytes());
        before.control([0x01, 11, 1, 0, 1, 0, 0, 0], &mut []);
        let after = UsbNet::new([0, 0x1b, 0x21, 0x3a, 0x5c, 0x7e]);
        after.restore(&before.save().unwrap()).unwrap();
        assert_eq!(after.save(), before.save());
        assert_eq!(after.control.lock().unwrap().ntb_in, 4096);
    }

    #[test]
    fn frames_survive_a_block() {
        let frames = vec![vec![1; 60], vec![2; 1514], vec![3; 61]];
        let block = pack(&frames, 7);
        assert_eq!(block.len(), packed_len(frames.iter().map(Vec::len)));
        assert_eq!(unpack(&block), frames.iter().map(Vec::as_slice).collect::<Vec<_>>());
    }

    /// The whole way: an ARP request goes in as a block, and the gateway's answer comes back as one.
    #[test]
    fn the_gateway_answers() {
        let net = UsbNet::new([0, 0x1b, 0x21, 0x3a, 0x5c, 0x7e]);
        let mut arp = vec![0xff; 6];
        arp.extend_from_slice(&net.mac);
        arp.extend_from_slice(&[8, 6, 0, 1, 8, 0, 6, 4, 0, 1]);
        arp.extend_from_slice(&net.mac);
        arp.extend_from_slice(&[10, 0, 2, 15, 0, 0, 0, 0, 0, 0, 10, 0, 2, 2]);
        let never = || false;
        net.transfer(EP_OUT, false, &mut pack(&[arp], 0), &never);
        let mut data = vec![0; NTB_MAX];
        let Outcome::Done(n) = net.transfer(EP_IN, false, &mut data, &never) else { panic!("no answer") };
        let frames = unpack(&data[..n]);
        assert_eq!(frames.len(), 1);
        assert_eq!(&frames[0][20..22], &[0, 2]); // a reply
        assert_eq!(&frames[0][28..32], &[10, 0, 2, 2]);
    }

    #[test]
    fn selecting_the_data_interface_reports_the_link() {
        let net = UsbNet::new([0, 0x1b, 0x21, 0x3a, 0x5c, 0x7e]);
        net.control([0x01, 11, 1, 0, 1, 0, 0, 0], &mut []);
        let mut data = [0; 16];
        let never = || false;
        assert_eq!(net.transfer(EP_NOTIFY, true, &mut data, &never), Outcome::Done(16));
        assert_eq!(data[1], 0x2a);
        assert_eq!(net.transfer(EP_NOTIFY, true, &mut data, &never), Outcome::Done(8));
        assert_eq!(&data[..3], &[0xa1, 0, 1]);
        assert_eq!(net.transfer(EP_NOTIFY, true, &mut data, &|| true), Outcome::Failed);
    }

    #[test]
    fn survives_anything_the_guest_sends() {
        use crate::fuzz::Rng;
        for seed in 0..20_000 {
            let mut rng = Rng::new(seed);
            let n = rng.below(256) as usize;
            let mut block = rng.bytes(n);
            // Mostly with the signatures in place, so the tables are walked.
            if block.len() >= 32 && rng.below(4) != 0 {
                block[..4].copy_from_slice(b"NCMH");
                block[10..12].copy_from_slice(&16u16.to_le_bytes());
                block[16..20].copy_from_slice(b"NCM0");
            }
            for frame in unpack(&block) {
                assert!(frame.len() <= MAX_FRAME);
            }
        }
    }

    /// Any request on the control endpoint, and blocks taken into buffers of any size. What goes out to the
    /// network is left alone: the translator would send it on.
    #[test]
    fn survives_any_request() {
        use crate::fuzz::Rng;
        let net = UsbNet::new([0, 0x1b, 0x21, 0x3a, 0x5c, 0x7e]);
        let mut rng = Rng::new(1);
        for _ in 0..20_000 {
            let mut setup = rng.bytes(8);
            // Mostly requests it knows, of either direction.
            if rng.below(2) == 0 {
                let known = [(0x80, 6), (0x80, 0), (0x81, 10), (0x01, 11), (0xa1, 0x80), (0xa1, 0x85), (0x21, 0x86)];
                (setup[0], setup[1]) = known[rng.below(known.len() as u64) as usize];
            }
            let length = rng.below(300) as usize;
            let mut data = rng.bytes(length);
            if let Outcome::Done(n) = net.control(setup.try_into().unwrap(), &mut data) {
                assert!(n <= data.len());
            }
        }
        // ARP requests for the gateway, which the translator answers itself.
        let mut arp = [0u8; 42];
        arp[12..14].copy_from_slice(&0x0806u16.to_be_bytes());
        arp[20..22].copy_from_slice(&1u16.to_be_bytes());
        arp[38..42].copy_from_slice(&[10, 0, 2, 2]);
        for _ in 0..30 {
            for _ in 0..rng.below(50) {
                net.nat().from_guest(&arp);
            }
            let size = rng.below(5000) as u32;
            net.control([0x21, 0x86, 0, 0, 0, 0, 4, 0], &mut size.to_le_bytes());
            let mut data = vec![0; rng.below(20_000) as usize];
            if let Outcome::Done(n) = net.transfer(EP_IN, false, &mut data, &|| true) {
                assert!(n <= data.len());
                assert!(n == 0 || !unpack(&data[..n]).is_empty());
            }
        }
    }
}
