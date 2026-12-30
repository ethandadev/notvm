//! A fingerprint reader of the match-on-chip kind that libfprint drives with its `goodixmoc` driver (Goodix, USB
//! 27c6:63ac), so that Linux's fprintd, and the logins that ask it, see a laptop's reader.
//!
//! The reader keeps templates itself and says which one matched; the guest never receives an image. This one has no
//! finger to look at: whether a finger "matched" is decided outside (the Mac's Touch ID, or `notvm ctl finger`) and
//! reaches the device through a [`Finger`]. What the guest can learn is that, and the names of the templates it made.
//!
//! The wire format is the one the driver speaks, which has no cryptography and no firmware to load: two bulk
//! endpoints, a frame with an 8-byte header (a CRC-8 pair) and a CRC-32 behind it, and for every command an
//! acknowledgement frame followed by the answer. See docs/fingerprint.md for the commands and where they come from.
use crate::sealed::{self, Purpose, Sealer};
use crate::xhci::host::{HostDevice, Outcome, Speed};
use notvm_core::state::{Reader, Writer};
use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const EP_OUT: u8 = 0x01;
const EP_IN: u8 = 0x83;

const HEADER: usize = 8;
const CRC: usize = 4;
/// What the device pads each answer to, as the real one does (its endpoint's packet size).
const PACKET: usize = 64;
/// Templates the reader holds, as it tells the driver.
const MAX_TEMPLATES: usize = 20;
/// The size of a template ID inside a template, and of the bytes that precede it.
const TID: usize = 32;
const TID_AT: usize = 4 + 32;
/// A template as the driver writes it: 67, type, finger, 0, 32 bytes of account, the ID, a length and that many bytes
/// of name, and a zero.
const MIN_TEMPLATE: usize = TID_AT + TID + 1 + 1;
const MAX_TEMPLATE: usize = MIN_TEMPLATE + 255;

const ACK: u8 = 0xaa;
const OK: u8 = 0x00;
const FAILED: u8 = 0x80;
const NO_SPACE: u8 = 0x8f;
const NO_SUCH_TEMPLATE: u8 = 0x9c;

const CMD_ENROLL: u8 = 0xa0;
const CMD_ENROLL_INIT: u8 = 0xa1;
const CMD_CAPTURE: u8 = 0xa2;
const CMD_DUPLICATE: u8 = 0xa3;
const CMD_COMMIT: u8 = 0xa4;
const CMD_IDENTIFY: u8 = 0xa5;
const CMD_LIST: u8 = 0xa6;
const CMD_DELETE: u8 = 0xa7;
const CMD_FINGER_MODE: u8 = 0xb0;
const CMD_CONFIG: u8 = 0xc0;
const CMD_VERSION: u8 = 0xd0;
const CMD_SHIELD: u8 = 0xe0;

/// How long one finger counts for the samples of an enrolment: the guest asks for a dozen, the user is asked once. A
/// finger that was just taken for a check counts too: fprintd checks that the finger is not enrolled already, and then
/// starts to enrol, and that is one visit of the person, not two.
const ENROLL_TRUST: Duration = Duration::from_secs(120);
/// How long `finger` on the command line waits for the guest to ask.
pub const ASK_WAIT: Duration = Duration::from_secs(8);

fn crc8(data: &[u8]) -> u8 {
    // The driver's: MSB first with the polynomial 0x1070 << 3 shifted along, the remainder inverted at the end.
    let mut crc = 0u32;
    for &b in data {
        crc ^= (b as u32) << 8;
        for _ in 0..8 {
            if crc & 0x8000 != 0 {
                crc ^= 0x1070 << 3;
            }
            crc <<= 1;
        }
    }
    !(crc >> 8) as u8
}

