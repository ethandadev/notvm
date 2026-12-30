//! Intel 82540EM (e1000) gigabit NIC, wired to the user-mode NAT.
//!
//! Emulates what the Linux `e1000` driver needs: Microwire EEPROM (bit-banged via EECD), M88 PHY over MDIC,
//! legacy TX/RX descriptor rings, ICR/IMS interrupts on a legacy INTx line.
use crate::e1000_offload::{self as offload, Wanted};
use crate::pci::{BusMaster, PciConfig, PciFunction, Turn};
use notvm_core::mem::GuestRam;
use notvm_core::state::{Reader, Writer};
use notvm_hv::Gic;
use notvm_net::nat::Nat;
use std::collections::VecDeque;
use std::sync::mpsc::{sync_channel, Receiver};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const CTRL: usize = 0x0000;
const STATUS: usize = 0x0008;
const EECD: usize = 0x0010;
const MDIC: usize = 0x0020;
const ICR: usize = 0x00c0;
const ICS: usize = 0x00c8;
const IMS: usize = 0x00d0;
const IMC: usize = 0x00d8;
const RCTL: usize = 0x0100;
const RXCSUM: usize = 0x5000;
/// The guest has the card check TCP and UDP checksums.
const RXCSUM_TCP_UDP: u32 = 1 << 9;
const RDBAL: usize = 0x2800;
const RDBAH: usize = 0x2804;
const RDLEN: usize = 0x2808;
const RDH: usize = 0x2810;
const RDT: usize = 0x2818;
const TDBAL: usize = 0x3800;
const TDBAH: usize = 0x3804;
const TDLEN: usize = 0x3808;
const TDH: usize = 0x3810;
const TDT: usize = 0x3818;
const RAL0: usize = 0x5400;
const RAH0: usize = 0x5404;

const INT_TXDW: u32 = 1 << 0;
const INT_RXT0: u32 = 1 << 7;
/// Link status change.
const INT_LSC: u32 = 1 << 2;

/// Receive status: the card checked the IP header's checksum, and the TCP one.
const RXD_IPCS: u8 = 1 << 6;
const RXD_TCPCS: u8 = 1 << 5;

const EECD_SK: u32 = 1 << 0;
const EECD_CS: u32 = 1 << 1;
const EECD_DI: u32 = 1 << 2;
const EECD_DO: u32 = 1 << 3;
const EECD_REQ: u32 = 1 << 6;
const EECD_GNT: u32 = 1 << 7;
const EECD_PRES: u32 = 1 << 8;

pub const DEVICE_ID: u16 = 0x100e; // 82540EM

struct Eeprom {
    words: [u16; 64],
    bits_in: u32,
    val_in: u32,
    out: u16,
    bits_out: u32,
    eecd: u32,
}

impl Eeprom {
    fn new(mac: [u8; 6]) -> Eeprom {
        let mut w = [0xffffu16; 64];
        let t: [u16; 38] = [
            0, 0, 0, 0, 0xffff, 0, 0, 0, 0x3000, 0x1000, 0x6403, DEVICE_ID, 0x8086, DEVICE_ID, 0x8086, 0x3040, 0x0008,
            0x2000, 0x7e14, 0x0048, 0x1000, 0x00d8, 0, 0x2700, 0x6cc9, 0x3150, 0x0722, 0x040b, 0x0984, 0, 0xc000,
            0x0706, 0x1008, 0, 0x0f04, 0x7fff, 0x4d01, 0xffff,
        ];
        w[..38].copy_from_slice(&t);
        for i in 0..3 {
            w[i] = u16::from_le_bytes([mac[i * 2], mac[i * 2 + 1]]);
        }
        let sum = w[..63].iter().fold(0u16, |a, &b| a.wrapping_add(b));
        w[63] = 0xbabau16.wrapping_sub(sum);
        Eeprom { words: w, bits_in: 0, val_in: 0, out: 0, bits_out: 0, eecd: EECD_PRES }
    }

    /// Bit-bang write to EECD (Microwire, 6 address bits).
    fn write(&mut self, v: u32) {
        let old = self.eecd;
        self.eecd = (v & (EECD_SK | EECD_CS | EECD_DI | EECD_REQ)) | EECD_PRES | (old & EECD_DO);
        if self.eecd & EECD_CS == 0 {
            self.bits_in = 0;
            self.val_in = 0;
            self.bits_out = 0;
            self.eecd &= !EECD_DO;
            return;
        }
        if old & EECD_SK == 0 && self.eecd & EECD_SK != 0 {
            const ADDR_BITS: u32 = 6;
            if self.bits_in < 3 + ADDR_BITS {
                self.val_in = (self.val_in << 1) | ((self.eecd & EECD_DI != 0) as u32);
                self.bits_in += 1;
                if self.bits_in == 3 + ADDR_BITS {
                    let (op, addr) = (self.val_in >> ADDR_BITS, (self.val_in & ((1 << ADDR_BITS) - 1)) as usize);
                    if op == 0x6 {
                        self.out = self.words[addr];
                        self.bits_out = 0;
                    }
                }
                self.eecd &= !EECD_DO;
            } else {
                let bit = (self.out >> (15 - (self.bits_out & 15))) & 1;
                self.bits_out += 1;
                self.eecd = (self.eecd & !EECD_DO) | if bit != 0 { EECD_DO } else { 0 };
            }
        }
    }

