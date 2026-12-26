//! `--gdb <port>` or `--gdb <path>`: a stub for GDB's remote serial protocol, so that GDB or LLDB can debug the
//! guest's kernel.
//!
//! It listens on 127.0.0.1 only, or on a Unix socket that only its user may open, which is how to keep any other
//! program, with no way to say who it is on a TCP port, away from a debugger that can read and write the machine. A debugger that connects stops every processor; each processor is a thread to it.
//! Registers are those of `org.gnu.gdb.aarch64.core` and `.fpu`, and some of EL1's system registers besides; memory
//! is read and written at virtual addresses, through the page tables of the processor being looked at, or at physical
//! ones after `monitor phys on`. Breakpoints are BRK instructions put into guest memory (`Z0`), stepping steps one
//! processor while the others stay stopped, and Ctrl-C stops them all. `D` (or the debugger going away) takes the
//! breakpoints out and lets the machine run on; `k` cuts its power.

use notvm_core::debug::{Access, Debugger, Reg, Registers, Stop, Why, SYSTEM};
use notvm_core::machine::Machine;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Most bytes in a packet, either way. Said in `qSupported`, in hexadecimal.
const PACKET_SIZE: usize = 0x4000;
/// Most bytes taken in for one packet before giving it up, a little more than a debugger is told it may send.
const LONGEST: usize = PACKET_SIZE + 16;

pub fn checksum(data: &[u8]) -> u8 {
    data.iter().fold(0, |sum, &b| sum.wrapping_add(b))
}

/// A packet as it goes out: `$`, the data with `$ # } *` escaped, `#` and the checksum.
pub fn frame(data: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(data.len() + 4);
    for &b in data {
        if matches!(b, b'$' | b'#' | b'}' | b'*') {
            body.extend([b'}', b ^ 0x20]);
        } else {
            body.push(b);
        }
    }
    let mut out = Vec::with_capacity(body.len() + 4);
    out.push(b'$');
    out.extend_from_slice(&body);
    out.extend(format!("#{:02x}", checksum(&body)).bytes());
    out
}

/// What comes in.
#[derive(Debug, PartialEq)]
pub enum Input {
    /// A packet's data, unescaped.
    Packet(Vec<u8>),
    /// One whose checksum is wrong, to be asked for again.
    Damaged,
    /// Ctrl-C.
    Interrupt,
    Ack,
    Nak,
    /// Something no debugger sends: the connection is to be closed.
    Invalid,
}

/// Turns the bytes that come in into packets.
#[derive(Default)]
pub struct Decoder {
    /// Inside a packet: the bytes as they came, for the checksum, and unescaped.
    raw: Option<(Vec<u8>, Vec<u8>)>,
    escaped: bool,
    /// After `#`: the checksum's digits so far.
    sum: Option<Vec<u8>>,
}

impl Decoder {
    pub fn push(&mut self, byte: u8) -> Option<Input> {
        if let Some(sum) = &mut self.sum {
            sum.push(byte);
            if sum.len() < 2 {
                return None;
            }
            let given = std::str::from_utf8(sum).ok().and_then(|s| u8::from_str_radix(s, 16).ok());
            let (raw, data) = self.raw.take().unwrap_or_default();
            self.sum = None;
            return Some(if given == Some(checksum(&raw)) { Input::Packet(data) } else { Input::Damaged });
        }
        if let Some((raw, data)) = &mut self.raw {
            match byte {
                b'#' => self.sum = Some(Vec::new()),
                // A new packet begins: the one before was cut short.
                b'$' => {
                    raw.clear();
                    data.clear();
                    self.escaped = false;
                }
                // A debugger keeps to the size it was told; whoever does not is not one.
                _ if raw.len() >= LONGEST => {
                    self.raw = None;
                    return Some(Input::Invalid);
                }
                _ => {
                    raw.push(byte);
                    if self.escaped {
                        data.push(byte ^ 0x20);
                        self.escaped = false;
                    } else if byte == b'}' {
                        self.escaped = true;
                    } else {
                        data.push(byte);
                    }
                }
            }
            return None;
        }
        match byte {
            b'$' => {
                self.raw = Some((Vec::new(), Vec::new()));
                self.escaped = false;
                None
            }
            0x03 => Some(Input::Interrupt),
            b'+' => Some(Input::Ack),
            b'-' => Some(Input::Nak),
            // A debugger sends nothing else between packets. Something that does, such as an HTTP request a web page
            // sent to the port, must not have the packets it carries obeyed.
            _ => Some(Input::Invalid),
        }
    }
}

fn hex(data: &[u8]) -> String {
    data.iter().fold(String::with_capacity(data.len() * 2), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok()).collect()
}

fn number(text: &str) -> Option<u64> {
    u64::from_str_radix(text, 16).ok()
}

/// `addr,len`.
fn range(text: &str) -> Option<(u64, usize)> {
    let (addr, len) = text.split_once(',')?;
    Some((number(addr)?, usize::try_from(number(len)?).ok()?))
}

// Registers, numbered as GDB numbers them for arm64: x0 to x30, sp, pc, cpsr, v0 to v31, fpsr, fpcr; then ours.

const FIRST_VECTOR: usize = 34;
const FIRST_SYSTEM: usize = 68;
pub const REGISTERS: usize = FIRST_SYSTEM + SYSTEM.len();

/// Register `n`, and its size in bytes.
pub fn register(n: usize) -> Option<(Reg, usize)> {
    Some(match n {
        0..=30 => (Reg::X(n as u8), 8),
        31 => (Reg::Sp, 8),
        32 => (Reg::Pc, 8),
        33 => (Reg::Cpsr, 4),
        34..=65 => (Reg::V((n - FIRST_VECTOR) as u8), 16),
        66 => (Reg::Fpsr, 4),
        67 => (Reg::Fpcr, 4),
        _ => (Reg::Sys(SYSTEM.get(n - FIRST_SYSTEM)?.1), 8),
    })
}

fn value(r: &Registers, reg: Reg) -> u128 {
    match reg {
        Reg::X(n) => r.x[usize::from(n)].into(),
        Reg::Sp => r.sp.into(),
        Reg::Pc => r.pc.into(),
        Reg::Cpsr => r.cpsr.into(),
        Reg::V(n) => u128::from_le_bytes(r.v[usize::from(n)]),
        Reg::Fpsr => r.fpsr.into(),
        Reg::Fpcr => r.fpcr.into(),
        Reg::Sys(s) => r.system(s).into(),
    }
}

/// Register `n` as the protocol has it: its bytes in the target's order, little-endian, in hexadecimal.
pub fn encode(r: &Registers, n: usize) -> Option<String> {
    let (reg, size) = register(n)?;
    Some(hex(&value(r, reg).to_le_bytes()[..size]))
}

