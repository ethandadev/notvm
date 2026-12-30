//! A running machine listens on a Unix socket, so that it can be asked about and stopped from outside the terminal
//! it runs in: `notvm ps`, `notvm ctl`, and the app. The socket is named for the disk, in a directory only this user
//! can enter. A request is one line, and so is the answer.
use notvm_core::footprint::Taken;
use notvm_devices::xhci::usb::{pad, PadState};
use notvm_net::nat::{Lease, Reach};
use std::fs::{self, DirBuilder};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// The directories the sockets may be in, the first that can be used first. `/tmp` is first because the path of a
/// socket may be only about a hundred bytes. Anyone may make a directory in `/tmp` before we do, though, and then we
/// cannot use it; the folder the system keeps for this user's caches, which no one else can enter, is the other.
/// The app looks in the same two places, in the same order.
fn candidates(user: u32) -> Vec<PathBuf> {
    let mut found = vec![PathBuf::from(format!("/tmp/notvm-{user}"))];
    let mut cache = vec![0u8; 1024];
    // SAFETY: fills `cache` with a null-terminated path, and says how many bytes that took.
    let length = unsafe { libc::confstr(libc::_CS_DARWIN_USER_CACHE_DIR, cache.as_mut_ptr().cast(), cache.len()) };
    if length > 1 && length <= cache.len() {
        cache.truncate(length - 1);
        found.push(PathBuf::from(std::ffi::OsString::from_vec(cache)).join("notvm"));
    }
    found
}

/// Make `directory` if it is not there, and say whether it is ours and closed to others.
fn private_to(directory: &Path, user: u32) -> io::Result<()> {
    match DirBuilder::new().mode(0o700).recursive(true).create(directory) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    let found = fs::symlink_metadata(directory)?;
    if !found.is_dir() || found.uid() != user || found.mode() & 0o077 != 0 {
        return Err(io::Error::other(format!("{} is not a private directory of ours", directory.display())));
    }
    Ok(())
}

/// The first of `places` that is private to `user`; the complaint about the first if none is.
fn first_private(places: &[PathBuf], user: u32) -> io::Result<PathBuf> {
    let mut complaint = None;
    for place in places {
        match private_to(place, user) {
            Ok(()) => return Ok(place.clone()),
            Err(e) => complaint = complaint.or(Some(e)),
        }
    }
    Err(complaint.unwrap_or_else(|| io::Error::other("there is nowhere for the control socket")))
}

pub(crate) fn directory() -> io::Result<PathBuf> {
    // SAFETY: always succeeds.
    let user = unsafe { libc::getuid() };
    first_private(&candidates(user), user)
}

/// FNV-1a. The app computes the same name from the same path.
fn name_of(path: &[u8]) -> String {
    let hash = path.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    format!("{hash:016x}.sock")
}

pub(crate) fn socket_of(disk: &Path) -> io::Result<PathBuf> {
    let real = fs::canonicalize(disk)?;
    Ok(directory()?.join(name_of(real.as_os_str().as_encoded_bytes())))
}

/// What a running machine can be asked to do.
#[derive(Debug, PartialEq)]
pub enum Request {
    /// Press the power button.
    Shutdown,
    /// Cut the power.
    Stop,
    Pause,
    Resume,
    /// Save the machine to the disk and end it, to be carried on from at the next start.
    Suspend,
    /// Copy the running machine to a second one at this disk path, to carry on from this moment.
    Fork(PathBuf),
    /// Plug the drive image at this path in as a USB drive.
    Attach(PathBuf),
    /// Pull it out again.
    Detach(PathBuf),
    /// Make a USB stick holding these files and folders, and plug it in; read-only unless `writable`.
    UsbStick {
        paths: Vec<PathBuf>,
        writable: bool,
    },
    /// Pull out the USB sticks made so, and throw them away.
    UsbStickEject,
    /// Hold this on the gamepad; with `tap`, for a moment only.
    Gamepad {
        state: PadState,
        tap: bool,
    },
    /// Record the screen into a new MP4 file, for this many seconds if a number is given, and what the guest plays
    /// with it if `sound`.
    Record {
        path: PathBuf,
        seconds: Option<u32>,
        sound: bool,
    },
    /// Finish the recording.
    RecordStop,
    /// Have the window take over its display, or give it back.
    Immersive(bool),
    /// Keep the window above all other windows, or no longer.
    OnTop(bool),
    /// Freeze the picture of the window in front, to take text from it, or let it go.
    LiveScreen(bool),
    /// Change what the Command keys are to the guest.
    CommandKey(notvm_display::CommandKey),
    /// Change the size of the screen.
    Resize(u32, u32),
    /// Type this text on the keyboard.
    Type(String),
    /// Press these keys together, as `ctrl+alt+delete`.
    Key(String),
    /// Click at a place on the screen, in its pixels: with button 1 (left) or 2 (right), this many times.
    Click {
        x: u32,
        y: u32,
        button: u8,
        count: u8,
    },
    /// Send this file to the guest, as dropping it on the window does.
    Send(PathBuf),
    /// Forward connections to a port on the Mac's loopback to a port in the guest, from now on.
    Forward(u16, u16),
    /// Take the network cable out for a moment and put it back.
    Replug,
    /// Turn the debug log on or off.
    Log(bool),
    /// The Mac is hot or in Low Power Mode (or is not any more): keep to the efficiency cores meanwhile.
    Pressure(bool),
    /// Put the pointer at a place on the screen.
    Move {
        x: u32,
        y: u32,
    },
    /// Move the plain mouse beside the tablet by this much, as immersive mode does when the pointer is pushed against
    /// an edge of the screen.
    Push {
        dx: i32,
        dy: i32,
    },
    /// A finger on the guest's fingerprint reader, which matches or does not.
    Finger(bool),
    /// Fingers on the touchpad, as a gesture.
    Touch(crate::touch::Touch),
    /// Write the screen to a PNG file, no wider than the width if there is one.
    Screenshot {
        path: PathBuf,
        width: Option<u32>,
        /// Which monitor, from 0.
        monitor: u32,
    },
    /// One of [`MONITORED`], done on a monitor after the first.
    OnMonitor(u32, Box<Request>),
}

/// The words that act on the screen, and take `--monitor <n>` for which. `screenshot` takes it too, in its own way.
const MONITORED: [&str; 6] = ["resize", "click", "doubleclick", "rightclick", "move", "record"];

/// The furthest one `push` goes, either way.
const MOST_PUSH: u32 = 10_000;

/// The longest recording that is given a length: a day.
const MOST_SECONDS: u32 = 24 * 3600;

/// The longest request, which a long `type` can come near.
const LONGEST: u64 = 64 << 10;

