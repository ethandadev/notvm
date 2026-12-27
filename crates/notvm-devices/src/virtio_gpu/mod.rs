//! virtio-gpu over modern virtio-pci: the display adapter that gives Linux a real DRM device, which Wayland
//! compositors need. The guest renders in its own memory and tells us which parts changed; we copy those into the
//! window's picture. With `NOTVM_3D=1` and virglrenderer installed the guest's OpenGL runs on the Mac's GPU (see
//! `accel`); otherwise the guest renders with its CPU.
//!
//! virtio is recognisably virtual hardware, so this device is optional (`--gpu`).
use crate::dylib::renderer_environment;
use crate::pci::{PciConfig, PciFunction};
use crate::shared_memory::MemoryPort;
use crate::virgl::Virgl;
use doorbell::{doorbell, Bell};
use notvm_core::fb::{Cursor, Framebuffer, CURSOR_SIZE};
use notvm_core::mem::GuestRam;
use notvm_core::state::{Reader, Writer};
use notvm_core::surface::Surface;
use notvm_hv::Gic;
use renderer::Renderer;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

mod accel;
mod accel_state;
mod blob;
mod doorbell;
pub mod edid;
#[cfg(test)]
mod fuzzing;
mod journal;
mod renderer;
mod state;

pub use accel_state::MOST_SAVED;

// BAR0 layout.
const COMMON: u64 = 0x0000;
const ISR: u64 = 0x1000;
const DEVICE_CFG: u64 = 0x2000;
const NOTIFY: u64 = 0x3000;
const BAR_SIZE: u64 = 0x4000;
const NOTIFY_MULTIPLIER: u32 = 4;

const QUEUES: usize = 2; // control, cursor
const QUEUE_MAX: u16 = 256;
const F_VIRGL: u64 = 1 << 0;
const F_EDID: u64 = 1 << 1;
/// The event that says to ask for the display information again, and the interrupt bit for configuration changes.
const EVENT_DISPLAY: u32 = 1;
const ISR_CONFIG: u8 = 2;
const F_RESOURCE_BLOB: u64 = 1 << 3;
const F_CONTEXT_INIT: u64 = 1 << 4;
const F_VERSION_1: u64 = 1 << 32;
const DESC_NEXT: u16 = 1;
const DESC_WRITE: u16 = 2;
const FLAG_FENCE: u32 = 1;
/// The fence belongs to one of the context's own timelines, whose number follows the context's.
const FLAG_RING: u32 = 2;

const CMD_GET_DISPLAY_INFO: u32 = 0x100;
const CMD_CREATE_2D: u32 = 0x101;
const CMD_UNREF: u32 = 0x102;
const CMD_SET_SCANOUT: u32 = 0x103;
const CMD_FLUSH: u32 = 0x104;
const CMD_TRANSFER: u32 = 0x105;
const CMD_ATTACH_BACKING: u32 = 0x106;
const CMD_DETACH_BACKING: u32 = 0x107;
const CMD_UPDATE_CURSOR: u32 = 0x300;
const CMD_MOVE_CURSOR: u32 = 0x301;
const CMD_GET_EDID: u32 = 0x10a;
const RESP_OK: u32 = 0x1100;
const RESP_DISPLAY_INFO: u32 = 0x1101;
const RESP_EDID: u32 = 0x1104;
const ERR_UNSPEC: u32 = 0x1200;
const ERR_NO_MEMORY: u32 = 0x1201;
const ERR_RESOURCE: u32 = 0x1203;
const ERR_PARAMETER: u32 = 0x1205;

/// How long the thread that runs commands waits for the GPU before it looks at the doorbell again.
const GPU_WAIT: Duration = Duration::from_micros(50);
/// How long it sleeps for a fence of Vulkan's, which wakes it: this long only if the renderer process is gone, which
/// is then seen.
const FENCE_WAIT: Duration = Duration::from_millis(100);
/// How long it sleeps before it looks at those fences again if the renderer cannot wake it (Homebrew's cannot).
const FENCE_TICK: Duration = Duration::from_micros(100);

/// The bit of the PCI command register that lets a device reach memory.
const BUS_MASTER: u16 = 1 << 2;

/// Limits that keep a misbehaving guest from exhausting the host.
const MAX_SIDE: u32 = 8192;

/// The most commands and frames that wait for the GPU at once. The rings have no room for more commands without an
/// answer than half of this, but a guest can say there are more, and each would be kept here.
const MOST_HELD: usize = 2 * QUEUES * QUEUE_MAX as usize;
const MAX_PIXELS_TOTAL: usize = 128 << 20; // 512 MiB
/// The most 2D pictures at once. The pixels of tiny ones do not come to much, but each takes memory of ours to keep.
const MAX_RESOURCES: usize = 65536;
const MAX_BACKING_ENTRIES: u32 = 65536;
const MAX_REQUEST: usize = 24 + 8 + MAX_BACKING_ENTRIES as usize * 16;

#[derive(Clone, Copy, Default)]
struct Rect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

impl Rect {
    /// The part of `self` inside a `w`×`h` area.
    fn clip(self, w: u32, h: u32) -> Rect {
        let (x, y) = (self.x.min(w), self.y.min(h));
        Rect { x, y, w: self.w.min(w - x), h: self.h.min(h - y) }
    }
}

struct Resource {
    width: u32,
    height: u32,
    /// Red and blue swapped relative to the window's `0x00RRGGBB`.
    rgb: bool,
    pixels: Vec<u32>,
    backing: Vec<(u64, u32)>,
}

#[derive(Clone, Copy, Default)]
struct Queue {
    size: u16,
    ready: bool,
    desc: u64,
    avail: u64,
    used: u64,
    next_avail: u16,
    next_used: u16,
}

/// The most monitors the virtio specification has room for.
const MAX_MONITORS: usize = 16;

/// One monitor plugged into the adapter.
struct Monitor {
    screen: Arc<Framebuffer>,
    /// Resource shown on the screen and the part of it that is shown.
    scanout: Option<(u32, Rect)>,
    /// How the pixels lie, when what is shown is a blob.
    picture: Option<blob::Picture>,
    /// Frames a second the monitor takes.
    refresh: u32,
    /// The size of the screen the monitor is, which the guest is asked to use.
    wanted: (u32, u32),
    /// Surfaces that frames drawn by the GPU are copied into, in turn.
    frames: Vec<Arc<Surface>>,
    /// The picture of the cursor last shown here. Each monitor has a cursor of its own: a guest may show one on
    /// several at once, where it reaches over a border.
    cursor_resource: u32,
}

impl Monitor {
    fn new(screen: Arc<Framebuffer>) -> Monitor {
        let wanted = (screen.width, screen.height);
        Monitor { screen, scanout: None, picture: None, refresh: 60, wanted, frames: Vec::new(), cursor_resource: 0 }
    }
}

/// The part of the device that executes commands.
struct Engine {
    ram: Arc<GuestRam>,
    /// In the guest's order of scanouts; there is at least one.
    monitors: Vec<Monitor>,
    /// The machine is being saved: commands wait.
    frozen: bool,
    /// The guest's memory is not the adapter's to touch: see [`VirtioGpu::config_written`].
    halted: Arc<AtomicBool>,
    queues: [Queue; QUEUES],
    resources: HashMap<u32, Resource>,
    /// Resources on the host GPU (3D mode).
    hosted: HashMap<u32, accel::HostResource>,
    /// How much of the Mac's memory they may take.
    gpu_room: accel::Room,
    /// What the OpenGL contexts hold, for suspending.
    contexts: BTreeMap<u32, journal::Context>,
    /// Failed 3D commands reported so far.
    failures: u32,
    /// The rate was chosen by the user, whatever the screens' are.
    pinned: bool,
    /// Set by a command whose effect may only be told once the GPU has reached this mark.
    hold: Option<u64>,
    /// The same for a Vulkan context's fence: context, timeline and fence.
    hold_context: Option<(u32, u32, u64)>,
    /// Commands waiting for such fences. Timelines pass in any order, so these are not queued.
    context_held: Vec<((u32, u32, u64), Held)>,
    /// Guest-reachable memory, where the service that memory is sent to is, and where the window it is mapped
    /// into has been put.
    blobs: HashMap<u32, blob::Blob>,
    port: Option<MemoryPort>,
    window: Arc<AtomicU64>,
    /// What waits for the GPU, oldest first.
    held: VecDeque<(u64, Held)>,
}

/// Something to do once the GPU is far enough.
enum Held {
    /// Answer a fenced command.
    Reply { queue: usize, head: u16, response: Vec<(u64, u32)>, reply: Vec<u8> },
    /// Show a frame that is being copied, on the monitor of this number.
    Frame(usize, Arc<Surface>),
}

/// `value`, or the error for a state file that cannot be right if `wrong` says so.
fn damaged_if<T>(value: T, wrong: impl Fn(&T) -> bool) -> Result<T, String> {
    if wrong(&value) {
        Err(notvm_core::state::damaged())
    } else {
        Ok(value)
    }
}

fn le32(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4).map_or(0, |s| u32::from_le_bytes(s.try_into().unwrap()))
}

fn le64(b: &[u8], at: usize) -> u64 {
    b.get(at..at + 8).map_or(0, |s| u64::from_le_bytes(s.try_into().unwrap()))
}

fn rect(b: &[u8], at: usize) -> Rect {
    Rect { x: le32(b, at), y: le32(b, at + 4), w: le32(b, at + 8), h: le32(b, at + 12) }
}

/// A response header (echoing the request's fence) followed by `body`.
fn response(req: &[u8], status: u32, body: &[u8]) -> Vec<u8> {
    let fenced = le32(req, 4) & FLAG_FENCE != 0;
    let ring = fenced && le32(req, 4) & FLAG_RING != 0;
    let mut r = status.to_le_bytes().to_vec();
    r.extend_from_slice(&if fenced { le32(req, 4) & (FLAG_FENCE | FLAG_RING) } else { 0 }.to_le_bytes());
    r.extend_from_slice(&if fenced { le64(req, 8) } else { 0 }.to_le_bytes());
    r.extend_from_slice(&le32(req, 16).to_le_bytes());
    r.extend_from_slice(&[if ring { req.get(20).copied().unwrap_or(0) } else { 0 }, 0, 0, 0]);
    r.extend_from_slice(body);
    r
}

/// The frames a second the monitor says it takes on a screen that refreshes `millihertz` thousandths of a time a
/// second: the screen's own, as far as the monitor's range goes (48 to 125 Hz).
fn rate_for(millihertz: u32) -> u32 {
    (millihertz.saturating_add(500) / 1000).clamp(50, 120)
}

/// Tell the guest that the monitor changed: its size or its rate.
fn announce(events: &Mutex<(u32, u8)>, irq: &Mutex<Irq>) {
    {
        let mut event = events.lock().unwrap();
        event.0 |= EVENT_DISPLAY;
        event.1 = event.1.wrapping_add(1);
    }
    let mut irq = irq.lock().unwrap();
    irq.isr |= ISR_CONFIG;
    (irq.line)(true);
}

