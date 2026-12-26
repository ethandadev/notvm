//! A folder of the host's, served to the guest over its own network as a web folder (WebDAV). Windows, Linux, BSD
//! and macOS can all open one with what they come with, so it needs no driver and nothing that says "virtual".
//!
//! It listens on the loopback address, and answers only connections the NAT says are its own, so that no other
//! program on the host can use it to get at the folder. Nothing outside the folder is reached, by name or by link:
//! every file is opened by the folder's descriptor (see [`crate::folder`]).

use crate::folder::{self, Folder, Place, Refused, Stat};
use std::collections::HashSet;
use std::ffi::{CString, OsStr};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The longest request head, and the most headers, that are read.
const MAX_HEAD: u64 = 32 << 10;
/// The longest body of a request that is only looked at, not stored.
const MAX_XML: u64 = 1 << 20;
/// How long a connection may say nothing.
const IDLE: Duration = Duration::from_secs(300);
/// The most connections served at once: each has a thread, and the guest may open as many as it likes.
const CONNECTIONS: usize = 64;

struct Share {
    folder: Folder,
    writable: bool,
    /// The source ports of connections the NAT has made here.
    ours: Mutex<HashSet<u16>>,
    locks: AtomicU64,
    /// How many connections are being served.
    connections: AtomicUsize,
}

/// The server of one shared folder.
#[derive(Clone)]
pub struct Dav {
    share: Arc<Share>,
    address: SocketAddr,
}

struct Request {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// The body of a request, however its length is told.
pub(crate) enum Body<'a> {
    Sized(io::Take<&'a mut BufReader<TcpStream>>),
    Chunked { from: &'a mut BufReader<TcpStream>, left: u64, done: bool },
}

impl Read for Body<'_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        match self {
            Body::Sized(r) => {
                let n = r.read(into)?;
                if n == 0 && r.limit() != 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                Ok(n)
            }
            Body::Chunked { from, left, done } => {
                if *done || into.is_empty() {
                    return Ok(0);
                }
                if *left == 0 {
                    let size = line(from, 1024)?;
                    let size = size.split(';').next().unwrap_or("").trim();
                    *left = u64::from_str_radix(size, 16).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
                    if *left == 0 {
                        // Trailers, up to the empty line.
                        while !line(from, 1024)?.is_empty() {}
                        *done = true;
                        return Ok(0);
                    }
                }
                let most = into.len().min(usize::try_from(*left).unwrap_or(usize::MAX));
                let n = from.read(&mut into[..most])?;
                if n == 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                *left -= n as u64;
                if *left == 0 {
                    line(from, 2)?;
                }
                Ok(n)
            }
        }
    }
}

/// One line, without its end.
pub(crate) fn line(from: &mut impl BufRead, most: u64) -> io::Result<String> {
    let mut text = Vec::new();
    from.take(most + 2).read_until(b'\n', &mut text)?;
    if text.last() != Some(&b'\n') {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    while matches!(text.last(), Some(b'\n' | b'\r')) {
        text.pop();
    }
    String::from_utf8(text).map_err(|_| io::ErrorKind::InvalidData.into())
}

/// What `%xx` stands for, or `None` for a path that is not text.
fn decode(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let coded = (bytes[at] == b'%')
            .then(|| bytes.get(at + 1..at + 3))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match coded {
            Some(b) => (out.push(b), at += 3),
            None => (out.push(bytes[at]), at += 1),
        };
    }
    String::from_utf8(out).ok().filter(|s| !s.contains('\0'))
}

fn encode(path: &str) -> String {
    path.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Year, month and day of the day `days` after 1 January 1970.
fn date(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let era = z / 146_097;
    let day_of_era = z % 146_097;
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (year_of_era + era * 400 + u64::from(month <= 2), month, day)
}

/// A time as HTTP writes it: `Thu, 01 Jan 1970 00:00:00 GMT`.
fn http_time(time: SystemTime) -> String {
    let seconds = time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let days = seconds / 86_400;
    let (year, month, day) = date(days);
    let week = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][(days % 7) as usize];
    let month =
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][month as usize - 1];
    let (h, m, s) = (seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);
    format!("{week}, {day:02} {month} {year} {h:02}:{m:02}:{s:02} GMT")
}