/// How a running machine answers.
pub struct Actions {
    /// Do what is asked, or say why not.
    pub perform: Box<dyn Fn(Request) -> Result<(), String> + Send + Sync>,
    pub paused: Box<dyn Fn() -> bool + Send + Sync>,
    /// The ports forwarded in so far, as (port on the Mac's loopback, port in the guest).
    pub ports: Box<dyn Fn() -> Vec<(u16, u16)> + Send + Sync>,
    /// Whether the script of `--helper` in the guest is asking for work; None for a machine without the helper.
    pub helper: Box<dyn Fn() -> Option<bool> + Send + Sync>,
    /// What the machine takes of the Mac's memory, if macOS says.
    pub memory: Box<dyn Fn() -> Option<Taken> + Send + Sync>,
}

/// Every word `notvm ctl <disk>` takes first, which the shell completions offer. `parse` is what decides, and a test
/// keeps this list to the words it knows.
pub const VERBS: [&str; 40] = [
    "status",
    "address",
    "ports",
    "helper",
    "memory",
    "front-monitor",
    "mute",
    "volume",
    "unplugged",
    "shutdown",
    "stop",
    "pause",
    "resume",
    "suspend",
    "fork",
    "attach",
    "detach",
    "usb-stick",
    "replug",
    "pressure",
    "immersive",
    "on-top",
    "live-screen",
    "command-key",
    "log",
    "resize",
    "type",
    "key",
    "click",
    "doubleclick",
    "rightclick",
    "forward",
    "send",
    "move",
    "push",
    "screenshot",
    "record",
    "gamepad",
    "touch",
    "finger",
];

pub fn parse(line: &str) -> Option<Request> {
    let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
    let numbers = || rest.split(' ').map(|n| n.parse::<u32>().ok()).collect::<Option<Vec<_>>>();
    let place = |button, count| match numbers()?[..] {
        [x, y] => Some(Request::Click { x, y, button, count }),
        _ => None,
    };
    Some(match verb {
        // `<verb> monitor=<n> …`, which an engine from before refuses, rather than act on the first monitor.
        _ if MONITORED.contains(&verb) && rest.starts_with("monitor=") => {
            let (number, rest) = rest.strip_prefix("monitor=")?.split_once(' ')?;
            let request = parse(&format!("{verb} {rest}"))?;
            if matches!(request, Request::RecordStop | Request::OnMonitor(..)) {
                return None;
            }
            Request::OnMonitor(number.parse().ok()?, Box::new(request))
        }
        "shutdown" if rest.is_empty() => Request::Shutdown,
        "stop" if rest.is_empty() => Request::Stop,
        "pause" if rest.is_empty() => Request::Pause,
        "resume" if rest.is_empty() => Request::Resume,
        "suspend" if rest.is_empty() => Request::Suspend,
        "replug" if rest.is_empty() => Request::Replug,
        "immersive" if rest == "on" || rest == "off" => Request::Immersive(rest == "on"),
        "on-top" if rest == "on" || rest == "off" => Request::OnTop(rest == "on"),
        "live-screen" if rest == "on" || rest == "off" => Request::LiveScreen(rest == "on"),
        "command-key" => Request::CommandKey(notvm_display::CommandKey::parse(rest)?),
        "log" if rest == "debug" || rest == "normal" => Request::Log(rest == "debug"),
        "pressure" if rest == "on" || rest == "off" => Request::Pressure(rest == "on"),
        "resize" => {
            let (width, height) = size(rest)?;
            Request::Resize(width, height)
        }
        "type" if !rest.is_empty() => Request::Type(unescape(rest)),
        "key" if !rest.is_empty() => Request::Key(rest.to_string()),
        "click" => place(1, 1)?,
        "doubleclick" => place(1, 2)?,
        "rightclick" => place(2, 1)?,
        "forward" => {
            let (host, guest) = rest.split_once(':')?;
            Request::Forward(host.parse().ok().filter(|&p| p != 0)?, guest.parse().ok()?)
        }
        "fork" => Request::Fork(Some(PathBuf::from(rest)).filter(|p| p.is_absolute())?),
        // `record stop`, or `record [sound] <seconds, or 0 for until stopped> <path>` with the path last as for a
        // screenshot.
        "record" => {
            let (sound, rest) = match rest.strip_prefix("sound ") {
                Some(rest) => (true, rest),
                None => (false, rest),
            };
            match rest.split_once(' ') {
                None if rest == "stop" && !sound => Request::RecordStop,
                Some((seconds, path)) => {
                    let seconds = seconds.parse::<u32>().ok().filter(|&s| s <= MOST_SECONDS)?;
                    let path = Some(PathBuf::from(path)).filter(|p| p.is_absolute())?;
                    Request::Record { path, seconds: Some(seconds).filter(|&s| s != 0), sound }
                }
                None => return None,
            }
        }
        "gamepad" => {
            let (tap, held) = match rest.strip_prefix("tap ") {
                Some(held) => (true, held),
                None => (false, rest),
            };
            Request::Gamepad { state: gamepad(held)?, tap }
        }
        "finger" if rest == "match" || rest == "nomatch" => Request::Finger(rest == "match"),
        "touch" => Request::Touch(crate::touch::Touch::parse(rest)?),
        "attach" => Request::Attach(Some(PathBuf::from(rest)).filter(|p| p.is_absolute())?),
        // `usb-stick eject`, or `usb-stick ro|rw <path>` with the paths apart by tabs.
        "usb-stick" => match rest.split_once(' ') {
            None if rest == "eject" => Request::UsbStickEject,
            Some((mode, paths)) if mode == "ro" || mode == "rw" => {
                let paths = paths.split('\t').map(|p| Some(PathBuf::from(p)).filter(|p| p.is_absolute()));
                Request::UsbStick { paths: paths.collect::<Option<Vec<_>>>()?, writable: mode == "rw" }
            }
            _ => return None,
        },
        "detach" => Request::Detach(Some(PathBuf::from(rest)).filter(|p| p.is_absolute())?),
        "send" => Request::Send(Some(PathBuf::from(rest)).filter(|p| p.is_absolute())?),
        "move" => match numbers()?[..] {
            [x, y] => Request::Move { x, y },
            _ => return None,
        },
        "push" => {
            let (dx, dy) = rest.split_once(' ')?;
            let part = |n: &str| n.parse::<i32>().ok().filter(|n| n.unsigned_abs() <= MOST_PUSH);
            Request::Push { dx: part(dx)?, dy: part(dy)? }
        }
        // `screenshot [monitor=<n>] <width, or 0 for the full size> <path>`: the path comes last, as it may hold
        // spaces. The first monitor's goes unnamed, as an engine from before expects.
        "screenshot" => {
            let (monitor, rest) = match rest.strip_prefix("monitor=") {
                Some(rest) => {
                    let (number, rest) = rest.split_once(' ')?;
                    (number.parse::<u32>().ok()?, rest)
                }
                None => (0, rest),
            };
            let (width, path) = rest.split_once(' ')?;
            let width = Some(width.parse::<u32>().ok()?).filter(|&w| w != 0);
            let path = PathBuf::from(path);
            if !path.is_absolute() {
                return None;
            }
            Request::Screenshot { path, width, monitor }
        }
        _ => return None,
    })
}