fn crc32(data: &[u8]) -> u32 {
    // The usual one (zlib's).
    let mut crc = !0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// One frame as the device sends it, padded to whole packets.
fn frame(cmd0: u8, cmd1: u8, count: u8, seq: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = vec![cmd0, cmd1, count, seq];
    f.extend_from_slice(&((payload.len() + CRC) as u16).to_le_bytes());
    let c = crc8(&f);
    f.extend_from_slice(&[c, !c]);
    f.extend_from_slice(payload);
    let c = crc32(&f);
    f.extend_from_slice(&c.to_le_bytes());
    f.resize(f.len().next_multiple_of(PACKET), 0);
    f
}

/// A command from the guest: its two command bytes and payload, if the frame is whole and its checks hold.
fn parse(data: &[u8]) -> Option<(u8, u8, &[u8])> {
    let head = data.get(..HEADER)?;
    if crc8(&head[..6]) != head[6] || head[7] != !head[6] {
        return None;
    }
    let len = u16::from_le_bytes([head[4], head[5]]) as usize;
    let payload = len.checked_sub(CRC)?;
    let whole = data.get(..HEADER + payload + CRC)?;
    let (body, sum) = whole.split_at(HEADER + payload);
    if crc32(body) != u32::from_le_bytes(sum.try_into().ok()?) {
        return None;
    }
    Some((head[0], head[1], &body[HEADER..]))
}

fn string_desc(s: &str) -> Vec<u8> {
    let mut d = vec![0, 3];
    d.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
    d[0] = d.len() as u8;
    d
}

/// The bytes the version command answers with after its result: a format, then the fields a real unit has.
fn version() -> Vec<u8> {
    let mut v = vec![0x02, 0xfe];
    let mut field = |at: usize, text: &str| {
        v.resize(v.len().max(2 + at + text.len()), 0);
        v[2 + at..2 + at + text.len()].copy_from_slice(text.as_bytes());
    };
    field(0, "APP");
    field(8, "01000274");
    field(16, "GOODIX");
    field(24, "GM188B0");
    field(32, "GF5288");
    field(40, "1.04.05.10.60");
    field(72, "USB");
    field(80, "VBS");
    field(88, "00000003");
    field(96, "2.01.02.03.00");
    v.resize(128, 0);
    v
}

/// What the finger source is asked to do when the guest waits for a finger: show a prompt and, with the id it was
/// given, call [`Finger::answer`]. It must not block.
pub type Prompt = Arc<dyn Fn(Finger, u64) + Send + Sync>;

struct State {
    /// Templates, each as the driver wrote it (starting with 67).
    templates: Vec<Vec<u8>>,
    /// Frames for the guest, in order.
    out: VecDeque<Vec<u8>>,
    seq: u8,
    /// The guest waits for a finger: the number of the wait.
    waiting: Option<u64>,
    waits: u64,
    /// A finger that came, and whether it was the right one, until the capture takes it.
    arrived: Option<bool>,
    /// What the last finger was, for the identify command that comes next.
    matched: Option<bool>,
    /// What kind of capture is under way: the guest says in its command, and the first of an enrolment is the one
    /// that asks.
    enrolling: bool,
    enroll_id: [u8; TID],
    trusted: Option<Instant>,
    prompt: Option<Prompt>,
    rng: u64,
    path: Option<PathBuf>,
    /// The disk's key, if it is encrypted: the templates are kept sealed with it.
    key: Option<&'static Sealer>,
}

impl State {
    fn push(&mut self, cmd0: u8, cmd1: u8, payload: &[u8]) {
        self.out.push_back(frame(cmd0, cmd1, 0, self.seq, payload));
        self.seq = self.seq.wrapping_add(1);
    }

    fn answer(&mut self, cmd0: u8, cmd1: u8, payload: &[u8]) {
        self.push(ACK, 0, &[OK, cmd0, cmd1, 1]);
        self.push(cmd0, cmd1, payload);
    }

    fn random(&mut self) -> u8 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 24) as u8
    }

    fn save_file(&self) {
        let Some(path) = &self.path else { return };
        let text: String =
            self.templates.iter().map(|t| t.iter().map(|b| format!("{b:02x}")).collect::<String>() + "\n").collect();
        // Written beside the file and moved into its place: it is the old list or the new one, whatever happens.
        let written = match self.key {
            Some(key) => {
                key.seal(Purpose::Fingerprint, text.as_bytes()).and_then(|sealed| sealed::replace(path, &sealed))
            }
            None => sealed::replace(path, text.as_bytes()),
        };
        if let Err(e) = written {
            eprintln!("notvm: {}: {e}", path.display());
        }
    }

    /// The finger that was waited for came, or did not match.
    fn capture_result(&mut self, matched: bool) -> Vec<u8> {
        if self.enrolling && !matched {
            return vec![FAILED];
        }
        if matched {
            self.trusted = Some(Instant::now());
        }
        self.matched = Some(matched);
        vec![OK, 0x40, 0x64, 0, 0x27, 0, 0x40, 0]
    }

    fn command(&mut self, cmd0: u8, cmd1: u8, payload: &[u8]) -> Option<u64> {
        // A new command abandons a finger still being waited for (the driver cancelled its read).
        self.waiting = None;
        self.arrived = None;
        let mut ask = None;
        match (cmd0, cmd1) {
            (CMD_VERSION, _) => {
                let mut p = vec![OK];
                p.extend(version());
                self.answer(cmd0, cmd1, &p);
            }
            (CMD_CONFIG, _) => self.answer(cmd0, cmd1, &[OK, 0x14, MAX_TEMPLATES as u8]),
            (CMD_SHIELD, 0) => {
                self.enrolling = false;
                self.answer(cmd0, cmd1, &[OK, 0, 0, 0]);
            }
            (CMD_SHIELD, _) => self.answer(cmd0, cmd1, &[OK, 0, 0, 0]),
            (CMD_LIST, _) => {
                let mut p = vec![OK, self.templates.len() as u8];
                for t in &self.templates {
                    p.extend_from_slice(&(t.len() as u16).to_le_bytes());
                    p.extend_from_slice(t);
                }
                self.answer(cmd0, cmd1, &p);
            }
            (CMD_ENROLL_INIT, _) => {
                self.enrolling = true;
                let id: Vec<u8> = (0..TID).map(|_| self.random()).collect();
                self.enroll_id.copy_from_slice(&id);
                let mut p = vec![OK];
                p.extend(id);
                self.answer(cmd0, cmd1, &p);
            }
            (CMD_CAPTURE, _) => {
                // The driver's first byte: 1 to check a finger, 0 to take a sample for an enrolment.
                let sample = payload.first() == Some(&0) && self.enrolling;
                let trusted = self.trusted.is_some_and(|t| t.elapsed() < ENROLL_TRUST);
                self.push(ACK, 0, &[OK, cmd0, cmd1, 1]);
                if sample && trusted {
                    let p = self.capture_result(true);
                    self.push(cmd0, cmd1, &p);
                } else {
                    self.waits += 1;
                    self.waiting = Some(self.waits);
                    ask = Some(self.waits);
                }
            }
            (CMD_ENROLL, _) => self.answer(cmd0, cmd1, &[OK, 0, 2]),
            (CMD_FINGER_MODE, _) => {
                let mut p = vec![OK];
                p.resize(65, 0);
                self.answer(cmd0, cmd1, &p);
            }
            (CMD_DUPLICATE, _) => self.answer(cmd0, cmd1, &[OK]),
            (CMD_COMMIT, _) => {
                let result = match payload.get(..2).map(|l| u16::from_le_bytes([l[0], l[1]]) as usize) {
                    Some(len) if (MIN_TEMPLATE..=MAX_TEMPLATE).contains(&len) && payload.len() >= 2 + len => {
                        let t = &payload[2..2 + len];
                        if t[0] != 67 || t[TID_AT + TID] as usize + MIN_TEMPLATE - 1 > len {
                            FAILED
                        } else if self.templates.len() >= MAX_TEMPLATES {
                            NO_SPACE
                        } else {
                            self.templates.retain(|o| o[TID_AT..TID_AT + TID] != t[TID_AT..TID_AT + TID]);
                            self.templates.push(t.to_vec());
                            self.save_file();
                            OK
                        }
                    }
                    _ => FAILED,
                };
                self.enrolling = false;
                self.trusted = None;
                self.answer(cmd0, cmd1, &[result]);
            }
            (CMD_IDENTIFY, _) => {
                let found = self.matched.take();
                self.enrolling = false;
                match (found, self.templates.last()) {
                    (Some(true), Some(t)) => {
                        // Result, why not (nothing), score, whether it learnt, and the template's bytes.
                        let mut p = vec![OK, 0, 0];
                        p.extend_from_slice(&0x40u32.to_le_bytes());
                        p.push(0);
                        p.extend_from_slice(&(t.len() as u16).to_le_bytes());
                        p.extend_from_slice(t);
                        self.answer(cmd0, cmd1, &p);
                    }
                    _ => self.answer(cmd0, cmd1, &[FAILED]),
                }
            }
            (CMD_DELETE, 1) => {
                self.templates.clear();
                self.save_file();
                self.answer(cmd0, cmd1, &[OK]);
            }
            (CMD_DELETE, _) => {
                let tid = payload
                    .get(2..)
                    .and_then(|t| t.get(TID_AT..TID_AT + TID))
                    .filter(|_| payload.first().copied().map(usize::from).is_some());
                let before = self.templates.len();
                if let Some(tid) = tid {
                    self.templates.retain(|t| &t[TID_AT..TID_AT + TID] != tid);
                }
                let result = if self.templates.len() < before { OK } else { NO_SUCH_TEMPLATE };
                if result == OK {
                    self.save_file();
                }
                self.answer(cmd0, cmd1, &[result]);
            }
            _ => self.answer(cmd0, cmd1, &[FAILED]),
        }
        ask
    }
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