/// A register's value from the protocol's hexadecimal.
pub fn decode(text: &str, size: usize) -> Option<u128> {
    let bytes = unhex(text).filter(|b| b.len() == size)?;
    let mut all = [0; 16];
    all[..size].copy_from_slice(&bytes);
    Some(u128::from_le_bytes(all))
}

/// What the debugger is told the machine is: GDB's arm64 features, with the system registers in one of ours.
pub fn target_xml() -> String {
    let mut x = String::from(
        "<?xml version=\"1.0\"?>\n<!DOCTYPE target SYSTEM \"gdb-target.dtd\">\n<target version=\"1.0\">\n\
         <architecture>aarch64</architecture>\n<feature name=\"org.gnu.gdb.aarch64.core\">\n",
    );
    for n in 0..=30 {
        let generic = match n {
            29 => " generic=\"fp\"",
            30 => " generic=\"ra\"",
            _ => "",
        };
        let _ = writeln!(x, "<reg name=\"x{n}\" bitsize=\"64\" type=\"int\" regnum=\"{n}\"{generic}/>");
    }
    x.push_str(
        "<reg name=\"sp\" bitsize=\"64\" type=\"data_ptr\" regnum=\"31\" generic=\"sp\"/>\n\
         <reg name=\"pc\" bitsize=\"64\" type=\"code_ptr\" regnum=\"32\" generic=\"pc\"/>\n\
         <reg name=\"cpsr\" bitsize=\"32\" type=\"int\" regnum=\"33\" generic=\"flags\"/>\n</feature>\n\
         <feature name=\"org.gnu.gdb.aarch64.fpu\">\n\
         <vector id=\"v2d\" type=\"ieee_double\" count=\"2\"/>\n<vector id=\"v2u\" type=\"uint64\" count=\"2\"/>\n\
         <vector id=\"v4f\" type=\"ieee_single\" count=\"4\"/>\n<vector id=\"v4u\" type=\"uint32\" count=\"4\"/>\n\
         <vector id=\"v8u\" type=\"uint16\" count=\"8\"/>\n<vector id=\"v16u\" type=\"uint8\" count=\"16\"/>\n\
         <union id=\"vnd\"><field name=\"f\" type=\"v2d\"/><field name=\"u\" type=\"v2u\"/></union>\n\
         <union id=\"vns\"><field name=\"f\" type=\"v4f\"/><field name=\"u\" type=\"v4u\"/></union>\n\
         <union id=\"vnh\"><field name=\"u\" type=\"v8u\"/></union>\n\
         <union id=\"vnb\"><field name=\"u\" type=\"v16u\"/></union>\n\
         <union id=\"vnq\"><field name=\"u\" type=\"uint128\"/></union>\n\
         <union id=\"aarch64v\"><field name=\"d\" type=\"vnd\"/><field name=\"s\" type=\"vns\"/>\
         <field name=\"h\" type=\"vnh\"/><field name=\"b\" type=\"vnb\"/><field name=\"q\" type=\"vnq\"/></union>\n",
    );
    for n in 0..32 {
        let regnum = FIRST_VECTOR + n;
        let _ = writeln!(x, "<reg name=\"v{n}\" bitsize=\"128\" type=\"aarch64v\" regnum=\"{regnum}\"/>");
    }
    x.push_str(
        "<reg name=\"fpsr\" bitsize=\"32\" type=\"int\" regnum=\"66\"/>\n\
         <reg name=\"fpcr\" bitsize=\"32\" type=\"int\" regnum=\"67\"/>\n</feature>\n\
         <feature name=\"org.notvm.aarch64.system\">\n",
    );
    for (i, (name, _)) in SYSTEM.iter().enumerate() {
        let regnum = FIRST_SYSTEM + i;
        let _ = writeln!(x, "<reg name=\"{name}\" bitsize=\"64\" type=\"int\" regnum=\"{regnum}\" group=\"system\"/>");
    }
    x.push_str("</feature>\n</target>\n");
    x
}

/// What the stub needs of the machine, so that the protocol can be tried without one.
pub trait Target {
    /// The processors that are switched on, by number.
    fn threads(&self) -> Vec<usize>;
    fn registers(&mut self, cpu: usize) -> Result<Registers, String>;
    fn set_registers(&mut self, cpu: usize, writes: Vec<(Reg, u128)>) -> Result<(), String>;
    /// Memory at a virtual address as `cpu` sees it, or at a physical one.
    fn read(&mut self, cpu: usize, address: u64, len: usize, physical: bool) -> Vec<u8>;
    fn write(&mut self, cpu: usize, address: u64, data: &[u8], physical: bool) -> usize;
    fn insert(&mut self, cpu: usize, address: u64, physical: bool) -> Result<(), String>;
    fn remove(&mut self, address: u64) -> bool;
    /// A breakpoint or watchpoint in the processors' own registers, at a virtual address.
    fn insert_hardware(&mut self, access: Access, address: u64, len: u64) -> Result<(), String>;
    fn remove_hardware(&mut self, access: Access, address: u64, len: u64) -> bool;
    /// How many watchpoint registers a processor has.
    fn watchpoints(&self) -> usize;
}

/// What is to be done after a packet.
#[derive(Debug, PartialEq)]
pub enum Action {
    /// Send these packets.
    Reply(Vec<Vec<u8>>),
    /// Set the processors going; with a processor, step only it.
    Resume(Option<usize>),
    Detach,
    Kill,
}

fn reply(data: impl Into<Vec<u8>>) -> Action {
    Action::Reply(vec![data.into()])
}

const OK: &str = "OK";
/// EFAULT, as gdbserver says it.
const FAULT: &str = "E14";
const INVALID: &str = "E16";

/// The thread ids are the processors' numbers from 1.
fn thread(cpu: usize) -> usize {
    cpu + 1
}

pub struct Session {
    /// The processor registers and memory are read for (`Hg`), and the one that steps (`Hc`).
    current: usize,
    resumed: Option<usize>,
    /// Addresses are physical.
    physical: bool,
    stop: Stop,
    /// The signal the last stop is reported with.
    signal: u8,
    /// Set when the debugger asked for no more `+`.
    pub no_ack: bool,
}

impl Session {
    pub fn new(stop: Stop) -> Session {
        Session { current: stop.cpu, resumed: None, physical: false, stop, signal: 5, no_ack: false }
    }

    /// The processors stopped, for `stop`.
    pub fn stopped(&mut self, stop: Stop) {
        self.stop = stop;
        self.signal = if stop.why == Why::Interrupted { 2 } else { 5 };
        self.current = stop.cpu;
        self.resumed = None;
    }

