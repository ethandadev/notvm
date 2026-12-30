//! A folder of the host's, served to the guest over its own network as a web folder (WebDAV). Windows, Linux, BSD
//! and macOS can all open one with what they come with, so it needs no driver and nothing that says "virtual".
//!
//! It listens on the loopback address, and answers only connections the NAT says are its own, so that no other
//! program on the host can use it to get at the folder. Nothing outside the folder is reached, by name or by link:
//! every file is opened by the folder's descriptor (see [`crate::folder`]).

use crate::folder::{self, Folder, Place, Refused, Stat};
use crate::limit;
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
/// The most that all lists of folders being sent may take together. The guest decides how many files there are, and how
/// slowly it reads what it asked for.
const LISTS: usize = 256 << 20;
/// The longest a file may be made where no other length is asked for, as for the other kind of share.
const FILE_MAX: u64 = 1 << 40;
/// The most files and folders a guest may add to the folder in one run, less what it removes, as for the other kind of
/// share.
const MAX_NEW: u64 = 1_000_000;
/// How much of a transfer is taken at a time.
const PIECE: usize = 64 << 10;

/// What the folder may hold.
struct Room {
    /// The most its files may add up to, in bytes.
    quota: Option<u64>,
    /// The longest one file may be made.
    file_max: u64,
    /// What they add up to, counted only where there is a quota. It is never less than what the guest has put there;
    /// what the Mac adds or removes is found when the folder is counted again.
    used: u64,
    /// How many files and folders the guest has added, and the most it may.
    new: u64,
    max_new: u64,
}

impl Room {
    /// Whether `more` files and folders may be added.
    fn has_entries(&self, more: u64) -> bool {
        more == 0 || self.new.saturating_add(more) <= self.max_new
    }

    /// The Mac is told in the log when that was the last there is room for.
    fn made(&mut self, entries: u64) {
        let had = self.new;
        self.new = self.new.saturating_add(entries);
        if had < self.max_new && self.new >= self.max_new {
            eprintln!(
                "notvm: the machine has added {} files and folders to the shared folder: no more in this run",
                self.new
            );
        }
    }

    fn unmade(&mut self, entries: u64) {
        self.new = self.new.saturating_sub(entries);
    }

    /// Whether `more` bytes may be added, if `freed` bytes are to go once they are. The folder is counted again
    /// before saying no, since the Mac may have made room.
    fn holds(&mut self, folder: &Folder, more: u64, freed: u64) -> bool {
        let Some(quota) = self.quota else { return true };
        let most = quota.saturating_add(freed);
        if self.used.saturating_add(more) <= most {
            return true;
        }
        self.used = folder::size(folder.fd(), c".");
        self.used.saturating_add(more) <= most
    }

    fn added(&mut self, bytes: u64) {
        self.used = self.used.saturating_add(bytes);
    }

    fn removed(&mut self, bytes: u64) {
        self.used = self.used.saturating_sub(bytes);
    }

    /// What was `bytes` long has been removed from the folder. Where that was too much to count, what is left is
    /// counted instead.
    fn gone(&mut self, folder: &Folder, bytes: u64) {
        if bytes == u64::MAX {
            self.used = folder::size(folder.fd(), c".");
        } else {
            self.removed(bytes);
        }
    }

    /// The length of what is at `place`, where it is counted at all.
    fn size_of(&self, place: &Place) -> u64 {
        self.quota.map_or(0, |_| folder::size(place.dir(), place.name()))
    }
}

/// Why a transfer was not stored.
enum Unstored {
    Full,
    TooLong,
    Broken(io::Error),
}

impl From<io::Error> for Unstored {
    fn from(e: io::Error) -> Self {
        Unstored::Broken(e)
    }
}

struct Share {
    folder: Folder,
    writable: bool,
    /// The source ports of connections the NAT has made here.
    ours: Mutex<HashSet<u16>>,
    locks: AtomicU64,
    /// Held while anything that changes how much is there is done.
    room: Mutex<Room>,
    /// How many connections are being served.
    connections: AtomicUsize,
    /// Held while a list is made, so that the names of one folder are in memory at a time.
    listing: Mutex<()>,
    /// The bytes of the lists being made and sent.
    lists: AtomicUsize,
}