/// What `gamepad` names as held, separated by spaces: buttons, directions and `lx=` and its like, in hundredths of the
/// way, right and up positive. `neutral` is nothing at all.
fn gamepad(held: &str) -> Option<PadState> {
    let mut state = PadState::default();
    if held == "neutral" {
        return Some(state);
    }
    for word in held.split(' ') {
        if let Some((axis, value)) = word.split_once('=') {
            let value = value.parse::<i32>().ok()?;
            // The range comes first: a number far outside it would overflow the sums.
            let within = |range: std::ops::RangeInclusive<i32>| range.contains(&value).then_some(value);
            let stick = || within(-100..=100).map(|v| (v * i32::from(i16::MAX) / 100) as i16);
            let pulled = || within(0..=100).map(|v| ((v * 255 + 50) / 100) as u8);
            match axis {
                "lx" => state.left.0 = stick()?,
                "ly" => state.left.1 = -stick()?,
                "rx" => state.right.0 = stick()?,
                "ry" => state.right.1 = -stick()?,
                "lt" => state.triggers.0 = pulled()?,
                "rt" => state.triggers.1 = pulled()?,
                _ => return None,
            }
            continue;
        }
        let button = match word {
            "a" => pad::A,
            "b" => pad::B,
            "x" => pad::X,
            "y" => pad::Y,
            "lb" => pad::LB,
            "rb" => pad::RB,
            "lt" => pad::LT,
            "rt" => pad::RT,
            "back" => pad::BACK,
            "start" => pad::START,
            "guide" => pad::GUIDE,
            "l3" => pad::L3,
            "r3" => pad::R3,
            _ => {
                state.dpad |= match word {
                    "up" => pad::UP,
                    "right" => pad::RIGHT,
                    "down" => pad::DOWN,
                    "left" => pad::LEFT,
                    _ => return None,
                };
                continue;
            }
        };
        state.buttons |= button;
        match button {
            pad::LT => state.triggers.0 = 255,
            pad::RT => state.triggers.1 = 255,
            _ => {}
        }
    }
    Some(state)
}

/// A request is one line, so the text to type has its line breaks and tabs written as `\n` and `\t`.
fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "").replace('\t', "\\t")
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut characters = text.chars();
    while let Some(c) = characters.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match characters.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// The socket to answer requests about the machine running `disk` on, or None if another is answering.
///
/// The socket belongs to the machine that owns the disk, the one holding its lock, and it takes it from whoever has
/// it. A disposable machine on the same disk only borrows it while nobody owns the disk and no one else answers.
pub fn bind(disk: &Path, owner: bool) -> io::Result<Option<UnixListener>> {
    let socket = socket_of(disk)?;
    if !owner && (UnixStream::connect(&socket).is_ok() || crate::snapshot::open_locked(disk).is_err()) {
        return Ok(None);
    }
    // What an earlier machine, or a disposable one, left behind.
    let _ = fs::remove_file(&socket);
    UnixListener::bind(&socket).map(Some)
}

/// Answer requests about the machine running `disk` until the process ends.
pub fn listen(disk: &Path, actions: Actions, owner: bool) -> io::Result<()> {
    let Some(listener) = bind(disk, owner)? else { return Ok(()) };
    let disk = fs::canonicalize(disk)?;
    serve(listener, move |stream| {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
        let _ = answer(BufReader::new(stream), &disk, &actions);
    });
    Ok(())
}

/// The most requests carried out at once. Past them a connection is closed, as one is to a machine that has ended.
const REQUESTS: usize = 32;

/// One request under way, for as long as this lives: a request that panics is over too.
struct Underway(Arc<AtomicUsize>);

impl Drop for Underway {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Have `answer` take each connection to `listener`, on a thread of its own: a slow request (a screenshot) must not
/// keep the next one, such as a question about the state, waiting.
fn serve(listener: UnixListener, answer: impl Fn(UnixStream) + Send + Sync + 'static) {
    let (answer, underway) = (Arc::new(answer), Arc::new(AtomicUsize::new(0)));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let before = underway.fetch_add(1, Ordering::AcqRel);
            let one = Underway(underway.clone());
            if before >= REQUESTS {
                notvm_core::debug_limited!(20, "ctl", "too many requests at once: one refused");
                continue;
            }
            let answer = answer.clone();
            // With no thread to be had, the connection is closed.
            let _ = std::thread::Builder::new().name("ctl".into()).spawn(move || {
                let _one = one;
                answer(stream);
            });
        }
    });
}

/// The line of a request on `stream`.
pub fn request_line(stream: &mut impl BufRead) -> io::Result<String> {
    let mut line = String::new();
    io::Read::take(stream, LONGEST).read_line(&mut line)?;
    // One broken off, as by an app that gave up waiting, is not to be done by half.
    if !line.ends_with('\n') {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    line.truncate(line.trim_end_matches(['\n', '\r']).len());
    Ok(line)
}

pub fn answer(mut stream: BufReader<UnixStream>, disk: &Path, actions: &Actions) -> io::Result<()> {
    let line = request_line(&mut stream)?;
    let line = line.as_str();
    let mut out = stream.get_ref();
    if line == "status" {
        let state = if (actions.paused)() { "paused" } else { "running" };
        return writeln!(out, "{state} {} {}", std::process::id(), disk.display());
    }
    if line == "ports" {
        return writeln!(out, "{}", ports_line(&(actions.ports)()));
    }
    if line == "helper" {
        let state = match (actions.helper)() {
            Some(true) => "answering",
            Some(false) => "quiet",
            None => "off",
        };
        return writeln!(out, "helper {state}");
    }
    if line == "memory" {
        return writeln!(out, "{}", memory_line((actions.memory)()));
    }
    if let Some(reply) = sound(line, notvm_core::sound::can_mute()) {
        return writeln!(out, "{reply}");
    }
    if line == "live-screen" {
        return writeln!(out, "live-screen {}", yes_or_no(notvm_display::live::has_window()));
    }
    if line == "front-monitor" {
        return writeln!(out, "front-monitor {}", notvm_display::front_monitor());
    }
    if line == "address" {
        return writeln!(out, "{}", address_line(notvm_net::nat::reported()));
    }
    let battery = notvm_devices::battery::can_pretend_unplugged();
    if let Some(reply) = adapter(line, battery, notvm_devices::battery::pretending_unplugged()) {
        return writeln!(out, "{reply}");
    }
    if let Some(on) = unplugged(line) {
        notvm_devices::battery::pretend_unplugged(on);
        return writeln!(out, "ok");
    }
    let request = parse(line);
    match &request {
        // The app asks for the picture every other second while it shows it, which would push all else out of the log.
        Some(Request::Screenshot { .. }) => {}
        // Only the verb: what follows may be typed text, or a path.
        Some(_) => notvm_core::debug!("ctl", "{}", line.split(' ').next().unwrap_or_default()),
        None => notvm_core::debug!("ctl", "an unknown request"),
    }
    match request {
        // Answered first: there is no one left to answer afterwards.
        Some(Request::Stop) => {
            writeln!(out, "ok")?;
            let _ = (actions.perform)(Request::Stop);
            Ok(())
        }
        Some(request) => match (actions.perform)(request) {
            Ok(()) => writeln!(out, "ok"),
            Err(why) => writeln!(out, "{why}"),
        },
        None => writeln!(out, "unknown request"),
    }
}

fn yes_or_no(yes: bool) -> &'static str {
    if yes {
        "yes"
    } else {
        "no"
    }
}