/// Where fingers come from, and what the guest is waiting for. Cheap to clone.
#[derive(Clone)]
pub struct Finger(Arc<Shared>);

impl Finger {
    /// Say what to do when the guest waits for a finger (nothing, until this is set).
    pub fn set_prompt(&self, prompt: Prompt) {
        self.0.state.lock().unwrap().prompt = Some(prompt);
    }

    /// Whether the guest still waits for the finger of this wait.
    pub fn waiting(&self, id: u64) -> bool {
        let s = self.0.state.lock().unwrap();
        s.waiting == Some(id) && s.arrived.is_none()
    }

    /// A finger for the wait with this id; false if the guest no longer waits for it.
    pub fn answer(&self, id: u64, matched: bool) -> bool {
        let mut s = self.0.state.lock().unwrap();
        if s.waiting != Some(id) || s.arrived.is_some() {
            return false;
        }
        s.arrived = Some(matched);
        self.0.changed.notify_all();
        true
    }

    /// A finger for whatever the guest waits for, waiting up to `wait` for it to ask.
    pub fn touch(&self, matched: bool, wait: Duration) -> Result<(), String> {
        let end = Instant::now() + wait;
        let mut s = self.0.state.lock().unwrap();
        loop {
            if s.waiting.is_some() && s.arrived.is_some() {
                return Err("a finger is already there".into());
            }
            if s.waiting.is_some() {
                s.arrived = Some(matched);
                self.0.changed.notify_all();
                return Ok(());
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err("the guest is not waiting for a finger".into());
            }
            s = self.0.changed.wait_timeout(s, left.min(Duration::from_millis(50))).unwrap().0;
        }
    }

    /// How many templates the reader holds.
    pub fn templates(&self) -> usize {
        self.0.state.lock().unwrap().templates.len()
    }
}

pub struct UsbFingerprint {
    shared: Arc<Shared>,
    serial: String,
}

impl UsbFingerprint {
    /// A reader whose serial number is made from `uid`, keeping its templates in `path` if there is one: sealed if the
    /// machine's disk is encrypted. A file that cannot be had does not keep the machine from starting: the reader starts
    /// with no fingers, and that is said on standard error. One whose contents are bad (not to be unsealed, or no list)
    /// is put aside under another name; one that cannot be read is left alone, and this run writes nothing to it.
    pub fn new(uid: u32, path: Option<PathBuf>) -> UsbFingerprint {
        let (reader, forgot) = UsbFingerprint::with_key(uid, path, sealed::current());
        if let Some(line) = forgot {
            eprintln!("{line}");
        }
        reader
    }

    /// A reader for a run whose changes are thrown away: it has the templates that are in `path`, and leaves the file
    /// as it is, however it reads.
    pub fn of_throwaway(uid: u32, path: Option<PathBuf>) -> UsbFingerprint {
        let key = sealed::current();
        let templates = path.as_ref().map(|p| stored(p, key).and_then(|read| read)).transpose();
        if let Err(why) = &templates {
            eprintln!("[notvm] this run has no fingerprints, as their file cannot be read: {why}");
        }
        let (reader, _) = UsbFingerprint::with_key(uid, None, key);
        reader.shared.state.lock().unwrap().templates = templates.ok().flatten().unwrap_or_default();
        reader
    }

    /// The reader, and what is to be said if the templates were not to be had. The app knows the line by its beginning.
    fn with_key(uid: u32, mut path: Option<PathBuf>, key: Option<&'static Sealer>) -> (UsbFingerprint, Option<String>) {
        let mut forgot = None;
        let templates = match path.as_ref().map(|p| stored(p, key)) {
            Some(Ok(Ok(templates))) => templates,
            Some(Err(why)) => {
                // It may well be sound: what stands in the way can pass.
                path = None;
                forgot = Some(format!("[notvm] this run has no fingerprints, as their file cannot be read: {why}"));
                Vec::new()
            }
            Some(Ok(Err(why))) => {
                let now = path.as_deref().map(|path| match put_aside(path) {
                    Ok(kept) => Ok(format!("the old file is kept as {}", kept.display())),
                    Err(e) => Err(format!("the old file is left as it is ({e}), and what is added now is not kept")),
                });
                // One that could not be moved is not to be written over.
                if matches!(now, Some(Err(_))) {
                    path = None;
                }
                let now = now.map(|now| now.unwrap_or_else(|left| left)).unwrap_or_default();
                forgot =
                    Some(format!("[notvm] the machine has forgotten its fingerprints, add them again: {why}; {now}"));
                Vec::new()
            }
            None => Vec::new(),
        };
        let state = State {
            templates,
            out: VecDeque::new(),
            seq: 0,
            waiting: None,
            waits: 0,
            arrived: None,
            matched: None,
            enrolling: false,
            enroll_id: [0; TID],
            trusted: None,
            prompt: None,
            rng: 0x9e37_79b9_7f4a_7c15 ^ (uid as u64) << 17 | 1,
            path,
            key,
        };
        let shared = Arc::new(Shared { state: Mutex::new(state), changed: Condvar::new() });
        (UsbFingerprint { shared, serial: format!("UID{uid:08X}_XXXX_MOC_B0") }, forgot)
    }