fn reply(to: &mut TcpStream, status: &str, headers: &[(&str, &str)], body: &[u8]) -> io::Result<()> {
    let mut head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n", body.len());
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    let mut out = head.into_bytes();
    out.extend_from_slice(body);
    to.write_all(&out)
}

impl Share {
    /// The path `target` names, from the folder. `None` for one that is not text or has a NUL in it.
    fn path(target: &str) -> Option<PathBuf> {
        // A whole address, as `Destination` headers have, or only its path.
        let path = match target.find("://") {
            Some(at) => target[at + 3..].find('/').map_or("/", |slash| &target[at + 3 + slash..]),
            None => target,
        };
        let path = decode(path.split(['?', '#']).next()?)?;
        Some(Path::new(path.trim_start_matches('/')).components().collect())
    }

    /// Where `path` leads, with a link at its end left as it is. A link that leads out of the folder, or nowhere, is
    /// refused wherever it is.
    fn find(&self, path: &Path) -> Result<Place, Refused> {
        let place = self.folder.walk(path, false)?;
        if place.stat().is_ok_and(|about| about.is_link()) && self.followed(path).is_none() {
            return Err(Refused::Outside);
        }
        Ok(place)
    }

    /// Where `path` leads through every link, and what is there.
    fn followed(&self, path: &Path) -> Option<(Place, Stat)> {
        let place = self.folder.walk(path, true).ok()?;
        let about = place.stat().ok()?;
        Some((place, about))
    }

    fn entry(&self, relative: &Path, about: &Stat) -> String {
        let text = relative.to_string_lossy();
        let mut href = encode(&format!("/{text}"));
        if about.is_dir() && !href.ends_with('/') {
            href.push('/');
        }
        let name = relative.file_name().map(|n| xml(&n.to_string_lossy())).unwrap_or_default();
        let modified = http_time(UNIX_EPOCH + Duration::from_secs(about.modified()));
        let kind = if about.is_dir() {
            "<D:resourcetype><D:collection/></D:resourcetype>".to_string()
        } else {
            format!("<D:resourcetype/><D:getcontentlength>{}</D:getcontentlength>", about.len())
        };
        format!(
            "<D:response><D:href>{href}</D:href><D:propstat><D:prop><D:displayname>{name}</D:displayname>{kind}\
             <D:getlastmodified>{modified}</D:getlastmodified><D:supportedlock><D:lockentry><D:lockscope>\
             <D:exclusive/></D:lockscope><D:locktype><D:write/></D:locktype></D:lockentry></D:supportedlock>\
             </D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>"
        )
    }