    fn read(&self) -> u32 {
        self.eecd | if self.eecd & EECD_REQ != 0 { EECD_GNT } else { 0 }
    }
}

/// The most frames taken from the network at once. The card's lock is held while they go into the ring.
const RX_BATCH: usize = 64;

/// The most bytes gathered for one transmitted frame.
const MAX_TX: usize = 256 << 10;

/// The most bytes of frames collected in one turn at the ring. A guest can make a ring of sixty thousand long
/// descriptors with one write; the rest is taken on the next turn, after these have gone to the network.
const TX_PASS: usize = 4 << 20;

/// What a received frame's status says has been verified: for TCP over IPv4, which the NAT makes itself and so
/// makes right, both checksums, as a real card would find them.
fn checksums_checked(frame: &[u8]) -> u8 {
    let tcp_in_ipv4 = frame.get(12..14) == Some(&[0x08, 0x00]) && frame.get(23) == Some(&6);
    if tcp_in_ipv4 {
        RXD_IPCS | RXD_TCPCS
    } else {
        0
    }
}

struct State {
    ram: Arc<GuestRam>,
    intid: u32,
    mac: [u8; 6],
    regs: Vec<u32>,
    phy: [u16; 32],
    eeprom: Eeprom,
    icr: u32,
    ims: u32,
    irq_level: bool,
    /// The machine is being saved: what arrives now is lost, as it is while a laptop sleeps.
    frozen: bool,
    /// Bus Master has been cleared: nothing is read from memory or written to it (see [`BusMaster`]).
    halted: bool,
    /// The cable is out for a moment, as a laptop's network goes away and comes back when it wakes.
    unplugged: bool,
    /// Sent frames go to other machines, so the checksums and segmenting the guest leaves to the card are done.
    offload: bool,
    /// Where the headers are in the frames being sent, from the last context descriptor. Not saved with the machine:
    /// Linux gives one with every packet that needs it.
    context: offload::Context,
}

impl State {
    fn reg(&self, off: usize) -> u32 {
        self.regs[off / 4]
    }

    fn set_reg(&mut self, off: usize, v: u32) {
        self.regs[off / 4] = v;
    }

    fn reset(&mut self) {
        self.regs.iter_mut().for_each(|r| *r = 0);
        self.icr = 0;
        self.ims = 0;
        let m = self.mac;
        self.set_reg(RAL0, u32::from_le_bytes([m[0], m[1], m[2], m[3]]));
        self.set_reg(RAH0, u16::from_le_bytes([m[4], m[5]]) as u32 | 1 << 31);
        self.phy = [0; 32];
        self.phy[0] = 0x1140;
        self.phy[1] = 0x796d;
        self.phy[2] = 0x0141;
        self.phy[3] = 0x0c20;
        self.phy[4] = 0x01e1;
        self.phy[5] = 0x41e1;
        self.phy[6] = 0x0005;
        self.phy[9] = 0x0300;
        self.phy[10] = 0x3c00;
        self.phy[0x11] = 0xac00;
        self.update_irq();
    }

    fn update_irq(&mut self) {
        let level = self.icr & self.ims != 0;
        if level != self.irq_level {
            self.irq_level = level;
            Gic::set_spi(self.intid, level);
        }
    }

    fn rx_buf_size(&self) -> usize {
        let r = self.reg(RCTL);
        let base = match (r >> 16) & 3 {
            0 => 2048,
            1 => 1024,
            2 => 512,
            _ => 256,
        };
        if r & (1 << 25) != 0 {
            match (r >> 16) & 3 {
                1 => 16384,
                2 => 8192,
                3 => 4096,
                _ => 2048,
            }
        } else {
            base
        }
    }

    /// How many descriptors a ring of `len` bytes holds, if its head and tail lie inside it. The length register is
    /// only so wide in the hardware too, which bounds the work a ring can ask for.
    fn ring_size(&self, len: usize, head: usize, tail: usize) -> Option<u32> {
        let count = (self.reg(len) & 0x000f_ff80) / 16;
        (self.reg(head) < count && self.reg(tail) < count).then_some(count)
    }