/// Copy `out.len()` bytes starting `offset` bytes into the scattered guest buffer.
fn read_backing(ram: &GuestRam, backing: &[(u64, u32)], mut offset: u64, mut out: &mut [u8]) {
    for &(addr, len) in backing {
        if out.is_empty() {
            return;
        }
        if offset >= len as u64 {
            offset -= len as u64;
            continue;
        }
        let n = out.len().min((len as u64 - offset) as usize);
        let (now, rest) = out.split_at_mut(n);
        if let Some(a) = addr.checked_add(offset).filter(|&a| ram.contains(a, n)) {
            ram.read(a, now);
        }
        out = rest;
        offset = 0;
    }
}

impl Engine {
    /// Run every request the guest has put on queue `q`. True if the guest has to be interrupted.
    fn run_queue(&mut self, q: usize, mut gl: Option<&mut dyn Renderer>) -> bool {
        let mut any = false;
        // A ring holds `size` requests: the guest cannot have more waiting than that, and one that does is
        // answered at the next doorbell, not by a pass that never ends.
        let mut budget = self.queues[q].size;
        while budget > 0 {
            budget -= 1;
            let queue = self.queues[q];
            if self.frozen
                || self.halted.load(Ordering::Acquire)
                || !queue.ready
                || queue.size == 0
                || !self.ram.contains(queue.avail, 4 + queue.size as usize * 2)
                || crate::virtio::rings_overlap(queue.size, queue.avail, queue.used)
            {
                return any;
            }
            if self.u16_at(queue.avail + 2) == queue.next_avail || self.held.len() + self.context_held.len() > MOST_HELD
            {
                return any;
            }
            // Not before the index has been read may the entry it announces be: the guest wrote that one first.
            std::sync::atomic::fence(Ordering::Acquire);
            let head = self.u16_at(queue.avail + 4 + (queue.next_avail % queue.size) as u64 * 2);
            let (request, response) = self.chain(&queue, head);
            let reply = match gl {
                _ if le32(&request, 0) == CMD_GET_EDID => self.edid(&request),
                Some(ref mut gl) => self.execute_3d(&mut **gl, &request),
                None => self.execute(&request),
            };
            self.queues[q].next_avail = queue.next_avail.wrapping_add(1);
            match (self.hold.take(), self.hold_context.take()) {
                (_, Some(fence)) => {
                    self.context_held.push((fence, Held::Reply { queue: q, head, response, reply }));
                }
                (Some(mark), None) => self.held.push_back((mark, Held::Reply { queue: q, head, response, reply })),
                (None, None) => {
                    self.complete(q, head, &response, &reply);
                    any = true;
                }
            }
            if let Some(gl) = gl.as_deref_mut() {
                any |= self.settle(gl);
            }
        }
        any
    }

    /// Give request `head` of queue `q` back to the guest, with its answer.
    fn complete(&mut self, q: usize, head: u16, response: &[(u64, u32)], reply: &[u8]) {
        let queue = self.queues[q];
        let written = self.respond(response, reply);
        let slot = queue.used.wrapping_add(4 + (queue.next_used % queue.size) as u64 * 8);
        if self.ram.contains(slot, 8) && self.ram.contains(queue.used, 4) {
            self.ram.write(slot, &(head as u32).to_le_bytes());
            self.ram.write(slot.wrapping_add(4), &written.to_le_bytes());
            // The entry must be visible before the index that publishes it.
            self.ram.publish(queue.used.wrapping_add(2), &queue.next_used.wrapping_add(1).to_le_bytes());
        }
        self.queues[q].next_used = queue.next_used.wrapping_add(1);
    }

    /// Do what the GPU has become ready for. True if the guest has to be interrupted.
    fn settle(&mut self, gl: &mut dyn Renderer) -> bool {
        let mut any = false;
        if self.halted.load(Ordering::Acquire) {
            return any;
        }
        while self.held.front().is_some_and(|&(mark, _)| gl.reached(mark)) {
            match self.held.pop_front() {
                Some((_, Held::Reply { queue, head, response, reply })) => {
                    self.complete(queue, head, &response, &reply);
                    any = true;
                }
                Some((_, Held::Frame(m, frame))) => self.monitors[m].screen.present(frame),
                None => break,
            }
        }
        if !self.context_held.is_empty() {
            for (context, timeline, fence) in gl.finished_fences() {
                any |= self.release(|held| held.0 == context && held.1 == timeline && held.2 <= fence);
            }
        }
        any
    }

    /// Answer the commands held for the context fences `passed` picks. True if there were any.
    fn release(&mut self, passed: impl Fn((u32, u32, u64)) -> bool) -> bool {
        let mut any = false;
        let mut at = 0;
        while at < self.context_held.len() {
            if !passed(self.context_held[at].0) {
                at += 1;
                continue;
            }
            if let Held::Reply { queue, head, response, reply } = self.context_held.remove(at).1 {
                self.complete(queue, head, &response, &reply);
                any = true;
            }
        }
        any
    }

    fn u16_at(&self, addr: u64) -> u16 {
        let mut b = [0; 2];
        self.ram.read(addr, &mut b);
        u16::from_le_bytes(b)
    }

    /// Gather a descriptor chain: the request bytes and the buffers the response goes into.
    fn chain(&self, queue: &Queue, head: u16) -> (Vec<u8>, Vec<(u64, u32)>) {
        let (mut request, mut response) = (Vec::new(), Vec::new());
        let mut i = head;
        for _ in 0..queue.size {
            let at = queue.desc.wrapping_add((i % queue.size) as u64 * 16);
            if !self.ram.contains(at, 16) {
                break;
            }
            let mut d = [0; 16];
            self.ram.read(at, &mut d);
            let (addr, len, flags) = (le64(&d, 0), le32(&d, 8), u16::from_le_bytes([d[12], d[13]]));
            if flags & DESC_WRITE != 0 {
                response.push((addr, len));
            } else if self.ram.contains(addr, len as usize) && request.len() + len as usize <= MAX_REQUEST {
                let start = request.len();
                request.resize(start + len as usize, 0);
                self.ram.read(addr, &mut request[start..]);
            }
            if flags & DESC_NEXT == 0 {
                break;
            }
            i = u16::from_le_bytes([d[14], d[15]]);
        }
        (request, response)
    }

    fn respond(&self, buffers: &[(u64, u32)], mut data: &[u8]) -> u32 {
        let total = data.len() as u32;
        for &(addr, len) in buffers {
            let n = data.len().min(len as usize);
            if n > 0 && self.ram.contains(addr, n) {
                self.ram.write(addr, &data[..n]);
            }
            data = &data[n..];
        }
        total - data.len() as u32
    }

    /// Whether `id` may be given `count` pieces of guest memory. Each takes memory of ours to keep, however often the
    /// guest names the same page, so all the pictures together have about as many as the guest has pages.
    fn may_back(&self, id: u32, count: usize) -> Result<(), u32> {
        let two_d = self.resources.iter().filter(|r| *r.0 != id).map(|r| r.1.backing.len());
        let three_d = self.hosted.iter().filter(|r| *r.0 != id).map(|r| r.1.backing.len());
        let blobs = self.blobs.values().map(blob::Blob::pieces);
        let held: usize = two_d.chain(three_d).chain(blobs).sum();
        let most = (self.ram.size / 2048).max(1 << 20);
        if held.saturating_add(count) > most {
            return Err(ERR_NO_MEMORY);
        }
        Ok(())
    }

    /// One command; returns the response.
    fn execute(&mut self, req: &[u8]) -> Vec<u8> {
        let kind = le32(req, 0);
        let result = match kind {
            CMD_GET_DISPLAY_INFO => Ok(self.display_info()),
            CMD_CREATE_2D => self.create(req),
            CMD_UNREF => self.unref(le32(req, 24)),
            CMD_SET_SCANOUT => self.set_scanout(req),
            CMD_FLUSH => self.flush(rect(req, 24), le32(req, 40)),
            CMD_TRANSFER => self.transfer(req),
            CMD_ATTACH_BACKING => self.attach(req),
            CMD_DETACH_BACKING => self.detach(le32(req, 24)),
            CMD_UPDATE_CURSOR => self.update_cursor(req),
            CMD_MOVE_CURSOR => self.move_cursor(req).map(|_| Vec::new()),
            _ => Err(ERR_UNSPEC),
        };
        let (status, body) = match result {
            Ok(body) if kind == CMD_GET_DISPLAY_INFO => (RESP_DISPLAY_INFO, body),
            Ok(body) => (RESP_OK, body),
            Err(e) => (e, Vec::new()),
        };
        response(req, status, &body)
    }

    fn edid(&self, req: &[u8]) -> Vec<u8> {
        let number = le32(req, 24) as usize;
        let blob = self.monitors.get(number).and_then(|m| edid::edid_for(number, m.wanted.0, m.wanted.1, m.refresh));
        let Some(blob) = blob else { return response(req, ERR_PARAMETER, &[]) };
        // `size`, padding, then room for 1024 bytes.
        let mut body = vec![0u8; 8 + 1024];
        body[..4].copy_from_slice(&(blob.len() as u32).to_le_bytes());
        body[8..8 + blob.len()].copy_from_slice(&blob);
        response(req, RESP_EDID, &body)
    }

    fn display_info(&self) -> Vec<u8> {
        let mut out = vec![0u8; MAX_MONITORS * 24];
        // The place of each is left at 0, 0: the guest arranges its monitors itself.
        for (one, m) in out.as_chunks_mut::<24>().0.iter_mut().zip(&self.monitors) {
            one[8..12].copy_from_slice(&m.wanted.0.to_le_bytes());
            one[12..16].copy_from_slice(&m.wanted.1.to_le_bytes());
            one[16..20].copy_from_slice(&1u32.to_le_bytes()); // enabled
        }
        out
    }

    /// The numbers of the monitors that show resource `id`, which can be several: X draws all of them from one.
    fn showing(&self, id: u32) -> Vec<usize> {
        let shows = |m: &Monitor| m.scanout.is_some_and(|(s, _)| s == id);
        self.monitors.iter().enumerate().filter(|(_, m)| shows(m)).map(|(number, _)| number).collect()
    }

    /// Stop showing anything on monitor `m`, including frames still on their way to it.
    fn blank(&mut self, m: usize) {
        self.held.retain(|(_, held)| !matches!(held, Held::Frame(to, _) if *to == m));
        let monitor = &mut self.monitors[m];
        monitor.scanout = None;
        monitor.picture = None;
        monitor.screen.turn_off();
    }

    /// The monitor a cursor command names. With one monitor the number is not looked at.
    fn cursor_monitor(&self, req: &[u8]) -> Result<usize, u32> {
        match le32(req, 24) as usize {
            _ if self.monitors.len() == 1 => Ok(0),
            m if m < self.monitors.len() => Ok(m),
            _ => Err(ERR_PARAMETER),
        }
    }