    pub fn stop_reply(&self) -> Vec<u8> {
        // A watchpoint is named, with the address, for the debugger to know which.
        let watched = match self.stop.why {
            Why::Watchpoint(access, address) => {
                let name = match access {
                    Access::Read => "rwatch",
                    Access::Any => "awatch",
                    Access::Write | Access::Execute => "watch",
                };
                format!("{name}:{address:x};")
            }
            _ => String::new(),
        };
        format!("T{:02x}{watched}thread:{:x};", self.signal, thread(self.stop.cpu)).into_bytes()
    }

    /// Which processor a thread id names; for 0 or -1, the one given.
    fn cpu(&self, t: &impl Target, id: &str, any: usize) -> Option<usize> {
        if id == "0" || id == "-1" {
            return Some(any);
        }
        let cpu = usize::try_from(number(id)?).ok()?.checked_sub(1)?;
        t.threads().contains(&cpu).then_some(cpu)
    }

    pub fn handle(&mut self, t: &mut impl Target, packet: &[u8]) -> Action {
        // Binary data, which is not text.
        if let Some(rest) = packet.strip_prefix(b"X") {
            let Some(colon) = rest.iter().position(|&b| b == b':') else { return reply(INVALID) };
            let header = String::from_utf8_lossy(&rest[..colon]);
            let Some((address, len)) = range(&header) else { return reply(INVALID) };
            let data = &rest[colon + 1..];
            if data.len() != len {
                return reply(INVALID);
            }
            let written = t.write(self.current, address, data, self.physical);
            return reply(if written == len { OK } else { FAULT });
        }
        // Every other packet is ASCII, and splitting what is not could cut a character in two.
        let Some(text) = packet.is_ascii().then(|| std::str::from_utf8(packet).ok()).flatten() else {
            return reply("");
        };
        let (kind, rest) = text.split_at(text.len().min(1));
        match kind {
            "?" => reply(self.stop_reply()),
            "g" => {
                let r = match t.registers(self.current) {
                    Ok(r) => r,
                    Err(_) => return reply(FAULT),
                };
                reply((0..REGISTERS).filter_map(|n| encode(&r, n)).collect::<String>())
            }
            "G" => {
                let mut writes = Vec::new();
                let mut at = 0;
                for n in 0..REGISTERS {
                    let (reg, size) = register(n).unwrap();
                    let Some(field) = rest.get(at..at + size * 2) else { break };
                    at += size * 2;
                    // `x` is a register the debugger does not know.
                    if let Some(v) = decode(field, size) {
                        writes.push((reg, v));
                    }
                }
                reply(if t.set_registers(self.current, writes).is_ok() { OK } else { FAULT })
            }
            "p" => {
                let Some(n) = number(rest).map(|n| n as usize).filter(|&n| n < REGISTERS) else { return reply("E45") };
                match t.registers(self.current) {
                    Ok(r) => reply(encode(&r, n).unwrap_or_default()),
                    Err(_) => reply(FAULT),
                }
            }
            "P" => {
                let parsed = rest.split_once('=').and_then(|(n, v)| {
                    let (reg, size) = register(number(n)? as usize)?;
                    Some((reg, decode(v, size)?))
                });
                match parsed {
                    Some(w) => reply(if t.set_registers(self.current, vec![w]).is_ok() { OK } else { FAULT }),
                    None => reply(INVALID),
                }
            }
            "m" => match range(rest) {
                Some((address, len)) => {
                    let data = t.read(self.current, address, len.min(PACKET_SIZE / 2 - 8), self.physical);
                    reply(if data.is_empty() && len > 0 { FAULT.to_string() } else { hex(&data) })
                }
                None => reply(INVALID),
            },
            "M" => {
                let parsed = rest.split_once(':').and_then(|(r, data)| Some((range(r)?, unhex(data)?)));
                match parsed {
                    Some(((address, len), data)) if data.len() == len => {
                        let written = t.write(self.current, address, &data, self.physical);
                        reply(if written == len { OK } else { FAULT })
                    }
                    _ => reply(INVALID),
                }
            }
            "Z" | "z" => {
                let mut fields = rest.split(',');
                let (Some(kind_), Some(address)) = (fields.next(), fields.next().and_then(number)) else {
                    return reply(INVALID);
                };
                if kind_ == "0" {
                    if kind == "z" {
                        t.remove(address);
                        return reply(OK);
                    }
                    return reply(if t.insert(self.current, address, self.physical).is_ok() { OK } else { FAULT });
                }
                let access = match kind_ {
                    "1" => Access::Execute,
                    "2" => Access::Write,
                    "3" => Access::Read,
                    "4" => Access::Any,
                    _ => return reply(""),
                };
                let Some(len) = fields.next().and_then(number) else { return reply(INVALID) };
                if kind == "z" {
                    t.remove_hardware(access, address, len);
                    return reply(OK);
                }
                // The registers compare virtual addresses only.
                reply(if !self.physical && t.insert_hardware(access, address, len).is_ok() { OK } else { FAULT })
            }
            "c" | "s" | "C" | "S" => {
                // `C sig;addr`: the signal means nothing here.
                let address =
                    if kind == "C" || kind == "S" { rest.split_once(';').map(|(_, a)| a) } else { Some(rest) };
                let cpu = self.resumed.unwrap_or(self.current);
                if let Some(pc) = address.filter(|a| !a.is_empty()).and_then(number) {
                    if t.set_registers(cpu, vec![(Reg::Pc, pc.into())]).is_err() {
                        return reply(FAULT);
                    }
                }
                Action::Resume((kind == "s" || kind == "S").then_some(cpu))
            }
            "H" => {
                let (op, id) = rest.split_at(rest.len().min(1));
                match (op, self.cpu(t, id, self.current)) {
                    ("g", Some(cpu)) => self.current = cpu,
                    ("c", Some(cpu)) => self.resumed = (id != "-1" && id != "0").then_some(cpu),
                    _ => return reply("E01"),
                }
                reply(OK)
            }
            "T" => reply(if self.cpu(t, rest, usize::MAX).is_some_and(|c| c != usize::MAX) { OK } else { "E01" }),
            "D" => Action::Detach,
            "k" => Action::Kill,
            "v" => self.v(t, text),
            "q" | "Q" => self.query(t, text),
            _ => reply(""),
        }
    }

    fn v(&mut self, t: &mut impl Target, text: &str) -> Action {
        if text == "vCont?" {
            return reply("vCont;c;C;s;S");
        }
        if text.starts_with("vKill") {
            return Action::Kill;
        }
        let Some(actions) = text.strip_prefix("vCont;") else { return reply("") };
        // Only one processor ever moves on its own: the first to be stepped. Otherwise they all go.
        for action in actions.split(';') {
            let (what, id) = action.split_once(':').unwrap_or((action, "-1"));
            if what.starts_with('s') || what.starts_with('S') {
                let cpu = self.cpu(t, id, self.resumed.unwrap_or(self.current));
                return cpu.map_or_else(|| reply("E01"), |cpu| Action::Resume(Some(cpu)));
            }
        }
        Action::Resume(None)
    }