    /// Place a frame in the RX ring. Returns false if the ring is currently full (caller retries).
    fn try_receive(&mut self, frame: &[u8]) -> bool {
        if self.frozen || self.halted {
            return true;
        }
        let rctl = self.reg(RCTL);
        let Some(count) = self.ring_size(RDLEN, RDH, RDT).filter(|_| rctl & (1 << 1) != 0) else {
            return true; // receiver disabled or its ring is nonsense: drop
        };
        let (head, tail) = (self.reg(RDH), self.reg(RDT));
        let free = if tail >= head { tail - head } else { count - head + tail };
        let bsz = self.rx_buf_size();
        let crc = if rctl & (1 << 26) != 0 { 0 } else { 4 };
        let total = frame.len() + crc;
        let need = total.div_ceil(bsz) as u32;
        if free < need {
            return false;
        }
        let base = self.reg(RDBAL) as u64 | (self.reg(RDBAH) as u64) << 32;
        let checked = if self.reg(RXCSUM) & RXCSUM_TCP_UDP != 0 { checksums_checked(frame) } else { 0 };
        let mut h = head;
        for i in 0..need as usize {
            // The frame, and after it the four bytes of the checksum of the wire where the guest has it kept.
            let (from, len) = (i * bsz, bsz.min(total - i * bsz));
            let chunk = &frame[from.min(frame.len())..(from + len).min(frame.len())];
            let da = base.wrapping_add(h as u64 * 16);
            if !self.ram.contains(da, 16) {
                return true;
            }
            let buf = self.ram.read_u64(da);
            if self.ram.contains(buf, len) {
                self.ram.write(buf, chunk);
                self.ram.write(buf.wrapping_add(chunk.len() as u64), &[0; 4][..len - chunk.len()]);
            }
            let last = i as u32 == need - 1;
            let mut d = [0u8; 8];
            d[0..2].copy_from_slice(&(len as u16).to_le_bytes());
            self.ram.write(da + 8, &d);
            // The status last: it is what says that the rest is there.
            self.ram.publish(da + 12, &[1 | if last { 2 | checked } else { 0 }]); // DD | EOP
            h = (h + 1) % count;
        }
        self.set_reg(RDH, h);
        self.icr |= INT_RXT0;
        self.update_irq();
        true
    }

    /// Run the TX ring; returns completed frames to hand to the NAT (outside the lock).
    fn process_tx(&mut self) -> Vec<Vec<u8>> {
        let mut frames = Vec::new();
        let Some(count) = self.ring_size(TDLEN, TDH, TDT).filter(|_| !self.halted) else { return frames };
        let base = self.reg(TDBAL) as u64 | (self.reg(TDBAH) as u64) << 32;
        let (mut head, tail) = (self.reg(TDH), self.reg(TDT));
        let mut cur: Vec<u8> = Vec::new();
        let mut any_rs = false;
        let mut taken = 0usize;
        let mut wanted = Wanted::default();
        while head != tail {
            // Enough for this turn, and no frame half gathered: TDH stays here for the next turn to go on from.
            if taken >= TX_PASS && cur.is_empty() {
                break;
            }
            let da = base.wrapping_add(head as u64 * 16);
            if !self.ram.contains(da, 16) {
                break;
            }
            let mut d = [0u8; 16];
            self.ram.read(da, &mut d);
            let dw2 = u32::from_le_bytes(d[8..12].try_into().unwrap());
            let cmd = (dw2 >> 24) as u8;
            let (is_ctx, len) = if cmd & 0x20 != 0 {
                (((dw2 >> 20) & 0xf) == 0, (dw2 & 0xfffff) as usize)
            } else {
                (false, (dw2 & 0xffff) as usize)
            };
            let extended = cmd & 0x20 != 0;
            if is_ctx {
                self.context = offload::Context::parse(&d);
            } else {
                // The options are in a frame's first descriptor; that it is to be segmented, in every one.
                if extended && cur.is_empty() {
                    (wanted.ip, wanted.tcp_udp) = (d[13] & 1 != 0, d[13] & 2 != 0);
                }
                wanted.segment |= extended && cmd & 0x04 != 0;
            }
            if !is_ctx && len > 0 {
                let addr = u64::from_le_bytes(d[0..8].try_into().unwrap());
                // No frame, segmented or not, comes near this; a ring full of long buffers must not exhaust memory.
                if self.ram.contains(addr, len) && cur.len() + len <= MAX_TX {
                    let mut b = vec![0u8; len];
                    self.ram.read(addr, &mut b);
                    cur.extend_from_slice(&b);
                    taken += len;
                }
            }
            if cmd & 0x01 != 0 && !is_ctx {
                let mut frame = std::mem::take(&mut cur);
                if !self.offload {
                    frames.push(frame);
                } else if extended {
                    frames.extend(offload::finish(frame, &self.context, wanted));
                } else {
                    // The older kind of descriptor: one checksum, its places given here.
                    if cmd & 0x04 != 0 {
                        offload::insert(&mut frame, d[13].into(), d[10].into(), 0, false);
                    }
                    frames.push(frame);
                }
                wanted = Wanted::default();
            }
            if cmd & 0x08 != 0 {
                any_rs = true;
                self.ram.publish(da + 12, &[d[12] | 1]); // DD
            }
            head = (head + 1) % count;
        }
        self.set_reg(TDH, head);
        if any_rs {
            self.icr |= INT_TXDW;
        }
        self.update_irq();
        frames
    }

