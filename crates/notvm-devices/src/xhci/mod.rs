//! xHCI host controller (Intel Panther Point identity) with a virtual HID keyboard and mouse on
//! its USB 2.0 root-hub ports, which are followed by USB 3 ports. Linux and Windows both ship inbox drivers for this.
//!
//! Real devices of the host can be attached to the other ports (see [`host`]).
pub mod host;
pub mod usb;

use crate::pci::{BusMaster, PciConfig, PciFunction, Turn};
use host::{HostDevice, Speed, Worker};
use notvm_core::mem::GuestRam;
use notvm_core::state::{damaged, Reader, Writer};
use notvm_hv::Gic;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use usb::{Contact, HidDevice, Kind, PadState, MEDIA_DCI};

const OP: u64 = 0x20;
const DB: u64 = 0x1000;
const RT: u64 = 0x2000;
const XCAP: u64 = 0x3000;
const PORT0: u64 = OP + 0x400;
/// Root-hub ports: the USB 2 ones come first.
const USB2_PORTS: usize = 6;
const USB3_PORTS: usize = 4;
pub const NPORTS: usize = USB2_PORTS + USB3_PORTS;
const NSLOTS: usize = 16;
/// The sizes of a device context and an input context, of 32-byte contexts.
const DEVICE_CONTEXT: usize = 32 * 32;
const INPUT_CONTEXT: usize = 33 * 32;

const TRB_NORMAL: u32 = 1;
const TRB_SETUP: u32 = 2;
const TRB_DATA: u32 = 3;
const TRB_STATUS: u32 = 4;
const TRB_LINK: u32 = 6;
/// The most entries of a ring handled at one ringing of its doorbell.
const RING_MOST: usize = 1 << 16;
const TRB_EVDATA: u32 = 7;
const EV_TRANSFER: u32 = 32;
const EV_CMD: u32 = 33;
const EV_PORT: u32 = 34;

const CC_SUCCESS: u32 = 1;
const CC_TRB_ERROR: u32 = 5;
const CC_STALL: u32 = 6;
const CC_SHORT: u32 = 13;
const CC_NO_SLOTS: u32 = 9;
const CC_SLOT_NOT_ENABLED: u32 = 11;
const CC_USB_TRANSACTION: u32 = 4;

#[derive(Clone, Copy, Default)]
struct Ring {
    deq: u64,
    cycle: bool,
    valid: bool,
}

#[derive(Clone, Default)]
struct Slot {
    enabled: bool,
    port: usize,
    eps: [Ring; 32],
    res: Option<Result<Vec<u8>, ()>>,
    /// Its device was pulled out, and whatever is in the port now is not it.
    gone: bool,
}

/// What is plugged into a port.
enum Attached {
    Hid(HidDevice),
    Host(Arc<dyn HostDevice>),
}

#[derive(Clone, Copy, Default)]
struct Port {
    ccs: bool,
    ped: bool,
    pls: u32,
    pp: bool,
    csc: bool,
    prc: bool,
    /// xHCI protocol speed ID of what is plugged in: 1 full, 2 low, 3 high, 4 super.
    speed: u32,
}

impl Port {
    fn portsc(&self) -> u32 {
        (self.ccs as u32)
            | (self.ped as u32) << 1
            | self.pls << 5
            | (self.pp as u32) << 9
            | if self.ccs { self.speed << 10 } else { 0 }
            | (self.csc as u32) << 17
            | (self.prc as u32) << 21
    }
}

struct Inner {
    ram: Arc<GuestRam>,
    /// The machine is being saved: input waits in the devices' queues, out of the guest's sight.
    frozen: bool,
    /// Bus Master has been cleared (see [`BusMaster`]): no ring is read, and nothing is written to the guest's memory.
    halted: bool,
    irq: Box<dyn Fn(bool) + Send>,
    line: bool,
    usbcmd: u32,
    usbsts: u32,
    dnctrl: u32,
    config: u32,
    cmd_deq: u64,
    cmd_cycle: bool,
    dcbaap: u64,
    iman: u32,
    imod: u32,
    erstsz: u32,
    erstba: u64,
    erdp: u64,
    er_dirty: bool,
    er_segs: Vec<(u64, u32)>,
    er_seg: usize,
    er_idx: u32,
    er_pcs: bool,
    ports: [Port; NPORTS],
    devs: [Option<Attached>; NPORTS],
    slots: Vec<Slot>,
    /// Threads serving endpoints of host devices, by slot and endpoint.
    workers: HashMap<(usize, usize), Worker>,
    me: std::sync::Weak<Mutex<Inner>>,
    /// Transfers on host devices being made right now.
    busy: usize,
    /// The bytes those hold.
    in_hand: usize,
    /// How many threads there are, with those that have yet to notice that their endpoint is gone.
    threads: usize,
    /// Endpoints whose transfer waits for another to end, as there was no thread or no room for it.
    owed: BTreeSet<(usize, usize)>,
    /// Ports whose devices changed over a suspend, and the guest is yet to be told.
    replugged: Vec<usize>,
    /// The port of the mouse beside a tablet: a port that was free when the tablet was given.
    companion: Option<usize>,
    /// Who is given the keyboard's keys first, and may keep them from the guest (see [`XhciInput::tap_keys`]).
    key_tap: Option<KeyTap>,
}

/// Called with each key (its USB usage code, and whether it went down); true keeps it from the guest.
pub type KeyTap = Arc<dyn Fn(u8, bool) -> bool + Send + Sync>;

/// A speed as the port status register has it.
fn portsc_speed(speed: Speed) -> u32 {
    match speed {
        Speed::Full => 1,
        Speed::Low => 2,
        Speed::High => 3,
        Speed::Super => 4,
    }
}

impl Inner {
    fn new(ram: Arc<GuestRam>, irq: Box<dyn Fn(bool) + Send>) -> Inner {
        let mut s = Inner {
            ram,
            frozen: false,
            halted: false,
            irq,
            line: false,
            usbcmd: 0,
            usbsts: 0,
            dnctrl: 0,
            config: 0,
            cmd_deq: 0,
            cmd_cycle: true,
            dcbaap: 0,
            iman: 0,
            imod: 0,
            erstsz: 0,
            erstba: 0,
            erdp: 0,
            er_dirty: false,
            er_segs: Vec::new(),
            er_seg: 0,
            er_idx: 0,
            er_pcs: true,
            ports: [Port::default(); NPORTS],
            devs: std::array::from_fn(|port| match port {
                0 => Some(Attached::Hid(HidDevice::new(Kind::Keyboard))),
                1 => Some(Attached::Hid(HidDevice::new(Kind::Mouse))),
                _ => None,
            }),
            slots: vec![Slot::default(); NSLOTS + 1],
            workers: HashMap::new(),
            me: std::sync::Weak::new(),
            busy: 0,
            in_hand: 0,
            threads: 0,
            owed: BTreeSet::new(),
            replugged: Vec::new(),
            companion: None,
            key_tap: None,
        };
        s.reset();
        s
    }

    fn reset(&mut self) {
        self.usbcmd = 0;
        self.usbsts = 0;
        self.dnctrl = 0;
        self.config = 0;
        self.cmd_deq = 0;
        self.cmd_cycle = true;
        self.dcbaap = 0;
        self.iman = 0;
        self.imod = 0x1f4;
        self.erstsz = 0;
        self.erstba = 0;
        self.erdp = 0;
        self.er_dirty = false;
        self.er_segs.clear();
        self.slots = vec![Slot::default(); NSLOTS + 1];
        self.workers.clear();
        self.owed.clear();
        for d in self.devs.iter_mut() {
            if let Some(Attached::Hid(hid)) = d {
                hid.reset();
            }
        }
        for (p, d) in self.ports.iter_mut().zip(self.devs.iter()) {
            let c = d.is_some();
            let speed = match d {
                Some(Attached::Host(h)) => portsc_speed(h.speed()),
                _ => 3,
            };
            // A USB 3 link comes up by itself; a USB 2 port waits for the guest to reset it.
            let pls = match (c, speed) {
                (false, _) => 5,
                (true, 4) => 0,
                (true, _) => 7,
            };
            *p = Port { ccs: c, ped: c && speed == 4, pls, pp: true, csc: c, prc: false, speed };
        }
        self.update_irq();
    }

    /// The controller as the guest set it up, and what is plugged into it.
    fn save(&self, w: &mut Writer) -> Result<(), String> {
        for v in [self.usbcmd, self.usbsts, self.dnctrl, self.config, self.iman, self.imod, self.erstsz] {
            w.u32(v);
        }
        for v in [self.cmd_deq, self.dcbaap, self.erstba, self.erdp] {
            w.u64(v);
        }
        w.bool(self.line);
        w.bool(self.cmd_cycle);
        w.bool(self.er_dirty);
        w.u32(self.er_segs.len() as u32);
        for &(base, size) in &self.er_segs {
            w.u64(base);
            w.u32(size);
        }
        w.u64(self.er_seg as u64);
        w.u32(self.er_idx);
        w.bool(self.er_pcs);
        for p in &self.ports {
            [p.ccs, p.ped, p.pp, p.csc, p.prc].iter().for_each(|&b| w.bool(b));
            w.u32(p.pls);
            w.u32(p.speed);
        }
        for slot in &self.slots {
            w.bool(slot.enabled);
            w.u64(slot.port as u64);
            for ring in &slot.eps {
                w.u64(ring.deq);
                w.bool(ring.cycle);
                w.bool(ring.valid);
            }
            // The answer to a control request whose status stage has not come yet.
            w.u8(match &slot.res {
                None => 0,
                Some(Ok(_)) => 1,
                Some(Err(())) => 2,
            });
            if let Some(Ok(data)) = &slot.res {
                w.bytes(data);
            }
        }
        for device in &self.devs {
            match device {
                None => w.u8(0),
                Some(Attached::Hid(hid)) => {
                    w.u8(1);
                    hid.save(w);
                }
                Some(Attached::Host(host)) => match host.save() {
                    Some(state) => {
                        w.u8(2);
                        w.bytes(&state);
                    }
                    None => w.u8(3),
                },
            }
        }
        Ok(())
    }

    fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        for v in [
            &mut self.usbcmd,
            &mut self.usbsts,
            &mut self.dnctrl,
            &mut self.config,
            &mut self.iman,
            &mut self.imod,
            &mut self.erstsz,
        ] {
            *v = r.u32()?;
        }
        for v in [&mut self.cmd_deq, &mut self.dcbaap, &mut self.erstba, &mut self.erdp] {
            *v = r.u64()?;
        }
        self.line = r.bool()?;
        self.cmd_cycle = r.bool()?;
        self.er_dirty = r.bool()?;
        self.er_segs = (0..r.u32()?).map(|_| Ok((r.u64()?, r.u32()?))).collect::<Result<_, String>>()?;
        self.er_seg = r.u64()? as usize;
        self.er_idx = r.u32()?;
        self.er_pcs = r.bool()?;
        for p in &mut self.ports {
            (p.ccs, p.ped, p.pp, p.csc, p.prc) = (r.bool()?, r.bool()?, r.bool()?, r.bool()?, r.bool()?);
            p.pls = r.u32()?;
            p.speed = r.u32()?;
        }
        for slot in &mut self.slots {
            slot.enabled = r.bool()?;
            slot.port = r.u64()? as usize;
            if slot.port >= NPORTS {
                return Err(damaged());
            }
            for ring in &mut slot.eps {
                ring.deq = r.u64()?;
                ring.cycle = r.bool()?;
                ring.valid = r.bool()?;
            }
            slot.res = match r.u8()? {
                0 => None,
                1 => Some(Ok(r.bytes()?.to_vec())),
                2 => Some(Err(())),
                _ => return Err(damaged()),
            };
        }
        self.replugged.clear();
        for port in 0..NPORTS {
            // Whether the guest is to see what is in the port as newly plugged in, or gone.
            let changed = match (r.u8()?, &mut self.devs[port]) {
                (0, None) => false,
                (1, Some(Attached::Hid(hid))) => {
                    hid.restore(r)?;
                    false
                }
                (2, device) => {
                    let state = r.bytes()?;
                    match device {
                        Some(Attached::Host(host)) => host.restore(state).is_err(),
                        _ => true,
                    }
                }
                (3, _) => true,
                (0, Some(Attached::Host(_))) => true,
                // Suspended before a tablet had a mouse beside it: it is there, but nobody has plugged it in.
                (0, Some(Attached::Hid(_))) if self.companion == Some(port) => false,
                _ => return Err("the machine was suspended with other USB devices".into()),
            };
            if changed {
                self.replug(port);
            }
        }
        Ok(())
    }

    /// Show the guest that the device in `port` is gone, or that there is another one. It hears of it on `thaw`.
    fn replug(&mut self, port: usize) {
        let speed = match &self.devs[port] {
            Some(Attached::Host(h)) => Some(portsc_speed(h.speed())),
            _ => None,
        };
        self.connect(port, speed);
        self.replugged.push(port);
    }

    /// The port as it is when something (of this speed) has just been plugged into it, or pulled out of it.
    fn connect(&mut self, port: usize, speed: Option<u32>) {
        let c = speed.is_some();
        let speed = speed.unwrap_or(self.ports[port].speed);
        // As on a reset of the controller: a USB 3 link comes up by itself, a USB 2 port waits to be reset.
        let pls = match (c, speed) {
            (false, _) => 5,
            (true, 4) => 0,
            (true, _) => 7,
        };
        self.ports[port] = Port { ccs: c, ped: c && speed == 4, pls, pp: true, csc: true, prc: false, speed };
    }

    /// Plug a device into a free port while the guest runs.
    fn plug(&mut self, device: Arc<dyn HostDevice>) -> Result<(), String> {
        if self.frozen {
            return Err("the machine is being saved".into());
        }
        if let Some((volume, file, _)) = device.image() {
            if self.port_of(volume, file).is_some() {
                return Err("that file is already attached".into());
            }
        }
        let speed = device.speed();
        let mut ports = if speed == Speed::Super { USB2_PORTS..NPORTS } else { 0..USB2_PORTS };
        let port = ports.find(|&p| self.devs[p].is_none()).ok_or("no USB port is free")?;
        self.devs[port] = Some(Attached::Host(device));
        self.connect(port, Some(portsc_speed(speed)));
        self.tell(port);
        Ok(())
    }

    fn port_of(&self, volume: u64, file: u64) -> Option<usize> {
        self.devs.iter().position(
            |d| matches!(d, Some(Attached::Host(h)) if h.image().is_some_and(|i| (i.0, i.1) == (volume, file))),
        )
    }

    /// Pull out the drive made from this file, while the guest runs.
    fn unplug(&mut self, volume: u64, file: u64) -> Result<(), String> {
        if self.frozen {
            return Err("the machine is being saved".into());
        }
        let port = self.port_of(volume, file).ok_or("that file is not attached")?;
        self.devs[port] = None;
        self.connect(port, None);
        for slot in 1..=NSLOTS {
            if !self.slots[slot].enabled || self.slots[slot].port != port {
                continue;
            }
            self.slots[slot].gone = true;
            // What is in hand is given up, and made again to fail.
            for dci in 1..32 {
                self.cancel(slot, dci);
                if self.slots[slot].eps[dci].valid {
                    self.wake(slot, dci);
                }
            }
        }
        self.tell(port);
        Ok(())
    }

    /// Tell a running guest that `port` changed. One that has not started the controller finds out when it looks.
    fn tell(&mut self, port: usize) {
        if self.usbcmd & 1 != 0 {
            self.port_event(port);
        }
    }

    // --- guest memory helpers (bounds-checked: the guest controls every address) ---
    fn mread(&self, a: u64, out: &mut [u8]) -> bool {
        if self.ram.contains(a, out.len()) {
            self.ram.read(a, out);
            true
        } else {
            false
        }
    }
    fn mwrite(&self, a: u64, d: &[u8]) {
        if self.ram.contains(a, d.len()) {
            self.ram.write(a, d);
        }
    }
    fn mread32(&self, a: u64) -> u32 {
        let mut b = [0u8; 4];
        self.mread(a, &mut b);
        u32::from_le_bytes(b)
    }
    fn mread64(&self, a: u64) -> u64 {
        let mut b = [0u8; 8];
        self.mread(a, &mut b);
        u64::from_le_bytes(b)
    }
    fn mwrite32(&self, a: u64, v: u32) {
        self.mwrite(a, &v.to_le_bytes());
    }

    fn update_irq(&mut self) {
        let level = self.iman & 3 == 3 && self.usbcmd & 4 != 0;
        if level != self.line {
            self.line = level;
            (self.irq)(level);
        }
    }

    // --- event ring ---
    fn post_event(&mut self, param: u64, status: u32, control: u32) {
        if self.erstsz == 0 {
            return;
        }
        if self.er_dirty {
            self.er_dirty = false;
            self.er_segs = (0..self.erstsz as u64)
                .map(|i| {
                    let e = self.erstba.wrapping_add(i * 16);
                    (self.mread64(e) & !0x3f, self.mread32(e.wrapping_add(8)) & 0xffff)
                })
                .collect();
            self.er_seg = 0;
            self.er_idx = 0;
            self.er_pcs = true;
        }
        let Some(&(base, size)) = self.er_segs.get(self.er_seg) else { return };
        if size == 0 {
            return;
        }
        let a = base.wrapping_add(self.er_idx as u64 * 16);
        let mut t = [0u8; 16];
        t[0..8].copy_from_slice(&param.to_le_bytes());
        t[8..12].copy_from_slice(&status.to_le_bytes());
        t[12..16].copy_from_slice(&(control | self.er_pcs as u32).to_le_bytes());
        // The word with the cycle bit last: the guest takes the event for new by it.
        if self.ram.contains(a, 16) {
            self.ram.write(a, &t[..12]);
            self.ram.publish(a + 12, &t[12..]);
        }
        self.er_idx += 1;
        if self.er_idx >= size {
            self.er_idx = 0;
            self.er_seg += 1;
            if self.er_seg >= self.er_segs.len() {
                self.er_seg = 0;
                self.er_pcs = !self.er_pcs;
            }
        }
        self.iman |= 1;
        self.usbsts |= 1 << 3;
        self.update_irq();
    }

    /// Not while halted: the port keeps its change bits, by which the guest hears of it in [`Inner::go_on`].
    fn port_event(&mut self, n: usize) {
        if self.halted {
            return;
        }
        self.usbsts |= 1 << 4;
        self.post_event(((n as u64) + 1) << 24, CC_SUCCESS << 24, EV_PORT << 10);
    }

    // --- rings ---
    fn fetch(&self, ring: &mut Ring) -> Option<(u64, [u32; 4])> {
        for _ in 0..64 {
            let mut b = [0u8; 16];
            if !self.mread(ring.deq, &mut b) {
                return None;
            }
            let d = [
                u32::from_le_bytes(b[0..4].try_into().unwrap()),
                u32::from_le_bytes(b[4..8].try_into().unwrap()),
                u32::from_le_bytes(b[8..12].try_into().unwrap()),
                u32::from_le_bytes(b[12..16].try_into().unwrap()),
            ];
            if (d[3] & 1 != 0) != ring.cycle {
                return None;
            }
            if (d[3] >> 10) & 63 == TRB_LINK {
                if d[3] & 2 != 0 {
                    ring.cycle = !ring.cycle;
                }
                ring.deq = (d[0] as u64 | (d[1] as u64) << 32) & !0xf;
                continue;
            }
            return Some((ring.deq, d));
        }
        None
    }

    // --- commands ---
    fn run_commands(&mut self) {
        if self.usbcmd & 1 == 0 {
            return;
        }
        // No more than any ring a driver makes holds: one linked back on itself would otherwise be walked for ever,
        // with the controller locked.
        for _ in 0..RING_MOST {
            let mut ring = Ring { deq: self.cmd_deq, cycle: self.cmd_cycle, valid: true };
            let found = self.fetch(&mut ring);
            let Some((addr, d)) = found else {
                self.cmd_deq = ring.deq;
                self.cmd_cycle = ring.cycle;
                break;
            };
            ring.deq += 16;
            self.cmd_deq = ring.deq;
            self.cmd_cycle = ring.cycle;
            let (code, slot) = self.exec_command((d[3] >> 10) & 63, &d, (d[3] >> 24) as usize);
            self.post_event(addr, code << 24, EV_CMD << 10 | (slot as u32) << 24);
        }
    }

    /// The slot's output device context, or 0 if it is not all in memory: the guest chooses where it is, and the
    /// places of its parts are added to that.
    fn out_ctx(&self, slot: usize) -> u64 {
        let out = self.mread64(self.dcbaap.wrapping_add(8 * slot as u64)) & !0x3f;
        if self.ram.contains(out, DEVICE_CONTEXT) {
            out
        } else {
            0
        }
    }

    fn exec_command(&mut self, ty: u32, d: &[u32; 4], slot: usize) -> (u32, usize) {
        let param = d[0] as u64 | (d[1] as u64) << 32;
        match ty {
            23 => return (CC_SUCCESS, 0),
            9 => {
                return match (1..=NSLOTS).find(|&s| !self.slots[s].enabled) {
                    Some(s) => {
                        self.slots[s] = Slot { enabled: true, ..Default::default() };
                        (CC_SUCCESS, s)
                    }
                    None => (CC_NO_SLOTS, 0),
                };
            }
            _ => {}
        }
        if slot == 0 || slot > NSLOTS || !self.slots[slot].enabled {
            return (CC_SLOT_NOT_ENABLED, slot);
        }
        let inp = param & !0xf;
        // Configure Endpoint with Deconfigure set ignores the input context, and FreeBSD passes 0 for it.
        let needs_input = ty == 11 || ty == 13 || (ty == 12 && d[3] >> 9 & 1 == 0);
        if needs_input && !self.ram.contains(inp, INPUT_CONTEXT) {
            return (CC_TRB_ERROR, slot);
        }
        let out = self.out_ctx(slot);
        let code = match ty {
            10 => {
                self.retire(slot);
                self.slots[slot] = Slot::default();
                CC_SUCCESS
            }
            11 => {
                // Address Device
                let bsr = d[3] >> 9 & 1 != 0;
                let mut sctx = [0u32; 8];
                let mut ep0 = [0u32; 8];
                for i in 0..8 {
                    sctx[i] = self.mread32(inp + 0x20 + 4 * i as u64);
                    ep0[i] = self.mread32(inp + 0x40 + 4 * i as u64);
                }
                let port = ((sctx[1] >> 16) & 0xff) as usize;
                if out == 0 || port == 0 || port > NPORTS || self.devs[port - 1].is_none() {
                    CC_USB_TRANSACTION
                } else {
                    let (addr, state) = if bsr { (0, 1) } else { (slot as u32, 2) };
                    sctx[3] = (sctx[3] & 0x07ff_ff00) | addr | state << 27;
                    ep0[0] = (ep0[0] & !7) | 1;
                    for i in 0..8 {
                        self.mwrite32(out + 4 * i as u64, sctx[i]);
                        self.mwrite32(out + 0x20 + 4 * i as u64, ep0[i]);
                    }
                    self.slots[slot].port = port - 1;
                    self.slots[slot].gone = false;
                    self.slots[slot].eps[1] = Ring {
                        deq: (ep0[2] as u64 | (ep0[3] as u64) << 32) & !0xf,
                        cycle: ep0[2] & 1 != 0,
                        valid: true,
                    };
                    CC_SUCCESS
                }
            }
            12 => {
                // Configure Endpoint
                let (drop, add) = (self.mread32(inp), self.mread32(inp + 4));
                if out == 0 {
                    CC_TRB_ERROR
                } else if d[3] >> 9 & 1 != 0 {
                    for dci in 2..32 {
                        self.cancel(slot, dci);
                    }
                    for ep in self.slots[slot].eps.iter_mut().skip(2) {
                        *ep = Ring::default();
                    }
                    CC_SUCCESS
                } else {
                    for dci in 2..32usize {
                        if (drop | add) & (1 << dci) != 0 {
                            self.cancel(slot, dci);
                        }
                        if drop & (1 << dci) != 0 {
                            self.slots[slot].eps[dci] = Ring::default();
                            self.mwrite32(out + 0x20 * dci as u64, 0);
                        }
                        if add & (1 << dci) != 0 {
                            let mut e = [0u32; 8];
                            for (i, w) in e.iter_mut().enumerate() {
                                *w = self.mread32(inp + 0x20 * (dci as u64 + 1) + 4 * i as u64);
                            }
                            e[0] = (e[0] & !7) | 1;
                            for (i, w) in e.iter().enumerate() {
                                self.mwrite32(out + 0x20 * dci as u64 + 4 * i as u64, *w);
                            }
                            self.slots[slot].eps[dci] = Ring {
                                deq: (e[2] as u64 | (e[3] as u64) << 32) & !0xf,
                                cycle: e[2] & 1 != 0,
                                valid: true,
                            };
                        }
                    }
                    let s0 = self.mread32(out + 12);
                    self.mwrite32(out + 12, (s0 & 0x07ff_ffff) | 3 << 27);
                    if add & 1 != 0 {
                        let ctx = self.mread32(inp + 0x20);
                        self.mwrite32(out, ctx);
                    }
                    CC_SUCCESS
                }
            }
            13 => {
                // Evaluate Context: only the EP0 max packet size matters to us.
                let add = self.mread32(inp + 4);
                if add & 2 != 0 && out != 0 {
                    let mps = self.mread32(inp + 0x44) & 0xffff_0000;
                    let cur = self.mread32(out + 0x24) & 0xffff;
                    self.mwrite32(out + 0x24, cur | mps);
                }
                CC_SUCCESS
            }
            14 | 15 => {
                let dci = ((d[3] >> 16) & 31) as u64;
                if out != 0 && dci > 0 {
                    self.cancel(slot, dci as usize);
                    // Where the ring got to, which is how the guest knows what was done.
                    let ring = self.slots[slot].eps[dci as usize];
                    if ring.valid {
                        let deq = ring.deq | ring.cycle as u64;
                        self.mwrite32(out + 0x20 * dci + 8, deq as u32);
                        self.mwrite32(out + 0x20 * dci + 12, (deq >> 32) as u32);
                    }
                    let w = self.mread32(out + 0x20 * dci);
                    // Both Reset Endpoint and Stop Endpoint leave it stopped.
                    self.mwrite32(out + 0x20 * dci, (w & !7) | 3);
                }
                CC_SUCCESS
            }
            16 => {
                let dci = ((d[3] >> 16) & 31) as usize;
                if dci == 0 {
                    CC_TRB_ERROR
                } else {
                    self.cancel(slot, dci);
                    self.slots[slot].eps[dci] = Ring { deq: param & !0xf, cycle: param & 1 != 0, valid: true };
                    // Linux reads the new position back out of the context to check that it took.
                    if out != 0 {
                        let deq = param & !0xe;
                        self.mwrite32(out + 0x20 * dci as u64 + 8, deq as u32);
                        self.mwrite32(out + 0x20 * dci as u64 + 12, (deq >> 32) as u32);
                    }
                    CC_SUCCESS
                }
            }
            17 => {
                for dci in 1..32 {
                    self.cancel(slot, dci);
                }
                CC_SUCCESS
            }
            _ => CC_TRB_ERROR,
        };
        (code, slot)
    }

    // --- transfers ---
    fn xfer_event(&mut self, trb: u64, code: u32, residual: u32, dci: usize, slot: usize, ed: bool) {
        self.post_event(
            trb,
            code << 24 | residual,
            EV_TRANSFER << 10 | (dci as u32) << 16 | (slot as u32) << 24 | (ed as u32) << 2,
        );
    }

    /// Take up the rings again, which were left as they were.
    fn go_on(&mut self) {
        self.halted = false;
        if self.usbcmd & 1 == 0 {
            return;
        }
        for n in 0..NPORTS {
            if self.ports[n].csc || self.ports[n].prc {
                self.port_event(n);
            }
        }
        self.doorbell(0, 0);
        for slot in 1..=NSLOTS {
            for dci in 1..self.slots[slot].eps.len() {
                if self.slots[slot].eps[dci].valid {
                    self.doorbell(slot, dci);
                }
            }
        }
    }

    fn doorbell(&mut self, slot: usize, dci: usize) {
        if self.halted {
            return;
        }
        if slot == 0 {
            self.run_commands();
        } else if slot <= NSLOTS && self.slots[slot].enabled && self.usbcmd & 1 != 0 {
            let hosted = self.slots[slot].gone || matches!(self.devs[self.slots[slot].port], Some(Attached::Host(_)));
            match dci {
                1..=31 if hosted => self.wake(slot, dci),
                1 => self.run_control(slot),
                2 if matches!(&self.devs[self.slots[slot].port], Some(Attached::Hid(d)) if d.kind == Kind::XInput) => {
                    self.take_out(slot, dci)
                }
                2..=31 => self.poll_in(slot, dci),
                _ => {}
            }
        }
    }

    fn run_control(&mut self, slot: usize) {
        let port = self.slots[slot].port;
        let mut ring = self.slots[slot].eps[1];
        if !ring.valid {
            return;
        }
        // Bytes moved since the last Event Data TRB, and whether that was fewer than asked.
        let (mut moved, mut cut) = (0u32, false);
        for _ in 0..RING_MOST {
            let Some((addr, d)) = self.fetch(&mut ring) else { break };
            let ioc = d[3] & (1 << 5) != 0;
            match (d[3] >> 10) & 63 {
                TRB_SETUP => {
                    let mut setup = [0u8; 8];
                    setup[0..4].copy_from_slice(&d[0].to_le_bytes());
                    setup[4..8].copy_from_slice(&d[1].to_le_bytes());
                    let res = match self.devs[port].as_mut() {
                        Some(Attached::Hid(dev)) => dev.control(&setup, &[]),
                        _ => Err(()),
                    };
                    self.slots[slot].res = Some(res);
                    if ioc {
                        self.xfer_event(addr, CC_SUCCESS, 0, 1, slot, false);
                    }
                }
                t @ (TRB_DATA | TRB_NORMAL) => {
                    let len = (d[2] & 0x1ffff) as usize;
                    let buf = d[0] as u64 | (d[1] as u64) << 32;
                    let mut n = len;
                    if t == TRB_DATA && d[3] & (1 << 16) != 0 {
                        if let Some(Ok(data)) = &self.slots[slot].res {
                            n = data.len().min(len);
                            let chunk = data[..n].to_vec();
                            self.mwrite(buf, &chunk);
                        }
                    }
                    // Data for the device, in the TRB itself if it is marked as immediate.
                    if matches!(&self.devs[port], Some(Attached::Hid(hid)) if hid.awaits_data()) && len > 0 {
                        let mut data = [0u8; 8];
                        if d[3] & (1 << 6) != 0 {
                            data[..4].copy_from_slice(&d[0].to_le_bytes());
                            data[4..].copy_from_slice(&d[1].to_le_bytes());
                        } else {
                            self.mread(buf, &mut data[..len.min(8)]);
                        }
                        if let Some(Attached::Hid(hid)) = &mut self.devs[port] {
                            hid.data_out(&data[..len.min(8)]);
                        }
                    }
                    let short = n < len;
                    // A ring linked back on itself is walked RING_MOST times, which would carry this past u32.
                    (moved, cut) = (moved.saturating_add(n as u32), cut || short);
                    if short && d[3] & (1 << 2) != 0 {
                        self.xfer_event(addr, CC_SHORT, (len - n) as u32, 1, slot, false);
                    } else if ioc {
                        self.xfer_event(addr, CC_SUCCESS, (len - n) as u32, 1, slot, false);
                    }
                }
                TRB_STATUS => {
                    (moved, cut) = (0, false);
                    let failed = matches!(self.slots[slot].res, Some(Err(())));
                    if failed {
                        self.xfer_event(addr, CC_STALL, 0, 1, slot, false);
                        let out = self.out_ctx(slot);
                        if out != 0 {
                            let w = self.mread32(out + 0x20);
                            self.mwrite32(out + 0x20, (w & !7) | 2);
                        }
                    } else if ioc {
                        self.xfer_event(addr, CC_SUCCESS, 0, 1, slot, false);
                    }
                    self.slots[slot].res = None;
                }
                TRB_EVDATA => {
                    if ioc {
                        let code = if cut { CC_SHORT } else { CC_SUCCESS };
                        // The length field has 24 bits; more would spill into the completion code.
                        let moved = moved.min(0xff_ffff);
                        self.xfer_event(d[0] as u64 | (d[1] as u64) << 32, code, moved, 1, slot, true);
                    }
                    moved = 0;
                }
                _ => {}
            }
            ring.deq += 16;
        }
        self.slots[slot].eps[1] = ring;
    }

    /// Read what the guest sends an XInput pad on its interrupt-OUT endpoint: rumble, and the ring of lights.
    fn take_out(&mut self, slot: usize, dci: usize) {
        let mut ring = self.slots[slot].eps[dci];
        if !ring.valid {
            return;
        }
        for _ in 0..RING_MOST {
            let Some((addr, d)) = self.fetch(&mut ring) else { break };
            let len = (d[2] & 0x1ffff) as usize;
            if (d[3] >> 10) & 63 == TRB_NORMAL {
                let mut message = [0u8; 8];
                let n = len.min(message.len());
                // As on the control endpoint: a message this short may be in the TRB itself.
                if d[3] & (1 << 6) != 0 {
                    message[..4].copy_from_slice(&d[0].to_le_bytes());
                    message[4..].copy_from_slice(&d[1].to_le_bytes());
                } else {
                    self.mread(d[0] as u64 | (d[1] as u64) << 32, &mut message[..n]);
                }
                if let Some((large, small)) = crate::gamepad::xinput_rumble(&message[..n]) {
                    crate::gamepad::rumble(large, small);
                }
            }
            if d[3] & (1 << 5) != 0 {
                self.xfer_event(addr, CC_SUCCESS, 0, dci, slot, false);
            }
            ring.deq += 16;
        }
        self.slots[slot].eps[dci] = ring;
    }

    /// Move pending HID reports into queued interrupt-IN buffers.
    fn poll_in(&mut self, slot: usize, dci: usize) {
        let port = self.slots[slot].port;
        let mut ring = self.slots[slot].eps[dci];
        if !ring.valid {
            return;
        }
        // The media keys' endpoint has its own reports.
        let media = dci == MEDIA_DCI && matches!(&self.devs[port], Some(Attached::Hid(d)) if d.has_media_keys());
        let waiting = |d: &HidDevice| if media { d.has_media_report() } else { d.has_report() };
        while matches!(&self.devs[port], Some(Attached::Hid(d)) if waiting(d)) {
            let Some((addr, d)) = self.fetch(&mut ring) else { break };
            let rep = match self.devs[port].as_mut() {
                Some(Attached::Hid(d)) if media => d.poll_media().unwrap_or_default(),
                Some(Attached::Hid(d)) => d.poll_in().unwrap_or_default(),
                _ => break,
            };
            let len = (d[2] & 0x1ffff) as usize;
            let n = rep.len().min(len);
            self.mwrite(d[0] as u64 | (d[1] as u64) << 32, &rep[..n]);
            ring.deq += 16;
            let short = n < len;
            let code = if short { CC_SHORT } else { CC_SUCCESS };
            if d[3] & (1 << 5) != 0 || (short && d[3] & (1 << 2) != 0) {
                self.xfer_event(addr, code, (len - n) as u32, dci, slot, false);
            }
            // An Event Data TRB chained to the buffer belongs to this transfer.
            if d[3] & (1 << 4) != 0 {
                let mut next = ring;
                if let Some((_, e)) = self.fetch(&mut next).filter(|(_, e)| (e[3] >> 10) & 63 == TRB_EVDATA) {
                    if e[3] & (1 << 5) != 0 {
                        self.xfer_event(e[0] as u64 | (e[1] as u64) << 32, code, n as u32, dci, slot, true);
                    }
                    next.deq += 16;
                    ring = next;
                }
            }
        }
        self.slots[slot].eps[dci] = ring;
    }

    fn poll_port(&mut self, port: usize) {
        if self.frozen || self.halted {
            return;
        }
        for s in 1..=NSLOTS {
            if self.slots[s].enabled && self.slots[s].port == port && self.usbcmd & 1 != 0 {
                self.poll_in(s, 3);
                if matches!(&self.devs[port], Some(Attached::Hid(d)) if d.has_media_keys()) {
                    self.poll_in(s, MEDIA_DCI);
                }
            }
        }
    }

    // --- registers ---
    fn reg_read(&mut self, off: u64) -> u32 {
        match off {
            0x00 => OP as u32 | 0x0100 << 16,
            0x04 => (NPORTS as u32) << 24 | 1 << 8 | NSLOTS as u32,
            0x08 => 0x40,
            0x0c => 0,
            0x10 => ((XCAP >> 2) as u32) << 16 | 1,
            0x14 => DB as u32,
            0x18 => RT as u32,
            0x1c => 0,
            o if o == OP => self.usbcmd,
            o if o == OP + 4 => self.usbsts | (self.usbcmd & 1 == 0) as u32,
            o if o == OP + 8 => 1,
            o if o == OP + 0x14 => self.dnctrl,
            o if o == OP + 0x18 => 0,
            o if o == OP + 0x30 => self.dcbaap as u32,
            o if o == OP + 0x34 => (self.dcbaap >> 32) as u32,
            o if o == OP + 0x38 => self.config,
            o if (PORT0..PORT0 + 0x10 * NPORTS as u64).contains(&o) => {
                let n = ((o - PORT0) / 0x10) as usize;
                if (o - PORT0).is_multiple_of(0x10) {
                    self.ports[n].portsc()
                } else {
                    0
                }
            }
            0x2000 => 0,
            0x2020 => self.iman,
            0x2024 => self.imod,
            0x2028 => self.erstsz,
            0x2030 => self.erstba as u32,
            0x2034 => (self.erstba >> 32) as u32,
            0x2038 => self.erdp as u32,
            0x203c => (self.erdp >> 32) as u32,
            // Supported Protocol capabilities: USB 2.0 ports, then USB 3.0 ports. Names are "USB ".
            o if o == XCAP => 0x0200_0402,
            o if o == XCAP + 4 => 0x2042_5355,
            o if o == XCAP + 8 => (USB2_PORTS as u32) << 8 | 1,
            o if o == XCAP + 0x10 => 0x0300_0002,
            o if o == XCAP + 0x14 => 0x2042_5355,
            o if o == XCAP + 0x18 => (USB3_PORTS as u32) << 8 | (USB2_PORTS as u32 + 1),
            _ => 0,
        }
    }

    fn reg_write(&mut self, off: u64, v: u32) {
        match off {
            o if o == OP => {
                if v & 2 != 0 {
                    self.reset();
                    return;
                }
                let was = self.usbcmd & 1;
                self.usbcmd = v & !2;
                if was == 0 && v & 1 != 0 {
                    for n in 0..NPORTS {
                        if self.ports[n].csc || self.ports[n].prc {
                            self.port_event(n);
                        }
                    }
                }
                self.update_irq();
            }
            o if o == OP + 4 => {
                self.usbsts &= !(v & 0x1c);
            }
            o if o == OP + 0x14 => self.dnctrl = v,
            o if o == OP + 0x18 => {
                self.cmd_cycle = v & 1 != 0;
                self.cmd_deq = (self.cmd_deq & !0xffff_ffff) | (v & !0x3f) as u64;
            }
            o if o == OP + 0x1c => self.cmd_deq = (self.cmd_deq & 0xffff_ffff) | (v as u64) << 32,
            o if o == OP + 0x30 => self.dcbaap = (self.dcbaap & !0xffff_ffff) | (v & !0x3f) as u64,
            o if o == OP + 0x34 => self.dcbaap = (self.dcbaap & 0xffff_ffff) | (v as u64) << 32,
            o if o == OP + 0x38 => self.config = v,
            o if (PORT0..PORT0 + 0x10 * NPORTS as u64).contains(&o) => {
                if (o - PORT0).is_multiple_of(0x10) {
                    self.port_write(((o - PORT0) / 0x10) as usize, v);
                }
            }
            o if (DB..DB + 4 * (NSLOTS as u64 + 1)).contains(&o) => {
                self.doorbell(((o - DB) / 4) as usize, (v & 0xff) as usize);
            }
            0x2020 => {
                if v & 1 != 0 {
                    self.iman &= !1;
                }
                self.iman = (self.iman & !2) | (v & 2);
                self.update_irq();
            }
            0x2024 => self.imod = v,
            0x2028 => {
                self.erstsz = v & 0xffff;
                self.er_dirty = true;
            }
            0x2030 => {
                self.erstba = (self.erstba & !0xffff_ffff) | (v & !0x3f) as u64;
                self.er_dirty = true;
            }
            0x2034 => {
                self.erstba = (self.erstba & 0xffff_ffff) | (v as u64) << 32;
                self.er_dirty = true;
            }
            0x2038 => self.erdp = (self.erdp & !0xffff_ffff) | (v & !0xf) as u64,
            0x203c => self.erdp = (self.erdp & 0xffff_ffff) | (v as u64) << 32,
            _ => {}
        }
    }

    fn port_write(&mut self, n: usize, v: u32) {
        let reset = v & (1 << 4) != 0;
        let p = &mut self.ports[n];
        if v & (1 << 17) != 0 {
            p.csc = false;
        }
        if v & (1 << 21) != 0 {
            p.prc = false;
        }
        if v & 2 != 0 {
            p.ped = false;
        }
        p.pp = v & (1 << 9) != 0;
        if v & (1 << 16) != 0 && p.ped {
            p.pls = (v >> 5) & 15;
        }
        if reset && p.ccs {
            p.ped = true;
            p.pls = 0;
            p.prc = true;
            if let Some(Attached::Hid(hid)) = &mut self.devs[n] {
                hid.reset();
            }
            self.port_event(n);
        }
    }
}