/// A list of a folder, counted in [`Share::lists`] for as long as it is there.
struct List<'a> {
    text: String,
    lists: &'a AtomicUsize,
    counted: usize,
}

impl List<'_> {
    /// Add `text`, unless the lists would come to more than [`LISTS`].
    fn add(&mut self, text: &str) -> io::Result<()> {
        let before = self.lists.fetch_add(text.len(), Ordering::AcqRel);
        self.counted += text.len();
        if before + text.len() > LISTS {
            return Err(io::ErrorKind::OutOfMemory.into());
        }
        self.text.push_str(text);
        Ok(())
    }
}

impl Drop for List<'_> {
    fn drop(&mut self) {
        self.lists.fetch_sub(self.counted, Ordering::AcqRel);
    }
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

impl Body<'_> {
    /// How long what is left of it is, where that was said beforehand.
    fn length(&self) -> Option<u64> {
        match self {
            Body::Sized(r) => Some(r.limit()),
            Body::Chunked { .. } => None,
        }
    }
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
    if body.len() > PIECE {
        to.write_all(&out)?;
        return to.write_all(body);
    }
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

    /// Store `body` as the file at `place`, under another name until it is whole, so that a broken or refused
    /// transfer leaves what was there.
    fn store(&self, place: &Place, body: &mut Body) -> Result<(), Unstored> {
        // The length of the file that is there, which goes when the new one takes its name.
        let old = || place.stat().ok().filter(Stat::is_file).map_or(0, |about| about.len());
        let new = || place.stat().is_err();
        if new() && !self.room.lock().unwrap().has_entries(1) {
            return Err(Unstored::Full);
        }
        if let Some(length) = body.length() {
            let mut room = self.room.lock().unwrap();
            if length > room.file_max {
                return Err(Unstored::TooLong);
            }
            if !room.holds(&self.folder, length, old()) {
                return Err(Unstored::Full);
            }
        }
        let mut part = place.name().to_bytes().to_vec();
        part.extend(format!(".{}.{}.part", std::process::id(), PARTS.fetch_add(1, Ordering::Relaxed)).bytes());
        let part = CString::new(part).map_err(io::Error::from)?;
        let mut file = folder::create_new(place.dir(), &part)?;
        let mut written = 0u64;
        let done = (|| {
            let mut piece = vec![0; PIECE];
            loop {
                let n = match body.read(&mut piece) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(e.into()),
                };
                let mut room = self.room.lock().unwrap();
                if written + n as u64 > room.file_max {
                    return Err(Unstored::TooLong);
                }
                if !room.holds(&self.folder, n as u64, old()) {
                    return Err(Unstored::Full);
                }
                file.write_all(&piece[..n])?;
                written += n as u64;
                room.added(n as u64);
            }
            // Looked at again: the old file may have been moved away while the new one came in.
            let mut room = self.room.lock().unwrap();
            let (replaced, added) = (old(), u64::from(new()));
            if !room.holds(&self.folder, 0, replaced) || !room.has_entries(added) {
                return Err(Unstored::Full);
            }
            folder::rename(place.dir(), &part, place.dir(), place.name())?;
            room.removed(replaced);
            room.made(added);
            Ok(())
        })();
        if done.is_err() {
            // Held over both: a count of the folder made between them would leave the part out, and then be told to
            // take it off again.
            let mut room = self.room.lock().unwrap();
            if folder::unlink(place.dir(), &part, false).is_ok() {
                room.removed(written);
            }
        }
        done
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

    fn list(&self, path: &Path, place: &Place, about: &Stat, children: bool) -> io::Result<List<'_>> {
        let _one_at_a_time = self.listing.lock().unwrap();
        let mut out = List { text: String::new(), lists: &self.lists, counted: 0 };
        out.add("<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\">")?;
        out.add(&self.entry(path, about))?;
        if about.is_dir() && children {
            for child in folder::names(place.dir(), place.name())? {
                let at = path.join(OsStr::from_bytes(child.as_bytes()));
                // Links that lead out of the folder, or nowhere, are left out.
                if let Some((_, about)) = self.followed(&at) {
                    out.add(&self.entry(&at, &about))?;
                }
            }
        }
        out.add("</D:multistatus>")?;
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
                let list = match self.list(&path, &place, &about, children) {
                    Err(e) if e.kind() == io::ErrorKind::OutOfMemory => {
                        return reply(out, "503 Service Unavailable", &[], b"");
                    }
                    list => list?,
                };
                let kind = [("Content-Type", "application/xml; charset=utf-8")];
                reply(out, "207 Multi-Status", &kind, list.text.as_bytes())
            }
            "GET" | "HEAD" => {
                // Its folders are not held for as long as the transfer lasts.
                drop(place);
                self.send(request, &path, out)
            }
            "PUT" => {
                if place.is_folder_itself() || self.followed(&path).is_some_and(|(_, about)| about.is_dir()) {
                    return reply(out, "409 Conflict", &[], b"");
                }
                match self.store(&place, body) {
                    Ok(()) => reply(out, if missing { "201 Created" } else { "204 No Content" }, &[], b""),
                    Err(Unstored::Full) => reply(out, "507 Insufficient Storage", &[], b""),
                    Err(Unstored::TooLong) => reply(out, "413 Content Too Large", &[], b""),
                    Err(Unstored::Broken(e)) => Err(e),
                }
            }
            "MKCOL" if !missing => reply(out, "405 Method Not Allowed", &[], b""),
            "MKCOL" => {
                let mut room = self.room.lock().unwrap();
                if !room.has_entries(1) {
                    drop(room);
                    return reply(out, "507 Insufficient Storage", &[], b"");
                }
                let made = folder::make_dir(place.dir(), place.name());
                room.made(u64::from(made.is_ok()));
                drop(room);
                let status = if made.is_ok() { "201 Created" } else { "409 Conflict" };
                reply(out, status, &[], b"")
            }
            "DELETE" if missing => reply(out, "404 Not Found", &[], b""),
            "DELETE" if place.is_folder_itself() => reply(out, "403 Forbidden", &[], b""),
            "DELETE" => {
                let mut room = self.room.lock().unwrap();
                let size = room.size_of(&place);
                let mut removed = 0;
                let done = folder::remove(place.dir(), place.name(), 0, &mut removed);
                // Also what went before it broke off.
                room.unmade(removed);
                done?;
                room.gone(&self.folder, size);
                drop(room);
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
                // A link is listed as what it leads to, so that is what a copy of it is of.
                let place = match method {
                    "COPY" => match self.followed(&path) {
                        Some((followed, _)) => followed,
                        None => return reply(out, "404 Not Found", &[], b""),
                    },
                    _ => place,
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
                // A link moved onto what it leads to would remove that, and be left leading to nothing.
                let onto_own = method == "MOVE"
                    && source.is_link()
                    && target.is_some_and(|t| self.followed(&path).is_some_and(|(_, about)| about.id() == t.id()));
                if into || out_of || onto_own || (same && method == "COPY") {
                    return reply(out, "403 Forbidden", &[], b"");
                }
                if target.is_some() && !same && request.header("Overwrite") == Some("F") {
                    return reply(out, "412 Precondition Failed", &[], b"");
                }
                let mut room = self.room.lock().unwrap();
                let old = if target.is_some() && !same { room.size_of(&there) } else { 0 };
                let new = if method == "COPY" { room.size_of(&place) } else { 0 };
                let entries = if method == "COPY" { folder::count(place.dir(), place.name()) } else { 0 };
                // A target too big to count frees an unknown amount, so none is allowed for.
                if !room.has_entries(entries)
                    || new != 0 && !room.holds(&self.folder, new, if old == u64::MAX { 0 } else { old })
                {
                    return reply(out, "507 Insufficient Storage", &[], b"");
                }
                // A file is replaced by the rename itself; anything else is removed first.
                let replaced = method == "MOVE" && !source.is_dir() && target.is_some_and(|t| !t.is_dir());
                if target.is_some() && !same && !replaced {
                    let mut removed = 0;
                    let done = folder::remove(there.dir(), there.name(), 0, &mut removed);
                    room.unmade(removed);
                    done?;
                    room.gone(&self.folder, old);
                }
                let done = if method == "MOVE" {
                    folder::rename(place.dir(), place.name(), there.dir(), there.name())
                } else {
                    // Counted first: what a copy that breaks off leaves behind is there all the same.
                    room.added(new);
                    room.made(entries);
                    folder::copy(place.dir(), place.name(), there.dir(), there.name(), 0)
                };
                if done.is_ok() && replaced {
                    room.removed(old);
                    // Unless the two were names of one file, which stay two.
                    room.unmade(u64::from(!same));
                }
                // Not held while the answer goes out, which the guest may be slow to take.
                drop(room);
                if done.is_ok() && same && method == "MOVE" && still_there(&place, &there, source.id()) {
                    return reply(out, "409 Conflict", &[], b"");
                }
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
                    let mut room = self.room.lock().unwrap();
                    if !room.has_entries(1) {
                        drop(room);
                        return reply(out, "507 Insufficient Storage", &[], b"");
                    }
                    folder::create_new(place.dir(), place.name())?;
                    room.made(1);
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
        let opened = folder::open_file(place.dir(), place.name());
        // A download holds its file and its socket, not every folder on the way.
        drop(place);
        let Ok(mut file) = opened else {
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

/// Whether the file `id` still has its old name after a move onto another name of its own. Renaming one hard link
/// onto another does nothing and says it did; one entry reached two ways (a linked folder, other capitals) is not that.
fn still_there(from: &Place, to: &Place, id: (i32, u64)) -> bool {
    let is_it = |dir, name: &std::ffi::CStr| folder::stat_at(dir, name).is_ok_and(|about| about.id() == id);
    if !is_it(from.dir(), from.name()) {
        return false;
    }
    let holder = |place: &Place| folder::stat_at(place.dir(), c".").map(|about| about.id()).ok();
    if holder(from) != holder(to) {
        return true;
    }
    from.name() != to.name()
        && folder::names(from.dir(), c".")
            .is_ok_and(|names| names.iter().filter(|name| is_it(from.dir(), name)).nth(1).is_some())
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

    pub(crate) fn start_with(folder: &Path, writable: bool, most: usize) -> io::Result<Dav> {
        limit::raise_file_limit();
        let folder = Folder::open(folder)?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        let share = Arc::new(Share {
            folder,
            writable,
            ours: Mutex::default(),
            locks: AtomicU64::new(1),
            room: Mutex::new(Room { quota: None, file_max: FILE_MAX, used: 0, new: 0, max_new: MAX_NEW }),
            connections: AtomicUsize::new(0),
            listing: Mutex::default(),
            lists: AtomicUsize::new(0),
        });
        let served = share.clone();
        std::thread::spawn(move || {
            for stream in limit::accepted(listener.incoming()) {
                // Past the most, the connection is closed, which a client that wants one tries again.
                if served.connections.fetch_add(1, Ordering::AcqRel) >= most {
                    served.connections.fetch_sub(1, Ordering::AcqRel);
                    continue;
                }
                let share = served.clone();
                let started = std::thread::Builder::new().name("dav".into()).spawn(move || {
                    let _ = share.serve(stream);
                    share.connections.fetch_sub(1, Ordering::AcqRel);
                });
                if started.is_err() {
                    served.connections.fetch_sub(1, Ordering::AcqRel);
                }
            }
        });
        Ok(Dav { share, address })
    }

    /// Let the folder's files add up to `quota` bytes at most, and one of them be made `file_max` long at most (the
    /// same two limits as `--share-quota` and `--share-file-max` put on the other kind of share). What is there is
    /// counted now.
    pub fn limit(&self, quota: Option<u64>, file_max: u64) {
        let used = quota.map_or(0, |_| folder::size(self.share.folder.fd(), c"."));
        let mut room = self.share.room.lock().unwrap();
        (room.quota, room.file_max, room.used) = (quota, file_max, used);
    }

    #[cfg(test)]
    fn most_new(&self, entries: u64) {
        self.share.room.lock().unwrap().max_new = entries;
    }

    /// Where it listens.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Answer the connection made from `port` of the loopback address.
    pub fn admit(&self, port: u16) {
        self.share.ours.lock().unwrap().insert(port);
    }

    /// The connection from `port` is about to be closed. Another program may have the port next.
    pub fn forget(&self, port: u16) {
        self.share.ours.lock().unwrap().remove(&port);
    }

    #[cfg(test)]
    pub fn admitted(&self) -> usize {
        self.share.ours.lock().unwrap().len()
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
    fn what_all_lists_together_hold_is_bounded() {
        let dir = folder("lists");
        let dav = Dav::start(&dir.join("share"), false).unwrap();
        let ask_for_list = || ask(&dav, &request("PROPFIND", "/", "Depth: 1\r\n", ""));
        assert!(ask_for_list().starts_with("HTTP/1.1 207"));
        // As if others were still being sent.
        dav.share.lists.fetch_add(LISTS - 500, Ordering::AcqRel);
        assert!(ask_for_list().starts_with("HTTP/1.1 503"));
        dav.share.lists.fetch_sub(LISTS - 500, Ordering::AcqRel);
        assert!(ask_for_list().starts_with("HTTP/1.1 207"));
        let none_left = || dav.share.lists.load(Ordering::Acquire) == 0;
        assert!((0..100).any(|_| none_left() || {
            std::thread::sleep(Duration::from_millis(10));
            false
        }));
        fs::remove_dir_all(dir).unwrap();
    }

    /// A long answer goes out in more than one write.
    #[test]
    fn a_long_list_arrives_whole() {
        let dir = folder("long-list");
        (0..400).for_each(|n| fs::write(dir.join(format!("share/{n:0200}")), "").unwrap());
        let dav = Dav::start(&dir.join("share"), false).unwrap();
        let list = ask(&dav, &request("PROPFIND", "/", "Depth: 1\r\n", ""));
        let (head, body) = list.split_once("\r\n\r\n").unwrap();
        assert!(body.len() > PIECE);
        assert!(head.contains(&format!("Content-Length: {}", body.len())), "{head}");
        assert_eq!(body.matches("<D:response>").count(), 402);
        fs::remove_dir_all(dir).unwrap();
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
        // Two hard links: renaming one onto the other does nothing, which is not to be called done.
        fs::hard_link(share.join("d/f"), share.join("d/g")).unwrap();
        fs::hard_link(share.join("d/f"), share.join("h")).unwrap();
        assert!(to("MOVE", "/d/g", "/d/f").starts_with("HTTP/1.1 409"));
        assert!(to("MOVE", "/h", "/d/f").starts_with("HTTP/1.1 409"));
        assert!(share.join("h").exists() && share.join("d/g").exists());
        fs::remove_file(share.join("d/g")).unwrap();
        fs::remove_file(share.join("h")).unwrap();
        // A link, which is listed as the file it leads to.
        std::os::unix::fs::symlink("d/f", share.join("short")).unwrap();
        assert!(to("COPY", "/short", "/d/f").starts_with("HTTP/1.1 403"));
        assert!(to("MOVE", "/short", "/d/f").starts_with("HTTP/1.1 403"));
        assert!(to("COPY", "/short", "/new").starts_with("HTTP/1.1 201"));
        assert_eq!(fs::read_to_string(share.join("new")).unwrap(), "kept");
        assert!(!fs::symlink_metadata(share.join("new")).unwrap().is_symlink());
        // Only the capitals change: one file on the Mac's usual volume, which must still be there after.
        let answer = to("MOVE", "/d/f", "/d/F");
        assert!(answer.starts_with("HTTP/1.1 20"), "{answer}");
        assert_eq!(fs::read_to_string(share.join("d/F")).unwrap(), "kept");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_quota_refuses_what_would_pass_it_and_room_comes_back() {
        let dir = folder("quota");
        let share = dir.join("share");
        let dav = Dav::start(&share, true).unwrap();
        // Ten bytes are there.
        dav.limit(Some(25), 12);
        let status = |method: &str, target: &str, headers: &str, body: &str| {
            ask(&dav, &request(method, target, headers, body))[9..12].to_string()
        };
        assert_eq!(status("PUT", "/long", "", "0123456789abc"), "413");
        assert_eq!(status("PUT", "/b", "", "0123456789"), "201");
        assert_eq!(status("PUT", "/c", "", "012345"), "507");
        // In pieces, with no length said beforehand.
        let chunked = "PUT /c HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n3\r\ndef\r\n0\r\n\r\n";
        assert!(ask(&dav, chunked).starts_with("HTTP/1.1 507"));
        assert_eq!(fs::read_dir(&share).unwrap().count(), 2, "nothing of a refused transfer is left");
        // The same length in place of a file is no growth.
        assert_eq!(status("PUT", "/b", "", "9876543210"), "204");
        assert_eq!(status("COPY", "/b", "Destination: /d\r\n", ""), "507");
        assert_eq!(status("MOVE", "/b", "Destination: /e\r\n", ""), "201");
        assert_eq!(status("DELETE", "/e", "", ""), "204");
        assert_eq!(status("COPY", "/a%20file.txt", "Destination: /d\r\n", ""), "201");
        // What the Mac removes is found before anything is refused.
        fs::remove_file(share.join("d")).unwrap();
        fs::remove_file(share.join("a file.txt")).unwrap();
        assert_eq!(status("PUT", "/f", "", "0123456789ab"), "201");
        assert_eq!(status("PUT", "/g", "", "0123456789ab"), "201");
        assert_eq!(status("PUT", "/h", "", "01"), "507");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_guest_adds_only_so_many_files_and_folders() {
        let dir = folder("entries");
        let share = dir.join("share");
        let dav = Dav::start(&share, true).unwrap();
        dav.most_new(3);
        let status = |method: &str, target: &str, headers: &str, body: &str| {
            ask(&dav, &request(method, target, headers, body))[9..12].to_string()
        };
        assert_eq!(status("MKCOL", "/d", "", ""), "201");
        assert_eq!(status("PUT", "/d/a", "", ""), "201");
        // A copy of a folder is as many as are in it, and none is made where they do not all fit.
        assert_eq!(status("COPY", "/d", "Destination: /c\r\n", ""), "507");
        assert!(!share.join("c").exists());
        assert_eq!(status("LOCK", "/l", "", ""), "201");
        assert_eq!(status("PUT", "/f", "", ""), "507");
        let chunked = "PUT /f HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n";
        assert!(ask(&dav, chunked).starts_with("HTTP/1.1 507"));
        assert_eq!(status("MKCOL", "/e", "", ""), "507");
        assert_eq!(status("LOCK", "/m", "", ""), "507");
        assert_eq!(status("COPY", "/l", "Destination: /m\r\n", ""), "507");
        // What is there is written, locked and moved all the same.
        assert_eq!(status("PUT", "/l", "", "text"), "204");
        assert_eq!(status("LOCK", "/l", "", ""), "200");
        assert_eq!(status("MOVE", "/l", "Destination: /m\r\n", ""), "201");
        // What goes gives room back: a folder for all that was in it.
        assert_eq!(status("DELETE", "/d", "", ""), "204");
        assert_eq!(status("COPY", "/m", "Destination: /n\r\n", ""), "201");
        assert_eq!(status("PUT", "/o", "", ""), "201");
        assert_eq!(status("PUT", "/p", "", ""), "507");
        // And so does what a move takes the place of.
        assert_eq!(status("MOVE", "/n", "Destination: /o\r\n", ""), "204");
        assert_eq!(status("PUT", "/p", "", ""), "201");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn removing_more_than_can_be_counted_does_not_empty_the_count() {
        let dir = folder("uncounted");
        let share = dir.join("share");
        let dav = Dav::start(&share, true).unwrap();
        // Ten bytes are there.
        dav.limit(Some(100), FILE_MAX);
        let status = |method: &str, target: &str, headers: &str, body: &str| {
            ask(&dav, &request(method, target, headers, body))[9..12].to_string()
        };
        let body = "x".repeat(80);
        assert_eq!(status("PUT", "/full", "", &body), "201");
        let crowd = || {
            fs::create_dir(share.join("many")).unwrap();
            (0..1_100).for_each(|n| fs::write(share.join(format!("many/{n}")), "").unwrap());
        };
        crowd();
        assert_eq!(status("DELETE", "/many", "", ""), "204");
        assert_eq!(status("PUT", "/more", "", &body), "507");
        // Nor when it is what a copy takes the place of.
        crowd();
        assert_eq!(status("COPY", "/full", "Destination: /many\r\n", ""), "507");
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
    fn serving_raises_the_limit_on_open_files() {
        let limit = || {
            let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
            // SAFETY: `limit` is writable.
            assert_eq!(unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) }, 0);
            limit
        };
        let dir = folder("limit");
        Dav::start(&dir.join("share"), false).unwrap();
        assert!(limit().rlim_cur >= limit().rlim_max.min(10240));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn dates_are_written_as_http_has_them() {
        let time = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        assert_eq!(http_time(time), "Tue, 14 Nov 2023 22:13:20 GMT");
        assert_eq!(http_time(UNIX_EPOCH), "Thu, 01 Jan 1970 00:00:00 GMT");
    }
}