    /// Show the cursor on monitor `m`. The others are not touched: the guest says itself where it leaves.
    fn put_cursor(&mut self, m: usize, cursor: Cursor) -> Vec<usize> {
        self.monitors[m].screen.set_cursor(Some(cursor));
        vec![m]
    }

    /// Take the cursor off monitor `m`.
    fn hide_cursor(&mut self, m: usize) -> Vec<usize> {
        self.monitors[m].screen.set_cursor(None);
        self.monitors[m].cursor_resource = 0;
        vec![m]
    }

    /// The monitors whose picture the move changes.
    fn move_cursor(&mut self, req: &[u8]) -> Result<Vec<usize>, u32> {
        let m = self.cursor_monitor(req)?;
        self.monitors[m].screen.move_cursor(le32(req, 28), le32(req, 32));
        Ok(vec![m])
    }

    fn create(&mut self, req: &[u8]) -> Result<Vec<u8>, u32> {
        let (id, format, width, height) = (le32(req, 24), le32(req, 28), le32(req, 32), le32(req, 36));
        let rgb = match format {
            1..=2 => false,   // B8G8R8A8, B8G8R8X8
            67 | 134 => true, // R8G8B8A8, R8G8B8X8
            _ => return Err(ERR_PARAMETER),
        };
        if id == 0 || self.resources.contains_key(&id) {
            return Err(ERR_RESOURCE);
        }
        if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
            return Err(ERR_PARAMETER);
        }
        let count = width as usize * height as usize;
        if self.resources.len() >= MAX_RESOURCES {
            return Err(ERR_NO_MEMORY);
        }
        if self.resources.values().map(|r| r.pixels.len()).sum::<usize>() + count > MAX_PIXELS_TOTAL {
            return Err(ERR_NO_MEMORY);
        }
        self.resources.insert(id, Resource { width, height, rgb, pixels: vec![0; count], backing: Vec::new() });
        Ok(Vec::new())
    }

    fn unref(&mut self, id: u32) -> Result<Vec<u8>, u32> {
        self.resources.remove(&id).ok_or(ERR_RESOURCE)?;
        for m in self.showing(id) {
            self.blank(m);
        }
        Ok(Vec::new())
    }

    fn attach(&mut self, req: &[u8]) -> Result<Vec<u8>, u32> {
        let (id, count) = (le32(req, 24), le32(req, 28));
        if count > MAX_BACKING_ENTRIES || req.len() < 32 + count as usize * 16 {
            return Err(ERR_PARAMETER);
        }
        self.may_back(id, count as usize)?;
        let r = self.resources.get_mut(&id).ok_or(ERR_RESOURCE)?;
        r.backing = (0..count as usize).map(|i| (le64(req, 32 + i * 16), le32(req, 40 + i * 16))).collect();
        Ok(Vec::new())
    }

    fn detach(&mut self, id: u32) -> Result<Vec<u8>, u32> {
        self.resources.get_mut(&id).ok_or(ERR_RESOURCE)?.backing.clear();
        Ok(Vec::new())
    }

    /// Guest memory -> our copy of the resource.
    fn transfer(&mut self, req: &[u8]) -> Result<Vec<u8>, u32> {
        let (area, offset, id) = (rect(req, 24), le64(req, 40), le32(req, 48));
        let r = self.resources.get_mut(&id).ok_or(ERR_RESOURCE)?;
        let area = area.clip(r.width, r.height);
        let mut row = vec![0u8; area.w as usize * 4];
        for line in 0..area.h {
            // `offset` is where the first pixel of the rectangle sits; rows are a full resource width apart.
            let at = offset.saturating_add(line as u64 * r.width as u64 * 4);
            read_backing(&self.ram, &r.backing, at, &mut row);
            let start = (area.y + line) as usize * r.width as usize + area.x as usize;
            for (out, p) in r.pixels[start..start + area.w as usize].iter_mut().zip(row.as_chunks::<4>().0) {
                *out = u32::from_le_bytes(*p);
            }
        }
        Ok(Vec::new())
    }

    fn set_scanout(&mut self, req: &[u8]) -> Result<Vec<u8>, u32> {
        let (area, m, id) = (rect(req, 24), le32(req, 40) as usize, le32(req, 44));
        if m >= self.monitors.len() {
            return Err(ERR_PARAMETER);
        }
        if id == 0 {
            self.blank(m);
            return Ok(Vec::new());
        }
        let r = self.resources.get(&id).ok_or(ERR_RESOURCE)?;
        let view = area.clip(r.width, r.height);
        // Nothing can be made of a picture of no size, a screenshot least of all.
        if view.w == 0 || view.h == 0 {
            return Err(ERR_PARAMETER);
        }
        let monitor = &mut self.monitors[m];
        // A page flip comes through here every frame, so the old picture stays until the new one replaces it.
        if monitor.scanout.is_some_and(|(_, old)| (old.w, old.h) != (view.w, view.h)) {
            monitor.screen.blank_scanout();
        }
        monitor.screen.set_picture_size(view.w, view.h);
        monitor.screen.set_source(id, view.x, view.y);
        monitor.scanout = Some((id, view));
        // The guest flushes what it wants shown.
        Ok(Vec::new())
    }

    fn flush(&mut self, area: Rect, id: u32) -> Result<Vec<u8>, u32> {
        if !self.resources.contains_key(&id) {
            return Err(ERR_RESOURCE);
        }
        for m in self.showing(id) {
            self.show(m, area)?;
        }
        Ok(Vec::new())
    }

    /// Copy `area` (in resource coordinates) of the resource monitor `m` shows to its screen.
    fn show(&self, m: usize, area: Rect) -> Result<Vec<u8>, u32> {
        let Some((id, view)) = self.monitors[m].scanout else { return Ok(Vec::new()) };
        let r = self.resources.get(&id).ok_or(ERR_RESOURCE)?;
        let area = area.clip(r.width, r.height);
        // The overlap of the changed area and the shown part.
        let (x0, y0) = (area.x.max(view.x), area.y.max(view.y));
        let (x1, y1) = ((area.x + area.w).min(view.x + view.w), (area.y + area.h).min(view.y + view.h));
        if x0 < x1 && y0 < y1 {
            let mut pixels = Vec::with_capacity((x1 - x0) as usize * (y1 - y0) as usize);
            for y in y0..y1 {
                let start = y as usize * r.width as usize;
                let src = &r.pixels[start + x0 as usize..start + x1 as usize];
                pixels.extend(src.iter().map(|&p| if r.rgb { swap_red_blue(p) } else { p } & 0x00ff_ffff));
            }
            self.monitors[m].screen.write_scanout(x0 - view.x, y0 - view.y, x1 - x0, &pixels);
        }
        Ok(Vec::new())
    }

    fn update_cursor(&mut self, req: &[u8]) -> Result<Vec<u8>, u32> {
        let (x, y, id) = (le32(req, 28), le32(req, 32), le32(req, 40));
        let (hot_x, hot_y) = (le32(req, 44), le32(req, 48));
        let m = self.cursor_monitor(req)?;
        if id == 0 {
            self.hide_cursor(m);
            return Ok(Vec::new());
        }
        self.monitors[m].cursor_resource = id;
        let r = self.resources.get(&id).ok_or(ERR_RESOURCE)?;
        if r.width != CURSOR_SIZE || r.height != CURSOR_SIZE {
            return Err(ERR_PARAMETER);
        }
        let pixels = r.pixels.iter().map(|&p| if r.rgb { swap_red_blue(p) } else { p }).collect();
        self.put_cursor(m, Cursor { x, y, hot_x, hot_y, pixels });
        Ok(Vec::new())
    }
}

fn swap_red_blue(p: u32) -> u32 {
    (p & 0xff00_ff00) | (p >> 16 & 0xff) | (p & 0xff) << 16
}

/// Interrupt state, shared by the registers and the worker.
struct Irq {
    isr: u8,
    line: Box<dyn Fn(bool) + Send>,
}

struct Regs {
    device_feature_select: u32,
    driver_feature_select: u32,
    driver_features: u64,
    status: u8,
    queue_select: u16,
}

/// What the thread that runs commands waits for next.
#[derive(Debug, PartialEq)]
enum Wait {
    /// Nothing is out: sleep until the doorbell rings.
    Doorbell,
    /// Only OpenGL work is out: wait for the GPU, looking at the doorbell between waits.
    Gpu,
    /// Only Vulkan work is out: sleep until the renderer process says that a fence is passed, or the doorbell rings.
    Fence,
    /// Both are out, or only Vulkan's and nobody would say: look at them again and again.
    Tick,
}

/// `wakes` is whether the renderer process says when a fence is passed.
fn wait_for(nothing_held: bool, no_context_fences: bool, has_gl: bool, wakes: bool) -> Wait {
    match (nothing_held, no_context_fences) {
        (true, true) => Wait::Doorbell,
        (false, true) if has_gl => Wait::Gpu,
        (true, false) if wakes => Wait::Fence,
        _ => Wait::Tick,
    }
}

/// Work for the thread that runs commands.
enum Work {
    Queue(usize),
    Reset,
    /// Finish everything the GPU is doing and answer what waits for it.
    Quiesce(Sender<()>),
    /// Say what the renderer holds, or take it back.
    Save(Sender<Result<Vec<u8>, String>>),
    Restore(Vec<u8>, Sender<Result<(), String>>),
}

pub struct VirtioGpu {
    accelerated: bool,
    vulkan: bool,
    /// How many monitors there are.
    monitors: u32,
    /// Where the guest has put the memory window, as of its last command.
    window: Arc<AtomicU64>,
    cfg: PciConfig,
    regs: Regs,
    /// A display event the driver has not acknowledged, and how often the device's configuration has changed.
    events: Arc<Mutex<(u32, u8)>>,
    engine: Arc<Mutex<Engine>>,
    irq: Arc<Mutex<Irq>>,
    kick: Bell<Work>,
    rung: Rung,
    /// The Bus Master bit as last written, and whether clearing it has stopped the engine.
    bus_master: bool,
    halted: Arc<AtomicBool>,
}

/// Whether a queue's doorbell has been rung and the thread that runs commands has not looked at the queue since. The
/// guest can ring far faster than commands run, and one look finds all there is.
type Rung = Arc<[AtomicBool; QUEUES]>;

impl VirtioGpu {
    /// `hardware` is the revision the machine is shown ([`notvm_core::hardware`]).
    pub fn new(ram: Arc<GuestRam>, screen: Arc<Framebuffer>, intid: u32, hardware: u32) -> VirtioGpu {
        let want_3d = std::env::var("NOTVM_3D").is_ok_and(|v| v == "1");
        // For the renderer process, which `with_irq` starts. No other thread of ours reads the environment this early.
        if let Some(limit) = blob::heap_limit(hardware) {
            std::env::set_var("VKR_HEAP_LIMIT", limit.to_string());
        }
        Self::with_irq(ram, screen, Box::new(move |level| Gic::set_spi(intid, level)), want_3d)
    }

