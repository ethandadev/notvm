//! The helper: the clipboard and files, shared with a guest that runs a small script for it. A web server on the gateway
//! hands out the script, the Mac's clipboard text and the files dropped on the machine's window, and takes back text
//! and files. Nothing here is on unless the user asked for it.
//!
//! Anything in the guest can then read what the Mac has copied, and put files in the Mac's Downloads folder (never over
//! another file, and marked as downloaded, so that macOS asks before running one). A page in the guest's browser can do
//! neither: it may not set the header asked for without the server's leave, which is never given, and a name that only
//! resolves to the gateway is not the address asked for in `Host`.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The gateway's port the server is found at.
pub const PORT: u16 = 81;
/// The most text that moves either way.
const MOST: u64 = 1 << 20;
/// The largest picture that moves either way.
const MOST_IMAGE: u64 = 32 << 20;
/// The most one file may hold, and all files of a run together, on their way to the Mac.
const MOST_FILE: u64 = 4 << 30;
const MOST_ALL: u64 = 16 << 30;
/// How long without asking before the script is taken not to be running.
const GONE: Duration = Duration::from_secs(10);
/// The most a notification may say, and how often the guest may show one on the Mac.
const MOST_NOTICE: u64 = 4096;
/// The most connections served at once: each has a thread, and the guest may open as many as it likes.
const CONNECTIONS: usize = 32;
const NOTICE_EVERY: Duration = Duration::from_secs(2);

/// The Mac's clipboard and notifications, or in tests something standing in for them.
pub trait Board: Send + Sync {
    fn get(&self) -> Vec<u8>;
    fn set(&self, text: &[u8]);
    /// Show a notification that the guest showed.
    fn notify(&self, _title: &str, _body: &str) {}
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

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {}