    fn list(&self, path: &Path, place: &Place, about: &Stat, children: bool) -> io::Result<String> {
        let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\">");
        out.push_str(&self.entry(path, about));
        if about.is_dir() && children {
            for child in folder::names(place.dir(), place.name())? {
                let at = path.join(OsStr::from_bytes(child.as_bytes()));
                // Links that lead out of the folder, or nowhere, are left out.
                if let Some((_, about)) = self.followed(&at) {
                    out.push_str(&self.entry(&at, &about));
                }
            }
        }
        out.push_str("</D:multistatus>");
        Ok(out)
    }

    fn answer(&self, request: &Request, body: &mut Body, out: &mut TcpStream) -> io::Result<()> {
        let method = request.method.as_str();
        if method == "OPTIONS" {
            let allow = "OPTIONS, GET, HEAD, PUT, DELETE, MKCOL, COPY, MOVE, PROPFIND, PROPPATCH, LOCK, UNLOCK";
            // Windows looks for the second before it will treat this as a folder.
            let headers = [("DAV", "1, 2"), ("MS-Author-Via", "DAV"), ("Allow", allow)];
            return reply(out, "200 OK", &headers, b"");
        }
        let changes = !matches!(method, "GET" | "HEAD" | "PROPFIND");
        if changes && !self.writable {
            return reply(out, "403 Forbidden", &[], b"");
        }
        let Some(path) = Share::path(&request.target) else { return reply(out, "403 Forbidden", &[], b"") };
        let place = match self.find(&path) {
            Ok(place) => place,
            Err(Refused::Outside) => return reply(out, "403 Forbidden", &[], b""),
            // A folder on the way is not there.
            Err(Refused::Missing) => {
                let status = match method {
                    "PUT" | "MKCOL" | "LOCK" => "409 Conflict",
                    "UNLOCK" => "204 No Content",
                    _ => "404 Not Found",
                };
                return reply(out, status, &[], b"");
            }
        };
        let missing = place.stat().is_err();
        match method {
            "PROPFIND" => {
                let Some((place, about)) = self.followed(&path) else { return reply(out, "404 Not Found", &[], b"") };
                let children = request.header("Depth") != Some("0");
                let list = self.list(&path, &place, &about, children)?;
                let kind = [("Content-Type", "application/xml; charset=utf-8")];
                reply(out, "207 Multi-Status", &kind, list.as_bytes())
            }
            "GET" | "HEAD" => self.send(request, &path, out),
            "PUT" => {
                if place.is_folder_itself() || self.followed(&path).is_some_and(|(_, about)| about.is_dir()) {
                    return reply(out, "409 Conflict", &[], b"");
                }
                // Under another name until it is whole, so that a broken transfer leaves the old file.
                let mut part = place.name().to_bytes().to_vec();
                part.extend(format!(".{}.{}.part", std::process::id(), PARTS.fetch_add(1, Ordering::Relaxed)).bytes());
                let part = CString::new(part)?;
                let written = folder::create_new(place.dir(), &part).and_then(|mut file| io::copy(body, &mut file));
                let named = written.and_then(|_| folder::rename(place.dir(), &part, place.dir(), place.name()));
                if let Err(e) = named {
                    let _ = folder::unlink(place.dir(), &part, false);
                    return Err(e);
                }
                reply(out, if missing { "201 Created" } else { "204 No Content" }, &[], b"")
            }
            "MKCOL" if !missing => reply(out, "405 Method Not Allowed", &[], b""),
            "MKCOL" => match folder::make_dir(place.dir(), place.name()) {
                Ok(()) => reply(out, "201 Created", &[], b""),
                Err(_) => reply(out, "409 Conflict", &[], b""),
            },
            "DELETE" if missing => reply(out, "404 Not Found", &[], b""),
            "DELETE" if place.is_folder_itself() => reply(out, "403 Forbidden", &[], b""),
            "DELETE" => {
                folder::remove(place.dir(), place.name(), 0)?;
                reply(out, "204 No Content", &[], b"")
            }
            "COPY" | "MOVE" => {
                let destination = request.header("Destination").and_then(Share::path);
                let Some(to) = destination else { return reply(out, "403 Forbidden", &[], b"") };
                let there = match self.find(&to) {
                    Ok(there) => there,
                    Err(Refused::Outside) => return reply(out, "403 Forbidden", &[], b""),
                    Err(Refused::Missing) => return reply(out, "409 Conflict", &[], b""),
                };
                let Ok(source) = place.stat() else { return reply(out, "404 Not Found", &[], b"") };
                if place.is_folder_itself() || there.is_folder_itself() || path == to {
                    return reply(out, "403 Forbidden", &[], b"");
                }
                let target = there.stat().ok();
                // By which files they are, not by their names: a link, or a volume that does not tell capitals
                // apart, gives one file two, and what is removed to make room must not be what is moved.
                let same = target.is_some_and(|t| t.id() == source.id());
                let into = there.above().contains(&source.id());
                let out_of = target.is_some_and(|t| place.above().contains(&t.id()));
                if into || out_of || (same && method == "COPY") {
                    return reply(out, "403 Forbidden", &[], b"");
                }
                if target.is_some() && !same && request.header("Overwrite") == Some("F") {
                    return reply(out, "412 Precondition Failed", &[], b"");
                }
                // A file is replaced by the rename itself; anything else is removed first.
                let replaced = method == "MOVE" && !source.is_dir() && target.is_some_and(|t| !t.is_dir());
                if target.is_some() && !same && !replaced {
                    folder::remove(there.dir(), there.name(), 0)?;
                }
                let done = if method == "MOVE" {
                    folder::rename(place.dir(), place.name(), there.dir(), there.name())
                } else {
                    folder::copy(place.dir(), place.name(), there.dir(), there.name(), 0)
                };
                match done {
                    Ok(()) => reply(out, if target.is_some() { "204 No Content" } else { "201 Created" }, &[], b""),
                    Err(_) => reply(out, "409 Conflict", &[], b""),
                }
            }
            // Windows and macOS set dates and lock before they write. The folder has one user, so both are
            // agreed to and nothing is kept.
            "PROPPATCH" => {
                let href = xml(&request.target);
                let text = format!(
                    "<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\"><D:response>\
                     <D:href>{href}</D:href><D:propstat><D:prop/><D:status>HTTP/1.1 200 OK</D:status></D:propstat>\
                     </D:response></D:multistatus>"
                );
                let kind = [("Content-Type", "application/xml; charset=utf-8")];
                reply(out, "207 Multi-Status", &kind, text.as_bytes())
            }
            "LOCK" => {
                if missing {
                    folder::create_new(place.dir(), place.name())?;
                }
                let token = format!("opaquelocktoken:{:016x}", self.locks.fetch_add(1, Ordering::Relaxed));
                let text = format!(
                    "<?xml version=\"1.0\" encoding=\"utf-8\"?><D:prop xmlns:D=\"DAV:\"><D:lockdiscovery>\
                     <D:activelock><D:locktype><D:write/></D:locktype><D:lockscope><D:exclusive/></D:lockscope>\
                     <D:depth>0</D:depth><D:timeout>Second-3600</D:timeout><D:locktoken><D:href>{token}</D:href>\
                     </D:locktoken></D:activelock></D:lockdiscovery></D:prop>"
                );
                let token = format!("<{token}>");
                let headers = [("Content-Type", "application/xml; charset=utf-8"), ("Lock-Token", token.as_str())];
                reply(out, if missing { "201 Created" } else { "200 OK" }, &headers, text.as_bytes())
            }
            "UNLOCK" => reply(out, "204 No Content", &[], b""),
            _ => reply(out, "405 Method Not Allowed", &[], b""),
        }
    }

    /// A file, whole or the part asked for.
    fn send(&self, request: &Request, path: &Path, out: &mut TcpStream) -> io::Result<()> {
        let Some((place, about)) = self.followed(path) else { return reply(out, "404 Not Found", &[], b"") };
        if about.is_dir() {
            let text = "This is a shared folder. Open it in your file manager rather than a web browser.\n";
            let body = if request.method == "HEAD" { "" } else { text };
            return reply(out, "200 OK", &[("Content-Type", "text/plain; charset=utf-8")], body.as_bytes());
        }
        let Ok(mut file) = folder::open_file(place.dir(), place.name()) else {
            return reply(out, "403 Forbidden", &[], b"");
        };
        let size = file.metadata()?.len();
        let range = request.header("Range").and_then(|r| range(r, size));
        let (start, length, status) = match range {
            Some((start, end)) => (start, end - start + 1, "206 Partial Content"),
            None => (0, size, "200 OK"),
        };
        let modified = http_time(UNIX_EPOCH + Duration::from_secs(about.modified()));
        let mut head = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nLast-Modified: {modified}\r\n\
             Accept-Ranges: bytes\r\nContent-Type: application/octet-stream\r\n"
        );
        if range.is_some() {
            head.push_str(&format!("Content-Range: bytes {start}-{}/{size}\r\n", start + length - 1));
        }
        head.push_str("\r\n");
        file.seek(SeekFrom::Start(start))?;
        out.write_all(head.as_bytes())?;
        if request.method != "HEAD" && io::copy(&mut file.take(length), out)? != length {
            // Shorter than it was: the connection is no use any more.
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(())
    }

    fn serve(&self, stream: TcpStream) -> io::Result<()> {
        let port = stream.peer_addr()?.port();
        stream.set_read_timeout(Some(IDLE))?;
        let mut out = stream.try_clone()?;
        let mut from = BufReader::new(stream);
        loop {
            let first = line(&mut from, MAX_HEAD)?;
            // Nothing is sent before the NAT has said which port it connected from, so by now it has.
            if !self.ours.lock().unwrap().contains(&port) {
                return Ok(());
            }
            let mut words = first.split(' ');
            let (Some(method), Some(target)) = (words.next(), words.next()) else { return Ok(()) };
            let mut headers = Vec::new();
            let mut room = MAX_HEAD;
            loop {
                let text = line(&mut from, room)?;
                if text.is_empty() {
                    break;
                }
                // Every line counts, however short, so that they end.
                room = room.checked_sub(text.len() as u64 + 2).ok_or(io::ErrorKind::InvalidData)?;
                let (name, value) = text.split_once(':').ok_or(io::ErrorKind::InvalidData)?;
                headers.push((name.trim().to_string(), value.trim().to_string()));
            }
            let request = Request { method: method.to_string(), target: target.to_string(), headers };
            if request.header("Expect").is_some_and(|e| e.eq_ignore_ascii_case("100-continue")) {
                out.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
            }
            let chunked = request.header("Transfer-Encoding").is_some_and(|e| e.eq_ignore_ascii_case("chunked"));
            let length = request.header("Content-Length").and_then(|l| l.parse().ok()).unwrap_or(0);
            let mut body = if chunked {
                Body::Chunked { from: &mut from, left: 0, done: false }
            } else {
                Body::Sized((&mut from).take(length))
            };
            self.answer(&request, &mut body, &mut out)?;
            // Whatever the answer did not need is read past, to where the next request starts.
            if io::copy(&mut (&mut body).take(MAX_XML), &mut io::sink())? == MAX_XML {
                return Ok(());
            }
        }
    }
}