    pub fn finger(&self) -> Finger {
        Finger(self.shared.clone())
    }

    fn descriptor(&self, kind: u8, index: u8) -> Option<Vec<u8>> {
        match kind {
            1 => Some(vec![18, 1, 0, 2, 0xef, 0, 0, 64, 0xc6, 0x27, 0xac, 0x63, 0, 1, 1, 2, 3, 1]),
            2 => Some(vec![
                9, 2, 32, 0, 1, 1, 3, 0xa0, 50, //
                9, 4, 0, 0, 2, 0xff, 0, 0, 4, //
                7, 5, EP_IN, 2, 64, 0, 0, //
                7, 5, EP_OUT, 2, 64, 0, 0,
            ]),
            3 => match index {
                0 => Some(vec![4, 3, 9, 4]),
                1 => Some(string_desc("Goodix Technology Co., Ltd.")),
                2 => Some(string_desc("Goodix USB2.0 MISC")),
                3 => Some(string_desc(&self.serial)),
                4 => Some(string_desc("Goodix USB2.0 MISC")),
                _ => None,
            },
            _ => None,
        }
    }

    fn receive(&self, data: &mut [u8], cancelled: &dyn Fn() -> bool) -> Outcome {
        let mut s = self.shared.state.lock().unwrap();
        loop {
            if let Some(f) = s.out.pop_front() {
                let n = f.len().min(data.len());
                data[..n].copy_from_slice(&f[..n]);
                return Outcome::Done(n);
            }
            if let (Some(_), Some(matched)) = (s.waiting, s.arrived) {
                s.waiting = None;
                s.arrived = None;
                let p = s.capture_result(matched);
                s.push(CMD_CAPTURE, 0, &p);
                continue;
            }
            if cancelled() {
                return Outcome::Failed;
            }
            s = self.shared.changed.wait_timeout(s, Duration::from_millis(20)).unwrap().0;
        }
    }

    fn send(&self, data: &[u8]) -> Outcome {
        // A frame that does not check out is not answered, as a device does not answer line noise.
        let Some((cmd0, cmd1, payload)) = parse(data) else { return Outcome::Done(data.len()) };
        let (ask, prompt) = {
            let mut s = self.shared.state.lock().unwrap();
            let ask = s.command(cmd0, cmd1, payload);
            self.shared.changed.notify_all();
            (ask, s.prompt.clone())
        };
        if let (Some(id), Some(prompt)) = (ask, prompt) {
            prompt(Finger(self.shared.clone()), id);
        }
        Outcome::Done(data.len())
    }
}

/// The capture command of a check, as a driver sends it, for tests of what sits on top of the device.
#[cfg(test)]
pub(crate) fn capture_command_for_tests(seq: u8) -> Vec<u8> {
    let mut f = frame(CMD_CAPTURE, 0, 0, seq, &[1, 0, 0x23]);
    f.truncate(HEADER + 3 + CRC);
    f
}

/// What has come for the guest's wait and has not been taken yet.
#[cfg(test)]
pub(crate) fn finger_arrived_for_tests(dev: &UsbFingerprint) -> Option<bool> {
    dev.shared.state.lock().unwrap().arrived
}

/// The templates in the file at `path`, which need not be there. The outer error is of reading the file, the inner one
/// of what was read. One in the clear beside an encrypted disk is what 1.5 and older wrote, and is taken: it is sealed
/// before the machine starts (`sealed::prepare`).
fn stored(path: &Path, key: Option<&Sealer>) -> io::Result<io::Result<Vec<Vec<u8>>>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Ok(Vec::new())),
        Err(e) => return Err(e),
    };
    Ok(contents(bytes, key))
}

fn contents(mut bytes: Vec<u8>, key: Option<&Sealer>) -> io::Result<Vec<Vec<u8>>> {
    if sealed::is_sealed(&bytes) {
        let key = key.ok_or_else(|| {
            io::Error::other("it is encrypted with a disk's key, and this machine's disk is not encrypted")
        })?;
        bytes = key.open(Purpose::Fingerprint, &bytes)?;
    }
    templates_in(&bytes).ok_or_else(|| io::Error::other("it is damaged"))
}

/// The templates in what the file holds, one a line. `None` if it holds anything else: it is then not written over.
pub(crate) fn templates_in(bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
    std::str::from_utf8(bytes)
        .ok()?
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| unhex(line).filter(|t| (MIN_TEMPLATE..=MAX_TEMPLATE).contains(&t.len())))
        .collect()
}

/// Give the file at `path` a name that nothing has, beside where it was, and say which.
fn put_aside(path: &Path) -> io::Result<PathBuf> {
    for n in 1..1000 {
        let mut name = path.as_os_str().to_owned();
        name.push(if n == 1 { ".unreadable".into() } else { format!(".unreadable-{n}") });
        let kept = PathBuf::from(name);
        match std::fs::symlink_metadata(&kept) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return std::fs::rename(path, &kept).map(|()| kept),
            Err(e) => return Err(e),
            Ok(_) => {}
        }
    }
    Err(io::Error::other("there are too many files put aside already"))
}

fn unhex(line: &str) -> Option<Vec<u8>> {
    let line = line.trim();
    if !line.len().is_multiple_of(2) || !line.is_ascii() {
        return None;
    }
    (0..line.len()).step_by(2).map(|i| u8::from_str_radix(&line[i..i + 2], 16).ok()).collect()
}

impl HostDevice for UsbFingerprint {
    fn speed(&self) -> Speed {
        Speed::Full
    }

    // The templates (names, nothing else). A finger being waited for is not kept: the guest asks again.
    fn save(&self) -> Option<Vec<u8>> {
        let s = self.shared.state.lock().unwrap();
        let mut w = Writer::default();
        w.bytes(b"goodixmoc");
        w.u8(s.seq);
        w.u32(s.templates.len() as u32);
        s.templates.iter().for_each(|t| w.bytes(t));
        Some(w.0)
    }