    /// NSBitmapImageFileTypePNG.
    const PNG: usize = 4;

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
        // SAFETY: a property of the pasteboard.
        autoreleasepool(|_| unsafe { msg_send![board(), changeCount] })
    }

    pub fn image() -> Option<Vec<u8>> {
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

/// `pbpaste` and `pbcopy`. `NOTVM_PBOARD=find` has them use that pasteboard, for trying this out without touching
/// what is on the clipboard.
pub struct Pasteboard;

impl Pasteboard {
    fn command(program: &str) -> Command {
        let mut command = Command::new(program);
        // Or anything but ASCII is mangled.
        command.env("LC_CTYPE", "UTF-8");
        if let Ok(board) = std::env::var("NOTVM_PBOARD") {
            command.args(["-pboard", &board]);
        }
        command
    }
}

impl Board for Pasteboard {
    fn get(&self) -> Vec<u8> {
        let out = Pasteboard::command("/usr/bin/pbpaste").output();
        out.map(|o| o.stdout).unwrap_or_default()
    }

    fn set(&self, text: &[u8]) {
        let Ok(mut child) = Pasteboard::command("/usr/bin/pbcopy").stdin(Stdio::piped()).spawn() else { return };
        if let Some(mut input) = child.stdin.take() {
            let _ = input.write_all(text);
        }
        let _ = child.wait();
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
    /// How many connections are being served.
    connections: AtomicUsize,
}

struct Waiting {
    id: u64,
    path: PathBuf,
    name: String,
    /// A folder, sent as a zip of what is in it that the guest unpacks. The zip is ours, and goes once sent.
    folder: bool,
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
            waiting: Mutex::default(),
            next: AtomicU64::new(1),
            asked: Mutex::default(),
            noticed: Mutex::default(),
            downloads,
            received: AtomicU64::new(0),
            connections: AtomicUsize::new(0),
        });
        let all = served.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                // Past the most, the connection is closed, which a client that wants one tries again.
                if all.connections.fetch_add(1, Ordering::AcqRel) >= CONNECTIONS {
                    all.connections.fetch_sub(1, Ordering::AcqRel);
                    continue;
                }
                let served = all.clone();
                let started = std::thread::Builder::new().name("helper".into()).spawn(move || {
                    let port = stream.peer_addr().map(|a| a.port());
                    let _ = served.answer(stream);
                    if let Ok(port) = port {
                        served.ours.lock().unwrap().remove(&port);
                    }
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
                    Ok(status) if status.success() => {
                        served.waiting.lock().unwrap().push(Waiting { id, path: zip, name: shown, folder: true })
                    }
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
        });
        let running = self.served.asked.lock().unwrap().is_some_and(|at| at.elapsed() < GONE);
        Ok(if running {
            format!("Sending {name} to the machine's Downloads")
        } else {
            format!("{name} is waiting: run the helper script in the machine")
        })
    }

    /// Answer the connection made from `port` of the loopback address.
    pub fn admit(&self, port: u16) {
        self.served.ours.lock().unwrap().insert(port);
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
        if !self.ours.lock().unwrap().contains(&port) {
            return Ok(());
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
                ("GET", "/clipboard") => {
                    let mut text = self.board.get();
                    text.truncate(MOST as usize);
                    ("200 OK", text)
                }
                ("POST", "/clipboard") => match length {
                    Some(length) if length <= MOST => {
                        if expects {
                            stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
                        }
                        from.get_mut().set_limit(length);
                        let mut text = vec![0; length as usize];
                        from.read_exact(&mut text)?;
                        self.board.set(&text);
                        ("200 OK", Vec::new())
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
                            let clean = |t: &str| t.chars().filter(|c| !c.is_control()).collect::<String>();
                            self.board.notify(&clean(title), &clean(body));
                            ("200 OK", Vec::new())
                        }
                    }
                    _ => ("413 Content Too Large", Vec::new()),
                },
                // One line a file: its number, its size and its name, with tabs between, and "folder" after a folder.
                ("GET", "/files") => {
                    *self.asked.lock().unwrap() = Some(Instant::now());
                    let mut list = String::new();
                    for file in self.waiting.lock().unwrap().iter() {
                        let size = fs::metadata(&file.path).map_or(0, |m| m.len());
                        let kind = if file.folder { "\tfolder" } else { "" };
                        list.push_str(&format!("{}\t{size}\t{}{kind}\n", file.id, file.name));
                    }
                    ("200 OK", list.into_bytes())
                }
                ("GET", _) if target.starts_with("/files/") => {
                    let path = self.waiting(target).map(|i| self.waiting.lock().unwrap()[i].path.clone());
                    match path.and_then(|p| File::open(p).ok()) {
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
    /// Where in the list the file that `/files/<number>` asks for is.
    fn waiting(&self, target: &str) -> Option<usize> {
        let id = target.strip_prefix("/files/")?.parse::<u64>().ok()?;
        self.waiting.lock().unwrap().iter().position(|f| f.id == id)
    }

    /// Whether one more file of this size is within what a guest may send, which it then counts as.
    fn room_for(&self, length: u64) -> bool {
        length <= MOST_FILE && self.received.fetch_add(length, Ordering::Relaxed) + length <= MOST_ALL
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
    quarantine(&path);
    let written = io::copy(&mut from.take(length), &mut file);
    match written {
        Ok(n) if n == length => Ok(path),
        other => {
            let _ = fs::remove_file(&path);
            Err(other.err().unwrap_or_else(|| io::ErrorKind::UnexpectedEof.into()))
        }
    }
}

/// Mark a file as having been downloaded, so that macOS checks it before running it.
fn quarantine(path: &Path) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_secs());
    let _ = Command::new("/usr/bin/xattr")
        .args(["-w", "com.apple.quarantine", &format!("0083;{now:x};notvm;")])
        .arg(path)
        .status();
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
mod tests {
    use super::*;

    #[derive(Clone, Default)]
    struct Kept(Arc<Mutex<Vec<u8>>>, Arc<Mutex<Vec<(String, String)>>>);

    impl Board for Kept {
        fn get(&self) -> Vec<u8> {
            self.0.lock().unwrap().clone()
        }
        fn set(&self, text: &[u8]) {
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
        assert_eq!(*kept.1.lock().unwrap(), [("Update".to_string(), "Three packages".to_string())]);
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
