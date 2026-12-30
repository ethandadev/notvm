//! The helper: the clipboard and files, shared with a guest that runs a small script for it. A web server on the gateway
//! hands out the script, the Mac's clipboard text and the files dropped on the machine's window, and takes back text
//! and files. Nothing here is on unless the user asked for it.
//!
//! Anything in the guest can then read what the Mac has copied, and put files in the Mac's Downloads folder (never over
//! another file, and marked as downloaded, so that macOS asks before running one). A page in the guest's browser can do
//! neither: it may not set the header asked for without the server's leave, which is never given, and a name that only
//! resolves to the gateway is not the address asked for in `Host`.
//!
//! What a password manager marks as secret (see [`is_concealed`]) is never handed to the guest. The guest hears of a new
//! copy by asking again with the count it last had (`X-Since`) and, to be told the moment there is one, for how long it
//! may be kept waiting (`X-Wait`, in seconds). A script that does neither still gets the text every time. Connections
//! and requests are capped, and the Mac is told whenever the guest sets its clipboard.

use crate::limit;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The gateway's port the server is found at.
pub const PORT: u16 = 81;
/// The most text that moves either way.
const MOST: u64 = 1 << 20;
/// The largest picture that moves either way.
const MOST_IMAGE: u64 = 32 << 20;
/// The most one file may hold, all files of a run together, and how many files a run may put in the Downloads
/// folder, on their way to the Mac. Overridden by `NOTVM_DOWNLOAD_MAX_FILE_MIB`, `NOTVM_DOWNLOAD_MAX_RUN_MIB` and
/// `NOTVM_DOWNLOAD_MAX_FILES` in notvm's environment (0 for no limit).
const MOST_FILE: u64 = 512 << 20;
const MOST_ALL: u64 = 2 << 30;
const MOST_FILES: usize = 200;
/// The most connections served at once, and requests in any second.
const CONNECTIONS: usize = 32;
const REQUESTS_A_SECOND: u32 = 100;
/// The longest a request for the clipboard may be kept waiting for a change, in seconds.
const MOST_WAIT: u64 = 25;
/// How long a folder's zip waits for a guest that never says it has it.
const KEEP_ZIP: Duration = Duration::from_secs(2 * 3600);
/// How often the Mac is shown that the guest set its clipboard; every time is written to the log.
const WROTE_EVERY: Duration = Duration::from_secs(30);
/// How long without asking before the script is taken not to be running.
const GONE: Duration = Duration::from_secs(10);
/// The most a notification may say, and how often the guest may show one on the Mac.
const MOST_NOTICE: u64 = 4096;
const NOTICE_EVERY: Duration = Duration::from_secs(2);
/// The most characters of a notification's title and of its text that are shown.
const TITLE_CHARS: usize = 60;
const BODY_CHARS: usize = 240;
/// What the Mac's own notification says before the title, so that the guest cannot pass one off as the Mac's.
const FROM_GUEST: &str = "From the machine: ";

/// The most the guest may put in the Downloads folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    pub file: u64,
    pub run: u64,
    pub files: usize,
}

impl Default for Caps {
    fn default() -> Caps {
        Caps { file: MOST_FILE, run: MOST_ALL, files: MOST_FILES }
    }
}

impl Caps {
    /// The defaults, with what `get` says for `NOTVM_DOWNLOAD_MAX_FILE_MIB`, `NOTVM_DOWNLOAD_MAX_RUN_MIB` and
    /// `NOTVM_DOWNLOAD_MAX_FILES`: a number, where 0 is no limit. What is not a number is ignored.
    pub fn from_environment(get: impl Fn(&str) -> Option<String>) -> Caps {
        let number = |name: &str| get(name).and_then(|v| v.trim().parse::<u64>().ok());
        let unlimited = |n: u64, unit: u64| if n == 0 { u64::MAX } else { n.saturating_mul(unit) };
        let mut caps = Caps::default();
        if let Some(n) = number("NOTVM_DOWNLOAD_MAX_FILE_MIB") {
            caps.file = unlimited(n, 1 << 20);
        }
        if let Some(n) = number("NOTVM_DOWNLOAD_MAX_RUN_MIB") {
            caps.run = unlimited(n, 1 << 20);
        }
        if let Some(n) = number("NOTVM_DOWNLOAD_MAX_FILES") {
            caps.files = usize::try_from(unlimited(n, 1)).unwrap_or(usize::MAX);
        }
        caps
    }
}

/// Text a guest wrote, fit to be put in a notification: no control characters, and none that change which way text
/// runs or hide in it (zero-width and bidirectional marks, line and paragraph separators), runs of spaces as one,
/// and at most `most` characters, with an ellipsis if it was cut.
pub fn plain(text: &str, most: usize) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}')
            || matches!(c, '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
    };
    let mut out = String::new();
    let mut count = 0;
    for c in text.chars().filter(|&c| !hidden(c)) {
        if c.is_whitespace() && out.ends_with(' ') {
            continue;
        }
        if count == most {
            out.push('…');
            break;
        }
        out.push(if c.is_whitespace() { ' ' } else { c });
        count += 1;
    }
    out.trim().to_string()
}

/// The Mac's clipboard and notifications, or in tests something standing in for them.
pub trait Board: Send + Sync {
    fn get(&self) -> Vec<u8>;
    fn set(&self, text: &[u8]);
    /// Show a notification that the guest showed.
    fn notify(&self, _title: &str, _body: &str) {}
    /// Whether the Mac is in Low Power Mode, for the guest to save power too.
    fn saving_power(&self) -> bool {
        false
    }
    /// A number that changes whenever anything is copied.
    fn change(&self) -> i64 {
        0
    }
    /// The picture that was copied, as PNG.
    fn image(&self) -> Option<Vec<u8>> {
        None
    }
    /// Copy this PNG picture, and say what `change` is now.
    fn set_image(&self, _png: &[u8]) -> i64 {
        0
    }
}

/// AppKit's pasteboard, for pictures, which `pbpaste` and `pbcopy` do not handle.
mod pictures {
    use objc2::rc::autoreleasepool;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use std::ffi::CString;
    use std::sync::{Mutex, MutexGuard, PoisonError};

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {}

    /// NSBitmapImageFileTypePNG.
    const PNG: usize = 4;

    /// AppKit's pasteboard is not to be used from two threads at once: it takes the process down. Every request from
    /// the guest has a thread of its own, so each function here that reaches it holds this while it does.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    fn alone() -> MutexGuard<'static, ()> {
        // It guards nothing of ours that a panic could leave half done.
        ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn string(text: &str) -> *mut AnyObject {
        let text = CString::new(text).unwrap_or_default();
        // SAFETY: a C string that lives through the call; the result is autoreleased.
        unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
    }

    /// The general pasteboard, or with `NOTVM_PBOARD` the one of that name.
    fn board() -> *mut AnyObject {
        // SAFETY: class methods that return a shared pasteboard.
        unsafe {
            match std::env::var("NOTVM_PBOARD") {
                Ok(name) => msg_send![class!(NSPasteboard), pasteboardWithName: string(&name)],
                Err(_) => msg_send![class!(NSPasteboard), generalPasteboard],
            }
        }
    }

    fn bytes(data: *mut AnyObject) -> Option<Vec<u8>> {
        if data.is_null() {
            return None;
        }
        // SAFETY: an NSData, whose bytes are valid for its length while it lives, which is through this call.
        unsafe {
            let length: usize = msg_send![data, length];
            let start: *const std::ffi::c_void = msg_send![data, bytes];
            (length > 0 && !start.is_null()).then(|| std::slice::from_raw_parts(start.cast::<u8>(), length).to_vec())
        }
    }

    pub fn change() -> i64 {
        let _alone = alone();
        // SAFETY: a property of the pasteboard.
        autoreleasepool(|_| unsafe { msg_send![board(), changeCount] })
    }

    /// The names of the types of what is on the pasteboard.
    fn types() -> Vec<String> {
        autoreleasepool(|_| {
            // SAFETY: an NSArray of NSStrings, read through its count and the strings' UTF-8; nil is checked for.
            unsafe {
                let types: *mut AnyObject = msg_send![board(), types];
                if types.is_null() {
                    return Vec::new();
                }
                let count: usize = msg_send![types, count];
                let mut names = Vec::new();
                for at in 0..count {
                    let name: *mut AnyObject = msg_send![types, objectAtIndex: at];
                    if name.is_null() {
                        continue;
                    }
                    let utf8: *const std::ffi::c_char = msg_send![name, UTF8String];
                    if !utf8.is_null() {
                        names.push(std::ffi::CStr::from_ptr(utf8).to_string_lossy().into_owned());
                    }
                }
                names
            }
        })
    }

    /// Whether what is on the pasteboard is marked as not to be kept or shown around.
    #[cfg(test)]
    pub(super) fn concealed() -> bool {
        let _alone = alone();
        marked_secret()
    }

    fn marked_secret() -> bool {
        super::is_concealed(&types())
    }

    /// The text on the pasteboard, unless something marked it as secret.
    pub fn text() -> Option<Vec<u8>> {
        let _alone = alone();
        if marked_secret() {
            return None;
        }
        autoreleasepool(|_| {
            // SAFETY: the pasteboard's string, an NSString whose UTF-8 is valid while it lives, which is through this call.
            unsafe {
                let text: *mut AnyObject = msg_send![board(), stringForType: string("public.utf8-plain-text")];
                if text.is_null() {
                    return None;
                }
                let utf8: *const std::ffi::c_char = msg_send![text, UTF8String];
                (!utf8.is_null()).then(|| std::ffi::CStr::from_ptr(utf8).to_bytes().to_vec())
            }
        })
    }