    fn query(&mut self, t: &mut impl Target, text: &str) -> Action {
        let (name, args) = text.split_once(':').unwrap_or((text, ""));
        match name {
            "qSupported" => reply(format!(
                "PacketSize={PACKET_SIZE:x};qXfer:features:read+;QStartNoAckMode+;vContSupported+;qRcmd+"
            )),
            "QStartNoAckMode" => {
                self.no_ack = true;
                reply(OK)
            }
            "qAttached" => reply("1"),
            // LLDB asks before it sets a watchpoint.
            "qWatchpointSupportInfo" => reply(format!("num:{};", t.watchpoints())),
            "qC" => reply(format!("QC{:x}", thread(self.current))),
            "qfThreadInfo" => {
                let ids: Vec<String> = t.threads().into_iter().map(|c| format!("{:x}", thread(c))).collect();
                reply(format!("m{}", ids.join(",")))
            }
            "qsThreadInfo" => reply("l"),
            "qSymbol" => reply(OK),
            "qOffsets" => reply("Text=0;Data=0;Bss=0"),
            "qHostInfo" => reply(format!("triple:{};ptrsize:8;endian:little;", hex(b"aarch64-unknown-none"))),
            "qProcessInfo" => reply(format!("pid:1;triple:{};ptrsize:8;endian:little;", hex(b"aarch64-unknown-none"))),
            "qXfer" => {
                // features:read:target.xml:offset,length
                let Some(rest) = args.strip_prefix("features:read:target.xml:") else { return reply("E00") };
                let Some((offset, len)) = range(rest) else { return reply(INVALID) };
                let xml = target_xml();
                let start = (offset as usize).min(xml.len());
                let end = start.saturating_add(len.min(PACKET_SIZE / 2)).min(xml.len());
                let more = if end < xml.len() { "m" } else { "l" };
                reply(format!("{more}{}", &xml[start..end]))
            }
            _ if name.starts_with("qThreadExtraInfo,") => {
                let id = &name["qThreadExtraInfo,".len()..];
                match self.cpu(t, id, self.current) {
                    Some(cpu) => reply(hex(format!("CPU {cpu}").as_bytes())),
                    None => reply("E01"),
                }
            }
            _ if name.starts_with("qThreadStopInfo") => {
                let id = &name["qThreadStopInfo".len()..];
                match self.cpu(t, id, self.current) {
                    Some(cpu) if cpu == self.stop.cpu => reply(self.stop_reply()),
                    Some(cpu) => reply(format!("T00thread:{:x};", thread(cpu))),
                    None => reply("E01"),
                }
            }
            _ if name.starts_with("qRcmd,") => {
                let command = unhex(&name["qRcmd,".len()..]).map(|c| String::from_utf8_lossy(&c).into_owned());
                let said = match command.as_deref().map(str::trim) {
                    Some("phys on") => {
                        self.physical = true;
                        "Addresses are physical.\n".to_string()
                    }
                    Some("phys off") => {
                        self.physical = false;
                        "Addresses are virtual, through the page tables of the current thread.\n".to_string()
                    }
                    Some("phys") => format!("Addresses are {}.\n", if self.physical { "physical" } else { "virtual" }),
                    _ => "notvm: monitor phys on|off  (addresses in memory and breakpoints are physical, or virtual)\n"
                        .to_string(),
                };
                Action::Reply(vec![format!("O{}", hex(said.as_bytes())).into_bytes(), OK.into()])
            }
            // QEMU's way to the same, which some scripts use.
            "Qqemu.PhyMemMode" => {
                self.physical = args == "1";
                reply(OK)
            }
            "qqemu.PhyMemMode" => reply(if self.physical { "1" } else { "0" }),
            _ => reply(""),
        }
    }
}

/// The machine itself.
struct Live {
    debugger: Arc<Debugger>,
    /// Registers read since the processors stopped.
    cache: HashMap<usize, Registers>,
}

impl Target for Live {
    fn threads(&self) -> Vec<usize> {
        self.debugger.online()
    }

    fn registers(&mut self, cpu: usize) -> Result<Registers, String> {
        if let Some(r) = self.cache.get(&cpu) {
            return Ok(r.clone());
        }
        let r = self.debugger.registers(cpu)?;
        self.cache.insert(cpu, r.clone());
        Ok(r)
    }

    fn set_registers(&mut self, cpu: usize, writes: Vec<(Reg, u128)>) -> Result<(), String> {
        self.cache.remove(&cpu);
        self.debugger.set_registers(cpu, writes)
    }

    fn read(&mut self, cpu: usize, address: u64, len: usize, physical: bool) -> Vec<u8> {
        let translation = if physical {
            None
        } else {
            match self.registers(cpu) {
                Ok(r) => Some(r.translation()),
                Err(_) => return Vec::new(),
            }
        };
        self.debugger.read(translation.as_ref(), address, len)
    }

    fn write(&mut self, cpu: usize, address: u64, data: &[u8], physical: bool) -> usize {
        let translation = if physical {
            None
        } else {
            match self.registers(cpu) {
                Ok(r) => Some(r.translation()),
                Err(_) => return 0,
            }
        };
        self.debugger.write(translation.as_ref(), address, data)
    }

    fn insert(&mut self, cpu: usize, address: u64, physical: bool) -> Result<(), String> {
        let translation = if physical { None } else { Some(self.registers(cpu)?.translation()) };
        self.debugger.insert(translation.as_ref(), address)
    }

    fn remove(&mut self, address: u64) -> bool {
        self.debugger.remove(address)
    }

    fn insert_hardware(&mut self, access: Access, address: u64, len: u64) -> Result<(), String> {
        self.debugger.insert_hardware(access, address, len)
    }

    fn remove_hardware(&mut self, access: Access, address: u64, len: u64) -> bool {
        self.debugger.remove_hardware(access, address, len)
    }

    fn watchpoints(&self) -> usize {
        self.debugger.watchpoint_registers()
    }
}

/// Where the stub listens.
#[derive(Clone, Debug, PartialEq)]
pub enum At {
    /// A TCP port of 127.0.0.1.
    Port(u16),
    /// A Unix socket at this path, which only the user running the machine may open.
    Socket(PathBuf),
}

impl At {
    /// A port number, or a path (which has a slash in it).
    pub fn parse(text: &str) -> Option<At> {
        match text.parse::<u16>() {
            Ok(0) => None,
            Ok(port) => Some(At::Port(port)),
            Err(_) if text.contains('/') => Some(At::Socket(text.into())),
            Err(_) => None,
        }
    }
}

impl std::fmt::Display for At {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            At::Port(port) => write!(f, "127.0.0.1:{port}"),
            At::Socket(path) => write!(f, "{}", path.display()),
        }
    }
}