    fn mdic(&mut self, v: u32) {
        let (op, phy_addr, reg, data) = ((v >> 26) & 3, (v >> 21) & 0x1f, ((v >> 16) & 0x1f) as usize, v as u16);
        let mut out = v & !(1 << 30);
        if phy_addr != 1 {
            out |= 1 << 30; // error
        } else if op == 1 {
            self.phy[reg] = if reg == 0 { data & !0x8000 } else { data }; // PHY reset self-clears
        } else if op == 2 {
            // Bit 2 of the status register: the link is up.
            let link = if reg == 1 && self.unplugged { !4 } else { 0xffff };
            out = (out & 0xffff_0000) | (self.phy[reg] & link) as u32;
        }
        self.set_reg(MDIC, out | 1 << 28); // ready
    }
}

struct Shared {
    st: Mutex<State>,
    cv: Condvar,
}

pub struct E1000 {
    cfg: PciConfig,
    io_addr: u32,
    sh: Arc<Shared>,
    nat: Nat,
    bus: BusMaster,
}

impl E1000 {
    pub fn new(ram: Arc<GuestRam>, intid: u32, mac: [u8; 6]) -> E1000 {
        let mut cfg = PciConfig::new(0x8086, DEVICE_ID, 0x020000, 0x8086, 0x001e, 1);
        cfg.add_bar32(0, 0x20000);
        cfg.add_io_bar(2, 0x40);
        let mut st = State {
            ram,
            intid,
            mac,
            regs: vec![0; 0x20000 / 4],
            phy: [0; 32],
            eeprom: Eeprom::new(mac),
            icr: 0,
            ims: 0,
            irq_level: false,
            frozen: false,
            halted: false,
            unplugged: false,
            offload: false,
            context: Default::default(),
        };
        st.reset();
        let sh = Arc::new(Shared { st: Mutex::new(st), cv: Condvar::new() });
        let (tx, rx) = sync_channel::<Vec<u8>>(1024);
        let nat = Nat::new(tx, mac);
        let rx_sh = sh.clone();
        std::thread::spawn(move || rx_loop(rx_sh, rx));
        E1000 { cfg, io_addr: 0, sh, nat, bus: BusMaster::default() }
    }
}

/// Deliver NAT frames into the guest RX ring, waiting for free descriptors (no drops).
fn rx_loop(sh: Arc<Shared>, rx: Receiver<Vec<u8>>) {
    let mut backlog: VecDeque<Vec<u8>> = VecDeque::new();
    let mut cores = notvm_core::cores::Follow::new(notvm_core::cores::Role::Worker);
    loop {
        cores.keep_up();
        if backlog.is_empty() {
            match rx.recv() {
                Ok(f) => backlog.push_back(f),
                Err(_) => return,
            }
        }
        // All that is waiting goes in together: one turn at the card, not one for every packet.
        backlog.extend(rx.try_iter().take(RX_BATCH));
        let mut st = sh.st.lock().unwrap();
        while let Some(f) = backlog.front() {
            if st.try_receive(f) {
                backlog.pop_front();
            } else {
                let (g, _) = sh.cv.wait_timeout(st, Duration::from_millis(5)).unwrap();
                st = g;
            }
        }
    }
}

/// A card's cable, to pull out and put back.
#[derive(Clone)]
pub struct Cable(Arc<dyn Fn(bool) + Send + Sync>);

impl Cable {
    /// `set` is told when the cable goes out (true) and when it is back.
    pub(crate) fn new(set: impl Fn(bool) + Send + Sync + 'static) -> Cable {
        Cable(Arc::new(set))
    }

    /// Take the cable out for a moment and put it back, as a laptop's network does when it wakes. The guest then
    /// asks for its address again, and its time service checks the clock.
    pub fn replug(&self) {
        (self.0)(true);
        let cable = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            (cable.0)(false);
        });
    }
}