    pub fn set_text(text: &[u8]) -> i64 {
        set("public.utf8-plain-text", text)
    }

    /// Add `bytes` of type `kind` to what is on the pasteboard.
    #[cfg(test)]
    pub(super) fn add(kind: &str, bytes: &[u8]) {
        let _alone = alone();
        autoreleasepool(|_| {
            // SAFETY: as in `set`.
            unsafe {
                let data: *mut AnyObject = msg_send![class!(NSData), dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(), length: bytes.len()];
                let _: bool = msg_send![board(), setData: data, forType: string(kind)];
            }
        })
    }

    pub fn image() -> Option<Vec<u8>> {
        let _alone = alone();
        if marked_secret() {
            return None;
        }
        autoreleasepool(|_| {
            let board = board();
            // SAFETY: pasteboard and image calls with the arguments they take; nil is checked for.
            unsafe {
                let png: *mut AnyObject = msg_send![board, dataForType: string("public.png")];
                if let Some(png) = bytes(png) {
                    return Some(png);
                }
                // Many programs copy only TIFF.
                let tiff: *mut AnyObject = msg_send![board, dataForType: string("public.tiff")];
                if tiff.is_null() {
                    return None;
                }
                let rep: *mut AnyObject = msg_send![class!(NSBitmapImageRep), imageRepWithData: tiff];
                if rep.is_null() {
                    return None;
                }
                let none: *mut AnyObject = msg_send![class!(NSDictionary), dictionary];
                bytes(msg_send![rep, representationUsingType: PNG, properties: none])
            }
        })
    }

    pub fn set_image(png: &[u8]) -> i64 {
        set("public.png", png)
    }

    /// Copy `bytes` as the one thing on the pasteboard, of type `kind`, and say what the count is now.
    pub(super) fn set(kind: &str, png: &[u8]) -> i64 {
        let _alone = alone();
        autoreleasepool(|_| {
            let board = board();
            // SAFETY: the bytes live through the call, which copies them; then pasteboard calls.
            unsafe {
                let data: *mut AnyObject = msg_send![class!(NSData), dataWithBytes: png.as_ptr().cast::<std::ffi::c_void>(), length: png.len()];
                let _: isize = msg_send![board, clearContents];
                let _: bool = msg_send![board, setData: data, forType: string(kind)];
                msg_send![board, changeCount]
            }
        })
    }
}

/// The Mac's general pasteboard. `NOTVM_PBOARD=find` has it use that pasteboard, for trying this out without touching
/// what is on the clipboard.
pub struct Pasteboard;

/// The pasteboard types password managers and other programs put on what they copy to say it is not for keeping:
/// secrets (`ConcealedType`), what is gone in a moment (`TransientType`) and what a program made up (`AutoGeneratedType`).
/// See nspasteboard.org.
const CONCEALED: [&str; 3] =
    ["org.nspasteboard.ConcealedType", "org.nspasteboard.TransientType", "org.nspasteboard.AutoGeneratedType"];

/// Whether pasteboard types, by name, say what has them is not to be shared.
pub fn is_concealed<S: AsRef<str>>(types: &[S]) -> bool {
    types.iter().any(|t| CONCEALED.contains(&t.as_ref()))
}

impl Board for Pasteboard {
    fn saving_power(&self) -> bool {
        use objc2::runtime::{AnyObject, Bool};
        use objc2::{class, msg_send};
        // `NOTVM_LOW_POWER=<file>`: the Mac is taken to be in Low Power Mode while that file is there, for trying this
        // out without touching the Mac's settings.
        if let Some(file) = std::env::var_os("NOTVM_LOW_POWER") {
            return Path::new(&file).exists();
        }
        objc2::rc::autoreleasepool(|_| {
            // SAFETY: a class method that returns the shared object, and a property of it, on any thread.
            let on: Bool = unsafe {
                let info: *mut AnyObject = msg_send![class!(NSProcessInfo), processInfo];
                msg_send![info, isLowPowerModeEnabled]
            };
            on.as_bool()
        })
    }

    fn get(&self) -> Vec<u8> {
        pictures::text().unwrap_or_default()
    }

    fn set(&self, text: &[u8]) {
        pictures::set_text(text);
    }

    fn notify(&self, title: &str, body: &str) {
        // `NOTVM_NOTICES=<file>`: written there instead, for trying this out without showing anything.
        if let Some(file) = std::env::var_os("NOTVM_NOTICES") {
            if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(file) {
                let _ = writeln!(file, "{title}\t{body}");
            }
            return;
        }
        // The texts go in as arguments, never into the script, so that nothing in them is run.
        let shown = Command::new("/usr/bin/osascript")
            .args(["-e", "on run argv", "-e", "display notification (item 2 of argv) with title (item 1 of argv)"])
            .args(["-e", "end run", title, body])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut child) = shown {
            std::thread::spawn(move || child.wait());
        }
    }

    fn change(&self) -> i64 {
        pictures::change()
    }

    fn image(&self) -> Option<Vec<u8>> {
        pictures::image()
    }

    fn set_image(&self, png: &[u8]) -> i64 {
        pictures::set_image(png)
    }
}

struct Served {
    board: Box<dyn Board>,
    /// The address the guest knows the server by.
    name: String,
    /// The source ports of connections the NAT has made here.
    ours: Mutex<HashSet<u16>>,
    /// Whether every connection is taken for one the NAT made, which only a test that is no NAT says.
    everyone: AtomicBool,
    /// Files waiting to go to the guest.
    waiting: Mutex<Vec<Waiting>>,
    next: AtomicU64,
    /// When the guest's script last asked what is waiting.
    asked: Mutex<Option<Instant>>,
    /// When the guest last had a notification shown.
    noticed: Mutex<Option<Instant>>,
    /// Where files from the guest are put, and how much has come.
    downloads: PathBuf,
    received: AtomicU64,
    caps: Caps,
    files: AtomicUsize,
    /// How many connections are being served, and how many requests came in the second that began at the instant.
    connections: AtomicUsize,
    rate: Mutex<(Instant, u32)>,
    /// When the Mac was last shown that the guest set its clipboard.
    wrote: Mutex<Option<Instant>>,
}

struct Waiting {
    id: u64,
    path: PathBuf,
    name: String,
    /// A folder, sent as a zip of what is in it that the guest unpacks. The zip is ours, and goes once sent, or when
    /// the guest has not said so for long.
    folder: bool,
    made: Instant,
}

#[derive(Clone)]
pub struct Helper {
    served: Arc<Served>,
    address: SocketAddr,
}

impl Helper {
    /// Serve `board` to a guest whose gateway is `gateway`, and keep the files it sends in `downloads`.
    pub fn start(gateway: Ipv4Addr, board: Box<dyn Board>, downloads: PathBuf) -> io::Result<Helper> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        let served = Arc::new(Served {
            board,
            name: format!("{gateway}:{PORT}"),
            ours: Mutex::default(),
            everyone: AtomicBool::new(false),
            waiting: Mutex::default(),
            next: AtomicU64::new(1),
            asked: Mutex::default(),
            noticed: Mutex::default(),
            downloads,
            received: AtomicU64::new(0),
            caps: Caps::from_environment(|name| std::env::var(name).ok()),
            files: AtomicUsize::new(0),
            connections: AtomicUsize::new(0),
            rate: Mutex::new((Instant::now(), 0)),
            wrote: Mutex::default(),
        });
        // Zips that an earlier run left behind, whose guest never said it had them.
        remove_stale_zips(&std::env::temp_dir());
        let all = served.clone();
        std::thread::spawn(move || {
            for stream in limit::accepted(listener.incoming()) {
                // Past the most, the connection is closed, which a client that wants one tries again.
                if all.connections.fetch_add(1, Ordering::AcqRel) >= CONNECTIONS {
                    all.connections.fetch_sub(1, Ordering::AcqRel);
                    continue;
                }
                let served = all.clone();
                let started = std::thread::Builder::new().name("helper".into()).spawn(move || {
                    let _ = served.answer(stream);
                    served.connections.fetch_sub(1, Ordering::AcqRel);
                });
                if started.is_err() {
                    all.connections.fetch_sub(1, Ordering::AcqRel);
                }
            }
        });
        Ok(Helper { served, address })
    }

    /// Where it listens.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Have the guest fetch this file or folder, and say what to tell the user about it.
    pub fn give(&self, path: &Path) -> Result<String, String> {
        let name = safe_name(&path.file_name().unwrap_or_default().to_string_lossy());
        let about = fs::metadata(path).map_err(|e| format!("cannot read {name}: {e}"))?;
        let id = self.served.next.fetch_add(1, Ordering::Relaxed);
        self.served.expire(KEEP_ZIP);
        if about.is_dir() {
            // Compressing a large folder takes a while, and whoever dropped it should not wait for that.
            let zip = std::env::temp_dir().join(format!("notvm-{}-{id}.zip", std::process::id()));
            let (served, folder, shown) = (self.served.clone(), path.to_path_buf(), name.clone());
            std::thread::spawn(move || {
                let made = Command::new("/usr/bin/ditto")
                    .args(["-c", "-k", "--norsrc", "--noextattr", "--noacl"])
                    .arg(&folder)
                    .arg(&zip)
                    .status();
                match made {
                    Ok(status) if status.success() => served.waiting.lock().unwrap().push(Waiting {
                        id,
                        path: zip,
                        name: shown,
                        folder: true,
                        made: Instant::now(),
                    }),
                    _ => {
                        eprintln!("notvm: cannot compress {} to send it", folder.display());
                        let _ = fs::remove_file(&zip);
                    }
                }
            });
            return Ok(format!("Compressing {name} to send it to the machine's Downloads"));
        }
        if !about.is_file() {
            return Err(format!("{name} is neither a file nor a folder"));
        }
        self.served.waiting.lock().unwrap().push(Waiting {
            id,
            path: path.to_path_buf(),
            name: name.clone(),
            folder: false,
            made: Instant::now(),
        });
        Ok(if self.answering() {
            format!("Sending {name} to the machine's Downloads")
        } else {
            format!("{name} is waiting: run the helper script in the machine")
        })
    }

    /// Whether the script in the guest has asked for work lately, and so will fetch what it is given.
    pub fn answering(&self) -> bool {
        self.served.asked.lock().unwrap().is_some_and(|at| at.elapsed() < GONE)
    }

    /// Answer every connection, as a test does that has no NAT to say which are the guest's.
    #[cfg(test)]
    fn admit_everyone(&self) {
        self.served.everyone.store(true, Ordering::Relaxed);
    }

    /// Answer the connection made from `port` of the loopback address.
    pub fn admit(&self, port: u16) {
        self.served.ours.lock().unwrap().insert(port);
    }

    /// The connection from `port` is about to be closed. Another program may have the port next.
    pub fn forget(&self, port: u16) {
        self.served.ours.lock().unwrap().remove(&port);
    }

    #[cfg(test)]
    pub(crate) fn admitted(&self) -> usize {
        self.served.ours.lock().unwrap().len()
    }

    /// As if as many connections as there may be were being served already.
    #[cfg(test)]
    pub(crate) fn turn_everyone_away(&self) {
        self.served.connections.store(CONNECTIONS, Ordering::Release);
    }
}