    pub fn with_irq(
        ram: Arc<GuestRam>,
        screen: Arc<Framebuffer>,
        line: Box<dyn Fn(bool) + Send>,
        want_3d: bool,
    ) -> VirtioGpu {
        // VGA class, so Linux replaces the firmware's framebuffer console with this adapter.
        let mut cfg = PciConfig::new(0x1af4, 0x1050, 0x030000, 0x17aa, 0x2315, 1);
        cfg.add_bar64(0, BAR_SIZE);
        // Vendor capabilities locate the virtio register blocks: (type, offset, length).
        for (kind, offset, length) in [(1, COMMON, 0x38), (3, ISR, 1), (4, DEVICE_CFG, 16), (2, NOTIFY, 0x1000)] {
            let mut cap = vec![kind, 0, 0, 0, 0]; // type, BAR, id, padding
            cap.extend_from_slice(&(offset as u32).to_le_bytes());
            cap.extend_from_slice(&(length as u32).to_le_bytes());
            if kind == 2 {
                cap.extend_from_slice(&NOTIFY_MULTIPLIER.to_le_bytes());
            }
            cfg.add_vendor_capability(&cap);
        }
        // Vulkan: a service for GPU memory, and a window in the address space for the guest to see it in.
        let port = if want_3d && std::env::var_os("NOTVM_VULKAN").is_some() { MemoryPort::new() } else { None };
        if let Some(port) = &port {
            // The renderer process is started by the library and finds us by this. No other thread of ours reads
            // the environment this early.
            std::env::set_var("NOTVM_MEMORY_PORT", port.name());
            for (name, path) in std::env::current_exe().map(|p| renderer_environment(&p)).unwrap_or_default() {
                if std::env::var_os(name).is_none() {
                    std::env::set_var(name, path);
                }
            }
            cfg.add_bar64(blob::WINDOW_BAR, blob::WINDOW_SIZE);
            cfg.add_vendor_capability(&blob::window_capability());
        }
        let window = Arc::new(AtomicU64::new(0));
        let halted = Arc::new(AtomicBool::new(false));
        let mut screens = vec![screen.clone()];
        screens.extend(screen.other_monitors());
        screens.truncate(MAX_MONITORS);
        let engine = Arc::new(Mutex::new(Engine {
            ram,
            frozen: false,
            halted: halted.clone(),
            monitors: screens.iter().cloned().map(Monitor::new).collect(),
            queues: [Queue { size: QUEUE_MAX, ..Queue::default() }; QUEUES],
            resources: HashMap::new(),
            hosted: HashMap::new(),
            gpu_room: accel::Room::on_this_mac(),
            contexts: BTreeMap::new(),
            failures: 0,
            pinned: false,
            hold: None,
            held: VecDeque::new(),
            hold_context: None,
            context_held: Vec::new(),
            blobs: HashMap::new(),
            port,
            window: window.clone(),
        }));
        let irq = Arc::new(Mutex::new(Irq { isr: 0, line }));
        // Commands copy whole screens, so they run off the vCPU thread that rang the doorbell.
        let (kick, doorbell) = doorbell::<Work>();
        let rung = Rung::default();
        let answered = rung.clone();
        let (started, has_3d) = channel();
        let (worker, interrupt) = (engine.clone(), irq.clone());
        std::thread::spawn(move || {
            // GL contexts belong to a thread, so the renderer is created and used only here.
            let mut gl = if want_3d { Virgl::new() } else { None };
            let _ = started.send((gl.is_some(), gl.as_ref().is_some_and(Virgl::has_vulkan)));
            let wakes = match (&mut gl, doorbell.descriptor()) {
                // SAFETY: open as long as `doorbell`, which this thread drops after the renderer.
                (Some(gl), Some(fd)) => unsafe { gl.tell_of_fences(fd) },
                _ => false,
            };
            let mut cores = notvm_core::cores::Follow::new(notvm_core::cores::Role::Worker);
            loop {
                cores.keep_up();
                let waiting = {
                    let engine = worker.lock().unwrap();
                    // What is held while halted waits for a doorbell or a reset, not for the GPU.
                    let halted = engine.halted.load(Ordering::Acquire);
                    let nothing_held = halted || engine.held.is_empty();
                    let no_context_fences = halted || engine.context_held.is_empty();
                    wait_for(nothing_held, no_context_fences, gl.is_some(), wakes)
                };
                let work = match (waiting, gl.as_mut()) {
                    (Wait::Doorbell, _) => doorbell.recv(),
                    (Wait::Fence, _) => doorbell.sleep(FENCE_WAIT),
                    // Only OpenGL work is out: sleep inside the wait for the GPU, which ends when it does, and look
                    // at the doorbell between waits.
                    (Wait::Gpu, Some(gl)) => match doorbell.try_recv() {
                        Ok(work) => Ok(work),
                        Err(TryRecvError::Empty) => {
                            gl.wait_for_gpu(GPU_WAIT);
                            Err(RecvTimeoutError::Timeout)
                        }
                        Err(TryRecvError::Disconnected) => Err(RecvTimeoutError::Disconnected),
                    },
                    _ => doorbell.recv_timeout(FENCE_TICK),
                };
                let raise = match work {
                    Ok(Work::Reset) => {
                        worker.lock().unwrap().unmap_all();
                        if let Some(gl) = &mut gl {
                            gl.reset();
                        }
                        let mut engine = worker.lock().unwrap();
                        engine.hosted.clear();
                        engine.contexts.clear();
                        engine.held.clear();
                        engine.context_held.clear();
                        engine.blobs.clear();
                        false
                    }
                    Ok(Work::Queue(q)) => {
                        // Before looking, so that what the guest adds from here on rings again.
                        answered[q].swap(false, Ordering::AcqRel);
                        worker.lock().unwrap().run_queue(q, gl.as_mut().map(|gl| gl as &mut dyn Renderer))
                    }
                    Ok(Work::Quiesce(done)) => {
                        let raise = gl.as_mut().is_some_and(|gl| {
                            gl.finish();
                            worker.lock().unwrap().settle(gl)
                        });
                        if raise {
                            let mut irq = interrupt.lock().unwrap();
                            irq.isr |= 1;
                            (irq.line)(true);
                        }
                        let _ = done.send(());
                        false
                    }
                    Ok(Work::Save(reply)) => {
                        let mut w = Writer::default();
                        let saved = match &mut gl {
                            Some(gl) => worker.lock().unwrap().save_3d(gl, &mut w),
                            None => Err("3D is not running".into()),
                        };
                        let _ = reply.send(saved.map(|()| w.0));
                        false
                    }
                    Ok(Work::Restore(state, reply)) => {
                        let restored = match &mut gl {
                            Some(gl) => {
                                let mut r = Reader::new(&state);
                                let mut engine = worker.lock().unwrap();
                                engine.restore_3d(gl, &mut r).and_then(|()| r.finish())
                            }
                            None => Err("this machine was suspended with 3D, which is not running".into()),
                        };
                        let _ = reply.send(restored);
                        false
                    }
                    Err(RecvTimeoutError::Timeout) => gl.as_mut().is_some_and(|gl| worker.lock().unwrap().settle(gl)),
                    Err(RecvTimeoutError::Disconnected) => break,
                };
                if raise {
                    let mut irq = interrupt.lock().unwrap();
                    irq.isr |= 1;
                    (irq.line)(true);
                }
            }
        });
        let (accelerated, vulkan) = has_3d.recv().unwrap_or((false, false));
        // Until a window says how often its screen refreshes. Drawing on the CPU does not keep up with a faster
        // monitor, so one without 3D or a window is left at 60.
        let rate = if accelerated { 120 } else { 60 };
        engine.lock().unwrap().monitors.iter_mut().for_each(|m| m.refresh = rate);
        let events = Arc::new(Mutex::new((0u32, 0u8)));
        for (number, screen) in screens.iter().enumerate() {
            // Held weakly: the screen outlives the adapter, which holds the screen.
            let (resized, event, interrupt) = (Arc::downgrade(&engine), events.clone(), irq.clone());
            screen.on_resize(Box::new(move |width, height| {
                let Some(engine) = resized.upgrade() else { return };
                {
                    let mut engine = engine.lock().unwrap();
                    if engine.frozen || engine.monitors[number].wanted == (width, height) {
                        return;
                    }
                    engine.monitors[number].wanted = (width, height);
                }
                announce(&event, &interrupt);
            }));
            let (rated, event, interrupt) = (Arc::downgrade(&engine), events.clone(), irq.clone());
            screen.on_screen_rate(Box::new(move |millihertz| {
                let Some(engine) = rated.upgrade() else { return };
                {
                    let mut engine = engine.lock().unwrap();
                    let rate = rate_for(millihertz);
                    if engine.frozen || engine.pinned || engine.monitors[number].refresh == rate {
                        return;
                    }
                    engine.monitors[number].refresh = rate;
                }
                announce(&event, &interrupt);
            }));
        }
        let regs =
            Regs { device_feature_select: 0, driver_feature_select: 0, driver_features: 0, status: 0, queue_select: 0 };
        let monitors = screens.len() as u32;
        let bus_master = false;
        VirtioGpu {
            accelerated,
            vulkan,
            cfg,
            regs,
            events,
            engine,
            irq,
            kick,
            rung,
            monitors,
            window,
            bus_master,
            halted,
        }
    }

    /// Have the monitor take `hz` frames a second whatever the screen does. For before the guest starts.
    pub fn pin_refresh(&self, hz: u32) {
        let mut engine = self.engine.lock().unwrap();
        engine.monitors.iter_mut().for_each(|m| m.refresh = hz);
        engine.pinned = true;
    }

    fn reset(&mut self) {
        let mut e = self.engine.lock().unwrap();
        e.queues = [Queue { size: QUEUE_MAX, ..Queue::default() }; QUEUES];
        e.resources.clear();
        // What waits for the GPU was asked for in the old rings. The thread that empties the rest may come to it only
        // after the next driver has set up its own.
        e.held.clear();
        e.context_held.clear();
        for monitor in &mut e.monitors {
            monitor.scanout = None;
            monitor.picture = None;
            monitor.screen.end_scanout();
        }
        self.halted.store(false, Ordering::Release);
        drop(e);
        let _ = self.kick.send(Work::Reset);
        // A doorbell from before the reset does not stand for one after it.
        self.rung.iter().for_each(|rung| rung.store(false, Ordering::Release));
        self.regs =
            Regs { device_feature_select: 0, driver_feature_select: 0, driver_features: 0, status: 0, queue_select: 0 };
        let mut irq = self.irq.lock().unwrap();
        irq.isr = 0;
        (irq.line)(false);
    }