/// `bytes=first-last` of a file of `size` bytes, as the two positions.
fn range(header: &str, size: u64) -> Option<(u64, u64)> {
    let (first, last) = header.strip_prefix("bytes=")?.split_once('-')?;
    let end = size.checked_sub(1)?;
    let (first, last) = match (first.parse::<u64>(), last.parse::<u64>()) {
        (Ok(first), Ok(last)) => (first, last.min(end)),
        (Ok(first), Err(_)) => (first, end),
        (Err(_), Ok(tail)) => (size.saturating_sub(tail), end),
        _ => return None,
    };
    (first <= last).then_some((first, last))
}

/// For the names of the files a transfer is written to.
static PARTS: AtomicU64 = AtomicU64::new(0);

impl Dav {
    /// Serve `folder`, which the guest may change only if `writable`.
    pub fn start(folder: &Path, writable: bool) -> io::Result<Dav> {
        Dav::start_with(folder, writable, CONNECTIONS)
    }

    fn start_with(folder: &Path, writable: bool, most: usize) -> io::Result<Dav> {
        let folder = Folder::open(folder)?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        let share = Arc::new(Share {
            folder,
            writable,
            ours: Mutex::default(),
            locks: AtomicU64::new(1),
            connections: AtomicUsize::new(0),
        });
        let served = share.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                // Past the most, the connection is closed, which a client that wants one tries again.
                if served.connections.fetch_add(1, Ordering::AcqRel) >= most {
                    served.connections.fetch_sub(1, Ordering::AcqRel);
                    continue;
                }
                let share = served.clone();
                let started = std::thread::Builder::new().name("dav".into()).spawn(move || {
                    let port = stream.peer_addr().map(|a| a.port());
                    let _ = share.serve(stream);
                    if let Ok(port) = port {
                        share.ours.lock().unwrap().remove(&port);
                    }
                    share.connections.fetch_sub(1, Ordering::AcqRel);
                });
                if started.is_err() {
                    served.connections.fetch_sub(1, Ordering::AcqRel);
                }
            }
        });
        Ok(Dav { share, address })
    }

    /// Where it listens.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Answer the connection made from `port` of the loopback address.
    pub fn admit(&self, port: u16) {
        self.share.ours.lock().unwrap().insert(port);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("notvm-dav-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("share")).unwrap();
        fs::write(dir.join("secret"), "outside").unwrap();
        fs::write(dir.join("share/a file.txt"), "0123456789").unwrap();
        dir
    }

    /// Send one request and return the whole answer.
    fn ask(dav: &Dav, request: &str) -> String {
        let mut stream = TcpStream::connect(dav.address()).unwrap();
        dav.admit(stream.local_addr().unwrap().port());
        stream.write_all(request.as_bytes()).unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer);
        answer
    }

    #[test]
    fn connections_past_the_most_are_closed() {
        let dir = folder("many");
        let dav = Dav::start_with(&dir.join("share"), true, 3).unwrap();
        // Connections that say nothing hold their places.
        let held: Vec<TcpStream> = (0..3).map(|_| TcpStream::connect(dav.address()).unwrap()).collect();
        std::thread::sleep(Duration::from_millis(200));
        for _ in 0..5 {
            let mut over = TcpStream::connect(dav.address()).unwrap();
            over.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            // Closed by the server, not left waiting: end of stream, not a timeout.
            assert_eq!(over.read(&mut [0u8; 8]).unwrap_or(usize::MAX), 0);
        }
        drop(held);
        // Their places come back when they are gone.
        let mut served = false;
        for _ in 0..50 {
            let answer = ask(&dav, &request("GET", "/a%20file.txt", "", ""));
            if answer.starts_with("HTTP/1.1 200") {
                served = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(served);
        fs::remove_dir_all(dir).unwrap();
    }

    fn request(method: &str, target: &str, headers: &str, body: &str) -> String {
        format!("{method} {target} HTTP/1.1\r\n{headers}Content-Length: {}\r\n\r\n{body}", body.len())
    }

    /// Headers of nothing at all, which once were kept for as long as they came.
    #[test]
    fn a_head_without_end_is_cut_off() {
        let dir = folder("head");
        let dav = Dav::start(&dir.join("share"), false).unwrap();
        let headers = ":\n".repeat(MAX_HEAD as usize);
        let mut stream = TcpStream::connect(dav.address()).unwrap();
        dav.admit(stream.local_addr().unwrap().port());
        // The server may close before all of it is sent.
        let _ = stream.write_all(format!("OPTIONS / HTTP/1.1\r\n{headers}\r\n").as_bytes());
        let _ = stream.shutdown(std::net::Shutdown::Write);
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer);
        assert_eq!(answer, "");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn files_can_be_listed_read_written_and_moved() {
        let dir = folder("use");
        let dav = Dav::start(&dir.join("share"), true).unwrap();
        let list = ask(&dav, &request("PROPFIND", "/", "Depth: 1\r\n", ""));
        assert!(list.starts_with("HTTP/1.1 207"), "{list}");
        assert!(list.contains("<D:href>/a%20file.txt</D:href>"), "{list}");
        assert!(list.contains("<D:getcontentlength>10</D:getcontentlength>"));
        let part = ask(&dav, &request("GET", "/a%20file.txt", "Range: bytes=2-4\r\n", ""));
        assert!(part.starts_with("HTTP/1.1 206") && part.ends_with("\r\n\r\n234"), "{part}");
        assert!(ask(&dav, &request("MKCOL", "/new", "", "")).starts_with("HTTP/1.1 201"));
        // Two requests on one connection, the first in chunks.
        let two = "PUT /new/b HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nhel\r\n2\r\nlo\r\n0\r\n\r\n\
                   GET /new/b HTTP/1.1\r\n\r\n";
        let answers = ask(&dav, two);
        assert!(answers.starts_with("HTTP/1.1 201") && answers.ends_with("\r\n\r\nhello"), "{answers}");
        let moved = request("MOVE", "/new/b", "Destination: http://10.0.2.2/new/c\r\n", "");
        assert!(ask(&dav, &moved).starts_with("HTTP/1.1 201"));
        assert_eq!(fs::read_to_string(dir.join("share/new/c")).unwrap(), "hello");
        assert!(ask(&dav, &request("LOCK", "/new/d", "", "<x/>")).contains("Lock-Token: <opaquelocktoken:"));
        assert!(ask(&dav, &request("DELETE", "/new", "", "")).starts_with("HTTP/1.1 204"));
        assert!(!dir.join("share/new").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn nothing_outside_the_folder_is_reached() {
        let dir = folder("outside");
        std::os::unix::fs::symlink(&dir, dir.join("share/way-out")).unwrap();
        let dav = Dav::start(&dir.join("share"), true).unwrap();
        for target in ["/../secret", "/%2e%2e/secret", "/way-out/secret", "http://h/..%2Fsecret"] {
            let answer = ask(&dav, &request("GET", target, "", ""));
            assert!(answer.starts_with("HTTP/1.1 403"), "{target}: {answer}");
        }
        let put = ask(&dav, &request("PUT", "/way-out/new", "", "x"));
        assert!(put.starts_with("HTTP/1.1 403") && !dir.join("new").exists());
        let listed = ask(&dav, &request("PROPFIND", "/", "Depth: 1\r\n", ""));
        assert!(!listed.contains("way-out"));
        assert!(ask(&dav, &request("DELETE", "/", "", "")).starts_with("HTTP/1.1 403"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_move_onto_the_same_file_by_another_name_loses_nothing() {
        let dir = folder("alias");
        let share = dir.join("share");
        fs::create_dir(share.join("d")).unwrap();
        fs::write(share.join("d/f"), "kept").unwrap();
        std::os::unix::fs::symlink("d", share.join("link")).unwrap();
        let dav = Dav::start(&share, true).unwrap();
        let to = |method: &str, from: &str, to: &str| {
            ask(&dav, &request(method, from, &format!("Destination: {to}\r\n"), ""))
        };
        assert!(to("MOVE", "/d/f", "/link/f").starts_with("HTTP/1.1 204"));
        assert!(to("COPY", "/d/f", "/link/f").starts_with("HTTP/1.1 403"));
        assert!(to("MOVE", "/d", "/link/inside").starts_with("HTTP/1.1 403"));
        assert_eq!(fs::read_to_string(share.join("d/f")).unwrap(), "kept");
        // Only the capitals change: one file on the Mac's usual volume, which must still be there after.
        let answer = to("MOVE", "/d/f", "/d/F");
        assert!(answer.starts_with("HTTP/1.1 20"), "{answer}");
        assert_eq!(fs::read_to_string(share.join("d/F")).unwrap(), "kept");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_link_that_leads_out_is_neither_read_nor_written() {
        let dir = folder("swapped");
        let share = dir.join("share");
        std::os::unix::fs::symlink(dir.join("secret"), share.join("s")).unwrap();
        let dav = Dav::start(&share, true).unwrap();
        for method in ["GET", "PUT", "DELETE", "LOCK"] {
            let answer = ask(&dav, &request(method, "/s", "", ""));
            assert!(answer.starts_with("HTTP/1.1 403"), "{method}: {answer}");
        }
        assert_eq!(fs::read_to_string(dir.join("secret")).unwrap(), "outside");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_read_only_folder_is_not_changed_and_strangers_get_nothing() {
        let dir = folder("read-only");
        let dav = Dav::start(&dir.join("share"), false).unwrap();
        for method in ["PUT", "DELETE", "MKCOL", "LOCK", "MOVE"] {
            assert!(ask(&dav, &request(method, "/a%20file.txt", "", "")).starts_with("HTTP/1.1 403"));
        }
        assert_eq!(fs::read_to_string(dir.join("share/a file.txt")).unwrap(), "0123456789");
        // A connection the NAT did not make.
        let mut stranger = TcpStream::connect(dav.address()).unwrap();
        stranger.write_all(b"GET /a%20file.txt HTTP/1.1\r\n\r\n").unwrap();
        let mut answer = String::new();
        let _ = stranger.read_to_string(&mut answer);
        assert_eq!(answer, "");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn dates_are_written_as_http_has_them() {
        let time = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        assert_eq!(http_time(time), "Tue, 14 Nov 2023 22:13:20 GMT");
        assert_eq!(http_time(UNIX_EPOCH), "Thu, 01 Jan 1970 00:00:00 GMT");
    }
}