    fn restore(&self, state: &[u8]) -> Result<(), String> {
        let mut r = Reader::new(state);
        if r.bytes()? != b"goodixmoc" {
            return Err("this is not a fingerprint reader's state".into());
        }
        let mut s = self.shared.state.lock().unwrap();
        s.seq = r.u8()?;
        let templates: Vec<Vec<u8>> = (0..r.u32()?).map(|_| Ok(r.bytes()?.to_vec())).collect::<Result<_, String>>()?;
        r.finish()?;
        s.templates = templates.into_iter().filter(|t| (MIN_TEMPLATE..=MAX_TEMPLATE).contains(&t.len())).collect();
        s.out.clear();
        s.waiting = None;
        s.arrived = None;
        s.enrolling = false;
        Ok(())
    }

    fn control(&self, setup: [u8; 8], data: &mut [u8]) -> Outcome {
        let reply = |bytes: &[u8], data: &mut [u8]| {
            let n = bytes.len().min(data.len());
            data[..n].copy_from_slice(&bytes[..n]);
            Outcome::Done(n)
        };
        match (setup[0], setup[1]) {
            (0x80, 6) => match self.descriptor(setup[3], setup[2]) {
                Some(d) => reply(&d, data),
                None => Outcome::Stall,
            },
            // GET_STATUS (self powered clear, remote wakeup off).
            (0x80..=0x82, 0) => reply(&[0, 0], data),
            (0x80, 8) => reply(&[1], data),
            (0x81, 10) => reply(&[0], data),
            // SET_ADDRESS, SET_CONFIGURATION, CLEAR_FEATURE, SET_FEATURE, SET_INTERFACE.
            (0x00, 5) | (0x00, 9) | (0x00..=0x02, 1) | (0x00..=0x02, 3) | (0x01, 11) => Outcome::Done(0),
            _ => Outcome::Stall,
        }
    }