    /// The common configuration block as bytes, so any access width reads correctly.
    fn common(&self) -> [u8; 0x38] {
        let mut b = [0u8; 0x38];
        let mut put = |at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
        let r = &self.regs;
        let features = match r.device_feature_select {
            0 => {
                let three_d = if self.accelerated { F_VIRGL } else { 0 };
                let vulkan = if self.vulkan { F_RESOURCE_BLOB | F_CONTEXT_INIT } else { 0 };
                (F_VERSION_1 | F_EDID | three_d | vulkan) as u32
            }
            1 => (F_VERSION_1 >> 32) as u32,
            _ => 0,
        };
        put(0x00, &r.device_feature_select.to_le_bytes());
        put(0x04, &features.to_le_bytes());
        put(0x08, &r.driver_feature_select.to_le_bytes());
        put(0x10, &0xffffu16.to_le_bytes()); // no MSI-X
        put(0x12, &(QUEUES as u16).to_le_bytes());
        put(0x14, &[r.status]);
        put(0x15, &[self.events.lock().unwrap().1]);
        put(0x16, &r.queue_select.to_le_bytes());
        put(0x1a, &0xffffu16.to_le_bytes());
        if let Some(q) = self.engine.lock().unwrap().queues.get(r.queue_select as usize) {
            put(0x18, &q.size.to_le_bytes());
            put(0x1c, &(q.ready as u16).to_le_bytes());
            put(0x1e, &r.queue_select.to_le_bytes()); // notify offset
            put(0x20, &q.desc.to_le_bytes());
            put(0x28, &q.avail.to_le_bytes());
            put(0x30, &q.used.to_le_bytes());
        }
        b
    }