/// The answer to `mute`, `mute on|off`, `volume` and `volume <0-100>`, or None for any other request. `status`
/// itself stays the one line that the app and `ps` read; `notvm ctl <disk> status` asks these as well.
fn sound(line: &str, card: bool) -> Option<String> {
    enum Asked {
        Muted,
        Mute(bool),
        Volume,
        Turn(u8),
    }
    let asked = match line {
        "mute" => Asked::Muted,
        "mute on" => Asked::Mute(true),
        "mute off" => Asked::Mute(false),
        "volume" => Asked::Volume,
        _ => Asked::Turn(line.strip_prefix("volume ")?.parse().ok().filter(|&v| v <= notvm_core::sound::FULL)?),
    };
    if !card {
        return Some("this machine has no sound card".into());
    }
    Some(match asked {
        Asked::Muted if notvm_devices::hda::muted() => "muted yes".into(),
        Asked::Muted => "muted no".into(),
        Asked::Mute(muted) => {
            notvm_devices::hda::set_muted(muted);
            "ok".into()
        }
        Asked::Volume => format!("volume {}", notvm_core::sound::volume()),
        Asked::Turn(volume) => {
            notvm_core::sound::set_volume(volume);
            "ok".into()
        }
    })
}

/// The answer to `address`, from what [`notvm_net::nat::reported`] says: `address <ip> nat|bridged|machines`, then
/// `joined=<seconds>` for the time from the start to the first DHCP answer, or `address none`. The app reads it.
fn address_line(lease: Option<Option<Lease>>) -> String {
    let Some(lease) = lease else { return "this machine has no network".into() };
    let Some(Lease { address, reach, joined }) = lease else { return "address none".into() };
    let reach = match reach {
        Reach::Nat => "nat",
        Reach::Bridged => "bridged",
        Reach::Machines => "machines",
    };
    let joined = joined.map(|seconds| format!(" joined={seconds}")).unwrap_or_default();
    format!("address {address} {reach}{joined}")
}

/// The answer to `memory`: `memory <bytes> twice=<bytes>`, what the machine takes and what macOS counts beyond that. The
/// app shows the first.
fn memory_line(taken: Option<Taken>) -> String {
    let Some(Taken { memory, twice }) = taken else { return "this Mac does not say".into() };
    format!("memory {memory} twice={twice}")
}

/// The answer to `unplugged` on its own, which asks how things are: the app has a button for a machine that says.
fn adapter(line: &str, battery: bool, pretending: bool) -> Option<&'static str> {
    (line == "unplugged").then_some(match (battery, pretending) {
        (false, _) => "this machine has no battery",
        (true, true) => "unplugged yes",
        (true, false) => "unplugged no",
    })
}

/// Whether what a machine said is what was asked for, and not why there is none.
fn is_answer(said: &str) -> bool {
    let answers = [
        "running ",
        "paused ",
        "address ",
        "helper ",
        "memory ",
        "muted ",
        "volume ",
        "unplugged ",
        "live-screen ",
        "front-monitor ",
    ];
    said == "ok" || answers.iter().any(|a| said.starts_with(a))
}

/// What `unplugged on|off` asks for, or None for any other request.
fn unplugged(line: &str) -> Option<bool> {
    match line {
        "unplugged on" => Some(true),
        "unplugged off" => Some(false),
        _ => None,
    }
}

/// The answer to `ports`: the word, then each forward as `<port on the Mac>:<port in the guest>`, apart by spaces.
pub(crate) fn ports_line(ports: &[(u16, u16)]) -> String {
    ports.iter().fold("ports".to_string(), |line, (host, guest)| format!("{line} {host}:{guest}"))
}

/// What `ports_line` says, or None for any other answer (an error, say).
pub(crate) fn read_ports(answer: &str) -> Option<Vec<(u16, u16)>> {
    let rest = answer.strip_prefix("ports")?;
    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }
    rest.split_whitespace()
        .map(|pair| {
            let (host, guest) = pair.split_once(':')?;
            Some((host.parse().ok().filter(|&p| p != 0)?, guest.parse().ok().filter(|&p| p != 0)?))
        })
        .collect()
}

/// `<width>x<height>`
fn size(text: &str) -> Option<(u32, u32)> {
    let (width, height) = text.split_once('x')?;
    Some((width.parse().ok()?, height.parse().ok()?))
}

pub(crate) fn ask(socket: &Path, request: &str) -> io::Result<String> {
    let mut stream = UnixStream::connect(socket)?;
    // Suspending and forking write the whole of the machine's memory before they answer, and a recording is finished
    // before its end is answered.
    let patience = match request {
        "suspend" => 600,
        "record stop" => 60,
        _ if request.starts_with("fork ") => 600,
        // The files are copied into the stick before it is answered.
        _ if request.starts_with("usb-stick ") => 3600,
        _ => 10,
    };
    stream.set_read_timeout(Some(Duration::from_secs(patience)))?;
    writeln!(stream, "{request}")?;
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer)?;
    Ok(answer.trim_end().to_string())
}

/// `notvm ps`: the machines that are running, by process and disk.
pub fn list() -> ! {
    let running = directory()
        .and_then(fs::read_dir)
        .map(|entries| entries.flatten().filter_map(|e| ask(&e.path(), "status").ok()).collect::<Vec<_>>());
    match running {
        Ok(mut machines) => {
            machines.sort();
            for machine in machines {
                match machine.strip_prefix("paused ") {
                    Some(paused) => println!("{paused} (paused)"),
                    None => println!("{}", machine.strip_prefix("running ").unwrap_or(&machine)),
                }
            }
            std::process::exit(0);
        }
        Err(e) => {
            eprintln!("notvm: {e}");
            std::process::exit(1);
        }
    }
}