    fn transfer(&self, endpoint: u8, _interrupt: bool, data: &mut [u8], cancelled: &dyn Fn() -> bool) -> Outcome {
        match endpoint {
            EP_IN => self.receive(data, cancelled),
            EP_OUT => self.send(data),
            _ => Outcome::Stall,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_is_pinned() {
        let reader = UsbFingerprint::new(1, None);
        {
            let mut state = reader.shared.state.lock().unwrap();
            (state.seq, state.templates) = (2, vec![vec![3; MIN_TEMPLATE], vec![4; MAX_TEMPLATE]]);
        }
        crate::pci::saved::pinned("the fingerprint reader", &reader.save().unwrap(), (433, 0xa7f1_217a_c024_1563));
    }

    fn hex(s: &str) -> Vec<u8> {
        unhex(s).unwrap()
    }

    // Frames of libfprint's recording of a real reader (tests/goodixmoc/custom.pcapng), without the padding.
    const VERSION_COMMAND: &str = "d00000000500ba4500611a297f";
    const VERSION_ACK: &str = "aa00000008009d6200d00001b5a57582";
    const LIST_COMMAND: &str = "a6000002050049b600c27e4b39";
    const LIST_EMPTY: &str = "a60000050600609f000094d6c40e";
    const DELETE_ALL: &str = "a701000304007c83af33245c";
    const DELETE_ALL_ANSWER: &str = "a70100070500c23d004d4e4087";
    const CAPTURE_ENROLL: &str = "a2000007070007f8000f41630a457a";
    const CAPTURE_VERIFY: &str = "a200003307004db2010023d9d9ceb8";

    fn tid_of(n: u8) -> [u8; TID] {
        [n; TID]
    }

    /// What the driver sends to commit or delete a template.
    fn encoded(tid: &[u8], name: &str) -> Vec<u8> {
        let len = 70 + name.len();
        let mut p = vec![len as u8, (len >> 8) as u8, 67, 1, 1, 0];
        p.extend([0; 32]);
        p.extend_from_slice(tid);
        p.push(name.len() as u8);
        p.extend_from_slice(name.as_bytes());
        p.push(0);
        p
    }

    struct Guest {
        dev: UsbFingerprint,
        seq: u8,
    }

    impl Guest {
        fn new() -> Guest {
            Guest { dev: UsbFingerprint::new(0x4c77c784, None), seq: 0 }
        }

        /// Send a command, and read what the device sends back for it: the acknowledgement, then the answer.
        fn command(&mut self, cmd0: u8, cmd1: u8, payload: &[u8]) -> (Vec<u8>, Vec<u8>) {
            let sent = self.send_exact(cmd0, cmd1, payload);
            assert_eq!(sent, Outcome::Done(HEADER + payload.len() + CRC));
            (self.read(), self.read())
        }

        /// A command as the driver writes it: the frame, with no padding.
        fn send_exact(&mut self, cmd0: u8, cmd1: u8, payload: &[u8]) -> Outcome {
            let mut f = frame(cmd0, cmd1, 0, self.seq, payload);
            self.seq = self.seq.wrapping_add(1);
            f.truncate(HEADER + payload.len() + CRC);
            self.dev.transfer(EP_OUT, false, &mut f, &|| false)
        }

        fn read(&self) -> Vec<u8> {
            let mut buf = [0u8; 2048];
            let n = match self.dev.transfer(EP_IN, false, &mut buf, &|| false) {
                Outcome::Done(n) => n,
                other => panic!("{other:?}"),
            };
            assert_eq!(n % PACKET, 0);
            let (_, _, p) = parse(&buf[..n]).expect("a frame that checks out");
            p.to_vec()
        }
    }

    #[test]
    fn frames_of_a_real_reader_check_out_and_ours_are_the_same_bytes() {
        let command = hex(VERSION_COMMAND);
        let (c0, c1, p) = parse(&command).unwrap();
        assert_eq!((c0, c1, p), (CMD_VERSION, 0, &[0][..]));
        // Our acknowledgement of that command is the real one's, bit for bit, apart from its padding.
        assert_eq!(frame(ACK, 0, 0, 0, &[OK, CMD_VERSION, 0, 1])[..16], hex(VERSION_ACK)[..]);
        assert_eq!(frame(CMD_LIST, 0, 0, 5, &[OK, 0])[..14], hex(LIST_EMPTY)[..14]);
        assert_eq!(parse(&hex(LIST_COMMAND)).map(|(a, b, _)| (a, b)), Some((CMD_LIST, 0)));
        assert_eq!(parse(&hex(DELETE_ALL)).map(|(a, b, _)| (a, b)), Some((CMD_DELETE, 1)));
        assert_eq!(frame(CMD_DELETE, 1, 0, 7, &[OK])[..13], hex(DELETE_ALL_ANSWER)[..]);
        assert_eq!(parse(&hex(CAPTURE_ENROLL)).unwrap().2, &[0, 0x0f, 0x41]);
        assert_eq!(parse(&hex(CAPTURE_VERIFY)).unwrap().2, &[1, 0, 0x23]);
    }

    #[test]
    fn a_damaged_frame_is_not_a_command() {
        let mut f = hex(VERSION_COMMAND);
        f[9] ^= 1;
        assert!(parse(&f).is_none());
        let mut f = hex(VERSION_COMMAND);
        f[3] ^= 1; // the counter is under the header's check
        assert!(parse(&f).is_none());
        assert!(parse(&hex(VERSION_COMMAND)[..12]).is_none());
    }

    #[test]
    fn descriptors_are_a_goodix_readers() {
        let dev = UsbFingerprint::new(1, None);
        let mut buf = [0u8; 255];
        let Outcome::Done(n) = dev.control([0x80, 6, 0, 1, 0, 0, 255, 0], &mut buf) else { panic!() };
        assert_eq!(&buf[..n], &hex("12010002EF000040C627AC6300010102030101")[..18]);
        let Outcome::Done(n) = dev.control([0x80, 6, 0, 2, 0, 0, 255, 0], &mut buf) else { panic!() };
        assert_eq!(&buf[..n], &hex("09022000010103A0320904000002FF0000040705830240000007050102400000")[..]);
        assert_eq!(u16::from_le_bytes([buf[2], buf[3]]) as usize, n);
        let Outcome::Done(n) = dev.control([0x80, 6, 3, 3, 9, 4, 255, 0], &mut buf) else { panic!() };
        let serial: String = buf[2..n].chunks(2).map(|c| c[0] as char).collect();
        assert_eq!(serial, "UID00000001_XXXX_MOC_B0");
    }

    #[test]
    fn the_version_and_the_configuration_answer_as_the_driver_reads_them() {
        let mut g = Guest::new();
        let (ack, version) = g.command(CMD_VERSION, 0, &[0]);
        assert_eq!(ack, [OK, CMD_VERSION, 0, 1]);
        assert_eq!(version.len(), 129);
        assert_eq!(&version[3..6], b"APP");
        let (_, config) = g.command(CMD_CONFIG, 1, &[0; 128]);
        assert_eq!(config, [OK, 0x14, 20]);
    }

    /// Run an enrolment as the driver does, with the finger of `matched` for its first capture.
    fn enroll(g: &mut Guest, finger: &Finger, tid_out: &mut Vec<u8>, name: &str, stages: usize) {
        g.command(CMD_SHIELD, 1, &[]);
        g.command(CMD_LIST, 0, &[0]);
        let (_, init) = g.command(CMD_ENROLL_INIT, 0, &[0]);
        assert_eq!(init[0], OK);
        *tid_out = init[1..].to_vec();
        for stage in 0..stages {
            g.send_exact(CMD_CAPTURE, 0, &[0, 0x0f, 0x41]);
            assert_eq!(g.read(), [OK, CMD_CAPTURE, 0, 1]);
            if stage == 0 {
                // The first capture waits; the finger comes from outside.
                finger.touch(true, Duration::from_secs(1)).unwrap();
            }
            let capture = g.read();
            assert_eq!(capture[0], OK, "stage {stage}");
            assert_eq!(&capture[..3], &[OK, 0x40, 0x64]);
            let (_, update) = g.command(CMD_ENROLL, 0, &[1, 0x64, 0x50]);
            assert_eq!(update, [OK, 0, 2]);
            g.command(CMD_FINGER_MODE, 2, &[0]);
        }
        let (_, dup) = g.command(CMD_DUPLICATE, 0, &[0, 0x0f, 0x41]);
        assert_eq!(dup, [OK]);
        let (_, commit) = g.command(CMD_COMMIT, 0, &encoded(tid_out, name));
        assert_eq!(commit, [OK]);
        g.command(CMD_SHIELD, 0, &[]);
    }

    #[test]
    fn enrolling_asks_for_one_finger_and_listing_shows_the_template() {
        let mut g = Guest::new();
        let finger = g.dev.finger();
        let mut tid = vec![];
        enroll(&mut g, &finger, &mut tid, "FP1-00000000-0-00000000-nobody", 12);
        assert_eq!(finger.templates(), 1);
        let (_, list) = g.command(CMD_LIST, 0, &[0]);
        assert_eq!(list[..2], [OK, 1]);
        let len = u16::from_le_bytes([list[2], list[3]]) as usize;
        assert_eq!(len, 100);
        let t = &list[4..4 + len];
        assert_eq!(&t[..4], &[67, 1, 1, 0]);
        assert_eq!(&t[TID_AT..TID_AT + TID], &tid[..]);
        assert_eq!(&t[69..99], b"FP1-00000000-0-00000000-nobody");
    }

    /// A check of a finger as the driver does it: capture (waiting), then identify.
    fn verify(g: &mut Guest, finger: &Finger, matched: bool) -> Vec<u8> {
        g.send_exact(CMD_CAPTURE, 0, &[1, 0, 0x23]);
        assert_eq!(g.read(), [OK, CMD_CAPTURE, 0, 1]);
        finger.touch(matched, Duration::from_secs(1)).unwrap();
        assert_eq!(g.read()[..3], [OK, 0x40, 0x64]);
        g.command(CMD_IDENTIFY, 0, &[0; 32]).1
    }

    #[test]
    fn a_finger_that_matches_names_the_template_and_one_that_does_not_fails() {
        let mut g = Guest::new();
        let finger = g.dev.finger();
        let mut tid = vec![];
        enroll(&mut g, &finger, &mut tid, "FP1-a-b-me", 8);
        let hit = verify(&mut g, &finger, true);
        assert_eq!(hit[0], OK);
        let len = u16::from_le_bytes([hit[8], hit[9]]) as usize;
        assert_eq!(&hit[10 + TID_AT..10 + TID_AT + TID], &tid[..]);
        assert_eq!(len, 80);
        let miss = verify(&mut g, &finger, false);
        assert_eq!(miss, [FAILED]);
        // An identify without a finger first does not match either.
        assert_eq!(g.command(CMD_IDENTIFY, 0, &[0; 32]).1, [FAILED]);
        // Nor does the same finger count twice.
        verify(&mut g, &finger, true);
        assert_eq!(g.command(CMD_IDENTIFY, 0, &[0; 32]).1, [FAILED]);
    }

    #[test]
    fn a_checking_capture_never_rides_on_an_enrolments_finger() {
        let mut g = Guest::new();
        let finger = g.dev.finger();
        // An enrolment that never commits leaves its trust behind; a check must still wait for a finger.
        g.command(CMD_ENROLL_INIT, 0, &[0]);
        g.send_exact(CMD_CAPTURE, 0, &[0, 0x0f, 0x41]);
        g.read();
        finger.touch(true, Duration::from_secs(1)).unwrap();
        g.read();
        g.send_exact(CMD_CAPTURE, 0, &[1, 0, 0x23]);
        g.read();
        // The device has nothing more to say until a finger comes.
        let mut buf = [0u8; 64];
        let polls = std::cell::Cell::new(0);
        let outcome = g.dev.transfer(EP_IN, false, &mut buf, &|| {
            polls.set(polls.get() + 1);
            polls.get() > 2
        });
        assert_eq!(outcome, Outcome::Failed);
        assert!(finger.touch(true, Duration::from_millis(10)).is_ok());
    }

    #[test]
    fn a_finger_taken_for_the_duplicate_check_also_starts_the_enrolment() {
        let mut g = Guest::new();
        let finger = g.dev.finger();
        // fprintd checks first (no template matches), then enrols.
        assert_eq!(verify(&mut g, &finger, true), [FAILED]);
        g.command(CMD_ENROLL_INIT, 0, &[0]);
        g.send_exact(CMD_CAPTURE, 0, &[0, 0x0f, 0x41]);
        assert_eq!(g.read(), [OK, CMD_CAPTURE, 0, 1]);
        // No second finger: the capture is answered at once.
        assert_eq!(g.read()[..3], [OK, 0x40, 0x64]);
        // A check that did not match gives no such credit.
        let mut g = Guest::new();
        let finger = g.dev.finger();
        verify(&mut g, &finger, false);
        g.command(CMD_ENROLL_INIT, 0, &[0]);
        g.send_exact(CMD_CAPTURE, 0, &[0, 0x0f, 0x41]);
        g.read();
        assert!(finger.touch(true, Duration::from_millis(100)).is_ok());
    }

    #[test]
    fn an_enrolment_whose_finger_fails_is_asked_again() {
        let mut g = Guest::new();
        let finger = g.dev.finger();
        g.command(CMD_ENROLL_INIT, 0, &[0]);
        g.send_exact(CMD_CAPTURE, 0, &[0, 0x0f, 0x41]);
        g.read();
        finger.touch(false, Duration::from_secs(1)).unwrap();
        assert_eq!(g.read(), [FAILED]);
    }

    #[test]
    fn nobody_waiting_means_a_finger_has_nowhere_to_go() {
        let g = Guest::new();
        assert!(g.dev.finger().touch(true, Duration::from_millis(30)).is_err());
    }

    #[test]
    fn the_prompt_is_asked_once_per_wait_and_a_later_answer_is_refused() {
        let mut g = Guest::new();
        let finger = g.dev.finger();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        finger.set_prompt(Arc::new(move |_, id| log.lock().unwrap().push(id)));
        g.send_exact(CMD_CAPTURE, 0, &[1, 0, 0x23]);
        assert_eq!(*asked.lock().unwrap(), [1]);
        assert!(finger.waiting(1));
        // The guest gives up (its next command), and the answer that arrives afterwards is not taken.
        g.command(CMD_LIST, 0, &[0]);
        assert!(!finger.waiting(1));
        assert!(!finger.answer(1, true));
    }

    #[test]
    fn deleting_one_template_and_all_of_them() {
        let mut g = Guest::new();
        let finger = g.dev.finger();
        let (mut t1, mut t2) = (vec![], vec![]);
        enroll(&mut g, &finger, &mut t1, "FP1-1", 1);
        enroll(&mut g, &finger, &mut t2, "FP1-2", 1);
        assert_eq!(finger.templates(), 2);
        assert_eq!(g.command(CMD_DELETE, 0, &encoded(&t1, "FP1-1")).1, [OK]);
        assert_eq!(finger.templates(), 1);
        assert_eq!(g.command(CMD_DELETE, 0, &encoded(&t1, "FP1-1")).1, [NO_SUCH_TEMPLATE]);
        assert_eq!(g.command(CMD_DELETE, 1, &[]).1, [OK]);
        assert_eq!(finger.templates(), 0);
        // The newest template is the one a match names.
        enroll(&mut g, &finger, &mut t1, "FP1-1", 1);
        enroll(&mut g, &finger, &mut t2, "FP1-2", 1);
        let hit = verify(&mut g, &finger, true);
        assert_eq!(&hit[10 + TID_AT..10 + TID_AT + TID], &t2[..]);
    }

    #[test]
    fn the_template_store_is_full_at_twenty() {
        let mut g = Guest::new();
        for n in 0..MAX_TEMPLATES as u8 {
            assert_eq!(g.command(CMD_COMMIT, 0, &encoded(&tid_of(n), "x")).1, [OK]);
        }
        assert_eq!(g.command(CMD_COMMIT, 0, &encoded(&tid_of(99), "x")).1, [NO_SPACE]);
        assert_eq!(g.command(CMD_COMMIT, 0, &[1, 0, 67]).1, [FAILED]);
    }

    #[test]
    fn templates_keep_across_a_restart_and_a_suspend() {
        let dir = std::env::temp_dir().join(format!("notvm-fp-{}", std::process::id()));
        let _ = std::fs::remove_file(&dir);
        let mut g = Guest { dev: UsbFingerprint::new(7, Some(dir.clone())), seq: 0 };
        g.command(CMD_COMMIT, 0, &encoded(&tid_of(3), "FP1-keep"));
        let again = UsbFingerprint::new(7, Some(dir.clone()));
        assert_eq!(again.finger().templates(), 1);
        let state = g.dev.save().unwrap();
        let third = UsbFingerprint::new(7, None);
        third.restore(&state).unwrap();
        assert_eq!(third.finger().templates(), 1);
        assert!(third.restore(b"junk").is_err());
        std::fs::remove_file(&dir).unwrap();
    }

    #[test]
    fn templates_beside_an_encrypted_disk_are_kept_sealed() {
        let path = std::env::temp_dir().join(format!("notvm-fp-sealed-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let key: &'static Sealer = Box::leak(Box::new(Sealer::new(&[7; 64])));
        let open = |key| UsbFingerprint::with_key(7, Some(path.clone()), key).0;
        let mut g = Guest { dev: open(None), seq: 0 };
        g.command(CMD_COMMIT, 0, &encoded(&tid_of(3), "FP1-user"));
        // In the clear, as 1.5 left it: read, and sealed at the next change.
        let mut g = Guest { dev: open(Some(key)), seq: 0 };
        assert_eq!(g.dev.finger().templates(), 1);
        g.command(CMD_COMMIT, 0, &encoded(&tid_of(4), "FP2-user"));
        let written = std::fs::read(&path).unwrap();
        assert!(sealed::is_sealed(&written));
        assert_eq!(open(Some(key)).finger().templates(), 2);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn templates_that_cannot_be_read_are_put_aside_and_the_reader_starts_with_none() {
        let dir = std::env::temp_dir().join(format!("notvm-fp-aside-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("d.img.fingerprint");
        let key: &'static Sealer = Box::leak(Box::new(Sealer::new(&[7; 64])));
        let other: &'static Sealer = Box::leak(Box::new(Sealer::new(&[8; 64])));
        let sealed_by_other = other.seal(Purpose::Fingerprint, b"4300\n").unwrap();
        let mut cut = key.seal(Purpose::Fingerprint, b"4300\n").unwrap();
        cut.pop();
        // Another disk's, a damaged one, one that no key is there for, and one in the clear that is no list.
        let kinds: [(&[u8], Option<&'static Sealer>); 4] = [
            (&sealed_by_other, Some(key)),
            (&cut, Some(key)),
            (&sealed_by_other, None),
            (b"not a template\n", Some(key)),
        ];
        for (n, (bytes, key)) in kinds.into_iter().enumerate() {
            std::fs::write(&path, bytes).unwrap();
            let (reader, forgot) = UsbFingerprint::with_key(7, Some(path.clone()), key);
            assert_eq!(reader.finger().templates(), 0);
            let forgot = forgot.unwrap();
            assert!(forgot.starts_with("[notvm] the machine has forgotten its fingerprints, add them again: "));
            // Kept under a name of its own, none over another, and said only the once.
            let name = if n == 0 { ".unreadable".into() } else { format!(".unreadable-{}", n + 1) };
            assert_eq!(std::fs::read(dir.join(format!("d.img.fingerprint{name}"))).unwrap(), bytes);
            assert!(!path.exists());
            assert!(UsbFingerprint::with_key(7, Some(path.clone()), key).1.is_none());
        }
        // A new one is kept as usual.
        let mut g = Guest { dev: UsbFingerprint::new(7, Some(path.clone())), seq: 0 };
        g.command(CMD_COMMIT, 0, &encoded(&tid_of(3), "FP1-user"));
        assert_eq!(UsbFingerprint::new(7, Some(path.clone())).finger().templates(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_run_whose_changes_are_thrown_away_writes_nothing_to_the_file() {
        let dir = std::env::temp_dir().join(format!("notvm-fp-throwaway-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("d.img.fingerprint");
        let mut g = Guest { dev: UsbFingerprint::new(7, Some(path.clone())), seq: 0 };
        g.command(CMD_COMMIT, 0, &encoded(&tid_of(1), "FP1-user"));
        let before = std::fs::read(&path).unwrap();
        let mut g = Guest { dev: UsbFingerprint::of_throwaway(7, Some(path.clone())), seq: 0 };
        assert_eq!(g.dev.finger().templates(), 1);
        g.command(CMD_COMMIT, 0, &encoded(&tid_of(2), "FP2-user"));
        assert_eq!(g.dev.finger().templates(), 2);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        // Nor is a file that cannot be read moved.
        std::fs::write(&path, b"not a template\n").unwrap();
        assert_eq!(UsbFingerprint::of_throwaway(7, Some(path.clone())).finger().templates(), 0);
        assert_eq!(std::fs::read(&path).unwrap(), b"not a template\n");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_that_cannot_be_opened_is_left_alone_and_not_written_to() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("notvm-fp-shut-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("d.img.fingerprint");
        let mode = |mode| std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        std::fs::write(&path, b"what is in it is not looked at\n").unwrap();
        mode(0o200);
        let (reader, forgot) = UsbFingerprint::with_key(7, Some(path.clone()), None);
        assert!(forgot.unwrap().starts_with("[notvm] this run has no fingerprints"));
        let mut g = Guest { dev: reader, seq: 0 };
        g.command(CMD_COMMIT, 0, &encoded(&tid_of(3), "FP1-user"));
        mode(0o600);
        assert_eq!(std::fs::read(&path).unwrap(), b"what is in it is not looked at\n");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn templates_in_the_clear_are_written_beside_and_moved_into_place() {
        use std::os::unix::fs::MetadataExt;
        let dir = std::env::temp_dir().join(format!("notvm-fp-whole-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("d.img.fingerprint");
        std::fs::write(&path, b"").unwrap();
        let before = std::fs::metadata(&path).unwrap().ino();
        let mut g = Guest { dev: UsbFingerprint::new(7, Some(path.clone())), seq: 0 };
        g.command(CMD_COMMIT, 0, &encoded(&tid_of(3), "FP1-user"));
        // Not truncated and filled again, which a full drive or a lost process would leave half done.
        assert_ne!(std::fs::metadata(&path).unwrap().ino(), before);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unknown_commands_fail_and_the_version_is_a_whole_block() {
        let mut g = Guest::new();
        assert_eq!(g.command(0x99, 0, &[]).1, [FAILED]);
        assert_eq!(version().len(), 128);
    }
}