/// Handle used by the host side (window/console) to inject input into the virtual USB devices.
#[derive(Clone)]
pub struct XhciInput(Arc<Mutex<Inner>>);

impl XhciInput {
    /// Have `tap` given the keys before the guest, or none (`None`). While it says yes the guest hears of nothing:
    /// this is how a screen drawn by the VMM before the guest starts is typed on. Keys held down when the tap is
    /// taken off are let go of, so none stays pressed in the guest.
    pub fn tap_keys(&self, tap: Option<KeyTap>) {
        self.0.lock().unwrap().key_tap = tap;
    }

    pub fn key(&self, usage: u8, down: bool) {
        let tap = self.0.lock().unwrap().key_tap.clone();
        if tap.is_some_and(|tap| tap(usage, down)) {
            return;
        }
        let mut s = self.0.lock().unwrap();
        if let Some(Attached::Hid(d)) = s.devs[0].as_mut() {
            d.key(usage, down);
        }
        s.poll_port(0);
    }

    /// Whether the keyboard has the media keys ([`notvm_core::media`]).
    pub fn has_media_keys(&self) -> bool {
        matches!(&self.0.lock().unwrap().devs[0], Some(Attached::Hid(d)) if d.has_media_keys())
    }

    pub fn mouse(&self, dx: i8, dy: i8, buttons: u8, wheel: i16) {
        self.with_pointer(|d| d.mouse(dx, dy, buttons, wheel), Kind::Mouse);
    }

    /// Put the tablet's pointer somewhere. Nothing happens if the machine has a mouse instead. Scrolling is in parts
    /// of a [`usb::NOTCH`].
    pub fn pointer(&self, x: u16, y: u16, buttons: u8, wheel: i16, pan: i16) {
        self.with_pointer(|d| d.pointer(x, y, buttons, wheel, pan), Kind::Tablet);
    }

    /// Move the plain mouse that sits beside a tablet, which is how the guest hears of the pointer being pushed
    /// against an edge of its screen. Nothing happens without a tablet, or in a state suspended before there was one.
    pub fn push(&self, dx: i8, dy: i8) {
        self.beside(dx, dy, 0, 0);
    }

    /// [`XhciInput::mouse`] of that mouse beside a tablet, buttons and wheel and all: it stands in for the tablet
    /// while the host's pointer is held.
    pub fn beside(&self, dx: i8, dy: i8, buttons: u8, wheel: i16) {
        let mut s = self.0.lock().unwrap();
        let beside = matches!(&s.devs[1], Some(Attached::Hid(d)) if d.kind == Kind::Tablet);
        let Some(port) = s.companion else { return };
        match s.devs[port].as_mut() {
            Some(Attached::Hid(d)) if beside && d.kind == Kind::Mouse => d.mouse(dx, dy, buttons, wheel),
            _ => return,
        }
        s.poll_port(port);
    }

    /// Whether there is a mouse beside a tablet: not in a state suspended before there was one.
    pub fn has_beside(&self) -> bool {
        let s = self.0.lock().unwrap();
        let tablet = matches!(&s.devs[1], Some(Attached::Hid(d)) if d.kind == Kind::Tablet);
        tablet && s.companion.is_some_and(|p| matches!(&s.devs[p], Some(Attached::Hid(d)) if d.kind == Kind::Mouse))
    }

    /// Say where the fingers on the touchpad are, and whether its button is down. False if the machine has no
    /// touchpad.
    pub fn touchpad(&self, contacts: &[Contact], button: bool) -> bool {
        let mut s = self.0.lock().unwrap();
        match s.devs[1].as_mut() {
            Some(Attached::Hid(d)) if d.kind == Kind::Touchpad => d.touchpad(contacts, button),
            _ => return false,
        }
        s.poll_port(1);
        true
    }

    /// Whether the pointer is a touchpad, which is given fingers rather than a place.
    pub fn has_touchpad(&self) -> bool {
        matches!(&self.0.lock().unwrap().devs[1], Some(Attached::Hid(d)) if d.kind == Kind::Touchpad)
    }

    /// Say what the gamepad holds. False if the machine has none.
    pub fn gamepad(&self, state: PadState) -> bool {
        let mut s = self.0.lock().unwrap();
        let found = s.devs.iter_mut().enumerate().find_map(|(port, device)| match device {
            Some(Attached::Hid(d)) if d.kind.is_pad() => Some((port, d)),
            _ => None,
        });
        let Some((port, d)) = found else { return false };
        d.gamepad(state);
        s.poll_port(port);
        true
    }

    /// Plug a device in while the guest runs, as a memory stick is. A file that is attached already is refused.
    pub fn plug(&self, device: Arc<dyn HostDevice>) -> Result<(), String> {
        self.0.lock().unwrap().plug(device)
    }

    /// Whether there is a port for a device of this speed, so that a slow preparation is not begun for nothing.
    pub fn has_free_port(&self, speed: Speed) -> bool {
        let ports = if speed == Speed::Super { USB2_PORTS..NPORTS } else { 0..USB2_PORTS };
        ports.into_iter().any(|p| self.0.lock().unwrap().devs[p].is_none())
    }

    /// Whether a drive made from the file with this volume and file number is attached.
    pub fn is_attached(&self, volume: u64, file: u64) -> bool {
        self.0.lock().unwrap().port_of(volume, file).is_some()
    }

    /// Pull out the drive made from the file with this volume and file number.
    pub fn unplug(&self, volume: u64, file: u64) -> Result<(), String> {
        self.0.lock().unwrap().unplug(volume, file)
    }