impl E1000 {
    pub fn cable(&self) -> Cable {
        let sh = self.sh.clone();
        Cable::new(move |out| {
            let mut st = sh.st.lock().unwrap();
            st.unplugged = out;
            st.icr |= INT_LSC;
            st.update_irq();
        })
    }

    /// The network behind the card, to forward ports or record traffic.
    pub fn nat(&self) -> &Nat {
        &self.nat
    }
}

impl PciFunction for E1000 {
    fn freeze(&mut self) {
        self.sh.st.lock().unwrap().frozen = true;
    }

    fn thaw(&mut self) {
        self.sh.st.lock().unwrap().frozen = false;
    }

    // The registers and the EEPROM. Connections through the NAT are not kept.
    fn save(&mut self, w: &mut Writer) -> Result<(), String> {
        let st = self.sh.st.lock().unwrap();
        w.u32(self.io_addr);
        st.regs.iter().for_each(|&v| w.u32(v));
        st.phy.iter().for_each(|&v| w.u16(v));
        let e = &st.eeprom;
        e.words.iter().for_each(|&v| w.u16(v));
        w.u32(e.bits_in);
        w.u32(e.val_in);
        w.u16(e.out);
        w.u32(e.bits_out);
        w.u32(e.eecd);
        w.u32(st.icr);
        w.u32(st.ims);
        w.bool(st.irq_level);
        self.bus.save(w);
        Ok(())
    }

    fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        let mut st = self.sh.st.lock().unwrap();
        self.io_addr = r.u32()?;
        for v in &mut st.regs {
            *v = r.u32()?;
        }
        for v in &mut st.phy {
            *v = r.u16()?;
        }
        let e = &mut st.eeprom;
        for v in &mut e.words {
            *v = r.u16()?;
        }
        (e.bits_in, e.val_in, e.out, e.bits_out, e.eecd) = (r.u32()?, r.u32()?, r.u16()?, r.u32()?, r.u32()?);
        (st.icr, st.ims, st.irq_level) = (r.u32()?, r.u32()?, r.bool()?);
        st.halted = self.bus.restore(r, &self.cfg)?;
        Ok(())
    }

    fn config_written(&mut self) {
        match self.bus.written(&self.cfg) {
            // The lock waits for what is going into or out of memory.
            Turn::Halt => self.sh.st.lock().unwrap().halted = true,
            Turn::GoOn => self.go_on(),
            Turn::Same => {}
        }
    }

    fn config(&mut self) -> &mut PciConfig {
        &mut self.cfg
    }

    fn bar_read(&mut self, bar: usize, off: u64, size: usize) -> u64 {
        if bar == 2 {
            // I/O window: IOADDR at 0, IODATA at 4.
            return if off & 4 == 0 { self.io_addr as u64 } else { self.reg_read(self.io_addr as u64, 4) };
        }
        self.reg_read(off, size)
    }

    fn bar_write(&mut self, bar: usize, off: u64, size: usize, val: u64) {
        if bar == 2 {
            if off & 4 == 0 {
                self.io_addr = val as u32;
            } else {
                self.reg_write(self.io_addr as u64, size, val);
            }
            return;
        }
        self.reg_write(off, size, val);
    }
}

impl E1000 {
    /// Take up the rings again, which were left as they were.
    fn go_on(&mut self) {
        self.sh.st.lock().unwrap().halted = false;
        self.transmit();
        self.sh.cv.notify_all();
    }

    /// Send what is in the ring: what one turn leaves there goes on, a turn at a time, each out of memory before
    /// the next.
    fn transmit(&mut self) {
        let mut first = true;
        loop {
            let (frames, more) = {
                let mut st = self.sh.st.lock().unwrap();
                if first {
                    st.offload = self.nat.switched();
                }
                let frames = st.process_tx();
                let more = (first || !frames.is_empty()) && st.reg(TDH) != st.reg(TDT);
                (frames, more)
            };
            for f in frames {
                self.nat.from_guest(&f);
            }
            if !more {
                break;
            }
            first = false;
        }
    }

    fn reg_read(&mut self, off: u64, size: usize) -> u64 {
        let mut st = self.sh.st.lock().unwrap();
        let o = (off & !3) as usize;
        if o >= 0x20000 {
            return 0;
        }
        let v = match o {
            // Full duplex, link up and 1000 Mbit/s, + PCI-X mode, 133 MHz, 64-bit bus: lets the driver use 64-bit DMA.
            STATUS => (0x83 | 1 << 13 | 0b10 << 14 | 1 << 16) & if st.unplugged { !2 } else { !0 },
            EECD => st.eeprom.read(),
            ICR => {
                let v = st.icr;
                st.icr = 0;
                st.update_irq();
                v
            }
            IMS => st.ims,
            _ => st.reg(o),
        };
        let shifted = (v as u64) >> ((off & 3) * 8);
        if size >= 4 {
            shifted
        } else {
            shifted & ((1u64 << (size * 8)) - 1)
        }
    }