/// What a debugger's connection is made of: a stream that can be read from with a limit on the wait.
trait Link: Read + Write + Send {
    fn wait_at_most(&self, time: Option<Duration>) -> std::io::Result<()>;
}

impl Link for TcpStream {
    fn wait_at_most(&self, time: Option<Duration>) -> std::io::Result<()> {
        self.set_read_timeout(time)
    }
}

impl Link for UnixStream {
    fn wait_at_most(&self, time: Option<Duration>) -> std::io::Result<()> {
        self.set_read_timeout(time)
    }
}

/// A socket only its owner may use. The process's umask is not touched (it is the whole process's, and files other
/// threads make meanwhile would take it): the socket is made in a folder that only the owner can enter, made private,
/// and moved to `path`, where it is private from the first moment anyone else can name it. A path too long for that
/// folder's is bound directly and made private at once.
fn bind_private(path: &std::path::Path) -> std::io::Result<UnixListener> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let private = std::fs::Permissions::from_mode(0o600);
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => std::path::Path::new("."),
    };
    let folder = parent.join(format!(".notvm-gdb-{}", std::process::id()));
    let inside = folder.join("s");
    // A path longer than a socket's name can be, or a folder that cannot be made (a sandbox that allows only the
    // socket's own name), is bound directly.
    let _ = std::fs::remove_dir_all(&folder);
    if inside.as_os_str().len() >= 100 || std::fs::DirBuilder::new().mode(0o700).create(&folder).is_err() {
        let listener = UnixListener::bind(path)?;
        std::fs::set_permissions(path, private)?;
        return Ok(listener);
    }
    let made = (|| {
        let listener = UnixListener::bind(&inside)?;
        std::fs::set_permissions(&inside, private)?;
        std::fs::rename(&inside, path)?;
        Ok(listener)
    })();
    let _ = std::fs::remove_dir_all(&folder);
    made
}

/// Listen at `at`, one debugger at a time. `kill` cuts the machine's power.
pub fn listen(
    at: &At,
    machine: Arc<Machine>,
    debugger: Arc<Debugger>,
    kill: Box<dyn Fn() + Send>,
) -> std::io::Result<()> {
    let serve = move |stream: Box<dyn Link>| {
        let mut attached = false;
        if let Err(e) = connection(stream, &machine, &debugger, &*kill, &mut attached) {
            eprintln!("notvm: the debugger's connection: {e}\r");
        }
        // However a debugger's connection ended, the machine runs on.
        if attached {
            debugger.remove_all();
            debugger.set_attached(false);
            machine.debug_go(None);
        }
    };
    match at {
        At::Port(port) => {
            let listener = TcpListener::bind(("127.0.0.1", *port))?;
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let _ = stream.set_nodelay(true);
                    serve(Box::new(stream));
                }
            });
        }
        At::Socket(path) => {
            // A socket left by a machine that is gone is in the way; anything else there is not ours to remove.
            if std::fs::symlink_metadata(path).is_ok_and(|m| std::os::unix::fs::FileTypeExt::is_socket(&m.file_type()))
            {
                std::fs::remove_file(path)?;
            }
            let listener = bind_private(path)?;
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    serve(Box::new(stream));
                }
            });
        }
    }
    Ok(())
}

/// Stop every processor and wait until they are.
fn stop(machine: &Machine, debugger: &Debugger) {
    machine.debug_stop();
    if !debugger.wait_parked(Instant::now() + Duration::from_secs(2)) {
        eprintln!("notvm: not every processor stopped for the debugger\r");
    }
}

struct Wire {
    stream: Box<dyn Link>,
    decoder: Decoder,
    /// The last packet sent, for sending again when the debugger asks.
    last: Vec<u8>,
    no_ack: bool,
}

impl Wire {
    fn send(&mut self, data: &[u8]) -> std::io::Result<()> {
        self.last = frame(data);
        self.stream.write_all(&self.last)
    }