pub const USAGE: &str = "usage: notvm ctl <disk> status|shutdown|stop|pause|resume|suspend
       notvm ctl <disk> ports                                (the ports forwarded to the guest, one to a line)
       notvm ctl <disk> address                              (the guest's IPv4 address, from DHCP; in `status` too)
       notvm ctl <disk> helper                               (whether the helper script in the guest is running)
       notvm ctl <disk> mute [on|off]                        (silence on the Mac; the guest is not told)
       notvm ctl <disk> volume [<0-100>]                     (how loud on the Mac; the guest is not told)
       notvm ctl <disk> unplugged [on|off]                   (tell the guest its adapter is out)
       notvm ctl <disk> fork <new disk>                      (a copy that carries on from this moment)
       notvm ctl <disk> attach|detach <image>                (a USB drive, while it runs)
       notvm ctl <disk> usb-stick [--writable] <file or folder>... | usb-stick eject
                                                             (a USB stick made of them; FAT32, exFAT past 4 GiB)
       notvm ctl <disk> resize <width>x<height>
       notvm ctl <disk> type <text> | key <ctrl+alt+delete> | move <x> <y>
       notvm ctl <disk> click|doubleclick|rightclick <x> <y>
       notvm ctl <disk> gamepad [tap] <a b x y lb rb lt rt back start guide l3 r3 up down left right
                                       lx= ly= rx= ry= lt= rt=>... | neutral     (needs --gamepad)
       notvm ctl <disk> push <dx> <dy>                       (push against a screen edge; tablet only)
       notvm ctl <disk> touch scroll <up|down|left|right> [<mm>] | pinch <in|out> | swipe <way> [<fingers>]
                            | tap [<fingers>] | click [<fingers>] | move <dx> <dy>   (needs --pointer touchpad)
       notvm ctl <disk> finger match|nomatch                 (the guest's fingerprint reader; needs --fingerprint)
       notvm ctl <disk> screenshot <file.png> [<widest>]
                            resize, move, click, record and screenshot take --monitor <n>: 0, the first, if not
                            given (see --monitors); x and y are then places on that monitor
       notvm ctl <disk> record <file.mp4> [<seconds>] [--sound] | record stop
                                                             (one recording at a time, of one monitor)
       notvm ctl <disk> memory                               (what it takes of the Mac's, in bytes, and what
                                                             macOS counts twice)
       notvm ctl <disk> front-monitor                        (the monitor whose window was last in front)
       notvm ctl <disk> send <file>                          (needs --helper)
       notvm ctl <disk> immersive on|off
       notvm ctl <disk> on-top on|off                        (keep the window above all other windows)
       notvm ctl <disk> live-screen [on|off]                 (freeze the window's picture, to select text in it)
       notvm ctl <disk> command-key super|control|alt|auto   (what Command is in the guest)
       notvm ctl <disk> log debug|normal
       notvm ctl <disk> pressure on|off                      (keep to the efficiency cores)";

/// The line to send for the words after `notvm ctl <disk>`.
pub(crate) fn line_for(words: &[String]) -> Option<String> {
    let line = match words {
        [verb, text @ ..] if verb == "type" && !text.is_empty() => format!("type {}", escape(&text.join(" "))),
        [verb, rest @ ..] if MONITORED.contains(&verb.as_str()) && rest.iter().any(|w| w == "--monitor") => {
            let mut rest = rest.to_vec();
            let at = rest.iter().position(|w| w == "--monitor")?;
            let number = rest.get(at + 1)?.parse::<u32>().ok()?;
            rest.drain(at..at + 2);
            if rest.iter().any(|w| w == "--monitor") {
                return None;
            }
            let line = line_for(&[std::slice::from_ref(verb), &rest].concat())?;
            if number == 0 {
                line
            } else {
                let (verb, rest) = line.split_once(' ')?;
                format!("{verb} monitor={number} {rest}")
            }
        }
        [verb, file, rest @ ..] if verb == "screenshot" => {
            let (width, monitor) = match rest {
                [rest @ .., flag, number] if flag == "--monitor" => (rest, number.parse::<u32>().ok()?),
                rest => (rest, 0),
            };
            if width.len() > 1 {
                return None;
            }
            // The machine may have been started somewhere else, so the path is made whole here.
            let file = std::path::absolute(file).ok()?;
            let width = width.first().map_or("0", |w| w.as_str());
            let monitor = if monitor == 0 { String::new() } else { format!("monitor={monitor} ") };
            format!("screenshot {monitor}{width} {}", file.display())
        }
        [verb, rest @ ..] if verb == "record" && rest.iter().any(|w| w == "--sound") => {
            let rest: Vec<String> = rest.iter().filter(|w| *w != "--sound").cloned().collect();
            let line = line_for(&[[verb.clone()].as_slice(), &rest].concat())?;
            let timed = line.strip_prefix("record ").filter(|_| rest.first().is_some_and(|f| f != "stop"))?;
            format!("record sound {timed}")
        }
        [verb, file, rest @ ..] if verb == "record" && file != "stop" && rest.len() <= 1 => {
            let file = std::path::absolute(file).ok()?;
            // No number is until stopped; a number given is at least one.
            let seconds = match rest.first() {
                Some(seconds) => seconds.parse::<u32>().ok().filter(|&s| s != 0)?,
                None => 0,
            };
            format!("record {seconds} {}", file.display())
        }
        [verb, rest @ ..] if verb == "usb-stick" && rest != ["eject"] => {
            let (writable, files) = match rest {
                [flag, files @ ..] if flag == "--writable" => (true, files),
                files => (false, files),
            };
            let files = files.iter().map(|f| std::path::absolute(f).ok()).collect::<Option<Vec<_>>>()?;
            let files = files.iter().map(|f| f.to_str().filter(|f| !f.contains('\t'))).collect::<Option<Vec<_>>>()?;
            if files.is_empty() {
                return None;
            }
            format!("usb-stick {} {}", if writable { "rw" } else { "ro" }, files.join("\t"))
        }
        [verb, file] if ["send", "fork", "attach", "detach"].contains(&verb.as_str()) => {
            format!("{verb} {}", std::path::absolute(file).ok()?.display())
        }
        _ => words.join(" "),
    };
    let known =
        matches!(line.as_str(), "status" | "address" | "ports" | "helper" | "memory" | "live-screen" | "front-monitor")
            || sound(&line, false).is_some()
            || adapter(&line, false, false).is_some()
            || unplugged(&line).is_some();
    let known = known || parse(&line).is_some();
    (known && !line.contains('\n') && (line.len() as u64) < LONGEST).then_some(line)
}

/// `notvm ctl <disk> …`
pub fn command(args: &[String]) -> ! {
    let Some((disk, request)) = args.split_first().and_then(|(disk, words)| Some((disk, line_for(words)?))) else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    match socket_of(Path::new(disk)).and_then(|socket| ask(&socket, &request)) {
        Ok(answer) if read_ports(&answer).is_some() => {
            let ports = read_ports(&answer).unwrap_or_default();
            if ports.is_empty() {
                println!("no ports are forwarded (--forward <host port>:<guest port>, or `ctl forward`)");
            }
            for (host, guest) in ports {
                println!("127.0.0.1:{host} -> guest port {guest}");
            }
            std::process::exit(0);
        }
        Ok(answer) => {
            println!("{answer}");
            let done = is_answer(&answer);
            // A machine with no sound card or network, one whose guest has no address yet, or one started by an
            // earlier notvm, has no such line.
            if request == "status" && done {
                for (more, said) in [("address", "address "), ("mute", "muted "), ("volume", "volume ")] {
                    if let Ok(line) = socket_of(Path::new(disk)).and_then(|socket| ask(&socket, more)) {
                        // Full volume is as ever, and goes unsaid.
                        if line.starts_with(said) && line != "address none" && line != "volume 100" {
                            println!("{line}");
                        }
                    }
                }
            }
            std::process::exit(if done { 0 } else { 1 });
        }
        Err(e) if matches!(e.kind(), io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound) => {
            eprintln!("notvm: no machine is running {disk}");
            std::process::exit(1);
        }
        Err(e) => {
            eprintln!("notvm: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn ports_are_written_and_read_back() {
        assert_eq!(ports_line(&[]), "ports");
        assert_eq!(ports_line(&[(2222, 22), (8080, 80)]), "ports 2222:22 8080:80");
        assert_eq!(read_ports("ports"), Some(vec![]));
        assert_eq!(read_ports("ports 2222:22 8080:80"), Some(vec![(2222, 22), (8080, 80)]));
        assert_eq!(read_ports("portsx 1:2"), None);
        assert_eq!(read_ports("ok"), None);
        assert_eq!(read_ports("ports 0:22"), None);
        assert_eq!(read_ports("ports 22"), None);
        assert_eq!(read_ports("ports a:b"), None);
        assert_eq!(read_ports("ports 70000:22"), None);
        assert_eq!(line_for(&["ports".to_string()]).as_deref(), Some("ports"));
        assert_eq!(line_for(&["ports".to_string(), "x".to_string()]), None);
    }

    #[test]
    fn the_address_is_said_in_one_line() {
        let lease = Lease { address: [10, 0, 2, 15].into(), reach: Reach::Nat, joined: Some(12) };
        assert_eq!(address_line(None), "this machine has no network");
        assert_eq!(address_line(Some(None)), "address none");
        assert_eq!(address_line(Some(Some(lease))), "address 10.0.2.15 nat joined=12");
        let lease = Lease { address: [192, 168, 1, 40].into(), reach: Reach::Bridged, joined: None };
        assert_eq!(address_line(Some(Some(lease))), "address 192.168.1.40 bridged");
        assert_eq!(line_for(&["address".to_string()]).as_deref(), Some("address"));
        assert_eq!(line_for(&["address".to_string(), "x".to_string()]), None);
    }

    #[test]
    fn mute_is_asked_and_set() {
        let words = |w: &[&str]| line_for(&w.iter().map(|w| w.to_string()).collect::<Vec<_>>());
        assert_eq!(words(&["mute", "on"]).as_deref(), Some("mute on"));
        assert_eq!(words(&["mute", "off"]).as_deref(), Some("mute off"));
        assert_eq!(words(&["mute"]).as_deref(), Some("mute"));
        assert_eq!(words(&["mute", "maybe"]), None);
        let said = |words: &str| Some(words.to_string());
        assert_eq!(sound("mute on", false), said("this machine has no sound card"));
        assert_eq!(sound("status", true), None);
        assert_eq!(sound("mute on", true), said("ok"));
        assert_eq!(sound("mute", true), said("muted yes"));
        assert_eq!(sound("mute off", true), said("ok"));
        assert_eq!(sound("mute", true), said("muted no"));
        assert_eq!(words(&["volume", "40"]).as_deref(), Some("volume 40"));
        assert_eq!(words(&["volume"]).as_deref(), Some("volume"));
        for wrong in ["101", "-1", "loud", "1 2"] {
            assert_eq!(sound(&format!("volume {wrong}"), true), None, "{wrong}");
        }
        assert_eq!(sound("volume 40", false), said("this machine has no sound card"));
        assert_eq!(sound("volume 40", true), said("ok"));
        assert_eq!(sound("volume", true), said("volume 40"));
        assert_eq!(sound("volume 100", true), said("ok"));
    }

    #[test]
    fn the_adapter_is_pulled_and_put_back() {
        let words = |w: &[&str]| line_for(&w.iter().map(|w| w.to_string()).collect::<Vec<_>>());
        assert_eq!(words(&["unplugged", "on"]).as_deref(), Some("unplugged on"));
        assert_eq!(words(&["unplugged"]).as_deref(), Some("unplugged"));
        assert_eq!(adapter("unplugged", false, true), Some("this machine has no battery"));
        assert_eq!(adapter("unplugged", true, true), Some("unplugged yes"));
        assert_eq!(adapter("unplugged", true, false), Some("unplugged no"));
        assert_eq!(adapter("unplugged on", true, false), None);
        assert!([true, false].iter().all(|&out| is_answer(adapter("unplugged", true, out).unwrap())));
        assert!(!is_answer(adapter("unplugged", false, false).unwrap()));
        assert_eq!((unplugged("unplugged off"), unplugged("unplugged maybe")), (Some(false), None));
    }

    #[test]
    fn the_window_is_kept_on_top_and_let_go() {
        let words = |w: &[&str]| line_for(&w.iter().map(|w| w.to_string()).collect::<Vec<_>>());
        assert_eq!(parse("on-top on"), Some(Request::OnTop(true)));
        assert_eq!(parse("on-top off"), Some(Request::OnTop(false)));
        assert_eq!(words(&["on-top", "on"]).as_deref(), Some("on-top on"));
        assert_eq!(words(&["on-top", "off"]).as_deref(), Some("on-top off"));
        for bad in ["on-top", "on-top ", "on-top yes", "on-top on off", "on-top ON"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert_eq!(parse("live-screen on"), Some(Request::LiveScreen(true)));
        assert_eq!(words(&["live-screen", "off"]).as_deref(), Some("live-screen off"));
        assert_eq!(parse("live-screen"), None);
        // Asked for whether there is any, as the app does.
        assert_eq!(words(&["live-screen"]).as_deref(), Some("live-screen"));
        assert_eq!(words(&["on-top"]), None);
        assert_eq!(words(&["on-top", "maybe"]), None);
    }

    #[test]
    fn the_command_key_can_be_changed() {
        use notvm_display::CommandKey;
        let words = |w: &[&str]| line_for(&w.iter().map(|w| w.to_string()).collect::<Vec<_>>());
        for way in CommandKey::ALL {
            let word = way.word();
            assert_eq!(parse(&format!("command-key {word}")), Some(Request::CommandKey(way)));
            assert_eq!(words(&["command-key", word]), Some(format!("command-key {word}")));
        }
        for bad in ["command-key", "command-key ctrl", "command-key auto on"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn requests_are_read_and_nothing_else_is() {
        assert_eq!(parse("shutdown"), Some(Request::Shutdown));
        assert_eq!(parse("click 3 4"), Some(Request::Click { x: 3, y: 4, button: 1, count: 1 }));
        assert_eq!(parse("rightclick 3 4"), Some(Request::Click { x: 3, y: 4, button: 2, count: 1 }));
        assert_eq!(parse("resize 800x600"), Some(Request::Resize(800, 600)));
        assert_eq!(parse("forward 8080:80"), Some(Request::Forward(8080, 80)));
        assert_eq!(parse("replug"), Some(Request::Replug));
        let held = PadState {
            buttons: pad::A | pad::LT,
            dpad: pad::UP,
            left: (-32767, -16383),
            triggers: (255, 128),
            ..PadState::default()
        };
        assert_eq!(parse("gamepad a lt up lx=-100 ly=50 rt=50"), Some(Request::Gamepad { state: held, tap: false }));
        assert_eq!(parse("gamepad neutral"), Some(Request::Gamepad { state: PadState::default(), tap: false }));
        let b = PadState { buttons: pad::B, ..PadState::default() };
        assert_eq!(parse("gamepad tap b"), Some(Request::Gamepad { state: b, tap: true }));
        for bad in [
            "gamepad",
            "gamepad tap ",
            "gamepad z",
            "gamepad lx=101",
            "gamepad lx=2147483647",
            "gamepad lt=-1",
            "gamepad a  b",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert_eq!(parse("fork /tmp/a b.img"), Some(Request::Fork("/tmp/a b.img".into())));
        assert_eq!(parse("fork b.img"), None);
        assert_eq!(parse("attach /tmp/a b.iso"), Some(Request::Attach("/tmp/a b.iso".into())));
        assert_eq!(parse("usb-stick eject"), Some(Request::UsbStickEject));
        assert_eq!(
            parse("usb-stick ro /a b\t/c"),
            Some(Request::UsbStick { paths: vec!["/a b".into(), "/c".into()], writable: false })
        );
        assert_eq!(parse("usb-stick rw /a"), Some(Request::UsbStick { paths: vec!["/a".into()], writable: true }));
        for refused in ["usb-stick", "usb-stick ro", "usb-stick ro a", "usb-stick xx /a", "usb-stick ro /a\tb"] {
            assert_eq!(parse(refused), None, "{refused}");
        }
        let words = |w: &[&str]| line_for(&w.iter().map(|w| w.to_string()).collect::<Vec<_>>());
        assert_eq!(words(&["usb-stick", "eject"]).as_deref(), Some("usb-stick eject"));
        assert_eq!(words(&["usb-stick", "/a", "/b c"]).as_deref(), Some("usb-stick ro /a\t/b c"));
        assert_eq!(words(&["usb-stick", "--writable", "/a"]).as_deref(), Some("usb-stick rw /a"));
        assert_eq!(words(&["usb-stick"]), None);
        assert_eq!(words(&["usb-stick", "/a\tb"]), None);
        assert_eq!(parse("detach /tmp/a.img"), Some(Request::Detach("/tmp/a.img".into())));
        assert_eq!(parse("attach a.img"), None);
        assert_eq!(parse("record stop"), Some(Request::RecordStop));
        assert_eq!(
            parse("record 0 /tmp/a b.mp4"),
            Some(Request::Record { path: "/tmp/a b.mp4".into(), seconds: None, sound: false })
        );
        assert_eq!(
            parse("record sound 5 /tmp/a.mp4"),
            Some(Request::Record { path: "/tmp/a.mp4".into(), seconds: Some(5), sound: true })
        );
        assert_eq!(parse("record sound stop"), None);
        let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(line_for(&words(&["record", "/tmp/a.mp4", "5"])).as_deref(), Some("record 5 /tmp/a.mp4"));
        assert_eq!(line_for(&words(&["record", "stop"])).as_deref(), Some("record stop"));
        assert_eq!(
            line_for(&words(&["record", "/tmp/a.mp4", "--sound"])).as_deref(),
            Some("record sound 0 /tmp/a.mp4")
        );
        assert_eq!(
            line_for(&words(&["record", "--sound", "/tmp/a.mp4", "5"])).as_deref(),
            Some("record sound 5 /tmp/a.mp4")
        );
        assert_eq!(line_for(&words(&["record", "stop", "--sound"])), None);
        assert_eq!(line_for(&words(&["record", "--sound"])), None);
        for wrong in
            [&["record"][..], &["record", "a.mp4", "0"], &["record", "a.mp4", "x"], &["record", "a.mp4", "999999"]]
        {
            assert_eq!(line_for(&words(wrong)), None, "{wrong:?}");
        }
        assert_eq!(parse("log debug"), Some(Request::Log(true)));
        assert_eq!(parse("log normal"), Some(Request::Log(false)));
        assert_eq!(parse("pressure on"), Some(Request::Pressure(true)));
        assert_eq!(parse("pressure off"), Some(Request::Pressure(false)));
        assert_eq!(parse("pressure"), None);
        assert_eq!(parse("pressure maybe"), None);
        assert_eq!(parse("push -20 0"), Some(Request::Push { dx: -20, dy: 0 }));
        assert_eq!(parse("push 10000 -10000"), Some(Request::Push { dx: 10_000, dy: -10_000 }));
        let words = ["log".to_string(), "debug".to_string()];
        assert_eq!(line_for(&words).as_deref(), Some("log debug"));
        assert_eq!(
            parse("screenshot 400 /tmp/a b.png"),
            Some(Request::Screenshot { path: "/tmp/a b.png".into(), width: Some(400), monitor: 0 })
        );
        let words = ["screenshot", "/tmp/a.png", "400", "--monitor", "1"].map(String::from);
        assert_eq!(line_for(&words).as_deref(), Some("screenshot monitor=1 400 /tmp/a.png"));
        let second = Some(Request::Screenshot { path: "/tmp/a.png".into(), width: Some(400), monitor: 1 });
        assert_eq!(parse("screenshot monitor=1 400 /tmp/a.png"), second);
        assert_eq!(parse("screenshot monitor=x 0 /tmp/a.png"), None);
        for wrong in [
            "",
            "format the disk",
            "shutdown now",
            "click 1",
            "screenshot 0 a.png",
            "resize big",
            "type",
            "forward 0:80",
            "forward 80",
            "forward 70000:1",
            "log",
            "log loud",
            "push",
            "push 1",
            "push 1 2 3",
            "push 1.5 0",
            "push 10001 0",
        ] {
            assert_eq!(parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn typed_text_survives_the_one_line() {
        let text = "echo \\n\tnot a break\nsecond line\\";
        let words = ["type".to_string(), text.to_string()];
        let line = line_for(&words).unwrap();
        assert!(!line.contains('\n'));
        assert_eq!(parse(&line), Some(Request::Type(text.to_string())));
    }

    #[test]
    fn a_running_machine_answers() {
        // The same value as the app's test of its own copy of this.
        assert_eq!(name_of(b"/tmp/a.img"), "48c497b38b6d3742.sock");
        let disk = std::env::temp_dir().join(format!("notvm-control-{}", std::process::id()));
        fs::write(&disk, "").unwrap();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        let paused = asked.clone();
        let actions = Actions {
            perform: Box::new(move |request| match request {
                Request::Resize(width, _) if width != 800 => Err("this screen cannot change size".into()),
                other => {
                    log.lock().unwrap().push(other);
                    Ok(())
                }
            }),
            paused: Box::new(move || paused.lock().unwrap().contains(&Request::Pause)),
            ports: Box::new(|| vec![(2222, 22), (8080, 80)]),
            helper: Box::new(|| Some(false)),
            memory: Box::new(|| Some(Taken { memory: 2000, twice: 48 })),
        };
        listen(&disk, actions, true).unwrap();
        let socket = socket_of(&disk).unwrap();
        assert!(ask(&socket, "status").unwrap().starts_with(&format!("running {} ", std::process::id())));
        assert_eq!(ask(&socket, "ports").unwrap(), "ports 2222:22 8080:80");
        assert_eq!(ask(&socket, "helper").unwrap(), "helper quiet");
        assert_eq!(ask(&socket, "memory").unwrap(), "memory 2000 twice=48");
        // No sound card here, but the fan of --fan-noise is heard. Only asked: the flag is another test's to set.
        notvm_core::sound::fan_present();
        assert!(ask(&socket, "mute").unwrap().starts_with("muted "));
        assert_eq!(ask(&socket, "shutdown").unwrap(), "ok");
        assert_eq!(ask(&socket, "resize 800x600").unwrap(), "ok");
        assert!(ask(&socket, "resize 801x600").unwrap().contains("cannot"));
        assert_eq!(ask(&socket, "format the disk").unwrap(), "unknown request");
        assert_eq!(ask(&socket, "pause").unwrap(), "ok");
        assert!(ask(&socket, "status").unwrap().starts_with("paused "));
        assert_eq!(asked.lock().unwrap()[..], [Request::Shutdown, Request::Resize(800, 600), Request::Pause]);
        fs::remove_file(socket).unwrap();
        fs::remove_file(disk).unwrap();
    }

    #[test]
    fn so_many_requests_are_carried_out_at_once_and_no_more() {
        use std::io::Read;
        let path = std::env::temp_dir().join(format!("notvm-requests-{}.sock", std::process::id()));
        let _ = fs::remove_file(&path);
        let (began, begun) = std::sync::mpsc::channel();
        // Each says that it has begun, then takes as long as whoever asked stays.
        serve(UnixListener::bind(&path).unwrap(), move |mut stream| {
            began.send(()).unwrap();
            let _ = stream.read(&mut [0]);
        });
        let wait = Duration::from_secs(5);
        let mut asking: Vec<_> = (0..REQUESTS).map(|_| UnixStream::connect(&path).unwrap()).collect();
        (0..REQUESTS).for_each(|_| begun.recv_timeout(wait).unwrap());
        let mut refused = UnixStream::connect(&path).unwrap();
        refused.set_read_timeout(Some(wait)).unwrap();
        assert_eq!(refused.read(&mut [0]).unwrap(), 0);
        assert!(begun.try_recv().is_err(), "one too many was carried out");
        // Room again once one is done.
        asking.pop();
        let taken = (0..100).any(|_| {
            asking.push(UnixStream::connect(&path).unwrap());
            begun.recv_timeout(Duration::from_millis(50)).is_ok()
        });
        assert!(taken);
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_directory_someone_else_made_first_is_not_used() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("notvm-dirs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        // SAFETY: always succeeds.
        let user = unsafe { libc::getuid() };
        let (first, second) = (base.join("first"), base.join("second"));
        // A folder open to others, as another user could have made it in /tmp, is passed over for the next.
        fs::create_dir(&first).unwrap();
        fs::set_permissions(&first, fs::Permissions::from_mode(0o755)).unwrap();
        let places = [first.clone(), second.clone()];
        assert_eq!(first_private(&places, user).unwrap(), second);
        assert_eq!(fs::metadata(&second).unwrap().mode() & 0o777, 0o700);
        // One owned by another user is refused too.
        assert!(private_to(&second, user + 1).is_err());
        // Closed to others and ours, the first is used.
        fs::set_permissions(&first, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(first_private(&places, user).unwrap(), first);
        // None usable: the first complaint.
        fs::set_permissions(&first, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&second, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(first_private(&places, user).unwrap_err().to_string().contains("first"));
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn the_sockets_have_a_place_in_tmp_and_one_in_the_users_caches() {
        // SAFETY: always succeeds.
        let user = unsafe { libc::getuid() };
        let places = candidates(user);
        assert_eq!(places[0], PathBuf::from(format!("/tmp/notvm-{user}")));
        assert!(places[1].ends_with("notvm") && places[1].is_absolute());
        // Short enough for the path of a socket, which holds about a hundred bytes.
        assert!(places[1].as_os_str().len() + 1 + 21 < 104);
    }

    #[test]
    fn several_words_typed_are_one_escaped_text() {
        let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(line_for(&words(&["type", "a\\b", "c"])).as_deref(), Some("type a\\\\b c"));
        assert_eq!(line_for(&words(&["type", "x\ty"])).as_deref(), Some("type x\\ty"));
        assert_eq!(line_for(&words(&["type"])), None);
    }

    #[test]
    fn a_request_broken_off_is_not_done() {
        // As an app sends one that it gives up on half way, which would have half of the text typed.
        assert!(request_line(&mut io::Cursor::new("type half of what was me")).is_err());
        assert!(request_line(&mut io::Cursor::new("")).is_err());
        assert_eq!(request_line(&mut io::Cursor::new("status\r\n")).unwrap(), "status");
    }

    #[test]
    fn what_acts_on_the_screen_takes_a_monitor() {
        let line = |words: &str| line_for(&words.split(' ').map(String::from).collect::<Vec<_>>());
        let on = |monitor, request| Some(Request::OnMonitor(monitor, Box::new(request)));
        assert_eq!(line("click 3 4 --monitor 1").as_deref(), Some("click monitor=1 3 4"));
        assert_eq!(line("click --monitor 1 3 4").as_deref(), Some("click monitor=1 3 4"));
        assert_eq!(parse("click monitor=1 3 4"), on(1, Request::Click { x: 3, y: 4, button: 1, count: 1 }));
        assert_eq!(line("front-monitor").as_deref(), Some("front-monitor"));
        assert_eq!(parse("move monitor=2 3 4"), on(2, Request::Move { x: 3, y: 4 }));
        assert_eq!(parse("resize monitor=1 800x600"), on(1, Request::Resize(800, 600)));
        let sound = line("record /tmp/a.mp4 5 --sound --monitor 1").unwrap();
        assert_eq!(sound, "record monitor=1 sound 5 /tmp/a.mp4");
        let record = Request::Record { path: "/tmp/a.mp4".into(), seconds: Some(5), sound: true };
        assert_eq!(parse(&sound), on(1, record));
        // The first monitor's goes unnamed, as an engine from before expects.
        assert_eq!(line("rightclick 3 4 --monitor 0").as_deref(), Some("rightclick 3 4"));
        for wrong in ["click 3 4 --monitor", "click 3 4 --monitor x", "record stop --monitor 1", "shutdown --monitor 1"]
        {
            assert_eq!(line(wrong), None, "{wrong}");
        }
        assert_eq!(parse("click monitor=1 monitor=1 3 4"), None);
        assert_eq!(parse("shutdown monitor=1"), None);
    }
}