impl Served {
    /// One request, after which the connection is closed.
    fn answer(&self, mut stream: TcpStream) -> io::Result<()> {
        let port = stream.peer_addr()?.port();
        stream.set_read_timeout(Some(Duration::from_secs(20)))?;
        let mut from = BufReader::new(stream.try_clone()?.take(16 * 1024));
        let mut head = Vec::new();
        loop {
            let mut line = String::new();
            if from.read_line(&mut line)? == 0 {
                return Ok(());
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            head.push(line.to_string());
        }
        // Nothing is sent before the NAT has said which port it connected from, so by now it has.
        if !self.everyone.load(Ordering::Relaxed) && !self.ours.lock().unwrap().contains(&port) {
            return Ok(());
        }
        if !self.within_rate() {
            return write!(stream, "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
        let value = |wanted: &str| {
            head.iter()
                .skip(1)
                .filter_map(|l| l.split_once(':'))
                .find(|(name, _)| name.trim().eq_ignore_ascii_case(wanted))
                .map(|(_, v)| v.trim())
        };
        let mut words = head.first().map_or("", String::as_str).split(' ');
        let (method, target) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
        let script = |text: &str| text.replace("@ADDRESS@", &self.name).into_bytes();
        let length = value("Content-Length").and_then(|l| l.parse::<u64>().ok());
        let expects = value("Expect").is_some();
        let (status, body) = if value("Host") != Some(self.name.as_str()) {
            ("403 Forbidden", Vec::new())
        } else {
            match (method, target) {
                ("GET", "/linux.sh") => ("200 OK", script(include_str!("helper/linux.sh"))),
                ("GET", "/windows.ps1") => ("200 OK", script(include_str!("helper/windows.ps1"))),
                _ if value("X-Notvm").is_none() => ("403 Forbidden", Vec::new()),
                // `saver` while the Mac is in Low Power Mode, for the script to set the guest's power profile by.
                ("GET", "/power") => {
                    ("200 OK", if self.board.saving_power() { "saver" } else { "normal" }.as_bytes().to_vec())
                }
                // The text the Mac has copied, nothing if it was marked secret. With `X-Since`, only if the count has moved
                // from that; and then `X-Wait` says how many seconds it may be waited for. `X-Change` says where the
                // count is.
                ("GET", "/clipboard") => {
                    let since = value("X-Since").and_then(|v| v.parse::<i64>().ok());
                    let wait = value("X-Wait").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0).min(MOST_WAIT);
                    let until = Instant::now() + Duration::from_secs(wait);
                    let mut change = self.board.change();
                    *self.asked.lock().unwrap() = Some(Instant::now());
                    while since == Some(change) && Instant::now() < until {
                        std::thread::sleep(Duration::from_millis(50));
                        change = self.board.change();
                        *self.asked.lock().unwrap() = Some(Instant::now());
                    }
                    let mut text = if since == Some(change) { Vec::new() } else { self.board.get() };
                    text.truncate(MOST as usize);
                    let status = if since == Some(change) { "204 No Content" } else { "200 OK" };
                    write!(
                        stream,
                        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nX-Change: {change}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        text.len()
                    )?;
                    return stream.write_all(&text);
                }
                ("POST", "/clipboard") => match length {
                    Some(length) if length <= MOST => {
                        if expects {
                            stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
                        }
                        from.get_mut().set_limit(length);
                        let mut text = vec![0; length as usize];
                        from.read_exact(&mut text)?;
                        // Other bytes would take the place of what the Mac has copied and be of no use there.
                        if std::str::from_utf8(&text).is_err() {
                            ("415 Unsupported Media Type", Vec::new())
                        } else {
                            self.board.set(&text);
                            self.guest_wrote("text", length);
                            let change = self.board.change();
                            write!(
                                stream,
                                "HTTP/1.1 200 OK\r\nX-Change: {change}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            )?;
                            return Ok(());
                        }
                    }
                    _ => ("413 Content Too Large", Vec::new()),
                },
                // The picture the Mac has copied, if anything was copied since `X-Since`. `X-Change` says where the
                // count is now.
                ("GET", "/image") => {
                    let change = self.board.change();
                    let since = value("X-Since").and_then(|v| v.parse::<i64>().ok());
                    let image = if since == Some(change) { None } else { self.board.image() };
                    let image = image.filter(|png| png.len() as u64 <= MOST_IMAGE);
                    let (status, body) = match &image {
                        Some(png) => ("200 OK", png.as_slice()),
                        None => ("204 No Content", &[][..]),
                    };
                    write!(
                        stream,
                        "HTTP/1.1 {status}\r\nContent-Type: image/png\r\nX-Change: {change}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    )?;
                    return stream.write_all(body);
                }
                ("POST", "/image") => match length {
                    Some(length) if length <= MOST_IMAGE => {
                        if expects {
                            stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
                        }
                        from.get_mut().set_limit(length);
                        let mut png = vec![0; length as usize];
                        from.read_exact(&mut png)?;
                        if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
                            ("415 Unsupported Media Type", Vec::new())
                        } else {
                            let change = self.board.set_image(&png);
                            self.guest_wrote("picture", length);
                            write!(
                                stream,
                                "HTTP/1.1 200 OK\r\nX-Change: {change}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            )?;
                            return Ok(());
                        }
                    }
                    _ => ("413 Content Too Large", Vec::new()),
                },
                // A notification: its title, then a line break and what it says.
                ("POST", "/notify") => match length {
                    Some(length) if length <= MOST_NOTICE => {
                        from.get_mut().set_limit(length);
                        let mut text = vec![0; length as usize];
                        from.read_exact(&mut text)?;
                        let text = String::from_utf8_lossy(&text);
                        let (title, body) = text.split_once('\n').unwrap_or((&text, ""));
                        let mut noticed = self.noticed.lock().unwrap();
                        if noticed.is_some_and(|at| at.elapsed() < NOTICE_EVERY) {
                            ("429 Too Many Requests", Vec::new())
                        } else {
                            *noticed = Some(Instant::now());
                            let title = plain(title, TITLE_CHARS);
                            let title = if title.is_empty() { "notification".to_string() } else { title };
                            self.board.notify(&format!("{FROM_GUEST}{title}"), &plain(body, BODY_CHARS));
                            ("200 OK", Vec::new())
                        }
                    }
                    _ => ("413 Content Too Large", Vec::new()),
                },
                // One line a file: its number, its size and its name, with tabs between, and "folder" after a folder.
                ("GET", "/files") => {
                    *self.asked.lock().unwrap() = Some(Instant::now());
                    self.expire(KEEP_ZIP);
                    let mut list = String::new();
                    for file in self.waiting.lock().unwrap().iter() {
                        let size = fs::metadata(&file.path).map_or(0, |m| m.len());
                        let kind = if file.folder { "\tfolder" } else { "" };
                        list.push_str(&format!("{}\t{size}\t{}{kind}\n", file.id, file.name));
                    }
                    ("200 OK", list.into_bytes())
                }
                ("GET", _) if target.starts_with("/files/") => {
                    match self.waiting(target).and_then(|path| File::open(path).ok()) {
                        Some(mut file) => return send(&mut stream, &mut file),
                        None => ("404 Not Found", Vec::new()),
                    }
                }
                // The guest has the file, which is then no longer offered.
                ("POST", _) if target.starts_with("/done/") => {
                    let mut waiting = self.waiting.lock().unwrap();
                    let id = target.trim_start_matches("/done/").parse::<u64>().ok();
                    waiting.retain(|f| {
                        let sent = Some(f.id) == id;
                        if sent && f.folder {
                            let _ = fs::remove_file(&f.path);
                        }
                        !sent
                    });
                    ("200 OK", Vec::new())
                }
                ("PUT", "/send") => {
                    let name = value("X-Name-Hex").and_then(from_hex).map(|n| safe_name(&n));
                    match (name, length) {
                        (Some(name), Some(length)) if self.room_for(length) => {
                            if expects {
                                stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
                            }
                            from.get_mut().set_limit(length);
                            match keep(&self.downloads, &name, &mut from, length) {
                                Ok(kept) => {
                                    eprintln!("notvm: the machine sent {}", kept.display());
                                    ("200 OK", Vec::new())
                                }
                                Err(e) => {
                                    self.received.fetch_sub(length, Ordering::Relaxed);
                                    self.files.fetch_sub(1, Ordering::Relaxed);
                                    eprintln!("notvm: cannot keep {name} from the machine: {e}");
                                    ("500 Internal Server Error", Vec::new())
                                }
                            }
                        }
                        (Some(_), Some(_)) => ("413 Content Too Large", Vec::new()),
                        _ => ("400 Bad Request", Vec::new()),
                    }
                }
                _ => ("404 Not Found", Vec::new()),
            }
        };
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(head.as_bytes())?;
        stream.write_all(&body)
    }
}

impl Served {
    /// Where the file is that `/files/<number>` asks for. The path and not its place in the list, which another request
    /// may change at any moment.
    fn waiting(&self, target: &str) -> Option<PathBuf> {
        let id = target.strip_prefix("/files/")?.parse::<u64>().ok()?;
        self.waiting.lock().unwrap().iter().find(|f| f.id == id).map(|f| f.path.clone())
    }

    /// Whether this is within the most requests there may be in a second, which it then counts as one of.
    fn within_rate(&self) -> bool {
        let mut rate = self.rate.lock().unwrap();
        if rate.0.elapsed() >= Duration::from_secs(1) {
            *rate = (Instant::now(), 0);
        }
        rate.1 += 1;
        rate.1 <= REQUESTS_A_SECOND
    }

    /// Say that the guest set the Mac's clipboard: in the log, and now and then to the Mac itself.
    fn guest_wrote(&self, what: &str, size: u64) {
        eprintln!("notvm: the machine set the Mac's clipboard ({what}, {size} bytes)");
        let mut wrote = self.wrote.lock().unwrap();
        if wrote.is_none_or(|at| at.elapsed() >= WROTE_EVERY) {
            *wrote = Some(Instant::now());
            self.board.notify("notvm", &format!("The machine put a {what} on the Mac's clipboard"));
        }
    }

    /// Stop offering the folders whose zips have waited `age` or longer for the guest to say it has them, and delete
    /// the zips.
    fn expire(&self, age: Duration) {
        self.waiting.lock().unwrap().retain(|f| {
            let old = f.folder && f.made.elapsed() >= age;
            if old {
                let _ = fs::remove_file(&f.path);
            }
            !old
        });
    }

    /// Whether one more file of this size is within what a guest may send, which it then counts as.
    fn room_for(&self, length: u64) -> bool {
        if length > self.caps.file {
            return false;
        }
        // Each is given back by the caller if the file is not kept.
        let files = self.files.fetch_add(1, Ordering::Relaxed) + 1;
        let all = self.received.fetch_add(length, Ordering::Relaxed).saturating_add(length);
        let fits = files <= self.caps.files && all <= self.caps.run;
        if !fits {
            self.files.fetch_sub(1, Ordering::Relaxed);
            self.received.fetch_sub(length, Ordering::Relaxed);
        }
        fits
    }
}

/// Delete the zips of folders in `folder` that a run of notvm that is no more made and never finished sending. They are
/// named `notvm-<process>-<number>.zip`.
fn remove_stale_zips(folder: &Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix("notvm-").and_then(|n| n.strip_suffix(".zip")) else { continue };
        let Some((process, number)) = rest.split_once('-') else { continue };
        let (Ok(process), Ok(_)) = (process.parse::<i32>(), number.parse::<u64>()) else { continue };
        // SAFETY: signal 0 only asks whether the process is there.
        let gone = process > 1
            && unsafe { libc::kill(process, 0) } == -1
            && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        if gone {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// A whole file as the answer.
fn send(stream: &mut TcpStream, file: &mut File) -> io::Result<()> {
    let length = file.metadata()?.len();
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n")?;
    stream.set_write_timeout(Some(Duration::from_secs(60)))?;
    io::copy(&mut file.take(length), stream)?;
    Ok(())
}

/// Write `length` bytes to a new file in `folder` named `name`, or like it if that is taken.
fn keep(folder: &Path, name: &str, from: &mut impl Read, length: u64) -> io::Result<PathBuf> {
    let (stem, ending) = match name.rfind('.') {
        Some(at) if at > 0 => name.split_at(at),
        _ => (name, ""),
    };
    let mut number = 1;
    let (path, mut file) = loop {
        let path = match number {
            1 => folder.join(name),
            _ => folder.join(format!("{stem} {number}{ending}")),
        };
        match File::options().write(true).create_new(true).open(&path) {
            Ok(file) => break (path, file),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && number < 1000 => number += 1,
            Err(e) => return Err(e),
        }
    };
    // A file the Mac has not been told came from elsewhere would be opened without a word: so there is no such file.
    if let Err(e) = quarantine(&file) {
        let _ = fs::remove_file(&path);
        return Err(io::Error::new(e.kind(), format!("could not mark the file as downloaded (quarantine): {e}")));
    }
    let written = io::copy(&mut from.take(length), &mut file);
    match written {
        Ok(n) if n == length => Ok(path),
        other => {
            let _ = fs::remove_file(&path);
            Err(other.err().unwrap_or_else(|| io::ErrorKind::UnexpectedEof.into()))
        }
    }
}

/// Mark a file as having been downloaded, so that macOS checks it before running it. Says why if it could not.
fn quarantine(file: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_secs());
    let value = format!("0083;{now:x};notvm;");
    // SAFETY: the descriptor is open, the name is a C string, and the value is as long as it says.
    let status = unsafe {
        libc::fsetxattr(file.as_raw_fd(), c"com.apple.quarantine".as_ptr(), value.as_ptr().cast(), value.len(), 0, 0)
    };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// A name with nothing in it that leaves a folder, hides the file or breaks a line of the list.
fn safe_name(name: &str) -> String {
    let name: String = name.chars().map(|c| if c == '/' || c.is_control() { '_' } else { c }).collect();
    let name = name.trim_start_matches('.');
    // A name may be 255 bytes, and a number may be added.
    let mut end = name.len().min(240);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    match &name[..end] {
        "" => "file".to_string(),
        name => name.to_string(),
    }
}

/// The text whose bytes are written here in hexadecimal.
fn from_hex(hex: &str) -> Option<String> {
    let digits = hex.as_bytes();
    if !digits.len().is_multiple_of(2) || digits.len() > 2048 {
        return None;
    }
    let byte = |pair: &[u8]| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok();
    let bytes: Option<Vec<u8>> = digits.chunks(2).map(byte).collect();
    String::from_utf8(bytes?).ok()
}

#[cfg(test)]
mod scripts;

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Default)]
    struct Kept(Arc<Mutex<Vec<u8>>>, Arc<Mutex<Vec<(String, String)>>>, Arc<AtomicBool>, Arc<AtomicUsize>);

    impl Board for Kept {
        fn saving_power(&self) -> bool {
            self.2.load(Ordering::Relaxed)
        }
        fn get(&self) -> Vec<u8> {
            self.0.lock().unwrap().clone()
        }
        fn set(&self, text: &[u8]) {
            self.3.fetch_add(1, Ordering::SeqCst);
            *self.0.lock().unwrap() = text.to_vec();
        }
        fn notify(&self, title: &str, body: &str) {
            self.1.lock().unwrap().push((title.into(), body.into()));
        }
        fn change(&self) -> i64 {
            self.0.lock().unwrap().len() as i64
        }
        fn image(&self) -> Option<Vec<u8>> {
            Some(self.0.lock().unwrap().clone()).filter(|b| b.starts_with(b"\x89PNG"))
        }
        fn set_image(&self, png: &[u8]) -> i64 {
            *self.0.lock().unwrap() = png.to_vec();
            png.len() as i64
        }
    }

    #[test]
    fn low_power_mode_can_be_stood_in_for_by_a_file() {
        let file = std::env::temp_dir().join(format!("notvm-low-power-{}", std::process::id()));
        // SAFETY: nothing else reads or writes this variable.
        unsafe { std::env::set_var("NOTVM_LOW_POWER", &file) };
        assert!(!Pasteboard.saving_power());
        fs::write(&file, "").unwrap();
        assert!(Pasteboard.saving_power());
        fs::remove_file(file).unwrap();
        unsafe { std::env::remove_var("NOTVM_LOW_POWER") };
    }

    #[test]
    fn connections_past_the_most_are_closed() {
        let helper =
            Helper::start(Ipv4Addr::new(10, 0, 2, 2), Box::new(Kept::default()), std::env::temp_dir()).unwrap();
        // Connections that say nothing hold their places.
        let held: Vec<TcpStream> = (0..CONNECTIONS).map(|_| TcpStream::connect(helper.address()).unwrap()).collect();
        std::thread::sleep(Duration::from_millis(300));
        for _ in 0..5 {
            let mut over = TcpStream::connect(helper.address()).unwrap();
            over.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            // Closed by the server, not left waiting: end of stream, not a timeout.
            assert_eq!(over.read(&mut [0u8; 8]).unwrap_or(usize::MAX), 0);
        }
        drop(held);
    }

    /// The Mac's own pasteboard, a private one of it: run with `--ignored`, since it needs a login session.
    #[test]
    #[ignore]
    fn the_macs_pasteboard_holds_pictures() {
        // SAFETY: no other test reads this variable, and this one runs on its own.
        unsafe { std::env::set_var("NOTVM_PBOARD", format!("notvm-test-{}", std::process::id())) };
        let png = b"\x89PNG\r\n\x1a\nnot really a picture".to_vec();
        let before = Pasteboard.change();
        let after = Pasteboard.set_image(&png);
        assert!(after > before);
        assert_eq!(Pasteboard.change(), after);
        assert_eq!(Pasteboard.image().as_deref(), Some(png.as_slice()));
        // A program that copies only TIFF: what comes out is PNG.
        let tiff = std::env::temp_dir().join(format!("notvm-{}.tiff", std::process::id()));
        let made = Command::new("/usr/bin/sips")
            .args(["-s", "format", "tiff", "-z", "16", "16"])
            .arg("/System/Library/CoreServices/CoreTypes.bundle/Contents/Resources/GenericDocumentIcon.icns")
            .arg("--out")
            .arg(&tiff)
            .output()
            .unwrap();
        assert!(made.status.success());
        pictures::set("public.tiff", &fs::read(&tiff).unwrap());
        let _ = fs::remove_file(&tiff);
        assert!(Pasteboard.image().unwrap().starts_with(b"\x89PNG\r\n\x1a\n"));
    }

    #[test]
    fn pictures_go_both_ways_once() {
        let kept = Kept::default();
        let helper = Helper::start(Ipv4Addr::new(10, 0, 2, 2), Box::new(kept.clone()), std::env::temp_dir()).unwrap();
        let png = b"\x89PNG\r\n\x1a\nfrom the guest";
        let mut post =
            format!("POST /image HTTP/1.1\r\nHost: 10.0.2.2:81\r\nX-Notvm: 1\r\nContent-Length: {}\r\n\r\n", png.len())
                .into_bytes();
        post.extend_from_slice(png);
        let mut stream = TcpStream::connect(helper.address()).unwrap();
        helper.admit(stream.local_addr().unwrap().port());
        stream.write_all(&post).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 200") && answer.contains(&format!("X-Change: {}\r\n", png.len())));
        assert_eq!(kept.get(), png);
        let get =
            |since: &str| format!("GET /image HTTP/1.1\r\nHost: 10.0.2.2:81\r\nX-Notvm: 1\r\nX-Since: {since}\r\n\r\n");
        // What the guest put there itself does not come back.
        assert!(ask(&helper, true, &get(&png.len().to_string())).starts_with("HTTP/1.1 204"));
        let mut stream = TcpStream::connect(helper.address()).unwrap();
        helper.admit(stream.local_addr().unwrap().port());
        stream.write_all(get("0").as_bytes()).unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).unwrap();
        assert!(answer.starts_with(b"HTTP/1.1 200") && answer.ends_with(png));
        // Not a picture.
        let text = "POST /image HTTP/1.1\r\nHost: 10.0.2.2:81\r\nX-Notvm: 1\r\nContent-Length: 4\r\n\r\ntext";
        assert!(ask(&helper, true, text).starts_with("HTTP/1.1 415"));
        let page = get("0").replace("X-Notvm: 1\r\n", "");
        assert!(ask(&helper, true, &page).starts_with("HTTP/1.1 403"));
    }

    const HEAD: &str = "Host: 10.0.2.2:81\r\nX-Notvm: 1\r\n";

    fn get(target: &str, more: &str) -> String {
        format!("GET {target} HTTP/1.1\r\n{HEAD}{more}\r\n")
    }

    fn change_of(answer: &str) -> i64 {
        let line = answer.lines().find_map(|l| l.strip_prefix("X-Change: ")).unwrap();
        line.trim().parse().unwrap()
    }

    #[test]
    fn what_password_managers_mark_is_not_shared() {
        assert!(is_concealed(&["public.utf8-plain-text", "org.nspasteboard.ConcealedType"]));
        assert!(is_concealed(&["org.nspasteboard.TransientType"]));
        assert!(is_concealed(&["org.nspasteboard.AutoGeneratedType", "public.png"]));
        assert!(!is_concealed(&["public.utf8-plain-text", "public.html"]));
        assert!(!is_concealed::<&str>(&[]));
    }

    /// The Mac's own pasteboard, a private one of it: run with `--ignored`, since it needs a login session.
    #[test]
    #[ignore]
    fn the_macs_pasteboard_gives_text_unless_it_is_secret() {
        // SAFETY: no other test reads this variable, and this one runs on its own.
        unsafe { std::env::set_var("NOTVM_PBOARD", format!("notvm-test-text-{}", std::process::id())) };
        Pasteboard.set("héllo\nworld".as_bytes());
        assert_eq!(Pasteboard.get(), "héllo\nworld".as_bytes());
        pictures::add("org.nspasteboard.ConcealedType", b"");
        assert!(pictures::concealed());
        assert_eq!(Pasteboard.get(), b"", "a secret is not given");
        assert!(Pasteboard.image().is_none());
        Pasteboard.set(b"plain again");
        assert_eq!(Pasteboard.get(), b"plain again");
    }

    /// Every request has its own thread, and a guest's script makes several at once: they must not reach AppKit at
    /// the same moment, which takes the process down. Run with `--ignored`, as the other pasteboard tests are.
    #[test]
    #[ignore]
    fn the_macs_pasteboard_bears_many_threads_at_once() {
        // SAFETY: no other test reads this variable, and this one runs on its own.
        unsafe { std::env::set_var("NOTVM_PBOARD", format!("notvm-test-threads-{}", std::process::id())) };
        std::thread::scope(|threads| {
            for number in 0..8 {
                threads.spawn(move || {
                    for round in 0..500 {
                        match (number + round) % 4 {
                            0 => Pasteboard.set(b"text"),
                            1 => drop(Pasteboard.get()),
                            2 => drop(Pasteboard.image()),
                            _ => drop(Pasteboard.change()),
                        }
                    }
                });
            }
        });
    }

    #[test]
    fn a_change_of_the_clipboard_is_waited_for_and_told_at_once() {
        let kept = Kept::default();
        kept.set(b"first");
        let helper = Helper::start(Ipv4Addr::new(10, 0, 2, 2), Box::new(kept.clone()), std::env::temp_dir()).unwrap();
        // Asked without a count, as an older script does: the text, every time.
        let answer = ask(&helper, true, &get("/clipboard", ""));
        assert!(answer.starts_with("HTTP/1.1 200") && answer.ends_with("\r\n\r\nfirst"));
        let count = change_of(&answer);
        // Nothing new: told so at once, or after the wait.
        let same = ask(&helper, true, &get("/clipboard", &format!("X-Since: {count}\r\n")));
        assert!(same.starts_with("HTTP/1.1 204") && change_of(&same) == count, "{same}");
        let before = Instant::now();
        let waited = ask(&helper, true, &get("/clipboard", &format!("X-Since: {count}\r\nX-Wait: 1\r\n")));
        assert!(waited.starts_with("HTTP/1.1 204") && before.elapsed() >= Duration::from_millis(900));
        // A copy while it waits ends the wait.
        let copier = kept.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            copier.set(b"second, and longer");
        });
        let before = Instant::now();
        let woken = ask(&helper, true, &get("/clipboard", &format!("X-Since: {count}\r\nX-Wait: 20\r\n")));
        assert!(woken.ends_with("\r\n\r\nsecond, and longer"), "{woken}");
        assert!(before.elapsed() < Duration::from_secs(5), "it did not wait out the whole time");
        assert_ne!(change_of(&woken), count);
        // A wait is never longer than there is leave for, and the script that is waiting counts as running.
        assert!(helper.served.asked.lock().unwrap().is_some_and(|at| at.elapsed() < GONE));
    }