    /// The next thing that comes in, or None if the connection closed. With a timeout, `Some(None)` when it passed.
    fn next(&mut self) -> std::io::Result<Option<Option<Input>>> {
        let mut byte = [0];
        loop {
            match self.stream.read(&mut byte) {
                Ok(0) => return Ok(None),
                Ok(_) => {}
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => return Ok(Some(None)),
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
            match self.decoder.push(byte[0]) {
                Some(Input::Nak) => {
                    let last = self.last.clone();
                    self.stream.write_all(&last)?;
                }
                Some(Input::Ack) | None => {}
                Some(Input::Damaged) => {
                    if !self.no_ack {
                        self.stream.write_all(b"-")?;
                    }
                }
                Some(Input::Invalid) => {
                    return Err(std::io::Error::new(ErrorKind::InvalidData, "that is not GDB's remote protocol"))
                }
                Some(input) => return Ok(Some(Some(input))),
            }
        }
    }

    /// The next packet, acknowledged, or None if the connection closed. Interrupts are of no use while stopped.
    fn packet(&mut self) -> std::io::Result<Option<Vec<u8>>> {
        loop {
            match self.next()? {
                None => return Ok(None),
                Some(Some(Input::Packet(packet))) => {
                    if !self.no_ack {
                        self.stream.write_all(b"+")?;
                    }
                    return Ok(Some(packet));
                }
                Some(_) => {}
            }
        }
    }
}

/// One connection. It is a debugger's, and `attached` is set, only once a well-formed packet has come: until then it
/// could be anything that reached the port, and the machine runs on.
fn connection(
    stream: Box<dyn Link>,
    machine: &Machine,
    debugger: &Arc<Debugger>,
    kill: &dyn Fn(),
    attached: &mut bool,
) -> std::io::Result<()> {
    let mut wire = Wire { stream, decoder: Decoder::default(), last: Vec::new(), no_ack: false };
    let Some(mut packet) = wire.packet()? else { return Ok(()) };
    if !debugger.attach() {
        return Err(std::io::Error::other("the machine is being suspended"));
    }
    *attached = true;
    stop(machine, debugger);
    let first = debugger.online().first().copied().unwrap_or(0);
    let mut session = Session::new(debugger.interrupted(first));
    let mut target = Live { debugger: debugger.clone(), cache: HashMap::new() };
    loop {
        match session.handle(&mut target, &packet) {
            Action::Reply(packets) => {
                for p in packets {
                    wire.send(&p)?;
                }
                wire.no_ack = session.no_ack;
            }
            Action::Detach => {
                wire.send(OK.as_bytes())?;
                return Ok(());
            }
            Action::Kill => {
                kill();
                return Ok(());
            }
            Action::Resume(step) => {
                target.cache.clear();
                machine.debug_go(step);
                let Some(stopped) = run(&mut wire, machine, debugger, session.current)? else { return Ok(()) };
                session.stopped(stopped);
                wire.send(&session.stop_reply())?;
            }
        }
        let Some(next) = wire.packet()? else { return Ok(()) };
        packet = next;
    }
}

/// While the processors run: wait for them to stop, or for the debugger to stop them. None if it went away.
fn run(wire: &mut Wire, machine: &Machine, debugger: &Debugger, current: usize) -> std::io::Result<Option<Stop>> {
    wire.stream.wait_at_most(Some(Duration::from_millis(20)))?;
    let stopped = loop {
        if let Some(stop) = debugger.wait_stop(Duration::from_millis(20)) {
            break Some(stop);
        }
        match wire.next()? {
            None => break None,
            Some(Some(Input::Interrupt)) => {
                machine.debug_stop();
                break Some(debugger.interrupted(current));
            }
            // Nothing else is asked of a running machine in all-stop mode.
            Some(_) => {}
        }
    };
    wire.stream.wait_at_most(None)?;
    if stopped.is_some() {
        stop(machine, debugger);
    }
    Ok(stopped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_are_framed_with_their_checksum() {
        assert_eq!(frame(b"OK"), b"$OK#9a");
        assert_eq!(frame(b""), b"$#00");
        // `}` `#` `$` `*` are escaped, and the checksum is of what is sent.
        assert_eq!(frame(b"a}b*"), b"$a}]b}\x0a#24".to_vec());
        assert_eq!(checksum(b"a}]b}\x0a"), 0x24);
    }

    fn decode_all(bytes: &[u8]) -> Vec<Input> {
        let mut d = Decoder::default();
        bytes.iter().filter_map(|&b| d.push(b)).collect()
    }

    #[test]
    fn packets_acks_and_interrupts_come_out_of_the_stream() {
        let got = decode_all(b"+$g#67-\x03$m10,4#ff$qC#b4");
        assert_eq!(
            got,
            [
                Input::Ack,
                Input::Packet(b"g".to_vec()),
                Input::Nak,
                Input::Interrupt,
                Input::Damaged,
                Input::Packet(b"qC".to_vec())
            ]
        );
        // Escaped binary data comes out as it was.
        let x = frame(b"X10,2:#}");
        assert_eq!(decode_all(&x), [Input::Packet(b"X10,2:#}".to_vec())]);
        // A packet cut short by another.
        assert_eq!(decode_all(b"$m1$g#67"), [Input::Packet(b"g".to_vec())]);
        // Anything else between packets is not a debugger talking.
        assert_eq!(decode_all(b"P"), [Input::Invalid]);
        assert_eq!(decode_all(b"$g#67\n"), [Input::Packet(b"g".to_vec()), Input::Invalid]);
        // One that never ends is given up before it takes all memory.
        let mut d = Decoder::default();
        assert_eq!(d.push(b'$'), None);
        let given_up = (0..LONGEST * 2).find_map(|_| d.push(b'0')).unwrap();
        assert_eq!(given_up, Input::Invalid);
        assert!(d.raw.is_none());
        // The longest a debugger may send still comes through.
        let mut longest = vec![b'M'; PACKET_SIZE];
        longest[1..].fill(b'0');
        assert_eq!(decode_all(&frame(&longest)), [Input::Packet(longest)]);
    }

    fn registers() -> Registers {
        let mut r = Registers::default();
        r.x[0] = 0x1122_3344_5566_7788;
        r.x[30] = 0xffff_8000_0000_1234;
        r.sp = 0xffff_8000_0001_0000;
        r.pc = 0xffff_8000_0800_0000;
        r.cpsr = 0x3c5;
        r.v[1] = std::array::from_fn(|i| i as u8);
        r.fpcr = 0x0300_0000;
        r.sys[SYSTEM.iter().position(|&(n, _)| n == "ttbr1_el1").unwrap()] = 0x4000_1000;
        r
    }

    #[test]
    fn registers_are_little_endian_in_their_own_sizes() {
        let r = registers();
        assert_eq!(encode(&r, 0).unwrap(), "8877665544332211");
        assert_eq!(encode(&r, 32).unwrap(), "000000080080ffff");
        assert_eq!(encode(&r, 33).unwrap(), "c5030000");
        assert_eq!(encode(&r, 35).unwrap(), "000102030405060708090a0b0c0d0e0f");
        assert_eq!(encode(&r, 67).unwrap(), "00000003");
        assert_eq!(encode(&r, FIRST_SYSTEM + 10).unwrap(), "0010004000000000");
        assert_eq!(encode(&r, REGISTERS), None);
        assert_eq!(decode("c5030000", 4), Some(0x3c5));
        assert_eq!(decode("c50300", 4), None);
        assert_eq!(decode("xxxxxxxx", 4), None);
        let total: usize = (0..REGISTERS).map(|n| register(n).unwrap().1).sum();
        assert_eq!(total, 31 * 8 + 8 + 8 + 4 + 32 * 16 + 4 + 4 + SYSTEM.len() * 8);
    }

    #[test]
    fn the_target_description_numbers_every_register() {
        let xml = target_xml();
        assert!(xml.contains("<architecture>aarch64</architecture>"));
        assert!(xml.contains("name=\"org.gnu.gdb.aarch64.core\"") && xml.contains("name=\"org.gnu.gdb.aarch64.fpu\""));
        for n in 0..REGISTERS {
            assert!(xml.contains(&format!("regnum=\"{n}\"")), "register {n}");
        }
        assert!(xml.contains("<reg name=\"cpsr\" bitsize=\"32\""));
        assert!(!xml.contains(['$', '#', '}', '*']));
    }

    /// Two processors, the second switched off, and 64 KiB of memory at 0x1000 that reads the same at any address
    /// with `virtual` set.
    #[derive(Default)]
    struct Fake {
        regs: Registers,
        memory: Vec<u8>,
        breakpoints: Vec<u64>,
        physical_reads: usize,
        hardware: Vec<(Access, u64, u64)>,
    }

    impl Target for Fake {
        fn threads(&self) -> Vec<usize> {
            vec![0]
        }
        fn registers(&mut self, cpu: usize) -> Result<Registers, String> {
            if cpu == 0 {
                Ok(self.regs.clone())
            } else {
                Err("off".into())
            }
        }
        fn set_registers(&mut self, _: usize, writes: Vec<(Reg, u128)>) -> Result<(), String> {
            for (reg, v) in writes {
                match reg {
                    Reg::X(n) => self.regs.x[n as usize] = v as u64,
                    Reg::Pc => self.regs.pc = v as u64,
                    Reg::Cpsr => self.regs.cpsr = v as u64,
                    Reg::V(n) => self.regs.v[n as usize] = v.to_le_bytes(),
                    _ => {}
                }
            }
            Ok(())
        }
        fn read(&mut self, _: usize, address: u64, len: usize, physical: bool) -> Vec<u8> {
            self.physical_reads += usize::from(physical);
            let start = (address as usize).saturating_sub(0x1000).min(self.memory.len());
            if address < 0x1000 {
                return Vec::new();
            }
            self.memory[start..(start + len).min(self.memory.len())].to_vec()
        }
        fn write(&mut self, _: usize, address: u64, data: &[u8], _: bool) -> usize {
            let start = address as usize - 0x1000;
            self.memory[start..start + data.len()].copy_from_slice(data);
            data.len()
        }
        fn insert(&mut self, _: usize, address: u64, _: bool) -> Result<(), String> {
            self.breakpoints.push(address);
            Ok(())
        }
        fn remove(&mut self, address: u64) -> bool {
            self.breakpoints.retain(|&a| a != address);
            true
        }
        fn insert_hardware(&mut self, access: Access, address: u64, len: u64) -> Result<(), String> {
            if self.hardware.len() == 2 {
                return Err("full".into());
            }
            self.hardware.push((access, address, len));
            Ok(())
        }
        fn remove_hardware(&mut self, access: Access, address: u64, len: u64) -> bool {
            let before = self.hardware.len();
            self.hardware.retain(|&p| p != (access, address, len));
            self.hardware.len() != before
        }
        fn watchpoints(&self) -> usize {
            4
        }
    }

    fn ask(s: &mut Session, t: &mut Fake, packet: &str) -> String {
        match s.handle(t, packet.as_bytes()) {
            Action::Reply(p) => p.iter().map(|p| String::from_utf8_lossy(p).into_owned()).collect::<Vec<_>>().join("|"),
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn a_session_answers_what_gdb_asks() {
        let mut t = Fake { regs: registers(), memory: vec![0; 0x10000], ..Fake::default() };
        let mut s = Session::new(Stop { cpu: 0, why: Why::Interrupted });
        assert!(ask(&mut s, &mut t, "qSupported:multiprocess+;xmlRegisters=i386").contains("qXfer:features:read+"));
        assert_eq!(ask(&mut s, &mut t, "?"), "T05thread:1;");
        assert_eq!(ask(&mut s, &mut t, "qfThreadInfo"), "m1");
        assert_eq!(ask(&mut s, &mut t, "qsThreadInfo"), "l");
        assert_eq!(ask(&mut s, &mut t, "Hg2"), "E01");
        assert_eq!(ask(&mut s, &mut t, "Hg1"), "OK");
        assert_eq!(ask(&mut s, &mut t, "p20"), "000000080080ffff");
        assert_eq!(ask(&mut s, &mut t, "p100"), "E45");
        let g = ask(&mut s, &mut t, "g");
        assert_eq!(g.len(), (0..REGISTERS).map(|n| register(n).unwrap().1 * 2).sum());
        assert!(g.starts_with("8877665544332211"));
        // G writes what it is given back; P one register.
        let changed = format!("0100000000000000{}", &g[16..]);
        assert_eq!(ask(&mut s, &mut t, &format!("G{changed}")), "OK");
        assert_eq!(t.regs.x[0], 1);
        assert_eq!(ask(&mut s, &mut t, "P20=0010000000000000"), "OK");
        assert_eq!(t.regs.pc, 0x1000);
        // Memory, as hex and as binary.
        assert_eq!(ask(&mut s, &mut t, "M1004,3:abcdef"), "OK");
        assert_eq!(ask(&mut s, &mut t, "m1003,5"), "00abcdef00");
        assert_eq!(s.handle(&mut t, b"X1008,2:}\x03"), reply(OK));
        assert_eq!(ask(&mut s, &mut t, "m1008,2"), "}\x03".bytes().map(|b| format!("{b:02x}")).collect::<String>());
        assert_eq!(ask(&mut s, &mut t, "m10,4"), "E14");
        // Software breakpoints.
        assert_eq!(ask(&mut s, &mut t, "Z0,1010,4"), "OK");
        assert_eq!(t.breakpoints, [0x1010]);
        assert_eq!(ask(&mut s, &mut t, "z0,1010,4"), "OK");
        assert!(t.breakpoints.is_empty());
        // Going on.
        assert_eq!(ask(&mut s, &mut t, "vCont?"), "vCont;c;C;s;S");
        assert_eq!(ask(&mut s, &mut t, "c"), "Resume(None)");
        assert_eq!(ask(&mut s, &mut t, "s"), "Resume(Some(0))");
        assert_eq!(ask(&mut s, &mut t, "vCont;s:1;c"), "Resume(Some(0))");
        assert_eq!(ask(&mut s, &mut t, "vCont;c"), "Resume(None)");
        assert_eq!(ask(&mut s, &mut t, "c2000"), "Resume(None)");
        assert_eq!(t.regs.pc, 0x2000);
        assert_eq!(ask(&mut s, &mut t, "D"), "Detach");
        assert_eq!(ask(&mut s, &mut t, "k"), "Kill");
        assert_eq!(ask(&mut s, &mut t, "vMustReplyEmpty"), "");
    }

    /// A machine with a debugger, which has no processors to stop, and a connection to the stub for it.
    /// With `suspending`, the machine is being suspended.
    fn connect(send: &[u8], suspending: bool) -> (Arc<Debugger>, bool, std::io::Result<()>, Vec<u8>) {
        let ram = Arc::new(notvm_core::mem::GuestRam::new(0x4000_0000, 1 << 20));
        let machine = Machine::new(notvm_core::bus::Bus::default(), ram.clone(), Box::new(|| {}));
        let debugger = Arc::new(Debugger::new(1, ram, false));
        machine.attach_debugger(debugger.clone());
        if suspending {
            debugger.shut_out().unwrap();
        }
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        client.write_all(send).unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        let (stream, _) = listener.accept().unwrap();
        let killed = std::cell::Cell::new(false);
        let mut attached = false;
        let _ = stream.set_nodelay(true);
        let ended = connection(Box::new(stream), &machine, &debugger, &|| killed.set(true), &mut attached);
        assert!(!killed.get(), "the machine was killed");
        let mut answer = Vec::new();
        // Closing with what was sent unread resets the connection, which is not the point here.
        let _ = client.read_to_end(&mut answer);
        (debugger, attached, ended, answer)
    }

    #[test]
    fn the_stub_listens_at_a_port_or_at_a_socket_of_its_users() {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(At::parse("1234"), Some(At::Port(1234)));
        assert_eq!(At::parse("/tmp/debug.sock"), Some(At::Socket("/tmp/debug.sock".into())));
        for no in ["0", "70000", "debug", ""] {
            assert_eq!(At::parse(no), None, "{no}");
        }
        let path = std::env::temp_dir().join(format!("notvm-gdb-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = bind_private(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}: others may open it");
        // Nothing of the folder it was made in is left beside it.
        let left: Vec<_> = std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(".notvm-gdb-"))
            .collect();
        assert!(left.iter().all(|e| e.file_name().to_string_lossy() != format!(".notvm-gdb-{}", std::process::id())));
        // A debugger that connects there is one, as over a port.
        let mut client = UnixStream::connect(&path).unwrap();
        client.write_all(b"+$?#3f").unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        let (stream, _) = listener.accept().unwrap();
        let ram = Arc::new(notvm_core::mem::GuestRam::new(0x4000_0000, 1 << 20));
        let machine = Machine::new(notvm_core::bus::Bus::default(), ram.clone(), Box::new(|| {}));
        let debugger = Arc::new(Debugger::new(1, ram, false));
        machine.attach_debugger(debugger.clone());
        let mut attached = false;
        connection(Box::new(stream), &machine, &debugger, &|| {}, &mut attached).unwrap();
        assert!(attached);
        let mut answer = Vec::new();
        let _ = client.read_to_end(&mut answer);
        assert!(answer.starts_with(b"+$T05"), "{}", String::from_utf8_lossy(&answer));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn what_is_not_a_debugger_is_not_obeyed_and_stops_nothing() {
        // What a web page's fetch() sends, with packets in its body: `Qqemu.PhyMemMode:1`, a write, and a kill.
        let mut http = b"POST / HTTP/1.1\r\nHost: 127.0.0.1:1234\r\nContent-Type: text/plain\r\n\r\n".to_vec();
        for p in [&b"Qqemu.PhyMemMode:1"[..], b"M40001000,4:00000000", b"k"] {
            http.extend(frame(p));
        }
        let (debugger, attached, ended, answer) = connect(&http, false);
        assert_eq!(ended.unwrap_err().kind(), ErrorKind::InvalidData);
        assert!(!attached && !debugger.is_attached() && !debugger.is_halted());
        assert!(answer.is_empty());
    }

    #[test]
    fn a_debugger_is_attached_by_its_first_packet() {
        let (debugger, attached, ended, answer) = connect(b"+$?#3f", false);
        assert!(ended.is_ok() && attached && debugger.is_attached() && debugger.is_halted());
        assert!(answer.starts_with(b"+$T05thread:1;#"), "{}", String::from_utf8_lossy(&answer));
        // Nothing comes of a connection that closes without a packet.
        let (debugger, attached, ended, answer) = connect(b"+", false);
        assert!(ended.is_ok() && !attached && !debugger.is_attached() && !debugger.is_halted());
        assert!(answer.is_empty());
        // Nor of one while the machine is being suspended, whose memory is being saved.
        let (debugger, attached, ended, _) = connect(b"+$?#3f", true);
        assert!(ended.is_err() && !attached && !debugger.is_attached() && !debugger.is_halted());
    }

    #[test]
    fn a_packet_that_is_not_ascii_is_not_understood() {
        let mut t = Fake { regs: registers(), memory: vec![0; 0x10000], ..Fake::default() };
        let mut s = Session::new(Stop { cpu: 0, why: Why::Interrupted });
        // A byte that is not UTF-8, which would be read as the three bytes of U+FFFD, and a character of two bytes.
        assert_eq!(s.handle(&mut t, b"\xff"), reply(""));
        assert_eq!(s.handle(&mut t, "é".as_bytes()), reply(""));
        assert_eq!(s.handle(&mut t, "Hé".as_bytes()), reply(""));
        assert_eq!(s.handle(&mut t, b"H\xc3"), reply(""));
        assert_eq!(ask(&mut s, &mut t, "Hg1"), "OK");
    }

    #[test]
    fn a_session_reports_stops_and_switches_to_physical_addresses() {
        let mut t = Fake { regs: registers(), memory: vec![0; 0x10000], ..Fake::default() };
        let mut s = Session::new(Stop { cpu: 0, why: Why::Interrupted });
        s.stopped(Stop { cpu: 0, why: Why::Interrupted });
        assert_eq!(ask(&mut s, &mut t, "?"), "T02thread:1;");
        s.stopped(Stop { cpu: 0, why: Why::Breakpoint });
        assert_eq!(ask(&mut s, &mut t, "qThreadStopInfo1"), "T05thread:1;");
        let said = ask(&mut s, &mut t, &format!("qRcmd,{}", hex(b"phys on")));
        assert!(said.starts_with('O') && said.ends_with("|OK"));
        ask(&mut s, &mut t, "m1000,4");
        assert_eq!(t.physical_reads, 1);
        assert_eq!(ask(&mut s, &mut t, "Qqemu.PhyMemMode:0"), "OK");
        ask(&mut s, &mut t, "m1000,4");
        assert_eq!(t.physical_reads, 1);
        // The description comes in pieces.
        let xml = target_xml();
        let first = ask(&mut s, &mut t, "qXfer:features:read:target.xml:0,10");
        assert_eq!(first, format!("m{}", &xml[..16]));
        let end = ask(&mut s, &mut t, &format!("qXfer:features:read:target.xml:{:x},1000", xml.len() - 5));
        assert_eq!(end, format!("l{}", &xml[xml.len() - 5..]));
    }

    #[test]
    fn hardware_breakpoints_and_watchpoints_are_set_and_named() {
        let mut t = Fake::default();
        let mut s = Session::new(Stop { cpu: 0, why: Why::Interrupted });
        assert_eq!(ask(&mut s, &mut t, "Z1,1000,4"), OK);
        assert_eq!(ask(&mut s, &mut t, "Z4,2000,8"), OK);
        assert_eq!(t.hardware, [(Access::Execute, 0x1000, 4), (Access::Any, 0x2000, 8)]);
        assert_eq!(ask(&mut s, &mut t, "Z2,3000,4"), FAULT);
        assert_eq!(ask(&mut s, &mut t, "z4,2000,8"), OK);
        assert_eq!(ask(&mut s, &mut t, "Z3,3000,1"), OK);
        assert_eq!(t.hardware[1], (Access::Read, 0x3000, 1));
        assert_eq!(ask(&mut s, &mut t, "Z2,3000"), INVALID);
        assert_eq!(ask(&mut s, &mut t, "Z5,3000,4"), "");
        assert_eq!(ask(&mut s, &mut t, "qWatchpointSupportInfo:"), "num:4;");
        // Physical addresses are not what the registers compare.
        s.physical = true;
        assert_eq!(ask(&mut s, &mut t, "Z2,4000,4"), FAULT);
        for (access, name) in [(Access::Write, "watch"), (Access::Read, "rwatch"), (Access::Any, "awatch")] {
            s.stopped(Stop { cpu: 0, why: Why::Watchpoint(access, 0x2004) });
            assert_eq!(ask(&mut s, &mut t, "?"), format!("T05{name}:2004;thread:1;"));
        }
    }
}