    /// Whether a drive that the guest can write to is attached.
    pub fn writable_drives(&self) -> bool {
        let devs = &self.0.lock().unwrap().devs;
        devs.iter().any(|d| matches!(d, Some(Attached::Host(h)) if h.image().is_some_and(|i| i.2)))
    }

    /// Whether the pointer is a tablet, which is told where it is, rather than a mouse.
    pub fn absolute(&self) -> bool {
        matches!(&self.0.lock().unwrap().devs[1], Some(Attached::Hid(d)) if d.kind == Kind::Tablet)
    }

    /// Move the pointer a little and back, as someone waking a screen would.
    pub fn nudge(&self) {
        let at = match &self.0.lock().unwrap().devs[1] {
            Some(Attached::Hid(d)) => d.position(),
            _ => (0, 0),
        };
        for step in [4, -4] {
            if self.absolute() {
                self.pointer(at.0.saturating_add_signed(step * 8), at.1, 0, 0, 0);
            } else {
                self.mouse(step as i8, 0, 0, 0);
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }

    fn with_pointer(&self, give: impl FnOnce(&mut HidDevice), kind: Kind) {
        let mut s = self.0.lock().unwrap();
        match s.devs[1].as_mut() {
            Some(Attached::Hid(d)) if d.kind == kind => give(d),
            _ => return,
        }
        s.poll_port(1);
    }
}

pub struct Xhci {
    cfg: PciConfig,
    inner: Arc<Mutex<Inner>>,
    /// Whether the PCI Express capability has been added (see [`Xhci::set_hardware`]).
    pcie: bool,
    bus: BusMaster,
}

impl Xhci {
    pub fn new(ram: Arc<GuestRam>, intid: u32) -> (Xhci, XhciInput) {
        Self::with_irq(ram, Box::new(move |level| Gic::set_spi(intid, level)))
    }

    /// Show the hardware of this revision (`notvm_core::hardware`): from [`notvm_core::hardware::V1_0`] the controller
    /// has the PCI Express capability of an integrated endpoint, and before it none, as v0.9.0 had. From
    /// [`notvm_core::hardware::V1_5`] the keyboard has its media keys.
    pub fn set_hardware(&mut self, revision: u32) {
        if revision >= notvm_core::hardware::V1_0 && !self.pcie {
            self.cfg.add_pcie_integrated_endpoint();
            self.pcie = true;
        }
        if revision >= notvm_core::hardware::V1_5 {
            if let Some(Attached::Hid(keyboard)) = self.inner.lock().unwrap().devs[0].as_mut() {
                keyboard.add_media_keys();
            }
        }
    }

    pub fn with_irq(ram: Arc<GuestRam>, irq: Box<dyn Fn(bool) + Send>) -> (Xhci, XhciInput) {
        let mut cfg = PciConfig::new(0x8086, 0x1e31, 0x0c0330, 0x8086, 0x7270, 1);
        cfg.add_bar64(0, 0x10000);
        let inner = Arc::new(Mutex::new(Inner::new(ram, irq)));
        inner.lock().unwrap().me = Arc::downgrade(&inner);
        (Xhci { cfg, inner: inner.clone(), pcie: false, bus: BusMaster::default() }, XhciInput(inner))
    }
}

impl Xhci {
    /// Give the machine a tablet in place of the mouse, before the guest starts, and an ordinary mouse beside it
    /// (see [`XhciInput::push`]).
    pub fn use_tablet(&mut self) {
        let mut s = self.inner.lock().unwrap();
        s.devs[1] = Some(Attached::Hid(HidDevice::new(Kind::Tablet)));
        // Beside it goes in a port nothing else holds, for a device plugged in before is not to be pushed out.
        s.companion = (2..USB2_PORTS).find(|&p| s.devs[p].is_none());
        if let Some(port) = s.companion {
            s.devs[port] = Some(Attached::Hid(HidDevice::new(Kind::Mouse)));
        }
        s.reset();
    }

    /// Give the machine a touchpad in place of the mouse, before the guest starts.
    pub fn use_touchpad(&mut self) {
        let mut s = self.inner.lock().unwrap();
        s.devs[1] = Some(Attached::Hid(HidDevice::new(Kind::Touchpad)));
        s.companion = None;
        s.reset();
        // Fingers that rest are said to be there from time to time, or the guest lets go of them.
        let me = s.me.clone();
        std::thread::spawn(move || {
            while let Some(inner) = me.upgrade() {
                {
                    let mut s = inner.lock().unwrap();
                    let said = match s.devs[1].as_mut() {
                        Some(Attached::Hid(d)) => d.keep_alive(),
                        _ => false,
                    };
                    if said {
                        s.poll_port(1);
                    }
                }
                std::thread::sleep(HidDevice::KEEP_ALIVE);
            }
        });
    }

    /// Plug a gamepad into a free port, before the guest starts. False if there is none.
    pub fn add_gamepad(&mut self) -> bool {
        self.add_pad(Kind::Gamepad)
    }

    /// The same, but an XInput pad, which has rumble.
    pub fn add_xinput_gamepad(&mut self) -> bool {
        self.add_pad(Kind::XInput)
    }

    fn add_pad(&mut self, kind: Kind) -> bool {
        let mut s = self.inner.lock().unwrap();
        let free = (2..USB2_PORTS).find(|&p| s.devs[p].is_none());
        if let Some(port) = free {
            s.devs[port] = Some(Attached::Hid(HidDevice::new(kind)));
            s.reset();
        }
        free.is_some()
    }

    /// Wait until no transfer is being made, at most for `patience`.
    fn settle(&self, patience: Duration) -> bool {
        let until = Instant::now() + patience;
        while self.inner.lock().unwrap().busy > 0 {
            if Instant::now() > until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        true
    }

    /// Stop all use of the guest's memory. What the devices have in hand and finish soon is finished first; the rest,
    /// which waits for something to happen, is given up, and made again later.
    fn halt(&mut self) {
        self.inner.lock().unwrap().halted = true;
        self.settle(Duration::from_millis(300));
        self.inner.lock().unwrap().cancel_all();
    }

    /// Plug a host device into a free port of the right kind, before the guest starts. False if there is none.
    pub fn attach(&mut self, device: Arc<dyn HostDevice>) -> bool {
        let mut s = self.inner.lock().unwrap();
        let ports = if device.speed() == Speed::Super { USB2_PORTS..NPORTS } else { 0..USB2_PORTS };
        let free = ports.clone().find(|&p| s.devs[p].is_none());
        if let Some(port) = free {
            s.devs[port] = Some(Attached::Host(device));
            s.reset();
        }
        free.is_some()
    }
}

impl PciFunction for Xhci {
    fn config(&mut self) -> &mut PciConfig {
        &mut self.cfg
    }

    fn freeze(&mut self) {
        self.inner.lock().unwrap().frozen = true;
        // A device must not be left half way through a transfer: those that finish soon are let finish, and the rest,
        // which wait for something to happen, are given up.
        if !self.settle(Duration::from_millis(300)) {
            self.inner.lock().unwrap().cancel_all();
            self.settle(Duration::from_secs(2));
        }
    }

    fn thaw(&mut self) {
        let mut inner = self.inner.lock().unwrap();
        inner.frozen = false;
        (0..NPORTS).for_each(|port| inner.poll_port(port));
        inner.rouse();
        for port in std::mem::take(&mut inner.replugged) {
            inner.port_event(port);
        }
        inner.update_irq();
    }

    fn save(&mut self, w: &mut Writer) -> Result<(), String> {
        self.inner.lock().unwrap().save(w)?;
        self.bus.save(w);
        Ok(())
    }

    fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap();
        inner.restore(r)?;
        inner.halted = self.bus.restore(r, &self.cfg)?;
        Ok(())
    }

    fn config_written(&mut self) {
        match self.bus.written(&self.cfg) {
            Turn::Halt => self.halt(),
            Turn::GoOn => self.inner.lock().unwrap().go_on(),
            Turn::Same => {}
        }
    }

    fn bar_read(&mut self, _bar: usize, off: u64, size: usize) -> u64 {
        let mut s = self.inner.lock().unwrap();
        match size {
            8 => s.reg_read(off) as u64 | (s.reg_read(off + 4) as u64) << 32,
            4 => s.reg_read(off) as u64,
            _ => {
                let v = s.reg_read(off & !3) as u64 >> ((off & 3) * 8);
                v & ((1u64 << (size * 8)) - 1)
            }
        }
    }

    fn bar_write(&mut self, _bar: usize, off: u64, size: usize, val: u64) {
        let mut s = self.inner.lock().unwrap();
        if (DB..DB + 4 * (NSLOTS as u64 + 1)).contains(&off) && self.bus.rung() {
            s.go_on();
        }
        let reset = off == OP && val & 2 != 0;
        match size {
            8 => {
                s.reg_write(off, val as u32);
                s.reg_write(off + 4, (val >> 32) as u32);
            }
            4 => s.reg_write(off, val as u32),
            _ => return,
        }
        if reset {
            s.halted = self.bus.reset(&self.cfg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_is_pinned() {
        use crate::pci::saved::{halted, pinned};
        struct Keeps;
        impl HostDevice for Keeps {
            fn speed(&self) -> Speed {
                Speed::High
            }
            fn control(&self, _: [u8; 8], _: &mut [u8]) -> Outcome {
                Outcome::Stall
            }
            fn transfer(&self, _: u8, _: bool, _: &mut [u8], _: &dyn Fn() -> bool) -> Outcome {
                Outcome::Stall
            }
            fn save(&self) -> Option<Vec<u8>> {
                Some(vec![1, 2, 3])
            }
        }
        let (mut xhci, _input) = Xhci::with_irq(Arc::new(GuestRam::new(BASE, 1 << 16)), Box::new(|_| {}));
        {
            let mut s = xhci.inner.lock().unwrap();
            (s.usbcmd, s.usbsts, s.dnctrl, s.config, s.iman, s.imod, s.erstsz) = (1, 2, 3, 4, 5, 6, 7);
            (s.cmd_deq, s.dcbaap, s.erstba, s.erdp) = (8, 9, 10, 11);
            (s.line, s.cmd_cycle, s.er_dirty) = (true, false, true);
            (s.er_segs, s.er_seg, s.er_idx, s.er_pcs) = (vec![(12, 13), (14, 15)], 1, 16, false);
            for (p, n) in s.ports.iter_mut().zip(20..) {
                let even = n % 2 == 0;
                *p = Port { ccs: even, ped: !even, pls: n, pp: even, csc: n % 3 == 0, prc: n % 5 == 0, speed: n + 1 };
            }
            for (slot, n) in s.slots.iter_mut().zip(0..) {
                (slot.enabled, slot.port) = (n % 2 == 0, n % NPORTS);
                for (ring, k) in slot.eps.iter_mut().zip(0..) {
                    *ring = Ring { deq: (n * 100 + k) as u64, cycle: k % 2 == 0, valid: k % 3 == 0 };
                }
                slot.res = [None, Some(Ok(vec![4, 5])), Some(Err(()))][n % 3].clone();
            }
            // Beside the keyboard and the mouse, which are there from the start: one that is saved, one that is not.
            s.devs[2] = Some(Attached::Host(Arc::new(Keeps)));
            s.devs[3] = Some(Attached::Host(Arc::new(Counting)));
        }
        let mut save = |pin| {
            let mut w = Writer::default();
            xhci.save(&mut w).unwrap();
            pinned("the USB controller", &w.0, pin);
            xhci.bus = halted();
        };
        save((5961, 0xc82c_769a_0021_6952));
        save((5962, 0x44f6_daae_38c5_f809));
    }

    const BASE: u64 = 0x4000_0000;

    fn put(ram: &GuestRam, a: u64, w: &[u32]) {
        for (i, v) in w.iter().enumerate() {
            ram.write(a + 4 * i as u64, &v.to_le_bytes());
        }
    }

    fn get(ram: &GuestRam, a: u64) -> u32 {
        let mut b = [0u8; 4];
        ram.read(a, &mut b);
        u32::from_le_bytes(b)
    }

    /// A device outside the emulation that answers any request with 1, 2, 3 and on.
    struct Counting;

    impl HostDevice for Counting {
        fn speed(&self) -> Speed {
            Speed::High
        }
        fn control(&self, _setup: [u8; 8], data: &mut [u8]) -> Outcome {
            data.iter_mut().zip(1..).for_each(|(b, v)| *b = v);
            Outcome::Done(data.len())
        }
        fn transfer(&self, _: u8, _: bool, _: &mut [u8], _: &dyn Fn() -> bool) -> Outcome {
            Outcome::Stall
        }
    }

    /// FreeBSD queues the status stage only once the data stage has completed, so the data must not wait for it.
    #[test]
    fn a_control_request_queued_a_stage_at_a_time_is_answered() {
        let ram = Arc::new(GuestRam::new(BASE, 1 << 20));
        let (mut x, _input) = Xhci::with_irq(ram.clone(), Box::new(|_| {}));
        assert!(x.attach(Arc::new(Counting)));
        let [dcbaa, cmd, ev, erst, inp, out, ep0, buf] = [1, 2, 3, 4, 5, 6, 7, 8].map(|n| BASE + n * 0x1000);
        x.bar_write(0, OP + 0x30, 8, dcbaa);
        x.bar_write(0, OP + 0x18, 8, cmd | 1);
        put(&ram, erst, &[ev as u32, (ev >> 32) as u32, 64, 0]);
        x.bar_write(0, 0x2028, 4, 1);
        x.bar_write(0, 0x2038, 8, ev);
        x.bar_write(0, 0x2030, 8, erst);
        x.bar_write(0, OP, 4, 1 | 4);
        put(&ram, cmd, &[0, 0, 0, 9 << 10 | 1]);
        x.bar_write(0, DB, 4, 0);
        // The first free port after the keyboard and the pointer.
        put(&ram, dcbaa + 8, &[out as u32, (out >> 32) as u32]);
        put(&ram, inp, &[0, 3]);
        put(&ram, inp + 0x24, &[3 << 16]);
        put(&ram, inp + 0x40, &[0, 4 << 3 | 64 << 16, ep0 as u32 | 1, (ep0 >> 32) as u32]);
        put(&ram, cmd + 16, &[inp as u32, (inp >> 32) as u32, 0, 11 << 10 | 1 << 24 | 1]);
        x.bar_write(0, DB, 4, 0);
        assert_eq!(get(&ram, out + 12) >> 27, 2, "slot addressed");

        // The event for the TRB at `trb`, once there is one.
        let event_for = |trb: u64| {
            for _ in 0..500 {
                let found =
                    (0..64).map(|i| ev + 16 * i).find(|&a| get(&ram, a + 12) & 1 == 1 && get(&ram, a) == trb as u32);
                if let Some(a) = found {
                    return get(&ram, a + 8) >> 24;
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            panic!("no event for the TRB at {trb:#x}");
        };
        // Setup and data, and nothing more yet.
        put(&ram, ep0, &[0x0100_0680, 18 << 16, 8, 2 << 10 | 1 << 6 | 3 << 16 | 1]);
        put(&ram, ep0 + 16, &[buf as u32, (buf >> 32) as u32, 18, 3 << 10 | 1 << 16 | 1 << 5 | 1]);
        x.bar_write(0, DB + 4, 4, 1);
        assert_eq!(event_for(ep0 + 16), CC_SUCCESS);
        assert_eq!(get(&ram, buf), 0x0403_0201);
        put(&ram, ep0 + 32, &[0, 0, 0, 4 << 10 | 1 << 5 | 1]);
        x.bar_write(0, DB + 4, 4, 1);
        assert_eq!(event_for(ep0 + 32), CC_SUCCESS);
        // A request with nothing to move, SET_CONFIGURATION: the setup stage is all there is to begin with.
        put(&ram, ep0 + 48, &[0x0001_0900, 0, 8, 2 << 10 | 1 << 6 | 1 << 5 | 1]);
        x.bar_write(0, DB + 4, 4, 1);
        assert_eq!(event_for(ep0 + 48), CC_SUCCESS);
        put(&ram, ep0 + 64, &[0, 0, 0, 4 << 10 | 1 << 16 | 1 << 5 | 1]);
        x.bar_write(0, DB + 4, 4, 1);
        assert_eq!(event_for(ep0 + 64), CC_SUCCESS);
    }

    #[test]
    fn enumerate_and_read_device_descriptor() {
        let ram = Arc::new(GuestRam::new(BASE, 1 << 20));
        let (mut x, input) = Xhci::with_irq(ram.clone(), Box::new(|_| {}));
        let (dcbaa, cmd, ev, erst, inp, out, ep0, buf) = (
            BASE + 0x1000,
            BASE + 0x2000,
            BASE + 0x3000,
            BASE + 0x4000,
            BASE + 0x5000,
            BASE + 0x6000,
            BASE + 0x7000,
            BASE + 0x8000,
        );
        // controller setup
        x.bar_write(0, OP + 0x30, 8, dcbaa);
        x.bar_write(0, OP + 0x18, 8, cmd | 1);
        put(&ram, erst, &[ev as u32, (ev >> 32) as u32, 64, 0]);
        x.bar_write(0, 0x2028, 4, 1);
        x.bar_write(0, 0x2038, 8, ev);
        x.bar_write(0, 0x2030, 8, erst);
        x.bar_write(0, OP, 4, 1 | 4);
        // Enable Slot
        put(&ram, cmd, &[0, 0, 0, 9 << 10 | 1]);
        x.bar_write(0, DB, 4, 0);
        let find = |ty: u32| -> Option<u64> {
            (0..64).map(|i| ev + 16 * i).find(|&a| get(&ram, a + 12) >> 10 & 63 == ty && get(&ram, a + 12) & 1 == 1)
        };
        let e = find(EV_CMD).expect("command completion");
        assert_eq!(get(&ram, e + 8) >> 24, CC_SUCCESS);
        assert_eq!(get(&ram, e + 12) >> 24, 1, "slot id 1");
        // Address Device (port 1 = keyboard)
        put(&ram, dcbaa + 8, &[out as u32, (out >> 32) as u32]);
        put(&ram, inp, &[0, 3]);
        put(&ram, inp + 0x20, &[0, 0, 0, 0, 0, 0, 0, 0]);
        put(&ram, inp + 0x24, &[1 << 16]);
        put(&ram, inp + 0x40, &[0, 4 << 3 | 64 << 16, ep0 as u32 | 1, (ep0 >> 32) as u32]);
        put(&ram, cmd + 16, &[inp as u32, (inp >> 32) as u32, 0, 11 << 10 | 1 << 24 | 1]);
        x.bar_write(0, DB, 4, 0);
        assert_eq!(get(&ram, out + 12) >> 27, 2, "slot addressed");
        // GET_DESCRIPTOR(device) on EP0
        put(&ram, ep0, &[0x0100_0680, 18 << 16, 8, 2 << 10 | 1 << 6 | 3 << 16 | 1]);
        put(&ram, ep0 + 16, &[buf as u32, (buf >> 32) as u32, 18, 3 << 10 | 1 << 16 | 1]);
        put(&ram, ep0 + 32, &[0, 0, 0, 4 << 10 | 1 << 5 | 1]);
        x.bar_write(0, DB + 4, 4, 1);
        assert_eq!(get(&ram, buf) & 0xffff, 0x0112, "bLength=18, bDescriptorType=1");
        assert_eq!(find(EV_TRANSFER).map(|a| get(&ram, a + 8) >> 24), Some(CC_SUCCESS));
        // Configure the interrupt-IN endpoint, queue a buffer, then press a key.
        let (ring3, rep) = (BASE + 0x9000, BASE + 0xa000);
        put(&ram, inp, &[0, 1 | 1 << 3]);
        put(&ram, inp + 0x20 * 4, &[0, 3 << 3 | 7 << 3, ring3 as u32 | 1, (ring3 >> 32) as u32]);
        put(&ram, cmd + 32, &[inp as u32, (inp >> 32) as u32, 0, 12 << 10 | 1 << 24 | 1]);
        x.bar_write(0, DB, 4, 0);
        put(&ram, ring3, &[rep as u32, (rep >> 32) as u32, 8, 1 << 10 | 1 << 5 | 1]);
        x.bar_write(0, DB + 4, 4, 3);
        input.key(0x04, true);
        assert_eq!(get(&ram, rep + 2) & 0xff, 4, "usage 'a' in report byte 2");
    }

    /// FreeBSD deconfigures a device with Configure Endpoint, Deconfigure set and no input context at all.
    #[test]
    fn deconfigure_needs_no_input_context() {
        let ram = Arc::new(GuestRam::new(BASE, 1 << 20));
        let (mut x, _input) = Xhci::with_irq(ram.clone(), Box::new(|_| {}));
        let [dcbaa, cmd, ev, erst, inp, out, ep0, ring3] = [1, 2, 3, 4, 5, 6, 7, 8].map(|n| BASE + n * 0x1000);
        x.bar_write(0, OP + 0x30, 8, dcbaa);
        x.bar_write(0, OP + 0x18, 8, cmd | 1);
        put(&ram, erst, &[ev as u32, (ev >> 32) as u32, 64, 0]);
        x.bar_write(0, 0x2028, 4, 1);
        x.bar_write(0, 0x2038, 8, ev);
        x.bar_write(0, 0x2030, 8, erst);
        x.bar_write(0, OP, 4, 1 | 4);
        put(&ram, cmd, &[0, 0, 0, 9 << 10 | 1]);
        x.bar_write(0, DB, 4, 0);
        // Slot 1 on the keyboard's port, with its interrupt-IN endpoint configured.
        put(&ram, dcbaa + 8, &[out as u32, (out >> 32) as u32]);
        put(&ram, inp, &[0, 3]);
        put(&ram, inp + 0x24, &[1 << 16]);
        put(&ram, inp + 0x40, &[0, 4 << 3 | 64 << 16, ep0 as u32 | 1, (ep0 >> 32) as u32]);
        put(&ram, cmd + 16, &[inp as u32, (inp >> 32) as u32, 0, 11 << 10 | 1 << 24 | 1]);
        x.bar_write(0, DB, 4, 0);
        put(&ram, inp, &[0, 1 | 1 << 3]);
        put(&ram, inp + 0x20 * 4, &[0, 7 << 3, ring3 as u32 | 1, (ring3 >> 32) as u32]);
        put(&ram, cmd + 32, &[inp as u32, (inp >> 32) as u32, 0, 12 << 10 | 1 << 24 | 1]);
        x.bar_write(0, DB, 4, 0);
        assert!(x.inner.lock().unwrap().slots[1].eps[3].valid, "endpoint configured");
        // Deconfigure, with an input context pointer of 0.
        put(&ram, cmd + 48, &[0, 0, 0, 12 << 10 | 1 << 24 | 1 << 9 | 1]);
        x.bar_write(0, DB, 4, 0);
        let done = (0..64)
            .map(|i| ev + 16 * i)
            .find(|&a| {
                get(&ram, a + 12) & 1 == 1
                    && get(&ram, a + 12) >> 10 & 63 == EV_CMD
                    && get(&ram, a) == (cmd + 48) as u32
            })
            .expect("command completion");
        assert_eq!(get(&ram, done + 8) >> 24, CC_SUCCESS);
        assert!(!x.inner.lock().unwrap().slots[1].eps[3].valid, "endpoint deconfigured");
    }

    use host::{Outcome, Speed};
    use std::time::Duration;

    /// A device that answers control requests with its setup packet, takes what bulk OUT sends and gives it back
    /// on bulk IN, and stalls endpoint 2 IN.
    struct Echo {
        held: Mutex<Vec<u8>>,
    }

    impl HostDevice for Echo {
        fn speed(&self) -> Speed {
            Speed::High
        }

        fn control(&self, setup: [u8; 8], data: &mut [u8]) -> Outcome {
            let n = data.len().min(8);
            data[..n].copy_from_slice(&setup[..n]);
            Outcome::Done(n)
        }

        fn transfer(&self, endpoint: u8, _: bool, data: &mut [u8], _: &dyn Fn() -> bool) -> Outcome {
            let mut held = self.held.lock().unwrap();
            match endpoint {
                0x01 => {
                    held.extend_from_slice(data);
                    Outcome::Done(data.len())
                }
                0x81 => {
                    let n = data.len().min(held.len());
                    data[..n].copy_from_slice(&held[..n]);
                    held.drain(..n);
                    Outcome::Done(n)
                }
                _ => Outcome::Stall,
            }
        }
    }

    #[test]
    fn transfers_reach_a_host_device() {
        let ram = Arc::new(GuestRam::new(BASE, 1 << 20));
        let (mut x, _input) = Xhci::with_irq(ram.clone(), Box::new(|_| {}));
        assert!(x.attach(Arc::new(Echo { held: Mutex::default() })));
        let at = |n: u64| BASE + 0x1000 * n;
        let (dcbaa, cmd, ev, erst, inp, out, ep0) = (at(1), at(2), at(3), at(4), at(5), at(6), at(7));
        let (bulk_out, bulk_in, bad_in, buf, got) = (at(8), at(9), at(10), at(11), at(12));
        x.bar_write(0, OP + 0x30, 8, dcbaa);
        x.bar_write(0, OP + 0x18, 8, cmd | 1);
        put(&ram, erst, &[ev as u32, (ev >> 32) as u32, 64, 0]);
        x.bar_write(0, 0x2028, 4, 1);
        x.bar_write(0, 0x2038, 8, ev);
        x.bar_write(0, 0x2030, 8, erst);
        x.bar_write(0, OP, 4, 1 | 4);
        // Slot 1, on the first free port, with bulk OUT 1 (dci 2), bulk IN 1 (dci 3) and bulk IN 2 (dci 5).
        put(&ram, cmd, &[0, 0, 0, 9 << 10 | 1]);
        put(&ram, dcbaa + 8, &[out as u32, (out >> 32) as u32]);
        put(&ram, inp, &[0, 3]);
        put(&ram, inp + 0x24, &[3 << 16]);
        put(&ram, inp + 0x40, &[0, 4 << 3 | 64 << 16, ep0 as u32 | 1, (ep0 >> 32) as u32]);
        put(&ram, cmd + 16, &[inp as u32, (inp >> 32) as u32, 0, 11 << 10 | 1 << 24 | 1]);
        x.bar_write(0, DB, 4, 0);
        assert_eq!(get(&ram, out + 12) >> 27, 2, "slot addressed");
        put(&ram, inp, &[0, 1 | 1 << 2 | 1 << 3 | 1 << 5]);
        for (dci, kind, ring) in [(2, 2, bulk_out), (3, 6, bulk_in), (5, 6, bad_in)] {
            put(&ram, inp + 0x20 * (dci + 1), &[0, kind << 3, ring as u32 | 1, (ring >> 32) as u32]);
        }
        put(&ram, cmd + 32, &[inp as u32, (inp >> 32) as u32, 0, 12 << 10 | 1 << 24 | 1]);
        x.bar_write(0, DB, 4, 0);

        // Wait for the transfer event of the TRB at `trb`: its completion code and residual.
        let event = |trb: u64| -> (u32, u32) {
            for _ in 0..5000 {
                let found = (0..64).map(|i| ev + 16 * i).find(|&a| {
                    get(&ram, a + 12) & 1 == 1
                        && get(&ram, a + 12) >> 10 & 63 == EV_TRANSFER
                        && get(&ram, a) == trb as u32
                });
                if let Some(a) = found {
                    return (get(&ram, a + 8) >> 24, get(&ram, a + 8) & 0xff_ffff);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            panic!("no event for {trb:#x}");
        };
        // OUT of 12 bytes in two chained TRBs, the second with its data in the TRB itself.
        ram.write(buf, b"hello, ");
        put(&ram, bulk_out, &[buf as u32, (buf >> 32) as u32, 7, 1 << 10 | 1 << 4 | 1]);
        let word = u64::from_le_bytes(*b"usb!!\0\0\0");
        put(&ram, bulk_out + 16, &[word as u32, (word >> 32) as u32, 5, 1 << 10 | 1 << 6 | 1 << 5 | 1]);
        x.bar_write(0, DB + 4, 4, 2);
        assert_eq!(event(bulk_out + 16), (CC_SUCCESS, 0));
        // IN with room for 64: short.
        put(&ram, bulk_in, &[got as u32, (got >> 32) as u32, 64, 1 << 10 | 1 << 5 | 1 << 2 | 1]);
        x.bar_write(0, DB + 4, 4, 3);
        assert_eq!(event(bulk_in), (CC_SHORT, 52));
        let mut text = [0; 12];
        ram.read(got, &mut text);
        assert_eq!(&text, b"hello, usb!!");
        // A stall halts the endpoint.
        put(&ram, bad_in, &[got as u32, (got >> 32) as u32, 8, 1 << 10 | 1 << 5 | 1]);
        x.bar_write(0, DB + 4, 4, 5);
        assert_eq!(event(bad_in).0, CC_STALL);
        assert_eq!(get(&ram, out + 0x20 * 5) & 7, 2, "halted");
        // A control request goes to the device too.
        put(&ram, ep0, &[0x0100_0680, 8 << 16, 8, 2 << 10 | 1 << 6 | 3 << 16 | 1]);
        put(&ram, ep0 + 16, &[buf as u32 + 64, (buf >> 32) as u32, 8, 3 << 10 | 1 << 16 | 1]);
        put(&ram, ep0 + 32, &[0, 0, 0, 4 << 10 | 1 << 5 | 1]);
        x.bar_write(0, DB + 4, 4, 1);
        assert_eq!(event(ep0 + 32), (CC_SUCCESS, 0));
        assert_eq!(get(&ram, buf + 64), 0x0100_0680);
    }

    /// Takes its time over a transfer until it is let go or given up, and then has bytes for the guest.
    #[derive(Default)]
    struct Slow {
        go: std::sync::atomic::AtomicBool,
        started: std::sync::atomic::AtomicUsize,
    }

    impl HostDevice for Slow {
        fn speed(&self) -> Speed {
            Speed::High
        }

        fn control(&self, _: [u8; 8], _: &mut [u8]) -> Outcome {
            Outcome::Stall
        }

        fn transfer(&self, _: u8, _: bool, data: &mut [u8], cancelled: &dyn Fn() -> bool) -> Outcome {
            use std::sync::atomic::Ordering::SeqCst;
            self.started.fetch_add(1, SeqCst);
            while !self.go.load(SeqCst) && !cancelled() {
                std::thread::sleep(Duration::from_millis(1));
            }
            data.fill(7);
            Outcome::Done(data.len())
        }
    }

    /// With Bus Master cleared the controller takes nothing off a ring and reports nothing, and what was put in its
    /// rings waits.
    #[test]
    fn stops_when_the_guest_clears_bus_master() {
        use crate::pci::driver::{bus_master, measure_bars};
        use std::sync::atomic::Ordering::SeqCst;
        let ram = Arc::new(GuestRam::new(BASE, 1 << 20));
        let at = |n: u64| BASE + 0x1000 * n;
        let (dcbaa, cmd, ev, erst, inp, out, ep0) = (at(1), at(2), at(3), at(4), at(5), at(6), at(7));
        let (keys, report, slow_ring, slow_data) = (at(8), at(9), at(10), at(11));
        let moment = || std::thread::sleep(Duration::from_millis(100));
        let memory = || {
            let mut all = vec![0; 1 << 20];
            ram.read(BASE, &mut all);
            all
        };
        // How many events of this kind have been written.
        let events = |kind: u32| {
            (0..64)
                .map(|i| ev + 16 * i + 12)
                .filter(|&a| get(&ram, a) & 1 == 1 && get(&ram, a) >> 10 & 63 == kind)
                .count()
        };
        let slow = Arc::new(Slow::default());
        let make = || {
            let (mut x, input) = Xhci::with_irq(ram.clone(), Box::new(|_| {}));
            assert!(x.attach(slow.clone()));
            (x, input)
        };
        let start = |x: &mut Xhci| {
            x.bar_write(0, OP + 0x30, 8, dcbaa);
            x.bar_write(0, OP + 0x18, 8, cmd | 1);
            put(&ram, erst, &[ev as u32, (ev >> 32) as u32, 64, 0]);
            x.bar_write(0, 0x2028, 4, 1);
            x.bar_write(0, 0x2038, 8, ev);
            x.bar_write(0, 0x2030, 8, erst);
            x.bar_write(0, OP, 4, 1 | 4);
        };
        // A No Op command, the `n`th of the ring.
        let no_op = |x: &mut Xhci, n: u64| {
            put(&ram, cmd + 16 * n, &[0, 0, 0, 23 << 10 | 1]);
            x.bar_write(0, DB, 4, 0);
        };
        // A buffer for the keyboard's `n`th report, and one for the slow device's `n`th transfer.
        let buffer = |x: &mut Xhci, n: u64| {
            put(&ram, keys + 16 * n, &[(report + 8 * n) as u32, 0, 8, 1 << 10 | 1 << 5 | 1]);
            x.bar_write(0, DB + 4, 4, 3);
        };
        let ask = |x: &mut Xhci, n: u64| {
            put(&ram, slow_ring + 16 * n, &[(slow_data + 8 * n) as u32, 0, 8, 1 << 10 | 1 << 5 | 1]);
            x.bar_write(0, DB + 8, 4, 3);
        };

        let (mut x, input) = make();
        bus_master(&mut x, true);
        start(&mut x);
        // Slot 1 is the keyboard, with its interrupt endpoint.
        put(&ram, cmd, &[0, 0, 0, 9 << 10 | 1]);
        put(&ram, dcbaa + 8, &[out as u32, 0]);
        put(&ram, inp, &[0, 3]);
        put(&ram, inp + 0x24, &[1 << 16]);
        put(&ram, inp + 0x40, &[0, 4 << 3 | 64 << 16, ep0 as u32 | 1, 0]);
        put(&ram, cmd + 16, &[inp as u32, 0, 0, 11 << 10 | 1 << 24 | 1]);
        x.bar_write(0, DB, 4, 0);
        put(&ram, inp + 0x100, &[0, 1 | 1 << 3]);
        put(&ram, inp + 0x100 + 0x20 * 4, &[0, 3 << 3 | 7 << 3, keys as u32 | 1, 0]);
        put(&ram, cmd + 32, &[(inp + 0x100) as u32, 0, 0, 12 << 10 | 1 << 24 | 1]);
        x.bar_write(0, DB, 4, 0);
        // Slot 2 is the slow device, on the port it was given.
        {
            let mut s = x.inner.lock().unwrap();
            s.slots[2] = Slot { enabled: true, port: 2, ..Default::default() };
            s.slots[2].eps[3] = Ring { deq: slow_ring, cycle: true, valid: true };
        }
        let waits_for = |n: usize| {
            for _ in 0..2000 {
                if slow.started.load(SeqCst) == n {
                    return;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            panic!("the transfer was not begun");
        };

        // A transfer the device has in hand is given up, not reported.
        ask(&mut x, 0);
        waits_for(1);
        bus_master(&mut x, false);
        let then = memory();
        slow.go.store(true, SeqCst);
        moment();
        assert!(memory() == then, "memory was written after Bus Master was cleared");

        // What is put in while the bit is off waits, and so do a key and a device plugged in.
        no_op(&mut x, 3);
        buffer(&mut x, 0);
        input.key(0x04, true);
        x.inner.lock().unwrap().tell(0);
        let then = memory();
        moment();
        assert!(memory() == then, "served with Bus Master cleared");
        let (commands, transfers) = (events(EV_CMD), events(EV_TRANSFER));
        bus_master(&mut x, true);
        waits_for(2);
        moment();
        assert_eq!(get(&ram, report + 2) & 0xff, 4, "the key");
        assert_eq!(events(EV_CMD), commands + 1);
        assert_eq!(events(EV_TRANSFER), transfers + 2, "the key and the transfer that was given up");
        assert_eq!(get(&ram, slow_data), 0x0707_0707);

        // It is so in a machine that is suspended then, and in the one that wakes.
        bus_master(&mut x, false);
        no_op(&mut x, 4);
        x.freeze();
        let mut w = Writer::default();
        x.save(&mut w).unwrap();
        let then = memory();
        let (mut x, _input) = make();
        bus_master(&mut x, false);
        let mut r = Reader::new(&w.0);
        x.restore(&mut r).unwrap();
        r.finish().unwrap();
        x.thaw();
        moment();
        assert!(memory() == then, "served with Bus Master cleared, after waking");
        let commands = events(EV_CMD);
        bus_master(&mut x, true);
        assert_eq!(events(EV_CMD), commands + 1);

        // Another system (kexec) sets the bit before it resets the controller: the rings of the one before are left
        // alone, until the reset or a doorbell.
        bus_master(&mut x, false);
        no_op(&mut x, 5);
        measure_bars(&mut x);
        let then = memory();
        bus_master(&mut x, true);
        moment();
        assert!(memory() == then, "the rings of the system before were taken up again");
        let commands = events(EV_CMD);
        x.bar_write(0, DB, 4, 0);
        assert_eq!(events(EV_CMD), commands + 1);

        // Reset with the bit off, it waits for the bit all the same.
        bus_master(&mut x, false);
        x.bar_write(0, OP, 4, 2);
        ram.write(ev, &[0; 16 * 64]);
        ram.write(cmd, &[0; 0x1000]);
        start(&mut x);
        no_op(&mut x, 0);
        moment();
        assert_eq!(events(EV_CMD), 0, "a command was run with Bus Master cleared, after a reset");
        bus_master(&mut x, true);
        assert_eq!(events(EV_CMD), 1);
    }

    #[test]
    fn a_tablet_has_a_plain_mouse_beside_it_that_can_be_pushed() {
        let ram = Arc::new(GuestRam::new(BASE, 1 << 16));
        let (mut x, input) = Xhci::with_irq(ram, Box::new(|_| {}));
        // With a mouse of its own, there is nothing beside it.
        input.push(5, 0);
        assert!(x.inner.lock().unwrap().companion.is_none() && !input.has_beside());
        x.use_tablet();
        assert!(input.has_beside());
        input.beside(-5, 3, 1, 0);
        let s = x.inner.lock().unwrap();
        let Some(Attached::Hid(tablet)) = &s.devs[1] else { panic!("no tablet") };
        assert!(!tablet.has_report(), "the tablet is told where, not how far");
        let Some(Attached::Hid(mouse)) = &s.devs[s.companion.unwrap()] else { panic!("no mouse beside the tablet") };
        assert!(mouse.kind == Kind::Mouse && mouse.has_report());
    }

    #[test]
    fn a_gamepads_report_reaches_the_guest() {
        let ram = Arc::new(GuestRam::new(BASE, 1 << 16));
        let (mut x, input) = Xhci::with_irq(ram.clone(), Box::new(|_| {}));
        let held = PadState { buttons: usb::pad::A, left: (1000, -1000), ..PadState::default() };
        assert!(!input.gamepad(held), "off unless asked for");
        x.use_tablet();
        assert!(x.add_gamepad());
        let port = (0..NPORTS)
            .find(|&p| matches!(&x.inner.lock().unwrap().devs[p], Some(Attached::Hid(d)) if d.kind == Kind::Gamepad))
            .unwrap();
        assert_ne!(Some(port), x.inner.lock().unwrap().companion, "the mouse beside the tablet keeps its port");
        let at = |n: u64| BASE + 0x1000 * n;
        let (dcbaa, cmd, inp, out, ep0, ep1, buf) = (at(1), at(2), at(3), at(4), at(5), at(6), at(7));
        x.bar_write(0, OP + 0x30, 8, dcbaa);
        x.bar_write(0, OP + 0x18, 8, cmd | 1);
        x.bar_write(0, OP, 4, 1);
        put(&ram, cmd, &[0, 0, 0, 9 << 10 | 1]); // Enable Slot
        put(&ram, dcbaa + 8, &[out as u32, 0]);
        put(&ram, inp + 0x24, &[(port as u32 + 1) << 16]);
        put(&ram, inp + 0x40, &[0, 4 << 3 | 64 << 16, ep0 as u32 | 1, 0]);
        put(&ram, cmd + 16, &[inp as u32, 0, 0, 11 << 10 | 1 << 24 | 1]); // Address Device
        x.bar_write(0, DB, 4, 0);
        put(&ram, inp + 4, &[1 | 1 << 3]);
        put(&ram, inp + 0x80, &[0, 7 << 3 | 16 << 16, ep1 as u32 | 1, 0]); // endpoint 1 IN, interrupt
        put(&ram, cmd + 32, &[inp as u32, 0, 0, 12 << 10 | 1 << 24 | 1]); // Configure Endpoint
        x.bar_write(0, DB, 4, 0);
        put(&ram, ep1, &[buf as u32, 0, 13, 1 << 10 | 1 << 5 | 1]);
        x.bar_write(0, DB + 4, 4, 3);
        assert!(input.gamepad(held));
        let mut report = [0; 13];
        ram.read(buf, &mut report);
        assert_eq!(report, held.report());
    }

    #[test]
    fn an_xinput_pads_rumble_arrives_from_the_guest() {
        let ram = Arc::new(GuestRam::new(BASE, 1 << 16));
        let (mut x, _input) = Xhci::with_irq(ram.clone(), Box::new(|_| {}));
        assert!(x.add_xinput_gamepad());
        let port = (0..NPORTS)
            .find(|&p| matches!(&x.inner.lock().unwrap().devs[p], Some(Attached::Hid(d)) if d.kind == Kind::XInput))
            .unwrap();
        let at = |n: u64| BASE + 0x1000 * n;
        let (dcbaa, cmd, inp, out, ep0, ring, buf) = (at(1), at(2), at(3), at(4), at(5), at(6), at(7));
        x.bar_write(0, OP + 0x30, 8, dcbaa);
        x.bar_write(0, OP + 0x18, 8, cmd | 1);
        x.bar_write(0, OP, 4, 1);
        put(&ram, cmd, &[0, 0, 0, 9 << 10 | 1]); // Enable Slot
        put(&ram, dcbaa + 8, &[out as u32, 0]);
        put(&ram, inp + 0x24, &[(port as u32 + 1) << 16]);
        put(&ram, inp + 0x40, &[0, 4 << 3 | 64 << 16, ep0 as u32 | 1, 0]);
        put(&ram, cmd + 16, &[inp as u32, 0, 0, 11 << 10 | 1 << 24 | 1]); // Address Device
        x.bar_write(0, DB, 4, 0);
        put(&ram, inp + 4, &[1 | 1 << 2]);
        put(&ram, inp + 0x60, &[0, 3 << 3 | 32 << 16, ring as u32 | 1, 0]); // endpoint 1 OUT, interrupt
        put(&ram, cmd + 32, &[inp as u32, 0, 0, 12 << 10 | 1 << 24 | 1]); // Configure Endpoint
        x.bar_write(0, DB, 4, 0);
        ram.write(buf, &[0, 8, 0, 0xc0, 0x40, 0, 0, 0]);
        put(&ram, ring, &[buf as u32, 0, 8, 1 << 10 | 1 << 5 | 1]);
        x.bar_write(0, DB + 4, 4, 2);
        assert_eq!(crate::gamepad::rumbling(), 0xc040);
        assert_eq!(x.inner.lock().unwrap().slots[1].eps[2].deq, ring + 16, "the buffer was taken");
        // The same message with its bytes in the TRB instead of an address.
        let message = u32::from_le_bytes([0, 8, 0, 0x99]);
        put(&ram, ring + 16, &[message, 0x33, 8, 1 << 10 | 1 << 6 | 1 << 5 | 1]);
        x.bar_write(0, DB + 4, 4, 2);
        assert_eq!(crate::gamepad::rumbling(), 0x9933);
    }

    #[test]
    fn a_tablet_does_not_push_out_a_device_plugged_in_before() {
        let ram = Arc::new(GuestRam::new(BASE, 1 << 16));
        let (mut x, input) = Xhci::with_irq(ram, Box::new(|_| {}));
        assert!(x.attach(Arc::new(Counting)));
        let at = (0..USB2_PORTS).find(|&p| matches!(x.inner.lock().unwrap().devs[p], Some(Attached::Host(_)))).unwrap();
        x.use_tablet();
        input.push(4, 4);
        let s = x.inner.lock().unwrap();
        assert!(matches!(s.devs[at], Some(Attached::Host(_))), "the device is still there");
        let port = s.companion.expect("a free port for the mouse");
        assert_ne!(port, at);
        let Some(Attached::Hid(mouse)) = &s.devs[port] else { panic!("no mouse beside the tablet") };
        assert!(mouse.kind == Kind::Mouse && mouse.has_report());
    }

    /// Linux sends so little data in the TRB itself, others point at it: both must reach the tablet.
    #[test]
    fn the_resolution_multiplier_is_set_over_the_ring() {
        for immediate in [true, false] {
            let ram = Arc::new(GuestRam::new(BASE, 1 << 16));
            let (mut x, input) = Xhci::with_irq(ram.clone(), Box::new(|_| {}));
            x.use_tablet();
            let at = |n: u64| BASE + 0x1000 * n;
            let (dcbaa, cmd, inp, out, ep0, buf) = (at(1), at(2), at(3), at(4), at(5), at(6));
            x.bar_write(0, OP + 0x30, 8, dcbaa);
            x.bar_write(0, OP + 0x18, 8, cmd | 1);
            x.bar_write(0, OP, 4, 1);
            put(&ram, cmd, &[0, 0, 0, 9 << 10 | 1]);
            put(&ram, dcbaa + 8, &[out as u32, 0]);
            put(&ram, inp + 0x24, &[2 << 16]);
            put(&ram, inp + 0x40, &[0, 4 << 3 | 64 << 16, ep0 as u32 | 1, 0]);
            put(&ram, cmd + 16, &[inp as u32, 0, 0, 11 << 10 | 1 << 24 | 1]);
            x.bar_write(0, DB, 4, 0);
            // SET_REPORT of the feature, one byte turning both multipliers on.
            put(&ram, ep0, &[0x0300_0921, 1 << 16, 8, 2 << 10 | 1 << 6 | 2 << 16 | 1]);
            ram.write(buf, &[5]);
            let (first, mark) = if immediate { (5, 1 << 6) } else { (buf as u32, 0) };
            put(&ram, ep0 + 16, &[first, 0, 1, 3 << 10 | mark | 1]);
            put(&ram, ep0 + 32, &[0, 0, 0, 4 << 10 | 1 << 16 | 1 << 5 | 1]);
            x.bar_write(0, DB + 4, 4, 1);
            input.pointer(0, 0, 0, 5, 0);
            let s = x.inner.lock().unwrap();
            let Some(Attached::Hid(tablet)) = &s.devs[1] else { panic!("no tablet") };
            assert!(tablet.has_report(), "immediate: {immediate}");
        }
    }

    /// Wait for the transfer event whose first word is `param`: completion code, length and whether it is event data.
    fn transfer_event(ram: &GuestRam, ev: u64, param: u32) -> (u32, u32, bool) {
        for _ in 0..2000 {
            let found = (0..64).map(|i| ev + 16 * i).find(|&a| {
                get(ram, a + 12) & 1 == 1 && get(ram, a + 12) >> 10 & 63 == EV_TRANSFER && get(ram, a) == param
            });
            if let Some(a) = found {
                return (get(ram, a + 8) >> 24, get(ram, a + 8) & 0xff_ffff, get(ram, a + 12) & 4 != 0);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("no event for {param:#x}");
    }

    /// As Windows does it: no interrupt on the data TRBs, but an Event Data TRB chained to each stage, whose event
    /// carries the number of bytes moved.
    #[test]
    fn event_data_trbs_report_what_moved() {
        const ED: u32 = EV_DATA_TYPE | 1 << 5 | 1;
        const EV_DATA_TYPE: u32 = TRB_EVDATA << 10;
        let ram = Arc::new(GuestRam::new(BASE, 1 << 20));
        let (mut x, input) = Xhci::with_irq(ram.clone(), Box::new(|_| {}));
        assert!(x.attach(Arc::new(Echo { held: Mutex::default() })));
        let at = |n: u64| BASE + 0x1000 * n;
        let (dcbaa, cmd, ev, erst, inp, buf) = (at(1), at(2), at(3), at(4), at(5), at(11));
        let (out1, kbd_ep0, kbd_int) = (at(6), at(7), at(8));
        let (out2, drive_ep0, drive_in) = (at(12), at(13), at(14));
        x.bar_write(0, OP + 0x30, 8, dcbaa);
        x.bar_write(0, OP + 0x18, 8, cmd | 1);
        put(&ram, erst, &[ev as u32, (ev >> 32) as u32, 64, 0]);
        x.bar_write(0, 0x2028, 4, 1);
        x.bar_write(0, 0x2038, 8, ev);
        x.bar_write(0, 0x2030, 8, erst);
        x.bar_write(0, OP, 4, 1 | 4);
        // Slot 1 is the keyboard (port 1), slot 2 the drive (port 3); each gets EP0 and one IN endpoint.
        let mut next = cmd;
        let mut command = |x: &mut Xhci, words: [u32; 4]| {
            put(&ram, next, &words);
            next += 16;
            x.bar_write(0, DB, 4, 0);
        };
        for (slot, port, out, ep0, ring, kind) in
            [(1, 1, out1, kbd_ep0, kbd_int, 7), (2, 3, out2, drive_ep0, drive_in, 6)]
        {
            command(&mut x, [0, 0, 0, 9 << 10 | 1]);
            put(&ram, dcbaa + 8 * slot, &[out as u32, (out >> 32) as u32]);
            put(&ram, inp, &[0, 3]);
            put(&ram, inp + 0x24, &[port << 16]);
            put(&ram, inp + 0x40, &[0, 4 << 3 | 64 << 16, ep0 as u32 | 1, (ep0 >> 32) as u32]);
            command(&mut x, [inp as u32, (inp >> 32) as u32, 0, 11 << 10 | (slot as u32) << 24 | 1]);
            put(&ram, inp, &[0, 1 | 1 << 3]);
            put(&ram, inp + 0x20 * 4, &[0, kind << 3, ring as u32 | 1, (ring >> 32) as u32]);
            command(&mut x, [inp as u32, (inp >> 32) as u32, 0, 12 << 10 | (slot as u32) << 24 | 1]);
        }
        // GET_DESCRIPTOR(device) on both: setup, data + event data, status + event data.
        for (slot, ep0, tag) in [(1, kbd_ep0, 0x100u32), (2, drive_ep0, 0x200)] {
            put(&ram, ep0, &[0x0100_0680, 18 << 16, 8, 2 << 10 | 1 << 6 | 3 << 16 | 1]);
            put(&ram, ep0 + 16, &[buf as u32, (buf >> 32) as u32, 18, 3 << 10 | 1 << 16 | 1 << 4 | 1]);
            put(&ram, ep0 + 32, &[tag + 1, 0, 0, ED]);
            put(&ram, ep0 + 48, &[0, 0, 0, 4 << 10 | 1 << 4 | 1]);
            put(&ram, ep0 + 64, &[tag + 2, 0, 0, ED]);
            x.bar_write(0, DB + 4 * slot, 4, 1);
        }
        assert_eq!(transfer_event(&ram, ev, 0x101), (CC_SUCCESS, 18, true));
        assert_eq!(transfer_event(&ram, ev, 0x102), (CC_SUCCESS, 0, true));
        // The echo answers with the 8 bytes of the setup packet.
        assert_eq!(transfer_event(&ram, ev, 0x201), (CC_SHORT, 8, true));
        assert_eq!(transfer_event(&ram, ev, 0x202), (CC_SUCCESS, 0, true));
        // A bulk or interrupt transfer, likewise. First the drive's, short by all 64 bytes.
        put(&ram, drive_in, &[buf as u32, (buf >> 32) as u32, 64, 1 << 10 | 1 << 4 | 1 << 2 | 1]);
        put(&ram, drive_in + 16, &[0x203, 0, 0, ED]);
        x.bar_write(0, DB + 8, 4, 3);
        assert_eq!(transfer_event(&ram, ev, 0x203), (CC_SHORT, 0, true));
        // Then the keyboard's report, 8 bytes into an 8-byte buffer, twice to see that the ring moves past both TRBs.
        for (i, tag) in [(0, 0x103u32), (1, 0x104)] {
            put(&ram, kbd_int + 32 * i, &[buf as u32, (buf >> 32) as u32, 8, 1 << 10 | 1 << 4 | 1]);
            put(&ram, kbd_int + 32 * i + 16, &[tag, 0, 0, ED]);
            x.bar_write(0, DB + 4, 4, 3);
            input.key(0x04, i == 0);
            assert_eq!(transfer_event(&ram, ev, tag), (CC_SUCCESS, 8, true));
        }
    }

    /// Data stages that add up to more than the length field holds, or more than u32 does on a ring that loops.
    #[test]
    fn bytes_moved_on_the_control_ring_do_not_overflow() {
        const ED: u32 = TRB_EVDATA << 10 | 1 << 5 | 1;
        let ram = Arc::new(GuestRam::new(BASE, 1 << 20));
        let (mut x, _input) = Xhci::with_irq(ram.clone(), Box::new(|_| {}));
        let at = |n: u64| BASE + 0x1000 * n;
        let (dcbaa, cmd, ev, erst, inp, buf) = (at(1), at(2), at(3), at(4), at(5), at(6));
        let (out1, looped, out2, long) = (at(7), at(8), at(9), at(16));
        x.bar_write(0, OP + 0x30, 8, dcbaa);
        x.bar_write(0, OP + 0x18, 8, cmd | 1);
        put(&ram, erst, &[ev as u32, (ev >> 32) as u32, 64, 0]);
        x.bar_write(0, 0x2028, 4, 1);
        x.bar_write(0, 0x2038, 8, ev);
        x.bar_write(0, 0x2030, 8, erst);
        x.bar_write(0, OP, 4, 1 | 4);
        // Slot 1 on the keyboard's port, slot 2 on the pointer's.
        let mut next = cmd;
        for (slot, port, out, ep0) in [(1u64, 1u32, out1, looped), (2, 2, out2, long)] {
            put(&ram, next, &[0, 0, 0, 9 << 10 | 1]);
            put(&ram, dcbaa + 8 * slot, &[out as u32, (out >> 32) as u32]);
            put(&ram, inp, &[0, 3]);
            put(&ram, inp + 0x24, &[port << 16]);
            put(&ram, inp + 0x40, &[0, 4 << 3 | 64 << 16, ep0 as u32 | 1, (ep0 >> 32) as u32]);
            put(&ram, next + 16, &[inp as u32, (inp >> 32) as u32, 0, 11 << 10 | (slot as u32) << 24 | 1]);
            next += 32;
            x.bar_write(0, DB, 4, 0);
        }
        // A full-length data TRB and a link back to it, walked until the controller gives up on the ring.
        put(&ram, looped, &[buf as u32, (buf >> 32) as u32, 0x1ffff, 3 << 10 | 1]);
        put(&ram, looped + 16, &[looped as u32, (looped >> 32) as u32, 0, TRB_LINK << 10 | 1]);
        x.bar_write(0, DB + 4, 4, 1);
        // 384 of them, 0x2fffe80 bytes in all, then an Event Data TRB: its length is all ones, its code untouched.
        for i in 0..384 {
            put(&ram, long + 16 * i, &[buf as u32, (buf >> 32) as u32, 0x1ffff, 3 << 10 | 1]);
        }
        put(&ram, long + 16 * 384, &[0x777, 0, 0, ED]);
        x.bar_write(0, DB + 8, 4, 1);
        assert_eq!(transfer_event(&ram, ev, 0x777), (CC_SUCCESS, 0xff_ffff, true));
    }

    #[test]
    fn survives_anything_the_guest_does() {
        use crate::fuzz::Rng;
        for seed in crate::fuzz::seeds("xhci registers", 300) {
            let mut rng = Rng::new(seed);
            let (mut x, input) = Xhci::with_irq(rng.ram(), Box::new(|_| {}));
            // Rings somewhere, and running.
            let (dcbaa, ring) = (rng.value(), rng.value() | 1);
            x.bar_write(0, OP + 0x30, 8, dcbaa);
            x.bar_write(0, OP + 0x18, 8, ring);
            x.bar_write(0, 0x2028, 4, 1);
            x.bar_write(0, 0x2030, 8, rng.value());
            x.bar_write(0, OP, 4, 1 | 4);
            for _ in 0..300 {
                match rng.below(6) {
                    0 => x.bar_write(0, DB + rng.below(10) * 4, 4, rng.below(34)),
                    1 => x.bar_write(0, OP + (rng.below(0x40) & !3), 4, rng.value()),
                    2 => x.bar_write(0, PORT0 + rng.below(NPORTS as u64) * 16, 4, rng.value()),
                    3 => x.bar_write(0, 0x2000 + (rng.below(0x40) & !3), 8, rng.value()),
                    4 => input.key(rng.below(256) as u8, rng.below(2) == 0),
                    _ => {
                        x.bar_read(0, rng.below(0x3000) & !3, 4);
                    }
                }
            }
        }
    }

    /// A device that refuses every request, and counts them.
    struct Refusing(std::sync::atomic::AtomicUsize);

    impl HostDevice for Refusing {
        fn speed(&self) -> Speed {
            Speed::High
        }
        fn control(&self, _: [u8; 8], _: &mut [u8]) -> Outcome {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Outcome::Stall
        }
        fn transfer(&self, _: u8, _: bool, _: &mut [u8], _: &dyn Fn() -> bool) -> Outcome {
            self.control([0; 8], &mut [])
        }
    }

    /// A stall halts the endpoint until the guest resets it, even where the guest has taken its context away.
    #[test]
    fn a_stalled_request_is_not_made_again_and_again() {
        let ram = Arc::new(GuestRam::new(BASE, 1 << 20));
        let (mut x, _input) = Xhci::with_irq(ram.clone(), Box::new(|_| {}));
        let device = Arc::new(Refusing(Default::default()));
        assert!(x.attach(device.clone()));
        let [dcbaa, cmd, ev, erst, inp, out, ep0] = [1, 2, 3, 4, 5, 6, 7].map(|n| BASE + n * 0x1000);
        x.bar_write(0, OP + 0x30, 8, dcbaa);
        x.bar_write(0, OP + 0x18, 8, cmd | 1);
        put(&ram, erst, &[ev as u32, (ev >> 32) as u32, 64, 0]);
        x.bar_write(0, 0x2028, 4, 1);
        x.bar_write(0, 0x2038, 8, ev);
        x.bar_write(0, 0x2030, 8, erst);
        x.bar_write(0, OP, 4, 1 | 4);
        put(&ram, cmd, &[0, 0, 0, 9 << 10 | 1]);
        x.bar_write(0, DB, 4, 0);
        put(&ram, dcbaa + 8, &[out as u32, (out >> 32) as u32]);
        put(&ram, inp, &[0, 3]);
        put(&ram, inp + 0x24, &[3 << 16]);
        put(&ram, inp + 0x40, &[0, 4 << 3 | 64 << 16, ep0 as u32 | 1, (ep0 >> 32) as u32]);
        put(&ram, cmd + 16, &[inp as u32, (inp >> 32) as u32, 0, 11 << 10 | 1 << 24 | 1]);
        x.bar_write(0, DB, 4, 0);
        assert_eq!(get(&ram, out + 12) >> 27, 2, "slot addressed");
        // The context is gone from where it was.
        put(&ram, dcbaa + 8, &[0, 0]);
        put(&ram, ep0, &[0x0100_0680, 18 << 16, 8, 2 << 10 | 1 << 6 | 3 << 16 | 1]);
        put(&ram, ep0 + 16, &[ev as u32, (ev >> 32) as u32, 18, 3 << 10 | 1 << 16 | 1]);
        put(&ram, ep0 + 32, &[0, 0, 0, 4 << 10 | 1 << 5 | 1]);
        x.bar_write(0, DB + 4, 4, 1);
        // The request is made on a thread of its own, which a busy machine may not run for a while.
        let made = || device.0.load(std::sync::atomic::Ordering::SeqCst);
        let until = std::time::Instant::now() + Duration::from_secs(10);
        while made() == 0 && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(made(), 1);
        // And once it is over, it is not made again.
        assert!(x.settle(Duration::from_secs(10)), "the endpoint goes quiet");
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(made(), 1);
    }

    /// A device of the host's that does whatever it likes: moves some bytes, more than asked, or none, stalls, fails.
    struct Fickle(u64);

    impl Fickle {
        /// What to do is drawn from the request itself, not from the order requests arrive in from the endpoints'
        /// threads, so that a seed that fails fails again.
        fn outcome(&self, request: &[u8], data: &mut [u8]) -> Outcome {
            let words = request.iter().chain(data.iter()).map(|&b| b as u64).chain([data.len() as u64]);
            let hash = words.fold(self.0, |h, w| (h ^ w).wrapping_mul(0x100_0000_01b3));
            let mut rng = crate::fuzz::Rng::new(hash);
            data.iter_mut().for_each(|b| *b = rng.below(256) as u8);
            match rng.below(4) {
                0 => Outcome::Stall,
                1 => Outcome::Failed,
                _ => Outcome::Done(rng.below(data.len() as u64 + 16) as usize),
            }
        }
    }

    impl HostDevice for Fickle {
        fn speed(&self) -> Speed {
            Speed::High
        }
        fn control(&self, setup: [u8; 8], data: &mut [u8]) -> Outcome {
            self.outcome(&setup, data)
        }
        fn transfer(&self, endpoint: u8, interrupt: bool, data: &mut [u8], _: &dyn Fn() -> bool) -> Outcome {
            self.outcome(&[endpoint, interrupt as u8], data)
        }
    }

    /// Commands and transfers that make sense, mostly, with contexts, rings and buffers that may not.
    #[test]
    fn survives_any_command_or_transfer() {
        use crate::fuzz::{Rng, BASE};
        // Where things go: the controller's own structures at the start of memory, then rings, then contexts.
        let (dcbaa, cmd, erst, ev) = (BASE, BASE + 0x1000, BASE + 0x2000, BASE + 0x3000);
        fn ring(k: u64) -> u64 {
            BASE + 0x4000 + k * 0x1000
        }
        const RINGS: u64 = 8;
        fn context(k: u64) -> u64 {
            BASE + 0x10000 + k * 0x1000
        }
        const CMD_TRBS: u64 = 255;
        // The threads of the host's device still run as they are scheduled: name the seed of a failure.
        struct Seed(u64);
        impl Drop for Seed {
            fn drop(&mut self) {
                if std::thread::panicking() {
                    eprintln!("survives_any_command_or_transfer failed with seed {}", self.0);
                }
            }
        }
        for seed in crate::fuzz::seeds("xhci commands", 100) {
            let _seed = Seed(seed);
            let mut rng = Rng::new(seed);
            let ram = rng.ram();
            let (mut x, input) = Xhci::with_irq(ram.clone(), Box::new(|_| {}));
            if seed % 2 == 1 {
                assert!(x.attach(Arc::new(Fickle(seed))));
            }
            // A place: in memory and where it belongs, mostly; anywhere at all now and then.
            let somewhere = |rng: &mut Rng, usual: fn(u64) -> u64, n: u64| {
                if rng.below(8) == 0 {
                    rng.value()
                } else {
                    usual(rng.below(n))
                }
            };
            for slot in 0..=NSLOTS as u64 {
                let at = somewhere(&mut rng, context, 16);
                put(&ram, dcbaa + 8 * slot, &[at as u32, (at >> 32) as u32]);
            }
            put(&ram, erst, &[ev as u32, 0, 64, 0]);
            x.bar_write(0, OP + 0x30, 8, dcbaa);
            x.bar_write(0, OP + 0x18, 8, cmd | 1);
            x.bar_write(0, 0x2028, 4, 1 + rng.below(2));
            x.bar_write(0, 0x2038, 8, ev);
            x.bar_write(0, 0x2030, 8, erst);
            x.bar_write(0, OP, 4, 1 | 4);
            let (mut next, mut cycle) = (0, 1);
            for _ in 0..150 {
                match rng.below(8) {
                    // A command.
                    0..=2 => {
                        let kinds = [9, 9, 10, 11, 11, 12, 12, 13, 14, 15, 16, 17, 23, rng.below(64) as u32];
                        let kind = kinds[rng.below(kinds.len() as u64) as usize];
                        let inp = somewhere(&mut rng, context, 16);
                        let param = if kind == 16 { somewhere(&mut rng, ring, RINGS) } else { inp };
                        // An input context to go with it: which contexts it adds, its port, its rings.
                        if kind == 11 || kind == 12 || kind == 13 {
                            let (drop, add) = (rng.next() as u32 & !3, rng.next() as u32 | (rng.below(2) as u32) << 1);
                            let port = if rng.below(4) == 0 { rng.below(256) } else { 1 + rng.below(NPORTS as u64) };
                            if ram.contains(inp, 0x420) {
                                put(&ram, inp, &[drop, add]);
                                put(&ram, inp + 0x24, &[(port as u32) << 16]);
                                for dci in 1..32 {
                                    let at = somewhere(&mut rng, ring, RINGS) | rng.below(2);
                                    let kind = rng.below(8) as u32;
                                    put(
                                        &ram,
                                        inp + 0x20 * (dci + 1),
                                        &[0, kind << 3 | 64 << 16, at as u32, (at >> 32) as u32],
                                    );
                                }
                            }
                        }
                        // Mostly one of the first few, which are the ones enabled.
                        let slot = match rng.below(8) {
                            0 => rng.below(256),
                            1 => 1 + rng.below(NSLOTS as u64),
                            _ => 1 + rng.below(4),
                        } as u32;
                        let flags = (rng.below(2) as u32) << 9 | (rng.below(32) as u32) << 16;
                        let words = [param as u32, (param >> 32) as u32, 0, kind << 10 | slot << 24 | flags | cycle];
                        put(&ram, cmd + 16 * next, &words);
                        next += 1;
                        // Round again at the end, by a link that toggles the cycle.
                        if next == CMD_TRBS {
                            put(&ram, cmd + 16 * next, &[cmd as u32, 0, 0, TRB_LINK << 10 | 2 | cycle]);
                            (next, cycle) = (0, cycle ^ 1);
                        }
                        x.bar_write(0, DB, 4, 0);
                    }
                    // A ring of transfers, and its doorbell.
                    3..=5 => {
                        let at = ring(rng.below(RINGS));
                        let kinds = [TRB_NORMAL, TRB_SETUP, TRB_DATA, TRB_STATUS, TRB_EVDATA, TRB_LINK, 8, 0];
                        for i in 0..rng.below(256) {
                            let kind = kinds[rng.below(kinds.len() as u64) as usize];
                            let kind = if kind == 0 { rng.below(64) as u32 } else { kind };
                            let pointer = match kind {
                                TRB_LINK => somewhere(&mut rng, ring, RINGS),
                                TRB_SETUP => rng.next() & !0xffff_0000_0000_0000 | rng.below(64) << 48,
                                _ => rng.value(),
                            };
                            let length = if rng.below(8) == 0 { rng.next() as u32 } else { rng.below(80) as u32 };
                            let flags = rng.next() as u32 & (1 << 2 | 1 << 4 | 1 << 5 | 1 << 6 | 1 << 16 | 3 << 16 | 2);
                            let cycle = if rng.below(16) == 0 { 0 } else { 1 };
                            put(
                                &ram,
                                at + 16 * i,
                                &[pointer as u32, (pointer >> 32) as u32, length, kind << 10 | flags | cycle],
                            );
                        }
                        let slot = if rng.below(4) == 0 { 1 + rng.below(NSLOTS as u64 + 1) } else { 1 + rng.below(4) };
                        x.bar_write(
                            0,
                            DB + 4 * slot,
                            4,
                            if rng.below(4) == 0 { rng.value() } else { 1 + rng.below(31) },
                        );
                    }
                    6 => {
                        input.key(rng.below(256) as u8, rng.below(2) == 0);
                        input.mouse(rng.below(256) as i8, rng.below(256) as i8, rng.below(8) as u8, 0);
                    }
                    _ => match rng.below(4) {
                        0 => x.bar_write(0, PORT0 + rng.below(NPORTS as u64) * 16, 4, rng.next() & !2),
                        1 => x.bar_write(0, 0x2020, 4, rng.below(4)),
                        2 => x.bar_write(0, 0x2028, 4, rng.below(4)),
                        _ => x.bar_write(0, OP + 4, 4, rng.value()),
                    },
                }
            }
            // The threads of the host's device let go of the controller as it goes.
            x.settle(Duration::from_secs(2));
        }
    }

    #[test]
    fn a_real_device_comes_back_as_plugged_in_again() {
        struct Real;
        impl HostDevice for Real {
            fn speed(&self) -> Speed {
                Speed::High
            }
            fn control(&self, _: [u8; 8], _: &mut [u8]) -> host::Outcome {
                host::Outcome::Stall
            }
            fn transfer(&self, _: u8, _: bool, _: &mut [u8], _: &dyn Fn() -> bool) -> host::Outcome {
                host::Outcome::Stall
            }
        }
        let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 16));
        let machine = || Inner::new(ram.clone(), Box::new(|_| {}));
        let mut before = machine();
        before.devs[2] = Some(Attached::Host(Arc::new(Real)));
        before.reset();
        // The guest has seen it and set it up.
        before.ports[2] = Port { csc: false, ped: true, pls: 0, ..before.ports[2] };
        let mut w = Writer::default();
        before.save(&mut w).unwrap();

        // Still there: it shows as changed. Gone: it shows as unplugged.
        for present in [true, false] {
            let mut after = machine();
            if present {
                after.devs[2] = Some(Attached::Host(Arc::new(Real)));
                after.reset();
            }
            let mut r = Reader::new(&w.0);
            after.restore(&mut r).unwrap();
            r.finish().unwrap();
            let port = after.ports[2];
            assert_eq!((port.ccs, port.ped, port.csc), (present, false, true));
            assert_eq!(after.replugged, [2]);
        }
    }

    /// Why a resumed machine is given every device it was suspended with: they are known by their ports, so without
    /// the sensor the drive behind it moves down, gets the sensor's saved bytes and is pulled out.
    #[test]
    fn a_drive_behind_a_sensor_stays_only_if_the_sensor_does() {
        struct Named(&'static [u8]);
        impl HostDevice for Named {
            fn speed(&self) -> Speed {
                Speed::High
            }
            fn control(&self, _: [u8; 8], _: &mut [u8]) -> host::Outcome {
                host::Outcome::Stall
            }
            fn transfer(&self, _: u8, _: bool, _: &mut [u8], _: &dyn Fn() -> bool) -> host::Outcome {
                host::Outcome::Stall
            }
            fn save(&self) -> Option<Vec<u8>> {
                Some(self.0.to_vec())
            }
            fn restore(&self, state: &[u8]) -> Result<(), String> {
                (state == self.0).then_some(()).ok_or_else(|| "another device".into())
            }
        }
        let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 16));
        let machine = |names: &[&'static [u8]]| {
            let mut inner = Inner::new(ram.clone(), Box::new(|_| {}));
            for (port, &name) in names.iter().enumerate() {
                inner.devs[port] = Some(Attached::Host(Arc::new(Named(name))));
            }
            inner.reset();
            inner
        };
        let mut w = Writer::default();
        machine(&[b"sensor", b"drive"]).save(&mut w).unwrap();

        for (names, replugged) in [(&[b"sensor" as &[u8], b"drive"][..], &[][..]), (&[b"drive"], &[0, 1])] {
            let mut after = machine(names);
            after.restore(&mut Reader::new(&w.0)).unwrap();
            assert_eq!(after.replugged, replugged);
        }
    }

    #[test]
    fn a_drive_is_plugged_in_and_pulled_out_while_the_guest_runs() {
        struct Drive(u64);
        impl HostDevice for Drive {
            fn speed(&self) -> Speed {
                Speed::High
            }
            fn control(&self, _: [u8; 8], _: &mut [u8]) -> host::Outcome {
                host::Outcome::Stall
            }
            fn transfer(&self, _: u8, _: bool, _: &mut [u8], cancelled: &dyn Fn() -> bool) -> host::Outcome {
                // Waits for something to do, as a drive waits for a command.
                while !cancelled() {
                    std::thread::sleep(Duration::from_millis(1));
                }
                host::Outcome::Failed
            }
            fn image(&self) -> Option<(u64, u64, bool)> {
                Some((1, self.0, true))
            }
        }
        let base = 0x4000_0000;
        let ram = Arc::new(GuestRam::new(base, 1 << 20));
        let (mut x, input) = Xhci::with_irq(ram.clone(), Box::new(|_| {}));
        let [erst, events, data, transfers, dcbaa, context] =
            [base + 0x1000, base + 0x2000, base + 0x4000, base + 0x5000, base + 0x6000, base + 0x7000];
        ram.write(erst, &events.to_le_bytes());
        ram.write(erst + 8, &64u32.to_le_bytes());
        x.bar_write(0, 0x2028, 4, 1);
        x.bar_write(0, 0x2038, 8, events);
        x.bar_write(0, 0x2030, 8, erst);
        x.bar_write(0, OP + 0x30, 8, dcbaa);
        ram.write(dcbaa + 8, &context.to_le_bytes());
        x.bar_write(0, OP, 4, 1);
        let port_events = || {
            (0..64)
                .filter(|&i| {
                    get(&ram, events + 16 * i + 12) >> 10 & 63 == EV_PORT && get(&ram, events + 16 * i + 12) & 1 == 1
                })
                .map(|i| get(&ram, events + 16 * i) >> 24)
                .collect::<Vec<_>>()
        };
        assert!(!input.writable_drives());
        // What starting the controller reported of the keyboard and mouse.
        let at_start = port_events().len();
        input.plug(Arc::new(Drive(7))).unwrap();
        // The keyboard and the mouse have the first two ports.
        assert_eq!(port_events()[at_start..], [3]);
        assert_eq!(x.bar_read(0, PORT0 + 2 * 16, 4) & (1 | 1 << 17), 1 | 1 << 17);
        assert!(input.writable_drives());
        assert!(input.plug(Arc::new(Drive(7))).unwrap_err().contains("already"));
        assert!(input.unplug(1, 8).unwrap_err().contains("not attached"));

        // The guest has a slot for it, and a transfer in hand on it.
        {
            let mut s = x.inner.lock().unwrap();
            s.slots[1] = Slot { enabled: true, port: 2, ..Default::default() };
            s.slots[1].eps[3] = Ring { deq: transfers, cycle: true, valid: true };
        }
        put(&ram, transfers, &[data as u32, 0, 64, TRB_NORMAL << 10 | 1 << 5 | 1]);
        x.bar_write(0, DB + 4, 4, 3);
        let until = Instant::now() + Duration::from_secs(5);
        while x.inner.lock().unwrap().busy == 0 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(1));
        }
        input.unplug(1, 7).unwrap();
        assert_eq!(x.bar_read(0, PORT0 + 2 * 16, 4) & (1 | 1 << 17), 1 << 17);
        assert_eq!(port_events()[at_start..], [3, 3]);
        // The transfer fails rather than waiting for ever, and the next device in the port is not given it.
        input.plug(Arc::new(Drive(8))).unwrap();
        let failed = || {
            (0..64).any(|i| {
                get(&ram, events + 16 * i + 12) >> 10 & 63 == EV_TRANSFER
                    && get(&ram, events + 16 * i + 8) >> 24 == CC_USB_TRANSACTION
            })
        };
        while !failed() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(failed());
        assert!(x.settle(Duration::from_secs(2)));
        input.unplug(1, 8).unwrap();
        // Every port taken, the next is turned down.
        let taken = (0..USB2_PORTS as u64).map(|i| input.plug(Arc::new(Drive(100 + i)))).filter(Result::is_ok).count();
        assert_eq!(taken, USB2_PORTS - 2);
        assert!(input.plug(Arc::new(Drive(200))).unwrap_err().contains("free"));
    }
}

/// What the controller shows per hardware revision (`notvm_core::hardware`); see `nvme.rs` for how the fixtures were
/// made.
#[cfg(test)]
mod revision_tests {
    use super::*;

    fn lines(hardware: u32) -> String {
        let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 20));
        let (mut x, _input) = Xhci::with_irq(ram, Box::new(|_| {}));
        x.set_hardware(hardware);
        let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let config: Vec<u8> = (0..256).map(|at| x.config().read(at, 1) as u8).collect();
        let registers: Vec<u8> =
            (0..0x40).step_by(4).flat_map(|at| (x.bar_read(0, at, 4) as u32).to_le_bytes()).collect();
        format!("xhci config {}\nxhci registers {}\n", hex(&config), hex(&registers))
    }

    fn check(hardware: u32, fixture: &str) {
        let made = lines(hardware);
        if std::env::var_os("NOTVM_DUMP_HARDWARE").is_some() {
            made.lines().for_each(|line| println!("fixture {line}"));
        }
        assert_eq!(made, fixture, "revision {hardware}");
    }

    #[test]
    fn a_controller_without_a_revision_is_what_v0_9_0_was() {
        check(notvm_core::hardware::V0_9, include_str!("../../tests/fixtures/xhci_v0_9.txt"));
    }

    #[test]
    fn a_controller_of_the_current_revision_is_a_pcie_integrated_endpoint() {
        check(notvm_core::hardware::V1_0, include_str!("../../tests/fixtures/xhci_v1_0.txt"));
    }

    /// A guest looks at its keyboard again whenever it starts, so one that has been running must find it as it was.
    #[test]
    fn only_a_keyboard_of_1_5_has_media_keys() {
        use notvm_core::hardware::{V0_9, V1_0, V1_1, V1_2, V1_4, V1_5, V1_6};
        let configuration = |revision: u32| {
            let ram = Arc::new(GuestRam::new(0x4000_0000, 1 << 20));
            let (mut x, input) = Xhci::with_irq(ram, Box::new(|_| {}));
            x.set_hardware(revision);
            assert_eq!(input.has_media_keys(), revision >= V1_5, "revision {revision}");
            let mut inner = x.inner.lock().unwrap();
            let Some(Attached::Hid(keyboard)) = inner.devs[0].as_mut() else { panic!("no keyboard") };
            keyboard.control(&[0x80, 6, 0, 2, 0, 0, 0xff, 0], &[]).unwrap()
        };
        let before = configuration(V0_9);
        for revision in [V1_0, V1_1, V1_2, V1_4] {
            assert_eq!(configuration(revision), before, "revision {revision}");
        }
        assert_ne!(configuration(V1_5), before);
        assert_eq!(configuration(V1_6), configuration(V1_5));
    }
}