    #[test]
    fn the_mac_is_told_when_the_guest_sets_its_clipboard() {
        let kept = Kept::default();
        let helper = Helper::start(Ipv4Addr::new(10, 0, 2, 2), Box::new(kept.clone()), std::env::temp_dir()).unwrap();
        let post =
            |text: &str| format!("POST /clipboard HTTP/1.1\r\n{HEAD}Content-Length: {}\r\n\r\n{text}", text.len());
        let answer = ask(&helper, true, &post("one"));
        assert!(answer.starts_with("HTTP/1.1 200") && change_of(&answer) == 3, "{answer}");
        ask(&helper, true, &post("and two"));
        // Every time is in the log; the Mac is shown one now and then.
        let notices = kept.1.lock().unwrap().clone();
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert_eq!(notices[0].0, "notvm");
        assert!(notices[0].1.contains("clipboard"));
    }

    #[test]
    fn connections_and_requests_are_capped() {
        let helper =
            Helper::start(Ipv4Addr::new(10, 0, 2, 2), Box::new(Kept::default()), std::env::temp_dir()).unwrap();
        // The most there may be at once, each saying nothing.
        let idle: Vec<TcpStream> = (0..CONNECTIONS)
            .map(|_| {
                let stream = TcpStream::connect(helper.address()).unwrap();
                helper.admit(stream.local_addr().unwrap().port());
                stream
            })
            .collect();
        for _ in 0..100 {
            if helper.served.connections.load(Ordering::Acquire) == CONNECTIONS {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(ask(&helper, true, &get("/files", "")), "", "one more is turned away");
        drop(idle);
        // Past the most requests in a second, no answer is given but to say so.
        let mut told = false;
        for _ in 0..(REQUESTS_A_SECOND * 4) {
            // Some of these may find the connections of the first part not yet gone.
            if ask(&helper, true, &get("/files", "")).starts_with("HTTP/1.1 429") {
                told = true;
                break;
            }
        }
        assert!(told, "a flood is answered with 429");
    }

    #[test]
    fn the_zip_of_a_folder_nobody_confirms_is_removed() {
        let dir = std::env::temp_dir().join(format!("notvm-helper-expire-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let helper = Helper::start(Ipv4Addr::new(10, 0, 2, 2), Box::new(Kept::default()), dir.clone()).unwrap();
        // A folder whose zip was made, and a file that waits as long as it takes.
        let (zip, file) = (dir.join("folder.zip"), dir.join("file.txt"));
        fs::write(&zip, "PK").unwrap();
        fs::write(&file, "mine").unwrap();
        let waiting = |id, path: &PathBuf, folder| Waiting {
            id,
            path: path.clone(),
            name: "x".into(),
            folder,
            made: Instant::now(),
        };
        helper.served.waiting.lock().unwrap().extend([waiting(1, &zip, true), waiting(2, &file, false)]);
        // Not yet old: it stays. Old: it is no longer offered and the zip is gone; a file is the user's, and stays.
        helper.served.expire(Duration::from_secs(3600));
        assert!(zip.exists() && helper.served.waiting.lock().unwrap().len() == 2);
        helper.served.expire(Duration::ZERO);
        assert!(!zip.exists() && file.exists());
        assert_eq!(helper.served.waiting.lock().unwrap().len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn zips_of_runs_that_are_gone_are_swept_up_and_the_rest_left_alone() {
        let dir = std::env::temp_dir().join(format!("notvm-helper-stale-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // A process that has ended.
        let mut child = Command::new("/usr/bin/true").spawn().unwrap();
        let dead = child.id();
        child.wait().unwrap();
        let stale = dir.join(format!("notvm-{dead}-3.zip"));
        let ours = dir.join(format!("notvm-{}-3.zip", std::process::id()));
        let other = dir.join("notvm-notes.zip");
        let notzip = dir.join(format!("notvm-{dead}-3.txt"));
        for file in [&stale, &ours, &other, &notzip] {
            fs::write(file, "x").unwrap();
        }
        remove_stale_zips(&dir);
        assert!(!stale.exists());
        assert!(ours.exists() && other.exists() && notzip.exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_a_guest_may_send_in_a_run_is_limited() {
        let helper =
            Helper::start(Ipv4Addr::new(10, 0, 2, 2), Box::new(Kept::default()), std::env::temp_dir()).unwrap();
        let caps = helper.served.caps;
        assert_eq!(caps, Caps { file: 512 << 20, run: 2 << 30, files: 200 }, "what is documented");
        assert!(!helper.served.room_for(caps.file + 1));
        for _ in 0..4 {
            assert!(helper.served.room_for(caps.file));
        }
        assert!(!helper.served.room_for(1), "the run's share is used up");
    }

    #[test]
    fn the_number_of_files_a_run_may_send_is_limited_and_a_file_not_kept_gives_its_place_back() {
        let helper =
            Helper::start(Ipv4Addr::new(10, 0, 2, 2), Box::new(Kept::default()), std::env::temp_dir()).unwrap();
        for _ in 0..helper.served.caps.files {
            assert!(helper.served.room_for(1));
        }
        assert!(!helper.served.room_for(1), "200 files and no more");
        assert_eq!(helper.served.files.load(Ordering::Relaxed), 200, "a refusal takes no place");
        assert_eq!(helper.served.received.load(Ordering::Relaxed), 200);
    }

    #[test]
    fn the_caps_are_overridden_from_the_environment_and_zero_is_no_limit() {
        let from = |pairs: &'static [(&str, &str)]| {
            Caps::from_environment(move |name| pairs.iter().find(|(n, _)| *n == name).map(|(_, v)| v.to_string()))
        };
        assert_eq!(from(&[]), Caps::default());
        let caps = from(&[("NOTVM_DOWNLOAD_MAX_FILE_MIB", "10"), ("NOTVM_DOWNLOAD_MAX_RUN_MIB", " 20 ")]);
        assert_eq!((caps.file, caps.run, caps.files), (10 << 20, 20 << 20, 200));
        let caps = from(&[("NOTVM_DOWNLOAD_MAX_FILES", "5"), ("NOTVM_DOWNLOAD_MAX_FILE_MIB", "lots")]);
        assert_eq!((caps.file, caps.files), (512 << 20, 5), "what is not a number is ignored");
        let none = from(&[
            ("NOTVM_DOWNLOAD_MAX_FILE_MIB", "0"),
            ("NOTVM_DOWNLOAD_MAX_RUN_MIB", "0"),
            ("NOTVM_DOWNLOAD_MAX_FILES", "0"),
        ]);
        assert_eq!(none, Caps { file: u64::MAX, run: u64::MAX, files: usize::MAX });
        assert_eq!(from(&[("NOTVM_DOWNLOAD_MAX_RUN_MIB", "18446744073709551615")]).run, u64::MAX);
    }

    #[test]
    fn text_from_the_guest_is_plain_and_short_before_it_is_a_notification() {
        assert_eq!(plain("Update\u{7} ready\u{1b}[31m", 60), "Update ready[31m");
        // Right-to-left override, zero-width space, a line separator and a word joiner are gone.
        assert_eq!(plain("pay\u{202e}gnp.exe\u{200b}x\u{2028}y\u{2060}z", 60), "paygnp.exexyz");
        assert_eq!(plain("a \n\t  b", 60), "a b", "runs of white space are one space");
        assert_eq!(plain("  trimmed  ", 60), "trimmed");
        assert_eq!(plain(&"x".repeat(100), 10), format!("{}…", "x".repeat(10)));
        assert_eq!(plain(&"é".repeat(10), 10), "é".repeat(10), "counted in characters, not bytes");
        assert_eq!(plain("\u{7}\u{200f}", 10), "");
    }

    #[test]
    fn a_kept_file_is_marked_as_downloaded_and_a_file_that_cannot_be_is_said_so() {
        let dir = std::env::temp_dir().join(format!("notvm-quarantine-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = keep(&dir, "page.html", &mut &b"hello"[..], 5).unwrap();
        let mut value = [0u8; 128];
        let name = c"com.apple.quarantine";
        let path_c = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        // SAFETY: a C string path and name, and a buffer of the length given.
        let n = unsafe { libc::getxattr(path_c.as_ptr(), name.as_ptr(), value.as_mut_ptr().cast(), value.len(), 0, 0) };
        assert!(n > 0, "the quarantine attribute is on the file: {}", io::Error::last_os_error());
        assert!(String::from_utf8_lossy(&value[..n as usize]).starts_with("0083;"));
        // A file the attribute cannot be put on (a device) is an error with the reason, not a pass.
        let said = quarantine(&File::open("/dev/null").unwrap());
        assert!(said.is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// The Linux script, run for real against this server with a clipboard of files in place of the desktop's: the
    /// text goes both ways, the Mac's arrives as it is copied, and the helper stops when told to.
    #[test]
    fn the_linux_script_shares_the_clipboard_both_ways() {
        use std::os::unix::fs::PermissionsExt;
        let kept = Kept::default();
        kept.set(b"from the Mac");
        let (dir, script) = scripts::scratch("run", scripts::LINUX, "helper.sh");
        let from_guest = dir.join("from guest");
        fs::create_dir_all(&from_guest).unwrap();
        let helper = Helper::start(Ipv4Addr::new(10, 0, 2, 2), Box::new(kept.clone()), from_guest.clone()).unwrap();
        helper.admit_everyone();
        let (bin, clip) = (dir.join("bin"), dir.join("clipboard"));
        fs::create_dir_all(&bin).unwrap();
        // `curl` that finds the gateway where this server is, and a stand-in for xclip.
        let profile = dir.join("profile");
        fs::write(&profile, "balanced\n").unwrap();
        let tools = [
            (
                "powerprofilesctl",
                format!("#!/bin/sh\ncase $1 in\nget) cat '{0}' ;;\nset) echo \"$2\" >'{0}' ;;\nesac\n", profile.display()),
            ),
            (
                "curl",
                format!(
                    "#!/bin/sh\nprintf '%s\\n' \"$*\" >>\"$FAKE_ASKED\"\nexec /usr/bin/curl --connect-to 10.0.2.2:81:127.0.0.1:{} \"$@\"\n",
                    helper.address().port()
                ),
            ),
            // No folders set up: the real one then answers with the home folder. And GNU's `stat`, which a Mac's is not.
            ("xdg-user-dir", "#!/bin/sh\nprintf '%s\\n' \"$HOME\"\n".to_string()),
            ("stat", "#!/bin/sh\necho 0\n".to_string()),
            // A desktop that shows one notification and then stays quiet.
            (
                "dbus-monitor",
                "#!/bin/sh\necho $$ >\"$FAKE_MONITOR\"\necho 'method call member=Notify'\nfor word in app icon Update 'Three packages'; do printf '   string \"%s\"\\n' \"$word\"; done\nexec sleep 60\n"
                    .to_string(),
            ),
            (
                "xclip",
                "#!/bin/sh\ncase \" $* \" in\n*\" -i \"*) cat >\"$FAKE_CLIPBOARD.new\" && mv \"$FAKE_CLIPBOARD.new\" \"$FAKE_CLIPBOARD\"; sleep 2 ;;\n*TARGETS*) exit 1 ;;\n*) while [ -e \"$FAKE_HUNG\" ]; do : >\"$FAKE_HUNG.seen\"; sleep 0.1; done; cat \"$FAKE_CLIPBOARD\" 2>/dev/null ;;\nesac\n"
                    .to_string(),
            ),
        ];
        for (name, text) in tools {
            fs::write(bin.join(name), text).unwrap();
            fs::set_permissions(bin.join(name), fs::Permissions::from_mode(0o755)).unwrap();
        }
        /// Stops the helper however the test ends: one that failed would otherwise leave it running.
        struct Stopped(std::process::Child, std::path::PathBuf);
        impl Drop for Stopped {
            fn drop(&mut self) {
                // The stand-in that hangs would otherwise keep the script from ending.
                let _ = fs::remove_file(&self.1);
                if matches!(self.0.try_wait(), Ok(None)) {
                    // SAFETY: a signal to the child, which is ours and has not been waited for.
                    unsafe { libc::kill(self.0.id() as i32, libc::SIGTERM) };
                    let _ = self.0.wait();
                }
            }
        }
        let child = Command::new("/bin/sh")
            .arg(&script)
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("HOME", dir.join("home"))
            .env("TMPDIR", &dir)
            .env("DISPLAY", ":0")
            .env("FAKE_CLIPBOARD", &clip)
            .env("FAKE_HUNG", dir.join("hung"))
            .env("FAKE_ASKED", dir.join("asked"))
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("XDG_RUNTIME_DIR")
            .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
            .env("FAKE_MONITOR", dir.join("monitor"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut child = Stopped(child, dir.join("hung"));
        // Every step takes a dozen programs or more, which a busy Mac can be slow to start: waited for as long as that
        // may take, not as long as it should.
        let until = |what: &str, done: &dyn Fn() -> bool| {
            let began = Instant::now();
            while began.elapsed() < Duration::from_secs(60) {
                if done() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            panic!("{what}");
        };
        let here = || fs::read_to_string(&clip).unwrap_or_default();
        until("the Mac's text reaches the guest", &|| here() == "from the Mac");
        // A copy on the Mac arrives without waiting for a poll: the script has its request held from the count it was
        // last told, which `a_change_of_the_clipboard_is_waited_for_and_told_at_once` shows to be answered at once.
        let held_from = |count: usize| {
            let asked = fs::read_to_string(dir.join("asked")).unwrap_or_default();
            asked.lines().any(|a| a.contains(&format!("X-Since: {count} -H X-Wait: 25")))
        };
        until("the script asks to be told of a copy", &|| held_from("from the Mac".len()));
        // What the script has put in the guest is not taken for a copy made there, though the stand-in is slow to
        // return: sent back, it would take the place of whatever the Mac had copied since.
        let set = || kept.3.load(Ordering::SeqCst);
        assert_eq!(set(), 1, "the Mac's text came back from the guest");
        kept.set(b"copied later on the Mac");
        until("the Mac's next copy reaches the guest", &|| here() == "copied later on the Mac");
        until("and it asks again from there", &|| held_from("copied later on the Mac".len()));
        assert_eq!(set(), 2, "the Mac's text came back from the guest");
        // And a copy in the guest reaches the Mac.
        fs::write(&clip, "typed in the guest").unwrap();
        until("the guest's text reaches the Mac", &|| kept.get() == b"typed in the guest");
        // A program in the guest that does not answer when asked for its text keeps none of the Mac's from arriving.
        fs::write(dir.join("hung"), "").unwrap();
        until("the script is asking the program that hangs", &|| dir.join("hung.seen").exists());
        kept.set(b"copied past a program that hangs");
        until("the Mac's text arrives all the same", &|| here() == "copied past a program that hangs");
        fs::remove_file(dir.join("hung")).unwrap();
        // A file and a folder given to the guest arrive in its Downloads, names with spaces as they are.
        fs::create_dir_all(dir.join("a folder")).unwrap();
        fs::write(dir.join("a folder/inner.txt"), "inner").unwrap();
        fs::write(dir.join("dropped file.txt"), "dropped").unwrap();
        helper.give(&dir.join("dropped file.txt")).unwrap();
        helper.give(&dir.join("a folder")).unwrap();
        let downloads = dir.join("home/Downloads");
        until("the dropped file arrives", &|| {
            fs::read_to_string(downloads.join("dropped file.txt")).is_ok_and(|t| t == "dropped")
        });
        until("the dropped folder arrives", &|| {
            fs::read_to_string(downloads.join("a folder/inner.txt")).is_ok_and(|t| t == "inner")
        });
        // And one put in the "To Mac" folder comes to the Mac.
        fs::write(dir.join("home/Desktop/To Mac/for the Mac.txt"), "sent").unwrap();
        until("the guest's file reaches the Mac", &|| {
            fs::read_to_string(from_guest.join("for the Mac.txt")).is_ok_and(|t| t == "sent")
        });
        until("the guest's notification shows on the Mac", &|| {
            kept.1.lock().unwrap().contains(&("From the machine: Update".to_string(), "Three packages".to_string()))
        });
        // Low Power Mode on the Mac is power-saver in the guest, and leaving it puts the guest's own profile back.
        let profiled = || fs::read_to_string(&profile).unwrap_or_default().trim().to_string();
        assert_eq!(profiled(), "balanced");
        kept.2.store(true, Ordering::Relaxed);
        until("the guest saves power when the Mac does", &|| profiled() == "power-saver");
        kept.2.store(false, Ordering::Relaxed);
        until("the guest's own profile comes back", &|| profiled() == "balanced");
        // A helper that is stopped while saving does not leave the guest saving.
        kept.2.store(true, Ordering::Relaxed);
        until("the guest saves power again", &|| profiled() == "power-saver");
        let monitor: i32 = fs::read_to_string(dir.join("monitor")).unwrap().trim().parse().unwrap();
        // The helper that is running keeps a second from running, and stops when it is told to.
        let second = Command::new("/bin/sh").arg(&script).env("HOME", dir.join("home")).env("TMPDIR", &dir).output();
        assert!(scripts::said(&second.unwrap()).contains("already running"));
        // SAFETY: a signal to the child, which is ours.
        unsafe { libc::kill(child.0.id() as i32, libc::SIGTERM) };
        let ended = child.0.wait().unwrap();
        assert!(ended.success(), "{ended:?}");
        assert_eq!(profiled(), "balanced", "stopping puts the profile back");
        assert!(!dir.join(format!("notvm-helper-{}", unsafe { libc::getuid() })).exists(), "the lock is released");
        // SAFETY: signal 0 only asks whether the process is there.
        until("what watched the notifications stops too", &|| unsafe { libc::kill(monitor, 0) } != 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// The Linux script running against this server until the test ends, with stand-ins for the desktop's programs.
    /// `asked` in its folder lists what it asked the server, one request a line.
    struct Script {
        child: std::process::Child,
        dir: PathBuf,
        // Held so that the server runs as long as the script.
        _helper: Helper,
    }

    impl Drop for Script {
        fn drop(&mut self) {
            // SAFETY: a signal to the child, which is ours and has not been waited for.
            unsafe { libc::kill(self.child.id() as i32, libc::SIGTERM) };
            let _ = self.child.wait();
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn run_script(name: &str, board: Box<dyn Board>, tools: &[(&str, &str)], desktop: (&str, &str)) -> Script {
        use std::os::unix::fs::PermissionsExt;
        let (dir, script) = scripts::scratch(name, scripts::LINUX, "helper.sh");
        let helper = Helper::start(Ipv4Addr::new(10, 0, 2, 2), board, dir.clone()).unwrap();
        helper.admit_everyone();
        let bin = dir.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let curl = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >>\"$FAKE/asked\"\nexec /usr/bin/curl --connect-to 10.0.2.2:81:127.0.0.1:{} \"$@\"\n",
            helper.address().port()
        );
        let home = ("xdg-user-dir", "#!/bin/sh\nprintf '%s\\n' \"$HOME\"\n");
        for (name, text) in tools.iter().copied().chain([("curl", curl.as_str()), home]) {
            fs::write(bin.join(name), text).unwrap();
            fs::set_permissions(bin.join(name), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let child = Command::new("/bin/sh")
            .arg(&script)
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("HOME", dir.join("home"))
            .env("TMPDIR", &dir)
            .env("FAKE", &dir)
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("XDG_RUNTIME_DIR")
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env(desktop.0, desktop.1)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Script { child, dir, _helper: helper }
    }

    /// Wait until `file` has `lines` lines.
    fn wait_for_lines(file: &Path, lines: usize) {
        let began = Instant::now();
        while fs::read_to_string(file).unwrap_or_default().lines().count() < lines {
            assert!(began.elapsed() < Duration::from_secs(60), "{}", file.display());
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// A Mac clipboard that holds a picture and no text.
    struct Picture;

    impl Board for Picture {
        fn get(&self) -> Vec<u8> {
            Vec::new()
        }
        fn set(&self, _text: &[u8]) {}
        fn change(&self) -> i64 {
            1
        }
        fn image(&self) -> Option<Vec<u8>> {
            Some(b"\x89PNG\r\n\x1a\nfrom the Mac".to_vec())
        }
    }

    #[test]
    fn a_picture_from_the_mac_is_not_sent_back_as_text_by_wl_clipboard() {
        // wl-clipboard as it is: with no type asked for and no text on offer, `wl-paste` gives whatever there is.
        let tools = [
            (
                "wl-copy",
                "#!/bin/sh\nprintf %s \"${2:-text/plain}\" >\"$FAKE/type\"\ncat >\"$FAKE/clip\"\n",
            ),
            (
                "wl-paste",
                "#!/bin/sh\necho \"$*\" >>\"$FAKE/pasted\"\nhas=$(cat \"$FAKE/type\" 2>/dev/null)\ncase \"$*\" in\n*--list-types*) echo \"$has\" ;;\n*'--type text'*) case $has in text/*) cat \"$FAKE/clip\" ;; *) exit 1 ;; esac ;;\n*) cat \"$FAKE/clip\" ;;\nesac\n",
            ),
        ];
        let script = run_script("wayland", Box::new(Picture), &tools, ("WAYLAND_DISPLAY", "wayland-0"));
        // Several turns after the picture was put there: each reads the text once.
        wait_for_lines(&script.dir.join("pasted"), 12);
        assert_eq!(fs::read(script.dir.join("clip")).unwrap(), Picture.image().unwrap());
        let asked = fs::read_to_string(script.dir.join("asked")).unwrap();
        assert!(!asked.lines().any(|a| a.contains("--data-binary") && a.ends_with("/clipboard")), "{asked}");
    }

    #[test]
    fn text_that_cannot_be_put_in_the_guest_leaves_the_macs_clipboard_alone() {
        // An xclip that keeps what it has and refuses anything new, as KDE's clipboard does with a long text.
        let tools = [(
            "xclip",
            "#!/bin/sh\ncase \" $* \" in\n*\" -i \"*) cat >/dev/null; echo >>\"$FAKE/refused\"; exit 1 ;;\n*TARGETS*) exit 1 ;;\n*) echo >>\"$FAKE/read\"; printf 'old guest text' ;;\nesac\n",
        )];
        let kept = Kept::default();
        kept.set(b"copied on the Mac");
        let script = run_script("refused", Box::new(kept.clone()), &tools, ("DISPLAY", ":0"));
        wait_for_lines(&script.dir.join("refused"), 1);
        // Several turns after that.
        let read = fs::read_to_string(script.dir.join("read")).unwrap().lines().count();
        wait_for_lines(&script.dir.join("read"), read + 3);
        assert_eq!(String::from_utf8(kept.get()).unwrap(), "copied on the Mac");
    }

    #[test]
    fn the_guests_notifications_show_now_and_then() {
        let kept = Kept::default();
        let helper = Helper::start(Ipv4Addr::new(10, 0, 2, 2), Box::new(kept.clone()), std::env::temp_dir()).unwrap();
        let post = |text: &str| {
            format!(
                "POST /notify HTTP/1.1\r\nHost: 10.0.2.2:81\r\nX-Notvm: 1\r\nContent-Length: {}\r\n\r\n{text}",
                text.len()
            )
        };
        assert!(ask(&helper, true, &post("Update\nThree packages\u{7}")).starts_with("HTTP/1.1 200"));
        // Too soon after the last one: a guest cannot bury the Mac in them.
        assert!(ask(&helper, true, &post("Again\nand again")).starts_with("HTTP/1.1 429"));
        let page = post("x\ny").replace("X-Notvm: 1\r\n", "");
        assert!(ask(&helper, true, &page).starts_with("HTTP/1.1 403"));
        assert_eq!(
            *kept.1.lock().unwrap(),
            [("From the machine: Update".to_string(), "Three packages".to_string())],
            "the Mac says where it came from, and the control character is gone"
        );
    }

    fn ask(clipboard: &Helper, admitted: bool, request: &str) -> String {
        let mut stream = TcpStream::connect(clipboard.address()).unwrap();
        if admitted {
            clipboard.admit(stream.local_addr().unwrap().port());
        }
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer);
        answer
    }

    #[test]
    fn only_the_guest_and_not_its_web_pages_reads_and_sets_the_clipboard() {
        let kept = Kept::default();
        kept.set("from the Mac ✓".as_bytes());
        let clipboard =
            Helper::start(Ipv4Addr::new(10, 0, 2, 2), Box::new(kept.clone()), std::env::temp_dir()).unwrap();
        let get = "GET /clipboard HTTP/1.1\r\nHost: 10.0.2.2:81\r\nX-Notvm: 1\r\n\r\n";
        assert!(ask(&clipboard, true, get).ends_with("\r\n\r\nfrom the Mac ✓"));
        assert_eq!(ask(&clipboard, false, get), "");
        let post = "POST /clipboard HTTP/1.1\r\nHost: 10.0.2.2:81\r\nX-Notvm: 1\r\nContent-Length: 4\r\n\r\nback";
        assert!(ask(&clipboard, true, post).starts_with("HTTP/1.1 200"));
        assert_eq!(kept.get(), b"back");
        // A web page can send this much without asking leave.
        let page = "POST /clipboard HTTP/1.1\r\nHost: 10.0.2.2:81\r\nContent-Length: 4\r\n\r\nevil";
        assert!(ask(&clipboard, true, page).starts_with("HTTP/1.1 403"));
        let renamed = "GET /clipboard HTTP/1.1\r\nHost: evil.example:81\r\nX-Notvm: 1\r\n\r\n";
        assert!(ask(&clipboard, true, renamed).starts_with("HTTP/1.1 403"));
        assert_eq!(kept.get(), b"back");
        // What is not text is refused, and leaves what the Mac has copied.
        let mut stream = TcpStream::connect(clipboard.address()).unwrap();
        clipboard.admit(stream.local_addr().unwrap().port());
        stream.write_all(post.replace("back", "").as_bytes()).unwrap();
        stream.write_all(b"\x89PNG").unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 415"), "{answer}");
        assert_eq!(kept.get(), b"back");
        let script = ask(&clipboard, true, "GET /linux.sh HTTP/1.1\r\nHost: 10.0.2.2:81\r\n\r\n");
        assert!(script.contains("base=http://10.0.2.2:81\n"));
    }

    #[test]
    fn files_go_both_ways_and_never_over_another() {
        let dir = std::env::temp_dir().join(format!("notvm-helper-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("downloads")).unwrap();
        fs::write(dir.join("to the guest.txt"), "contents").unwrap();
        let helper =
            Helper::start(Ipv4Addr::new(10, 0, 2, 2), Box::new(Kept::default()), dir.join("downloads")).unwrap();
        let get = |target: &str| format!("GET {target} HTTP/1.1\r\nHost: 10.0.2.2:81\r\nX-Notvm: 1\r\n\r\n");
        assert!(helper.give(&dir.join("to the guest.txt")).unwrap().contains("run the helper"));
        assert!(ask(&helper, true, &get("/files")).ends_with("\r\n\r\n1\t8\tto the guest.txt\n"));
        assert!(helper.give(&dir.join("to the guest.txt")).unwrap().starts_with("Sending"));
        assert!(ask(&helper, true, &get("/files/1")).ends_with("\r\n\r\ncontents"));
        assert!(ask(&helper, true, &get("/files/9")).starts_with("HTTP/1.1 404"));
        let done = "POST /done/1 HTTP/1.1\r\nHost: 10.0.2.2:81\r\nX-Notvm: 1\r\nContent-Length: 0\r\n\r\n";
        ask(&helper, true, done);
        assert!(ask(&helper, true, &get("/files")).ends_with("\r\n\r\n2\t8\tto the guest.txt\n"));
        // "../.x" in hexadecimal: it stays in the folder and is not hidden.
        let put = "PUT /send HTTP/1.1\r\nHost: 10.0.2.2:81\r\nX-Notvm: 1\r\nX-Name-Hex: 2e2e2f2e78\r\n\
                   Content-Length: 4\r\n\r\nback";
        assert!(ask(&helper, true, put).starts_with("HTTP/1.1 200"));
        assert!(ask(&helper, true, put).starts_with("HTTP/1.1 200"));
        assert_eq!(fs::read(dir.join("downloads/_.x")).unwrap(), b"back");
        assert_eq!(fs::read(dir.join("downloads/_ 2.x")).unwrap(), b"back");
        let page = put.replace("X-Notvm: 1\r\n", "");
        assert!(ask(&helper, true, &page).starts_with("HTTP/1.1 403"));
        let huge = put.replace("Content-Length: 4", "Content-Length: 99999999999");
        assert!(ask(&helper, true, &huge).starts_with("HTTP/1.1 413"));
        assert_eq!(fs::read_dir(dir.join("downloads")).unwrap().count(), 2);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_folder_goes_as_a_zip_that_is_gone_once_sent() {
        let dir = std::env::temp_dir().join(format!("notvm-helper-folder-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("Photos/2026")).unwrap();
        fs::write(dir.join("Photos/2026/a.txt"), "inside").unwrap();
        let helper = Helper::start(Ipv4Addr::new(10, 0, 2, 2), Box::new(Kept::default()), dir.clone()).unwrap();
        let get = |target: &str| format!("GET {target} HTTP/1.1\r\nHost: 10.0.2.2:81\r\nX-Notvm: 1\r\n\r\n");
        assert!(helper.give(&dir.join("Photos")).unwrap().starts_with("Compressing Photos"));
        let mut list = String::new();
        for _ in 0..100 {
            list = ask(&helper, true, &get("/files"));
            if list.ends_with("\tPhotos\tfolder\n") {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(list.ends_with("\tPhotos\tfolder\n"), "{list}");
        let id = list.rsplit("\r\n\r\n").next().unwrap().split('\t').next().unwrap().to_string();
        let mut stream = TcpStream::connect(helper.address()).unwrap();
        helper.admit(stream.local_addr().unwrap().port());
        stream.write_all(get(&format!("/files/{id}")).as_bytes()).unwrap();
        let mut zip = Vec::new();
        stream.read_to_end(&mut zip).unwrap();
        let zip = String::from_utf8_lossy(&zip);
        assert!(zip.contains("2026/a.txt") && zip.contains("PK"), "a zip of what is in the folder");
        let zips = || {
            fs::read_dir(std::env::temp_dir())
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with(&format!("notvm-{}-{id}.", std::process::id())))
                .count()
        };
        assert_eq!(zips(), 1);
        let done = format!("POST /done/{id} HTTP/1.1\r\nHost: 10.0.2.2:81\r\nX-Notvm: 1\r\nContent-Length: 0\r\n\r\n");
        ask(&helper, true, &done);
        assert_eq!(zips(), 0);
        assert!(dir.join("Photos/2026/a.txt").exists(), "the folder itself stays");
        fs::remove_dir_all(&dir).unwrap();
    }
}