    fn write_common(&mut self, off: u64, size: usize, val: u64) {
        let r = &mut self.regs;
        match off {
            0x00 => r.device_feature_select = val as u32,
            0x08 => r.driver_feature_select = val as u32,
            0x0c if r.driver_feature_select < 2 => {
                let shift = 32 * r.driver_feature_select;
                r.driver_features = (r.driver_features & !(0xffff_ffff << shift)) | (val & 0xffff_ffff) << shift;
            }
            0x14 if val == 0 => self.reset(),
            0x14 => r.status = val as u8,
            0x16 => r.queue_select = val as u16,
            0x18..=0x37 => {
                let mut e = self.engine.lock().unwrap();
                let Some(q) = e.queues.get_mut(r.queue_select as usize) else { return };
                // The 64-bit addresses may be written whole or as two halves.
                let set = |field: &mut u64, base: u64| {
                    let shift = (off - base) * 8;
                    let mask = if size >= 8 { u64::MAX } else { 0xffff_ffff << shift };
                    *field = (*field & !mask) | (val << shift) & mask;
                };
                match off {
                    0x18 if val <= QUEUE_MAX as u64 && (val as u16).is_power_of_two() => q.size = val as u16,
                    0x1c => q.ready = val & 1 != 0,
                    0x20..=0x27 => set(&mut q.desc, 0x20),
                    0x28..=0x2f => set(&mut q.avail, 0x28),
                    0x30..=0x37 => set(&mut q.used, 0x30),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

fn extract(block: &[u8], off: u64, size: usize) -> u64 {
    (0..size).fold(0, |v, i| v | (block.get(off as usize + i).copied().unwrap_or(0) as u64) << (8 * i))
}

impl PciFunction for VirtioGpu {
    fn config(&mut self) -> &mut PciConfig {
        &mut self.cfg
    }

    /// A guest that clears Bus Master takes its memory back. Linux does so on every device before it starts another
    /// kernel without a reset of the machine (kexec), and that kernel lies where the rings were: a command still
    /// running then would be answered into it, and its bytes be taken for more commands. The next driver sets the bit
    /// before it resets the device, so only its reset, or a doorbell, has the engine go on.
    ///
    /// A driver that never sets the bit is served all the same, as it always was.
    fn config_written(&mut self) {
        let bus_master = self.cfg.command() & BUS_MASTER != 0;
        if std::mem::replace(&mut self.bus_master, bus_master) && !bus_master {
            self.halted.store(true, Ordering::Release);
            // The command that is running, if any, ends before the guest goes on.
            drop(self.engine.lock().unwrap());
        }
    }

    fn freeze(&mut self) {
        self.engine.lock().unwrap().frozen = true;
        // What waits for the GPU is answered now, while the guest's memory and interrupts are still to be saved.
        if self.accelerated {
            let (done, finished) = channel();
            let _ = self.kick.send(Work::Quiesce(done));
            let _ = finished.recv_timeout(Duration::from_secs(10));
        }
    }

    fn thaw(&mut self) {
        self.engine.lock().unwrap().frozen = false;
        Self::kick_all(&self.kick);
    }

    fn save(&mut self, w: &mut Writer) -> Result<(), String> {
        self.save_state(w)
    }

    fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        if self.vulkan && blob::window_told(&self.cfg) != Some(blob::WINDOW_SIZE) {
            return Err("the machine was suspended with another size of Vulkan memory window".into());
        }
        self.restore_state(r)
    }

    fn bar_read(&mut self, bar: usize, off: u64, size: usize) -> u64 {
        // The memory window, where nothing is mapped.
        if bar != 0 {
            return 0;
        }
        match off {
            COMMON..ISR => extract(&self.common(), off, size),
            ISR => {
                // Reading acknowledges the interrupt.
                let mut irq = self.irq.lock().unwrap();
                let v = std::mem::take(&mut irq.isr);
                (irq.line)(false);
                v as u64
            }
            DEVICE_CFG..NOTIFY => {
                let mut c = [0u8; 16];
                c[..4].copy_from_slice(&self.events.lock().unwrap().0.to_le_bytes()); // events to read
                c[8..12].copy_from_slice(&self.monitors.to_le_bytes()); // scanouts
                let sets = if self.accelerated { accel::capsets(self.vulkan).len() as u32 } else { 0 };
                c[12..16].copy_from_slice(&u32::to_le_bytes(sets)); // capability sets
                extract(&c, off - DEVICE_CFG, size)
            }
            _ => 0,
        }
    }

    fn bar_write(&mut self, bar: usize, off: u64, size: usize, val: u64) {
        if bar != 0 {
            return;
        }
        match off {
            COMMON..ISR => self.write_common(off, size, val),
            // The driver writes the events it has seen to the second word.
            off if off == DEVICE_CFG + 4 => self.events.lock().unwrap().0 &= !(val as u32),
            NOTIFY..BAR_SIZE => {
                let q = ((off - NOTIFY) / NOTIFY_MULTIPLIER as u64) as usize;
                if q < QUEUES {
                    if self.bus_master {
                        self.halted.store(false, Ordering::Release);
                    }
                    if self.vulkan {
                        self.window.store(self.cfg.bar_addr(blob::WINDOW_BAR), Ordering::Release);
                    }
                    if !self.rung[q].swap(true, Ordering::AcqRel) {
                        let _ = self.kick.send(Work::Queue(q));
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{channel, Receiver};
    use std::time::Duration;

    const BASE: u64 = 0x1_0000_0000;
    const DESC: u64 = BASE + 0x1000;
    const AVAIL: u64 = BASE + 0x2000;
    const USED: u64 = BASE + 0x3000;
    const REQ: u64 = BASE + 0x4000;
    const RESP: u64 = BASE + 0x5000;
    const PIXELS: u64 = BASE + 0x10000;

    struct Rig {
        gpu: VirtioGpu,
        ram: Arc<GuestRam>,
        screen: Arc<Framebuffer>,
        irq: Receiver<bool>,
        sent: u16,
    }

    fn rig() -> Rig {
        rig_with(false)
    }

    fn rig_with(want_3d: bool) -> Rig {
        rig_on(Arc::new(Framebuffer::new(4, 2)), want_3d)
    }

    fn rig_on(screen: Arc<Framebuffer>, want_3d: bool) -> Rig {
        let ram = Arc::new(GuestRam::new(BASE, 1 << 20));
        let (tx, irq) = channel();
        let mut gpu = VirtioGpu::with_irq(
            ram.clone(),
            screen.clone(),
            Box::new(move |l| {
                let _ = tx.send(l);
            }),
            want_3d,
        );
        for (off, v) in [(0x18, 8), (0x20, DESC), (0x28, AVAIL), (0x30, USED), (0x1c, 1)] {
            let size = if off < 0x20 { 2 } else { 8 };
            gpu.bar_write(0, off, size, v);
        }
        Rig { gpu, ram, screen, irq, sent: 0 }
    }

    impl Rig {
        /// Send one control command and return the response type.
        fn command(&mut self, kind: u32, words: &[u32]) -> u32 {
            let mut req = vec![0u8; 24];
            req[..4].copy_from_slice(&kind.to_le_bytes());
            words.iter().for_each(|w| req.extend_from_slice(&w.to_le_bytes()));
            self.send(&req)
        }

        fn send(&mut self, req: &[u8]) -> u32 {
            self.ram.write(REQ, req);
            for (i, (addr, len, flags, next)) in
                [(REQ, req.len() as u32, DESC_NEXT, 1u16), (RESP, 2048, DESC_WRITE, 0)].into_iter().enumerate()
            {
                let at = DESC + i as u64 * 16;
                self.ram.write(at, &addr.to_le_bytes());
                self.ram.write(at + 8, &len.to_le_bytes());
                self.ram.write(at + 12, &flags.to_le_bytes());
                self.ram.write(at + 14, &next.to_le_bytes());
            }
            self.ram.write(AVAIL + 4 + (self.sent % 8) as u64 * 2, &0u16.to_le_bytes());
            // The available ring's index wraps at 16 bits, as a guest's does.
            self.sent = self.sent.wrapping_add(1);
            self.ram.write(AVAIL + 2, &self.sent.to_le_bytes());
            self.gpu.bar_write(0, NOTIFY, 2, 0);
            assert!(self.irq.recv_timeout(Duration::from_secs(5)).unwrap());
            assert_eq!(self.gpu.bar_read(0, ISR, 1), 1);
            assert!(!self.irq.recv_timeout(Duration::from_secs(5)).unwrap());
            let mut r = [0u8; 4];
            self.ram.read(RESP, &mut r);
            u32::from_le_bytes(r)
        }

        fn picture(&self) -> Vec<u32> {
            let mut p = vec![0; 8];
            self.screen.read_pixels(&mut p);
            p
        }
    }

    /// An adapter with two monitors of 4 by 2, and the second's screen.
    fn two() -> (Rig, Arc<Framebuffer>) {
        let first = Arc::new(Framebuffer::new(4, 2));
        let second = first.add_monitor();
        (rig_on(first, false), second)
    }

    fn pixels(screen: &Framebuffer) -> Vec<u32> {
        let mut p = Vec::new();
        screen.read_pixels(&mut p);
        p
    }

    /// Resource `id`, `width` by 2, whose pixels count up from `from`, transferred.
    fn picture_of(t: &mut Rig, id: u32, width: u32, from: u32) {
        let at = PIXELS + u64::from(id) * 0x1000;
        (0..width * 2).for_each(|i| t.ram.write(at + u64::from(i) * 4, &(from + i).to_le_bytes()));
        assert_eq!(t.command(CMD_CREATE_2D, &[id, 2, width, 2]), RESP_OK);
        assert_eq!(t.command(CMD_ATTACH_BACKING, &[id, 1, at as u32, (at >> 32) as u32, width * 8, 0]), RESP_OK);
        assert_eq!(t.command(CMD_TRANSFER, &[0, 0, width, 2, 0, 0, id, 0]), RESP_OK);
    }

    #[test]
    fn each_monitor_is_stated_with_an_edid_of_its_own() {
        let (mut t, _second) = two();
        assert_eq!(t.gpu.bar_read(0, DEVICE_CFG + 8, 4), 2);
        assert_eq!(t.command(CMD_GET_DISPLAY_INFO, &[]), RESP_DISPLAY_INFO);
        let mut info = [0u8; 3 * 24];
        t.ram.read(RESP + 24, &mut info);
        for (m, enabled) in [(0, 1), (1, 1), (2, 0)] {
            assert_eq!(le32(&info, m * 24 + 16), enabled);
        }
        assert_eq!((le32(&info, 24 + 8), le32(&info, 24 + 12)), (4, 2));
        let mut blobs = Vec::new();
        for m in 0..2 {
            assert_eq!(t.command(CMD_GET_EDID, &[m, 0]), RESP_EDID);
            let mut blob = [0u8; 128];
            t.ram.read(RESP + 24 + 8, &mut blob);
            assert_eq!(blob.iter().fold(0u8, |sum, &b| sum.wrapping_add(b)), 0);
            blobs.push(blob);
        }
        assert_eq!((&blobs[0][12..16], &blobs[0][77..90]), (&[0; 4][..], &b"LEN L156\n    "[..]));
        assert_eq!((&blobs[1][12..16], &blobs[1][77..90]), (&[1, 0, 0, 0][..], &b"LEN L156 2\n  "[..]));
        assert_eq!(t.command(CMD_GET_EDID, &[2, 0]), ERR_PARAMETER);
        // The second's size changes by itself, and the guest is told.
        let screen = t.gpu.engine.lock().unwrap().monitors[1].screen.clone();
        screen.resize(800, 600);
        let wanted: Vec<_> = t.gpu.engine.lock().unwrap().monitors.iter().map(|m| m.wanted).collect();
        assert_eq!(wanted, [(4, 2), (800, 600)]);
        assert_eq!(t.gpu.events.lock().unwrap().1, 1);
    }

    /// As X does: one picture, and each monitor shows a part of it.
    #[test]
    fn two_monitors_show_parts_of_one_resource_and_lose_it_together() {
        let (mut t, second) = two();
        picture_of(&mut t, 1, 8, 10);
        assert_eq!(t.command(CMD_SET_SCANOUT, &[0, 0, 4, 2, 0, 1]), RESP_OK);
        assert_eq!(t.command(CMD_SET_SCANOUT, &[4, 0, 4, 2, 1, 1]), RESP_OK);
        assert_eq!(t.command(CMD_SET_SCANOUT, &[4, 0, 4, 2, 2, 1]), ERR_PARAMETER);
        assert_eq!(t.command(CMD_FLUSH, &[0, 0, 8, 2, 1, 0]), RESP_OK);
        assert_eq!(t.picture(), [10, 11, 12, 13, 18, 19, 20, 21]);
        assert_eq!(pixels(&second), [14, 15, 16, 17, 22, 23, 24, 25]);
        // Which parts they are is how the host knows where the guest's monitors lie.
        assert_eq!((t.screen.source(), second.source()), (Some((1, 0, 0)), Some((1, 4, 0))));
        assert_eq!(t.command(CMD_UNREF, &[1, 0]), RESP_OK);
        assert_eq!((t.picture(), pixels(&second)), (vec![0; 8], vec![0; 8]));
        assert_eq!((t.screen.source(), second.source()), (None, None));
    }

    #[test]
    fn a_resource_for_each_monitor_is_flushed_to_its_own() {
        let (mut t, second) = two();
        picture_of(&mut t, 1, 4, 10);
        picture_of(&mut t, 2, 4, 30);
        assert_eq!(t.command(CMD_SET_SCANOUT, &[0, 0, 4, 2, 0, 1]), RESP_OK);
        assert_eq!(t.command(CMD_SET_SCANOUT, &[0, 0, 4, 2, 1, 2]), RESP_OK);
        assert_eq!(t.command(CMD_FLUSH, &[0, 0, 4, 2, 2, 0]), RESP_OK);
        assert_eq!((t.picture()[0], pixels(&second)[0]), (0, 30));
        assert_eq!(t.command(CMD_FLUSH, &[0, 0, 4, 2, 1, 0]), RESP_OK);
        assert_eq!((t.picture()[0], pixels(&second)[0]), (10, 30));
        // Switching one off leaves the other.
        assert_eq!(t.command(CMD_SET_SCANOUT, &[0, 0, 0, 0, 1, 0]), RESP_OK);
        assert_eq!((t.picture()[0], pixels(&second)[0]), (10, 0));
    }

    #[test]
    fn each_monitor_has_a_cursor_of_its_own() {
        let (mut t, second) = two();
        assert_eq!(t.command(CMD_CREATE_2D, &[1, 2, CURSOR_SIZE, CURSOR_SIZE]), RESP_OK);
        assert_eq!(t.command(CMD_CREATE_2D, &[2, 2, CURSOR_SIZE, CURSOR_SIZE]), RESP_OK);
        let on = |t: &Rig| (t.screen.cursor_at(), second.cursor_at());
        // Over a border, the guest shows it on both, at a negative place on the right one.
        let left_of = 20u32.wrapping_neg();
        assert_eq!(t.command(CMD_UPDATE_CURSOR, &[0, 1260, 2, 0, 1, 5, 6]), RESP_OK);
        assert_eq!(t.command(CMD_UPDATE_CURSOR, &[1, left_of, 2, 0, 2, 5, 6]), RESP_OK);
        assert_eq!(on(&t), (Some((1260, 2, 5, 6)), Some((left_of, 2, 5, 6))));
        let of = |t: &Rig, m: usize| t.gpu.engine.lock().unwrap().monitors[m].cursor_resource;
        assert_eq!((of(&t, 0), of(&t, 1)), (1, 2));
        // A move is for the monitor it names.
        assert_eq!(t.command(CMD_MOVE_CURSOR, &[0, 1250, 3, 0, 1, 0, 0]), RESP_OK);
        assert_eq!(on(&t), (Some((1250, 3, 5, 6)), Some((left_of, 2, 5, 6))));
        assert_eq!(t.command(CMD_MOVE_CURSOR, &[9, 0, 0, 0, 0, 0, 0]), ERR_PARAMETER);
        assert_eq!(t.command(CMD_UPDATE_CURSOR, &[0, 0, 0, 0, 0, 0, 0]), RESP_OK);
        assert_eq!(on(&t), (None, Some((left_of, 2, 5, 6))));
        assert_eq!((of(&t, 0), of(&t, 1)), (0, 2));
        // A move does not bring it back where it was hidden.
        assert_eq!(t.command(CMD_MOVE_CURSOR, &[0, 7, 7, 0, 1, 0, 0]), RESP_OK);
        assert_eq!(on(&t), (None, Some((left_of, 2, 5, 6))));
    }

    /// With one monitor the number in a cursor command was never looked at.
    #[test]
    fn one_monitor_takes_a_cursor_whatever_number_the_command_names() {
        let mut t = rig();
        assert_eq!(t.command(CMD_CREATE_2D, &[1, 2, CURSOR_SIZE, CURSOR_SIZE]), RESP_OK);
        assert_eq!(t.command(CMD_UPDATE_CURSOR, &[7, 1, 2, 0, 1, 0, 0]), RESP_OK);
        assert_eq!(t.screen.cursor_at(), Some((1, 2, 0, 0)));
        assert_eq!(t.gpu.bar_read(0, DEVICE_CFG + 8, 4), 1);
    }

    #[test]
    fn draws_what_the_guest_flushes() {
        let mut t = rig();
        for i in 0..8u32 {
            t.ram.write(PIXELS + i as u64 * 4, &(0xff00_0000 | i).to_le_bytes());
        }
        assert_eq!(t.command(CMD_CREATE_2D, &[1, 2, 4, 2]), RESP_OK);
        // Backing in two pieces that split a row.
        let (a, b) = (PIXELS, PIXELS + 12);
        let words = [1, 2, a as u32, (a >> 32) as u32, 12, 0, b as u32, (b >> 32) as u32, 20, 0];
        assert_eq!(t.command(CMD_ATTACH_BACKING, &words), RESP_OK);
        assert_eq!(t.command(CMD_SET_SCANOUT, &[0, 0, 4, 2, 0, 1]), RESP_OK);
        assert_eq!(t.command(CMD_TRANSFER, &[0, 0, 4, 2, 0, 0, 1, 0]), RESP_OK);
        assert_eq!(t.picture(), vec![0; 8], "nothing shows before a flush");
        assert_eq!(t.command(CMD_FLUSH, &[0, 0, 4, 2, 1, 0]), RESP_OK);
        assert_eq!(t.picture(), vec![0, 1, 2, 3, 4, 5, 6, 7]);

        // A partial update: one pixel in the second row.
        t.ram.write(PIXELS + 5 * 4, &0x55u32.to_le_bytes());
        assert_eq!(t.command(CMD_TRANSFER, &[1, 1, 1, 1, 20, 0, 1, 0]), RESP_OK);
        assert_eq!(t.command(CMD_FLUSH, &[1, 1, 1, 1, 1, 0]), RESP_OK);
        assert_eq!(t.picture(), vec![0, 1, 2, 3, 4, 0x55, 6, 7]);
    }

    /// The rate the EDID the guest is given states.
    fn stated_rate(t: &mut Rig) -> u64 {
        // The rig's screen is too small for its clock to be stated closely.
        t.gpu.engine.lock().unwrap().monitors[0].wanted = (1920, 1200);
        assert_eq!(t.command(CMD_GET_EDID, &[0, 0]), RESP_EDID);
        let mut d = [0u8; 18];
        t.ram.read(RESP + 24 + 8 + 54, &mut d);
        let join = |low: u8, high: u8| u64::from(low) | u64::from(high) << 8;
        let across = join(d[2], d[4] >> 4) + join(d[3], d[4] & 15);
        let down = join(d[5], d[7] >> 4) + join(d[6], d[7] & 15);
        (join(d[0], d[1]) * 10_000 + across * down / 2) / (across * down)
    }

    /// How often the guest has been told of a change, once the events have been looked at.
    fn told(t: &Rig) -> u8 {
        t.gpu.events.lock().unwrap().1
    }

    #[test]
    fn a_screens_rate_is_taken_as_far_as_the_monitor_goes() {
        for (screen, rate) in [(120_000, 120), (59_940, 60), (60_000, 60), (75_000, 75), (144_000, 120), (30_000, 50)] {
            assert_eq!(rate_for(screen), rate, "{screen}");
        }
        assert_eq!(rate_for(u32::MAX), 120);
    }

    #[test]
    fn the_monitor_follows_the_screens_rate_and_says_so_once() {
        let mut t = rig();
        assert_eq!(stated_rate(&mut t), 60);
        // A screen at the rate the monitor already has is nothing new.
        t.screen.set_screen_rate(60_000);
        assert_eq!(told(&t), 0);
        t.screen.set_screen_rate(120_000);
        t.screen.set_screen_rate(120_000);
        assert_eq!(told(&t), 1);
        assert!(t.irq.recv_timeout(Duration::from_secs(5)).unwrap());
        assert_eq!(t.gpu.bar_read(0, ISR, 1), u64::from(ISR_CONFIG));
        assert!(!t.irq.recv_timeout(Duration::from_secs(5)).unwrap());
        assert_eq!(stated_rate(&mut t), 120);
        t.screen.set_screen_rate(59_940);
        assert_eq!(told(&t), 2);
    }

    #[test]
    fn a_pinned_rate_stays_whatever_the_screen_does() {
        let mut t = rig();
        t.gpu.pin_refresh(60);
        t.screen.set_screen_rate(120_000);
        assert_eq!(told(&t), 0);
        assert_eq!(stated_rate(&mut t), 60);
    }

    #[test]
    fn pictures_without_end_are_not_kept() {
        let mut t = rig();
        {
            let mut engine = t.gpu.engine.lock().unwrap();
            let tiny = || Resource { width: 1, height: 1, rgb: false, pixels: vec![0], backing: Vec::new() };
            engine.resources = (1..=MAX_RESOURCES as u32).map(|id| (id, tiny())).collect();
        }
        assert_eq!(t.command(CMD_CREATE_2D, &[u32::MAX, 2, 1, 1]), ERR_NO_MEMORY);
        assert_eq!(t.command(CMD_UNREF, &[1, 0]), RESP_OK);
        assert_eq!(t.command(CMD_CREATE_2D, &[u32::MAX, 2, 1, 1]), RESP_OK);
    }

    #[test]
    fn pieces_of_memory_without_end_are_not_kept() {
        let t = rig();
        let mut engine = t.gpu.engine.lock().unwrap();
        let most = 1 << 20;
        let holding = |n| Resource { width: 1, height: 1, rgb: false, pixels: vec![0], backing: vec![(BASE, 1); n] };
        engine.resources.insert(1, holding(most - 10));
        assert_eq!(engine.may_back(2, 10), Ok(()));
        assert_eq!(engine.may_back(2, 11), Err(ERR_NO_MEMORY));
        // What a picture had is replaced, not added to.
        assert_eq!(engine.may_back(1, most), Ok(()));
    }

    #[test]
    fn refuses_bad_requests() {
        let mut t = rig();
        assert_eq!(t.command(CMD_CREATE_2D, &[1, 2, MAX_SIDE + 1, 1]), ERR_PARAMETER);
        assert_eq!(t.command(CMD_FLUSH, &[0, 0, 1, 1, 9, 0]), ERR_RESOURCE);
        assert_eq!(t.command(0x999, &[]), ERR_UNSPEC);
        assert_eq!(t.command(CMD_GET_DISPLAY_INFO, &[]), RESP_DISPLAY_INFO);
        let mut size = [0u8; 8];
        t.ram.read(RESP + 24 + 8, &mut size);
        assert_eq!((le32(&size, 0), le32(&size, 4)), (4, 2));
        assert_eq!(t.command(CMD_GET_EDID, &[0, 0]), RESP_EDID);
        t.ram.read(RESP + 24, &mut size);
        assert_eq!(le32(&size, 0), 128);
    }

    /// The blob and Vulkan context commands against the real renderer. It runs where there is one, and is skipped
    /// where there is not (an ordinary `cargo test`, which has no libvirglrenderer and no Vulkan driver); where it
    /// runs it takes under a second. Point it at one with
    /// `NOTVM_VULKAN=1 NOTVM_VIRGL_LIBRARY=$PWD/build/virgl/lib/libvirglrenderer.1.dylib \
    /// RENDER_SERVER_EXEC_PATH=$PWD/build/virgl/libexec/virgl_render_server \
    /// VK_DRIVER_FILES=/opt/homebrew/share/vulkan/icd.d/kosmickrisp_mesa_icd.aarch64.json cargo test -p notvm-devices renderer`.
    /// `NOTVM_FUZZ_SEED` and `NOTVM_FUZZ_COMMANDS` (default 1 and 20000) look further.
    #[test]
    fn survives_anything_with_the_renderer() {
        use crate::fuzz::Rng;
        let number = |name: &str, usual: u64| std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(usual);
        if std::env::var_os("NOTVM_VIRGL_LIBRARY").is_none() || std::env::var_os("NOTVM_VULKAN").is_none() {
            eprintln!("skipped: NOTVM_VIRGL_LIBRARY and NOTVM_VULKAN name a renderer to try the commands on");
            return;
        }
        let mut t = rig_with(true);
        let (context_create, context_destroy) = (0x200u32, 0x201u32);
        let kinds = [context_create, context_destroy, CMD_UNREF, blob::CMD_CREATE_BLOB, blob::CMD_MAP_BLOB];
        let kinds = [&kinds[..], &[blob::CMD_UNMAP_BLOB, blob::CMD_SET_SCANOUT_BLOB, CMD_FLUSH]].concat();
        let mut rng = Rng::new(number("NOTVM_FUZZ_SEED", 1));
        let (mut blobs, mut contexts, mut scanouts) = (0, 0, 0);
        for _ in 0..number("NOTVM_FUZZ_COMMANDS", 20_000) {
            let kind = kinds[rng.below(kinds.len() as u64) as usize];
            let mut req = vec![0u8; 24];
            req[..4].copy_from_slice(&kind.to_le_bytes());
            req[16..20].copy_from_slice(&(rng.below(6) as u32).to_le_bytes());
            let mut word = |value: u64| req.extend_from_slice(&(value as u32).to_le_bytes());
            let often = |rng: &mut Rng, usual: u64| if rng.below(8) == 0 { rng.value() } else { usual };
            if kind == context_create {
                let speaks = 2 + 2 * rng.below(2);
                word(often(&mut rng, 4));
                word(often(&mut rng, speaks));
                word(0x74736574);
            } else if kind == blob::CMD_CREATE_BLOB {
                let count = rng.below(3);
                let (id, memory, flags) = (rng.below(12), 1 + rng.below(2), rng.below(2));
                word(often(&mut rng, id));
                word(often(&mut rng, memory));
                word(often(&mut rng, flags));
                word(often(&mut rng, count));
                word(rng.below(4));
                word(0);
                word(often(&mut rng, 4096 * (1 + id % 4)));
                word(0);
                for _ in 0..count {
                    let at = often(&mut rng, PIXELS);
                    word(at);
                    word(at >> 32);
                    word(often(&mut rng, 4096));
                    word(0);
                }
            } else if kind == blob::CMD_SET_SCANOUT_BLOB {
                let id = rng.below(12);
                let (width, height) = (1 + rng.below(32), 1 + rng.below(32));
                for value in [0, 0, width, height, 0, id, width, height, 2, 0, width * 4] {
                    word(often(&mut rng, value));
                }
                (0..7).for_each(|_| word(0));
            } else if kind == CMD_FLUSH {
                let id = rng.below(12);
                for value in [0, 0, 32, 32, id, 0] {
                    word(often(&mut rng, value));
                }
            } else {
                let id = rng.below(12);
                word(often(&mut rng, id));
                word(0);
                let place = 4096 * rng.below(4);
                word(often(&mut rng, place));
                word(0);
            }
            let answer = t.send(&req);
            blobs += u32::from(kind == blob::CMD_CREATE_BLOB && answer == RESP_OK);
            contexts += u32::from(kind == context_create && answer == RESP_OK);
            scanouts += u32::from(kind == blob::CMD_SET_SCANOUT_BLOB && answer == RESP_OK);
        }
        // Nothing was fuzzed if the renderer refused everything.
        assert!(blobs > 0 && contexts > 0, "{blobs} blobs and {contexts} contexts were made");
        eprintln!("{blobs} blobs and {contexts} contexts were made, and {scanouts} scanouts set");
        assert_eq!(t.command(CMD_GET_DISPLAY_INFO, &[]), RESP_DISPLAY_INFO);
    }

    /// The used ring laid over the available index: the failing seed of the fuzz test, and the shape it found.
    #[test]
    fn a_used_ring_over_the_available_index_is_not_served_for_ever() {
        let gpu = VirtioGpu::with_irq(
            crate::fuzz::Rng::new(1).ram(),
            Arc::new(Framebuffer::new(64, 32)),
            Box::new(|_| {}),
            false,
        );
        let mut engine = gpu.engine.lock().unwrap();
        let base = engine.ram.base;
        engine.ram.write(base, &[0; 0x1000]);
        engine.ram.write(base + 0x102, &1u16.to_le_bytes());
        engine.queues[0] = Queue {
            size: 16,
            ready: true,
            desc: base,
            avail: base + 0x100,
            used: base + 0x100 - 2,
            ..Queue::default()
        };
        assert!(!engine.run_queue(0, None));
        assert_eq!(engine.queues[0].next_avail, 0);
    }

    /// Whatever the avail index says, one pass takes no more than the ring holds.
    #[test]
    fn one_pass_takes_at_most_a_ring_full() {
        let gpu = VirtioGpu::with_irq(
            crate::fuzz::Rng::new(1).ram(),
            Arc::new(Framebuffer::new(64, 32)),
            Box::new(|_| {}),
            false,
        );
        let mut engine = gpu.engine.lock().unwrap();
        let base = engine.ram.base;
        engine.ram.write(base, &[0; 0x2000]);
        // 100 requests announced on a ring of 8.
        engine.ram.write(base + 0x102, &100u16.to_le_bytes());
        engine.queues[0] =
            Queue { size: 8, ready: true, desc: base, avail: base + 0x100, used: base + 0x1000, ..Queue::default() };
        assert!(engine.run_queue(0, None));
        assert_eq!(engine.queues[0].next_avail, 8);
        assert!(engine.run_queue(0, None));
        assert_eq!(engine.queues[0].next_avail, 16);
    }

    /// A guest can announce commands without end while the ones before wait for the GPU.
    #[test]
    fn commands_wait_in_the_ring_when_too_many_wait_for_the_gpu() {
        let gpu = VirtioGpu::with_irq(
            crate::fuzz::Rng::new(1).ram(),
            Arc::new(Framebuffer::new(64, 32)),
            Box::new(|_| {}),
            false,
        );
        let mut engine = gpu.engine.lock().unwrap();
        let base = engine.ram.base;
        engine.ram.write(base, &[0; 0x2000]);
        engine.ram.write(base + 0x102, &100u16.to_le_bytes());
        engine.queues[0] =
            Queue { size: 8, ready: true, desc: base, avail: base + 0x100, used: base + 0x1000, ..Queue::default() };
        let waiting =
            |fence| ((1, 0, fence), Held::Reply { queue: 1, head: 0, response: Vec::new(), reply: Vec::new() });
        engine.context_held = (0..=MOST_HELD as u64).map(waiting).collect();
        assert!(!engine.run_queue(0, None));
        assert_eq!(engine.queues[0].next_avail, 0);
        // Once one has been answered there is room again.
        engine.context_held.pop();
        assert!(engine.run_queue(0, None));
        assert_eq!(engine.queues[0].next_avail, 8);
    }

    /// The guest rings as often as it likes while a command runs; one look at the queue answers all of it.
    #[test]
    fn doorbells_do_not_pile_up_behind_a_busy_command() {
        let mut t = rig();
        // Stands in for the thread that runs commands, and never gets to them.
        let (kick, doorbell) = doorbell();
        let usual = std::mem::replace(&mut t.gpu.kick, kick);
        (0..10_000).for_each(|_| t.gpu.bar_write(0, NOTIFY, 2, 0));
        assert_eq!(doorbell.try_iter().count(), 1);
        t.gpu.bar_write(0, NOTIFY + NOTIFY_MULTIPLIER as u64, 2, 0);
        assert_eq!(doorbell.try_iter().count(), 1, "the other queue has a doorbell of its own");
        // One that has been looked at rings again, as `send` in the other tests shows for the real thread.
        t.gpu.rung[0].store(false, Ordering::Release);
        t.gpu.bar_write(0, NOTIFY, 2, 0);
        assert_eq!(doorbell.try_iter().count(), 1);
        t.gpu.kick = usual;
    }

    /// No doorbell is lost between the one that rings and the thread that looks: a guest that rings once for each
    /// command it adds, and never again, gets every answer.
    #[test]
    fn a_guest_that_rings_once_a_command_is_answered() {
        const COMMANDS: u32 = 100_000;
        let mut t = rig();
        // Eight commands at a time, all of them the one that `send` has laid out.
        t.command(CMD_MOVE_CURSOR, &[0; 8]);
        let done = |t: &Rig| {
            let mut index = [0; 2];
            t.ram.read(USED + 2, &mut index);
            u16::from_le_bytes(index)
        };
        for _ in 0..COMMANDS {
            let patience = std::time::Instant::now();
            while t.sent.wrapping_sub(done(&t)) >= 8 {
                assert!(patience.elapsed() < Duration::from_secs(20), "a doorbell was lost");
                std::hint::spin_loop();
            }
            t.ram.write(AVAIL + 4 + (t.sent % 8) as u64 * 2, &0u16.to_le_bytes());
            t.sent = t.sent.wrapping_add(1);
            t.ram.publish(AVAIL + 2, &t.sent.to_le_bytes());
            t.gpu.bar_write(0, NOTIFY, 2, 0);
        }
        let patience = std::time::Instant::now();
        while done(&t) != t.sent {
            assert!(patience.elapsed() < Duration::from_secs(20), "a doorbell was lost");
        }
    }

    /// What waited for the GPU before a reset is not answered in the rings the next driver sets up.
    #[test]
    fn nothing_from_before_a_reset_is_answered_after_it() {
        let mut t = rig();
        // Stands in for the thread that runs commands, which has not come to the reset yet.
        let (kick, _doorbell) = doorbell();
        let usual = std::mem::replace(&mut t.gpu.kick, kick);
        let reply = || Held::Reply { queue: 0, head: 0, response: Vec::new(), reply: Vec::new() };
        {
            let mut engine = t.gpu.engine.lock().unwrap();
            engine.held.push_back((0, reply()));
            engine.context_held.push(((1, 0, 1), reply()));
        }
        t.gpu.bar_write(0, 0x14, 1, 0);
        let mut engine = t.gpu.engine.lock().unwrap();
        assert!(engine.held.is_empty());
        assert!(!engine.release(|_| true));
        assert_eq!(engine.queues[0].next_used, 0);
        drop(engine);
        t.gpu.kick = usual;
    }

    /// A kernel that starts another without a reset of the machine (kexec) first clears Bus Master on every device.
    /// From then on the memory of the old rings is the next kernel's: whatever it puts there is no command, and
    /// answers written there damage it.
    #[test]
    fn nothing_is_read_or_answered_once_the_guest_has_cleared_bus_master() {
        let mut t = rig();
        let command = |t: &mut Rig, value: u64| {
            t.gpu.config().write(4, 2, value);
            t.gpu.config_written();
        };
        let used = |t: &Rig| {
            let mut index = [0; 2];
            t.ram.read(USED + 2, &mut index);
            u16::from_le_bytes(index)
        };
        // Once the thread has answered this, it has come to everything sent before.
        let settled = |t: &Rig| {
            let (done, finished) = channel();
            t.gpu.kick.send(Work::Save(done)).unwrap();
            let _ = finished.recv_timeout(Duration::from_secs(5)).unwrap();
        };
        command(&mut t, 6);
        assert_eq!(t.command(CMD_MOVE_CURSOR, &[0; 8]), RESP_OK);
        assert_eq!(used(&t), 1);

        command(&mut t, 2);
        t.ram.write(AVAIL + 2, &5u16.to_le_bytes());
        t.gpu.bar_write(0, NOTIFY, 2, 0);
        settled(&t);
        assert_eq!(used(&t), 1, "a command was run with Bus Master cleared");

        // The next driver sets it before it resets the device, and rings only after that.
        command(&mut t, 6);
        VirtioGpu::kick_all(&t.gpu.kick);
        settled(&t);
        assert_eq!(used(&t), 1, "the old rings were taken up again");

        t.gpu.bar_write(0, 0x14, 1, 0);
        t.ram.write(AVAIL, &[0; 4]);
        t.ram.write(USED, &[0; 4]);
        for (off, v) in [(0x18, 8), (0x20, DESC), (0x28, AVAIL), (0x30, USED), (0x1c, 1)] {
            t.gpu.bar_write(0, off, if off < 0x20 { 2 } else { 8 }, v);
        }
        t.sent = 0;
        while t.irq.try_recv().is_ok() {}
        assert_eq!(t.command(CMD_MOVE_CURSOR, &[0; 8]), RESP_OK);
        assert_eq!(used(&t), 1);
    }

    /// A driver that only turned Bus Master off for a while finds its rings as it left them.
    #[test]
    fn a_driver_that_sets_bus_master_again_and_rings_is_answered() {
        let mut t = rig();
        for command in [6, 2, 6] {
            t.gpu.config().write(4, 2, command);
            t.gpu.config_written();
        }
        assert_eq!(t.command(CMD_MOVE_CURSOR, &[0; 8]), RESP_OK);
    }

    /// A picture of no size cannot be shown, nor taken a screenshot of.
    #[test]
    fn a_scanout_of_nothing_is_refused() {
        let mut t = rig();
        assert_eq!(t.command(CMD_CREATE_2D, &[1, 2, 4, 2]), RESP_OK);
        for area in [[0, 0, 0, 2], [0, 0, 4, 0], [4, 0, 4, 2]] {
            assert_eq!(t.command(CMD_SET_SCANOUT, &[&area[..], &[0, 1]].concat()), ERR_PARAMETER);
        }
        assert!(!t.screen.to_png().is_empty());
    }

    /// One seed of the fuzz test below: commands, then a queue of garbage.
    fn fuzz_seed(seed: u64) {
        use crate::fuzz::Rng;
        let kinds = [
            CMD_GET_DISPLAY_INFO,
            CMD_CREATE_2D,
            CMD_UNREF,
            CMD_SET_SCANOUT,
            CMD_FLUSH,
            CMD_TRANSFER,
            CMD_ATTACH_BACKING,
            CMD_DETACH_BACKING,
            CMD_UPDATE_CURSOR,
            CMD_MOVE_CURSOR,
            CMD_GET_EDID,
        ];
        let mut rng = Rng::new(seed);
        let screen = Arc::new(Framebuffer::new(64, 32));
        if seed.is_multiple_of(2) {
            screen.add_monitor();
        }
        let gpu = VirtioGpu::with_irq(rng.ram(), screen.clone(), Box::new(|_| {}), false);
        let mut engine = gpu.engine.lock().unwrap();
        for _ in 0..200 {
            let mut req = vec![0u8; 24];
            req[..4].copy_from_slice(&kinds[rng.below(kinds.len() as u64) as usize].to_le_bytes());
            for _ in 0..rng.below(16) {
                // Mostly numbers small enough to name a resource or a place on it.
                let word = if rng.below(4) == 0 { rng.value() as u32 } else { rng.below(80) as u32 };
                req.extend_from_slice(&word.to_le_bytes());
            }
            engine.execute(&req);
            engine.edid(&req);
        }
        // Queues of garbage.
        let (desc, avail, used) = (rng.value(), rng.value(), rng.value());
        engine.queues[0] = Queue { size: 1 << rng.below(11), ready: true, desc, avail, used, ..Queue::default() };
        engine.run_queue(0, None);
        let mut pixels = vec![0; 64 * 32];
        screen.read_pixels(&mut pixels);
    }

    #[test]
    fn survives_anything_the_guest_does() {
        for seed in crate::fuzz::seeds("virtio-gpu commands", 300) {
            fuzz_seed(seed);
        }
    }

    /// The seed that once hung the command thread: a used ring over the available index.
    #[test]
    fn seed_22941_no_longer_hangs() {
        let (done, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            fuzz_seed(22941);
            let _ = done.send(());
        });
        rx.recv_timeout(std::time::Duration::from_secs(30)).expect("seed 22941 hung");
    }
}

#[cfg(test)]
mod wait_tests {
    use super::{wait_for, Wait};

    #[test]
    fn the_command_thread_sleeps_when_idle_and_waits_on_the_gpu_when_only_opengl_is_out() {
        for wakes in [false, true] {
            assert_eq!(wait_for(true, true, true, wakes), Wait::Doorbell);
            assert_eq!(wait_for(true, true, false, wakes), Wait::Doorbell);
            assert_eq!(wait_for(false, true, true, wakes), Wait::Gpu);
            // OpenGL's fences are found in one place and Vulkan's in another: with both out, look at them in turn.
            assert_eq!(wait_for(false, false, true, wakes), Wait::Tick);
            // Without a renderer nothing can be out, but if it were, the thread would not block forever on a wait.
            assert_eq!(wait_for(false, true, false, wakes), Wait::Tick);
        }
        // Vulkan's fences come from the renderer process, which says so or has to be looked at again and again.
        assert_eq!(wait_for(true, false, true, true), Wait::Fence);
        assert_eq!(wait_for(true, false, true, false), Wait::Tick);
    }
}