    fn reg_write(&mut self, off: u64, _size: usize, val: u64) {
        let o = off as usize;
        let v = val as u32;
        if o >= 0x20000 || o & 3 != 0 {
            return;
        }
        // A move of a tail is a doorbell.
        if matches!(o, TDT | RDT) && self.bus.rung() {
            self.go_on();
        }
        let mut st = self.sh.st.lock().unwrap();
        match o {
            CTRL => {
                if v & (1 << 26) != 0 {
                    st.reset();
                    st.halted = self.bus.reset(&self.cfg);
                } else {
                    st.set_reg(CTRL, v);
                }
            }
            EECD => st.eeprom.write(v),
            MDIC => st.mdic(v),
            ICS => {
                st.icr |= v;
                st.update_irq();
            }
            IMS => {
                st.ims |= v;
                st.update_irq();
            }
            IMC => {
                st.ims &= !v;
                st.update_irq();
            }
            RDT => {
                st.set_reg(RDT, v);
                self.sh.cv.notify_all();
            }
            TDT => {
                st.set_reg(TDT, v);
                drop(st);
                self.transmit();
            }
            RCTL => {
                st.set_reg(RCTL, v);
                self.sh.cv.notify_all();
            }
            _ => st.set_reg(o, v),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_is_pinned() {
        use crate::pci::saved::{halted, pinned};
        let mut card = E1000::new(Arc::new(GuestRam::new(0x4000_0000, 1 << 16)), 40, [2, 0, 0, 0, 0, 1]);
        card.io_addr = 1;
        {
            let mut st = card.sh.st.lock().unwrap();
            st.regs.iter_mut().zip(2..).for_each(|(v, n)| *v = n);
            st.phy.iter_mut().zip(3..).for_each(|(v, n)| *v = n);
            st.eeprom = Eeprom { words: [4; 64], bits_in: 5, val_in: 6, out: 7, bits_out: 8, eecd: 9 };
            (st.icr, st.ims, st.irq_level) = (10, 11, true);
        }
        let mut save = |pin| {
            let mut w = Writer::default();
            card.save(&mut w).unwrap();
            pinned("the Intel network card", &w.0, pin);
            card.bus = halted();
        };
        save((131295, 0x85f9_c0ea_98d2_64f3));
        save((131296, 0x79c7_c0a1_ad81_8736));
    }

    #[test]
    fn eeprom_checksum_and_mac() {
        let e = Eeprom::new([0x00, 0x1b, 0x21, 0x3a, 0x5c, 0x7e]);
        let sum = e.words.iter().fold(0u16, |a, &b| a.wrapping_add(b));
        assert_eq!(sum, 0xbaba);
        assert_eq!(e.words[0], 0x1b00);
    }

    /// Drive the Microwire protocol the way the Linux driver does and read word 1 (MAC bytes 2..3).
    #[test]
    fn eeprom_microwire_read() {
        let mut e = Eeprom::new([0x00, 0x1b, 0x21, 0x3a, 0x5c, 0x7e]);
        e.write(EECD_REQ);
        e.write(EECD_REQ | EECD_CS);
        let shift = |e: &mut Eeprom, bits: u32, n: u32| {
            for i in (0..n).rev() {
                let di = if (bits >> i) & 1 != 0 { EECD_DI } else { 0 };
                e.write(EECD_REQ | EECD_CS | di);
                e.write(EECD_REQ | EECD_CS | di | EECD_SK);
                e.write(EECD_REQ | EECD_CS | di);
            }
        };
        shift(&mut e, 0x6, 3);
        shift(&mut e, 1, 6);
        let mut data = 0u16;
        for _ in 0..16 {
            e.write(EECD_REQ | EECD_CS | EECD_SK);
            data = (data << 1) | ((e.read() & EECD_DO != 0) as u16);
            e.write(EECD_REQ | EECD_CS);
        }
        assert_eq!(data, 0x3a21);
    }

    #[test]
    fn survives_anything_the_guest_does() {
        use crate::fuzz::Rng;
        for seed in 0..2000 {
            let mut rng = Rng::new(seed);
            let mac = [0x00, 0x1b, 0x21, 0x3a, 0x5c, 0x7e];
            let mut st = State {
                ram: rng.ram(),
                intid: 40,
                mac,
                regs: vec![0; 0x20000 / 4],
                phy: [0; 32],
                eeprom: Eeprom::new(mac),
                icr: 0,
                ims: 0, // masked, so that no interrupt is raised outside a VM
                irq_level: false,
                frozen: false,
                halted: false,
                unplugged: false,
                offload: true,
                context: Default::default(),
            };
            for _ in 0..50 {
                for reg in [RCTL, RDBAL, RDBAH, RDLEN, RDH, RDT, TDBAL, TDBAH, TDLEN, TDH, TDT] {
                    if rng.below(4) == 0 {
                        let v = if reg == RDBAH || reg == TDBAH { rng.below(8).saturating_sub(6) } else { rng.value() };
                        st.set_reg(reg, v as u32);
                    }
                }
                let n = rng.below(4096) as usize;
                st.try_receive(&rng.bytes(n));
                st.process_tx();
                st.mdic(rng.value() as u32);
                st.eeprom.write(rng.value() as u32);
            }
        }
    }

    /// One write of the tail over a ring of long descriptors must not gather the whole ring at once.
    #[test]
    fn a_ring_of_long_frames_is_taken_a_turn_at_a_time() {
        use crate::fuzz::BASE;
        let mac = [0x00, 0x1b, 0x21, 0x3a, 0x5c, 0x7e];
        let ram = Arc::new(GuestRam::new(BASE, 2 << 20));
        let count = 65528u32;
        let data = BASE + (1 << 20) + (512 << 10);
        for i in 0..count as u64 {
            let mut d = [0u8; 16];
            d[0..8].copy_from_slice(&data.to_le_bytes());
            // Extended data descriptor: DEXT, type 1, 256 KiB long, EOP.
            let dw2 = (0x21u32 << 24) | (1 << 20) | (MAX_TX as u32);
            d[8..12].copy_from_slice(&dw2.to_le_bytes());
            ram.write(BASE + i * 16, &d);
        }
        let mut st = State {
            ram,
            intid: 40,
            mac,
            regs: vec![0; 0x20000 / 4],
            phy: [0; 32],
            eeprom: Eeprom::new(mac),
            icr: 0,
            ims: 0,
            irq_level: false,
            frozen: false,
            halted: false,
            unplugged: false,
            offload: false,
            context: Default::default(),
        };
        st.set_reg(TDBAL, BASE as u32);
        st.set_reg(TDBAH, (BASE >> 32) as u32);
        st.set_reg(TDLEN, count * 16);
        st.set_reg(TDT, count - 1);
        let mut turns = 0;
        let mut total = 0;
        while st.reg(TDH) != st.reg(TDT) {
            let frames = st.process_tx();
            let bytes: usize = frames.iter().map(Vec::len).sum();
            assert!(bytes <= TX_PASS + MAX_TX, "a turn gathered {bytes} bytes");
            assert!(bytes > 0);
            total += bytes;
            turns += 1;
        }
        assert!(turns > 1000);
        assert_eq!(total, (count as usize - 1) * MAX_TX);
    }

    /// A context descriptor and a frame of data to be segmented, as Linux puts them in the ring.
    #[test]
    fn what_goes_to_another_machine_is_cut_and_summed_by_the_card() {
        use crate::fuzz::BASE;
        let mac = [2, 0, 0, 0, 0, 1];
        let ram = Arc::new(GuestRam::new(BASE, 1 << 20));
        let mut context = [0u8; 16];
        context[..6].copy_from_slice(&[14, 24, 33, 0, 34, 50]);
        context[11] = 0x27; // DEXT, TSE, IPv4, TCP
        context[13] = 54;
        context[14..].copy_from_slice(&1460u16.to_le_bytes());
        ram.write(BASE, &context);
        let data = BASE + (1 << 16);
        let length = 54 + 3000;
        let mut d = [0u8; 16];
        d[..8].copy_from_slice(&data.to_le_bytes());
        // EOP, TSE and DEXT; a data descriptor; both checksums asked for.
        d[8..12].copy_from_slice(&((0x25u32 << 24) | (1 << 20) | length).to_le_bytes());
        d[13] = 3;
        ram.write(BASE + 16, &d);
        let send = |offload: bool| {
            let mut st = State {
                ram: ram.clone(),
                intid: 40,
                mac,
                regs: vec![0; 0x20000 / 4],
                phy: [0; 32],
                eeprom: Eeprom::new(mac),
                icr: 0,
                ims: 0,
                irq_level: false,
                frozen: false,
                halted: false,
                unplugged: false,
                offload,
                context: Default::default(),
            };
            st.set_reg(TDBAL, BASE as u32);
            st.set_reg(TDBAH, (BASE >> 32) as u32);
            st.set_reg(TDLEN, 128);
            st.set_reg(TDT, 2);
            st.process_tx().iter().map(Vec::len).collect::<Vec<_>>()
        };
        // The NAT takes the frame as the guest wrote it.
        assert_eq!(send(false), [3054]);
        assert_eq!(send(true), [1514, 1514, 134]);
    }

    /// With Bus Master cleared the card sends and receives nothing, and what was put in its ring waits.
    #[test]
    fn stops_when_the_guest_clears_bus_master() {
        use crate::fuzz::BASE;
        use crate::pci::driver::{bus_master, measure_bars};
        let mac = [2, 0, 0, 0, 0, 1];
        let ram = Arc::new(GuestRam::new(BASE, 1 << 20));
        let (tx, rx, data) = (BASE, BASE + 0x1000, BASE + 0x1_0000);
        let write = |card: &mut E1000, reg: usize, v: u64| card.bar_write(0, reg as u64, 4, v);
        let set_up = |card: &mut E1000| {
            write(card, TDBAL, tx & 0xffff_ffff);
            write(card, TDBAH, tx >> 32);
            write(card, TDLEN, 256);
            write(card, RDBAL, rx & 0xffff_ffff);
            write(card, RDBAH, rx >> 32);
            write(card, RDLEN, 256);
            write(card, RDT, 15);
            write(card, RCTL, 1 << 1);
        };
        // A frame of 60 bytes in place `i` of the ring, to be reported when sent, and the tail moved past it.
        let send = |card: &mut E1000, i: u64| {
            let mut d = [0u8; 16];
            d[..8].copy_from_slice(&data.to_le_bytes());
            d[8..12].copy_from_slice(&((0x09u32 << 24) | 60).to_le_bytes());
            ram.write(tx + i * 16, &d);
            write(card, TDT, i + 1);
        };
        let sent = |i: u64| {
            let mut status = [0];
            ram.read(tx + i * 16 + 12, &mut status);
            status[0] & 1 != 0
        };
        let receive = |card: &E1000| {
            let mut st = card.sh.st.lock().unwrap();
            assert!(st.try_receive(&[0xaa; 60]));
            st.reg(RDH)
        };
        for i in 0..16u64 {
            ram.write(rx + i * 16, &data.to_le_bytes());
        }

        let mut card = E1000::new(ram.clone(), 40, mac);
        bus_master(&mut card, true);
        set_up(&mut card);
        send(&mut card, 0);
        assert!(sent(0));
        assert_eq!(receive(&card), 1);

        bus_master(&mut card, false);
        send(&mut card, 1);
        assert!(!sent(1), "a frame was sent with Bus Master cleared");
        ram.write(data, &[0; 64]);
        assert_eq!(receive(&card), 1, "a frame was received with Bus Master cleared");
        let mut left = [1; 64];
        ram.read(data, &mut left);
        assert_eq!(left, [0; 64]);
        bus_master(&mut card, true);
        assert!(sent(1), "what waited was not sent once the bit was set again");

        // It is so in a machine that is suspended then, and in the one that wakes.
        bus_master(&mut card, false);
        send(&mut card, 2);
        card.freeze();
        let mut w = Writer::default();
        card.save(&mut w).unwrap();
        let mut card = E1000::new(ram.clone(), 40, mac);
        bus_master(&mut card, false);
        let mut r = Reader::new(&w.0);
        card.restore(&mut r).unwrap();
        r.finish().unwrap();
        card.thaw();
        assert!(!sent(2));
        assert_eq!(receive(&card), 1);
        bus_master(&mut card, true);
        assert!(sent(2));

        // Another system (kexec) sets the bit before it resets the card: the ring of the one before is left alone,
        // until the reset or a move of the tail.
        bus_master(&mut card, false);
        send(&mut card, 3);
        measure_bars(&mut card);
        bus_master(&mut card, true);
        assert!(!sent(3), "the ring of the system before was taken up again");
        write(&mut card, TDT, 4);
        assert!(sent(3));

        // Reset with the bit off, it waits for the bit all the same.
        bus_master(&mut card, false);
        write(&mut card, CTRL, 1 << 26);
        set_up(&mut card);
        send(&mut card, 0);
        ram.write(tx + 12, &[0]);
        write(&mut card, TDT, 1);
        assert!(!sent(0), "a frame was sent with Bus Master cleared, after a reset");
        bus_master(&mut card, true);
        assert!(sent(0));
    }

    #[test]
    fn only_tcp_over_ipv4_is_reported_as_checked() {
        let mut frame = [0u8; 54];
        frame[12..14].copy_from_slice(&[0x08, 0x00]);
        frame[23] = 6;
        assert_eq!(checksums_checked(&frame), RXD_IPCS | RXD_TCPCS);
        frame[23] = 17;
        assert_eq!(checksums_checked(&frame), 0);
        assert_eq!(checksums_checked(&frame[..13]), 0);
    }
}
