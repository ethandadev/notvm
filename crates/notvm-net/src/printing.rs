//! The Mac's printers, offered to the guest as network printers (IPP) on the gateway, port 631. The guest adds one
//! with what it comes with. What it prints is handed to `lp`; nothing else of the Mac's print system is reached, and
//! this takes the place of whatever the Mac itself has at that port, its print server's web pages included.
//!
//! Anything in the guest can then print. A page in the guest's browser cannot: it may not send the content type asked
//! for without the server's leave, which is never given, and a name that only resolves to the gateway is not the
//! address asked for in `Host`.

mod ipp;
mod raster;
mod sink;

pub use sink::{document_kind, open_documents_with, show_in_preview, Choice, Saver, MOST_JOB_BYTES, PDF_PRINTER};

use crate::dav::{line, Body};
use crate::limit;
use ipp::{Answer, Request, Value, JOB, PRINTER};
use std::collections::{HashSet, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The gateway's port the server is found at, which is IPP's.
pub const PORT: u16 = 631;
/// The largest document taken.
const MOST: u64 = 256 << 20;
/// How long a connection may say nothing.
const IDLE: Duration = Duration::from_secs(120);
/// The most connections served at once, and the most jobs remembered.
const CONNECTIONS: usize = 16;
const REMEMBERED: usize = 100;
/// The most jobs taken in any minute, and in one run: every one is paper, or a file, on the Mac.
const JOBS_A_MINUTE: usize = 30;
const JOBS_A_RUN: u32 = 500;

/// What a run has printed.
#[derive(Default)]
struct Allowance {
    /// When the jobs of the last minute were taken.
    lately: VecDeque<Instant>,
    taken: u32,
    /// The log has been told that jobs are refused, and none has been taken since.
    told: bool,
}

impl Allowance {
    /// Count one more job at `now`. Or the status it is refused with, and whether that is news for the log.
    fn take(&mut self, now: Instant) -> Result<(), (u16, bool)> {
        while self.lately.front().is_some_and(|&at| now.saturating_duration_since(at) >= Duration::from_secs(60)) {
            self.lately.pop_front();
        }
        let status = if self.taken >= JOBS_A_RUN {
            // Not accepting jobs.
            0x0506
        } else if self.lately.len() >= JOBS_A_MINUTE {
            // Busy: a client tries again later.
            0x0507
        } else {
            self.lately.push_back(now);
            self.taken += 1;
            self.told = false;
            return Ok(());
        };
        Err((status, !std::mem::replace(&mut self.told, true)))
    }
}

/// The paper offered, as the standard names it, and its size in hundredths of a millimetre.
const PAPER: [(&str, i32, i32); 6] = [
    ("na_letter_8.5x11in", 21590, 27940),
    ("iso_a4_210x297mm", 21000, 29700),
    ("na_legal_8.5x14in", 21590, 35560),
    ("iso_a5_148x210mm", 14800, 21000),
    ("iso_a3_297x420mm", 29700, 42000),
    ("na_index-4x6_4x6in", 10160, 15240),
];
const MARGIN: i32 = 423;

/// How a document is to be printed. Everything in it has been checked: it goes on a command line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ticket {
    /// The Mac's printer; its default one if none.
    pub printer: Option<String>,
    pub title: String,
    pub copies: u32,
    pub media: Option<&'static str>,
    pub sides: Option<&'static str>,
    pub colour: Option<&'static str>,
}

/// The Mac's print system, or in tests something standing in for it.
pub trait Spool: Send + Sync {
    /// The names of its printers.
    fn printers(&self) -> Vec<String>;
    /// Print the file, a PDF, a JPEG or a PNG, which is removed afterwards.
    fn print(&self, ticket: &Ticket, document: &Path) -> Result<(), String>;
    /// The name of the printer at `/ipp/print`.
    fn default_name(&self) -> String {
        "Mac".into()
    }
    /// What to tell the guest about the printer called `name`.
    fn describe(&self, name: &str) -> String {
        format!("{name} (the Mac's printer)")
    }
}

/// `lp` and `lpstat`.
pub struct Lp;

/// A job title that is only a title to `lp`: what a guest called its job, cut down to plain characters. Nothing else
/// of the guest's goes on the command line except the printer (a name the Mac itself listed) and the document's path;
/// the options are words from fixed lists.
fn lp_title(title: &str) -> String {
    let kept: String =
        title.chars().map(|c| if c.is_alphanumeric() || " -_.()+,&".contains(c) { c } else { '_' }).take(80).collect();
    let kept = kept.trim().trim_start_matches('-').trim();
    if kept.is_empty() {
        "From notvm".into()
    } else {
        kept.to_string()
    }
}

fn lp_arguments(ticket: &Ticket, document: &Path) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(printer) = &ticket.printer {
        args.extend(["-d".into(), printer.clone()]);
    }
    args.extend(["-t".into(), lp_title(&ticket.title), "-n".into(), ticket.copies.to_string()]);
    for (name, value) in [("media", ticket.media), ("sides", ticket.sides), ("print-color-mode", ticket.colour)] {
        if let Some(value) = value {
            args.extend(["-o".into(), format!("{name}={value}")]);
        }
    }
    args.extend(["--".into(), document.to_string_lossy().into_owned()]);
    args
}

impl Spool for Lp {
    fn printers(&self) -> Vec<String> {
        let out = Command::new("/usr/bin/lpstat").arg("-e").output();
        let out = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        out.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()
    }

    fn print(&self, ticket: &Ticket, document: &Path) -> Result<(), String> {
        let out = Command::new("/usr/bin/lp").args(lp_arguments(ticket, document)).output();
        match out {
            Ok(out) if out.status.success() => Ok(()),
            Ok(out) => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
            Err(e) => Err(e.to_string()),
        }
    }
}

#[derive(Clone)]
struct Job {
    id: i32,
    ticket: Ticket,
    /// As IPP numbers them: 4 waiting for its document, 5 being printed, 7 canceled, 8 failed, 9 done.
    state: i32,
}

struct Served {
    spool: Box<dyn Spool>,
    /// The address the guest knows the server by.
    host: Ipv4Addr,
    /// The source ports of connections the NAT has made here.
    ours: Mutex<HashSet<u16>>,
    jobs: Mutex<Vec<Job>>,
    next_job: AtomicU32,
    allowance: Mutex<Allowance>,
    connections: AtomicUsize,
    started: Instant,
}

#[derive(Clone)]
pub struct Printing {
    served: Arc<Served>,
    address: SocketAddr,
}

impl Printing {
    /// Offer `spool`'s printers to a guest whose gateway is `gateway`.
    pub fn start(gateway: Ipv4Addr, spool: Box<dyn Spool>) -> io::Result<Printing> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        let served = Arc::new(Served {
            spool,
            host: gateway,
            ours: Mutex::default(),
            jobs: Mutex::default(),
            next_job: AtomicU32::new(1),
            allowance: Mutex::default(),
            connections: AtomicUsize::new(0),
            started: Instant::now(),
        });
        let all = served.clone();
        std::thread::spawn(move || {
            for stream in limit::accepted(listener.incoming()) {
                if all.connections.fetch_add(1, Ordering::AcqRel) >= CONNECTIONS {
                    all.connections.fetch_sub(1, Ordering::AcqRel);
                    continue;
                }
                let served = all.clone();
                let started = std::thread::Builder::new().name("printing".into()).spawn(move || {
                    let _ = served.serve(stream);
                    served.connections.fetch_sub(1, Ordering::AcqRel);
                });
                if started.is_err() {
                    all.connections.fetch_sub(1, Ordering::AcqRel);
                }
            }
        });
        Ok(Printing { served, address })
    }

    /// Where it listens.
    pub fn address(&self) -> SocketAddr {
        self.address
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
    pub fn admitted(&self) -> usize {
        self.served.ours.lock().unwrap().len()
    }
}

/// A file for a document, removed when it is done with.
struct Temporary(PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// A new file only this user can read.
fn temporary() -> io::Result<(Temporary, File)> {
    static MADE: AtomicU64 = AtomicU64::new(0);
    let number = MADE.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("notvm-print-{}-{number}", std::process::id()));
    let file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
    Ok((Temporary(path), file))
}

fn paper(request: &Request) -> Option<&'static str> {
    if let Some(name) = request.text("media") {
        return PAPER.iter().find(|p| p.0 == name).map(|p| p.0);
    }
    let (x, y) = (request.number("x-dimension")?, request.number("y-dimension")?);
    PAPER.iter().find(|p| p.1.abs_diff(x) < 100 && p.2.abs_diff(y) < 100).map(|p| p.0)
}

fn ticket(request: &Request, printer: &Option<String>) -> Ticket {
    let sides = ["one-sided", "two-sided-long-edge", "two-sided-short-edge"];
    let colours = ["color", "monochrome"];
    let pick = |name: &str, from: &[&'static str]| {
        request.text(name).and_then(|given| from.iter().copied().find(|v| *v == given))
    };
    let title: String = request.text("job-name").unwrap_or("").chars().filter(|c| !c.is_control()).take(120).collect();
    Ticket {
        printer: printer.clone(),
        title: if title.is_empty() { "From notvm".into() } else { title },
        copies: request.number("copies").unwrap_or(1).clamp(1, 99) as u32,
        media: paper(request),
        sides: pick("sides", &sides),
        colour: pick("print-color-mode", &colours),
    }
}

impl Served {
    /// Requests, one after another, for as long as the connection says more.
    fn serve(&self, mut stream: TcpStream) -> io::Result<()> {
        let port = stream.peer_addr()?.port();
        stream.set_read_timeout(Some(IDLE))?;
        stream.set_write_timeout(Some(IDLE))?;
        let mut from = BufReader::new(stream.try_clone()?);
        loop {
            let first = line(&mut from, 4096)?;
            let mut head = Vec::new();
            loop {
                let header = line(&mut from, 4096)?;
                if header.is_empty() {
                    break;
                }
                if head.len() == 64 {
                    return Ok(());
                }
                head.push(header);
            }
            // Nothing is sent before the NAT has said which port it connected from, so by now it has.
            if !self.ours.lock().unwrap().contains(&port) {
                return Ok(());
            }
            let value = |wanted: &str| {
                head.iter()
                    .filter_map(|l| l.split_once(':'))
                    .find(|(name, _)| name.trim().eq_ignore_ascii_case(wanted))
                    .map(|(_, v)| v.trim())
            };
            let mut words = first.split(' ');
            let (method, target) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
            let host = value("Host").unwrap_or("");
            let ours = host == format!("{}:{PORT}", self.host) || host == self.host.to_string();
            let status = if !ours || value("Origin").is_some() {
                "403 Forbidden"
            } else if method != "POST" {
                "404 Not Found"
            } else if !value("Content-Type").is_some_and(|t| t.eq_ignore_ascii_case("application/ipp")) {
                "415 Unsupported Media Type"
            } else {
                "200 OK"
            };
            if status != "200 OK" {
                return respond(&mut stream, status, &[], true);
            }
            if value("Expect").is_some() {
                stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
            }
            let chunked = value("Transfer-Encoding").is_some_and(|t| t.eq_ignore_ascii_case("chunked"));
            let length = value("Content-Length").and_then(|l| l.parse::<u64>().ok()).unwrap_or(0);
            let mut body = if chunked {
                Body::Chunked { from: &mut from, left: 0, done: false }
            } else {
                Body::Sized((&mut from).take(length))
            };
            let request = Request::read(&mut body)?;
            let answer = self.answer(&request, target, &mut body)?;
            // The rest of a request that was not wanted, so that the next one is found.
            let left = io::copy(&mut (&mut body).take(MOST), &mut io::sink())?;
            let close = left == MOST || value("Connection").is_some_and(|c| c.eq_ignore_ascii_case("close"));
            respond(&mut stream, status, &answer, close)?;
            if close {
                return Ok(());
            }
        }
    }

    /// The path of `printer`, or `None` for the Mac's default one.
    fn uri(&self, printer: &Option<String>) -> String {
        match printer {
            Some(name) => format!("ipp://{}:{PORT}/printers/{name}", self.host),
            None => format!("ipp://{}:{PORT}/ipp/print", self.host),
        }
    }

    /// The printer `target` names. `Some(None)` is the default one.
    fn printer(&self, target: &str) -> Option<Option<String>> {
        if matches!(target, "/" | "/ipp/print" | "/ipp/print/") || target.starts_with("/jobs/") {
            return Some(None);
        }
        let name = target.strip_prefix("/printers/")?;
        // Only a name the Mac has, and never one that `lp` could take for something else.
        let fine = !name.starts_with('-') && self.spool.printers().iter().any(|p| p == name);
        fine.then(|| Some(name.to_string()))
    }

    fn answer(&self, request: &Request, target: &str, document: &mut impl Read) -> io::Result<Vec<u8>> {
        let status = |code: u16| Ok(Answer::new(request, code).finish());
        if !matches!(request.version[0], 1 | 2) {
            return status(0x0503);
        }
        let named = request.value("printer-uri").or_else(|| request.value("job-uri")).is_some();
        let unsaid = request.operation == 0x0006 && request.value("last-document").is_none();
        if !request.well_formed() || !named || unsaid {
            return status(0x0400);
        }
        let Some(printer) = self.printer(target) else { return status(0x0406) };
        let job_id = request.number("job-id").or_else(|| {
            let uri = request.text("job-uri").unwrap_or(target);
            uri.rsplit_once("/jobs/")?.1.parse().ok()
        });
        let job = job_id.and_then(|id| self.jobs.lock().unwrap().iter().find(|j| j.id == id).cloned());
        match request.operation {
            // Print-Job
            0x0002 => {
                let job = self.new_job(ticket(request, &printer), 5);
                self.print(request, job, document)
            }
            // Validate-Job
            0x0004 => match request.text("document-format") {
                Some(format) if !formats().contains(&format) => status(0x040a),
                _ => status(0),
            },
            // Create-Job
            0x0005 => Ok(self.job_answer(request, 0, &self.new_job(ticket(request, &printer), 4))),
            // Send-Document
            0x0006 => match job {
                Some(job) if job.state == 4 => self.print(request, job, document),
                Some(job) => {
                    // A last, empty one only closes the job; more to print would be a second document.
                    let more = document.read(&mut [0])? != 0;
                    Ok(self.job_answer(request, if more { 0x0509 } else { 0 }, &job))
                }
                None => status(0x0406),
            },
            // Cancel-Job: what has been handed to the Mac is the Mac's.
            0x0008 => match job {
                Some(job) if job.state == 4 => {
                    self.set_state(job.id, 7);
                    status(0)
                }
                Some(_) => status(0x0404),
                None => status(0x0406),
            },
            // Get-Job-Attributes
            0x0009 => match job {
                Some(job) => Ok(self.job_answer(request, 0, &job)),
                None => status(0x0406),
            },
            // Get-Jobs
            0x000a => {
                let done = request.text("which-jobs") == Some("completed");
                let mut answer = Answer::new(request, 0);
                // Which job is which, unless more is asked for.
                let default = || vec!["job-id".into(), "job-uri".into()];
                if let Some(names) =
                    wanted(request).or_else(|| request.value("requested-attributes").is_none().then(default))
                {
                    answer.only(names);
                }
                for job in self.jobs.lock().unwrap().iter().filter(|j| (j.state >= 7) == done) {
                    self.describe_job(&mut answer, job);
                }
                Ok(answer.finish())
            }
            // Get-Printer-Attributes
            0x000b => Ok(self.describe_printer(request, &printer)),
            // Cancel-My-Jobs, Close-Job and Identify-Printer: there is nothing to do.
            0x0039..=0x003c => status(0),
            _ => status(0x0501),
        }
    }

    fn new_job(&self, ticket: Ticket, state: i32) -> Job {
        let job = Job { id: self.next_job.fetch_add(1, Ordering::Relaxed) as i32, ticket, state };
        let mut jobs = self.jobs.lock().unwrap();
        if jobs.len() == REMEMBERED {
            jobs.remove(0);
        }
        jobs.push(job.clone());
        job
    }

    fn set_state(&self, id: i32, state: i32) {
        if let Some(job) = self.jobs.lock().unwrap().iter_mut().find(|j| j.id == id) {
            job.state = state;
        }
    }

    /// Take the document of `job` and hand it to the Mac.
    fn print(&self, request: &Request, job: Job, document: &mut impl Read) -> io::Result<Vec<u8>> {
        let allowed = self.allowance.lock().unwrap().take(Instant::now());
        if let Err((status, news)) = allowed {
            if news {
                eprintln!(
                    "[notvm] the machine is printing too much: jobs are refused (at most {JOBS_A_MINUTE} a minute and \
                     {JOBS_A_RUN} in a run)"
                );
            }
            self.set_state(job.id, 8);
            return Ok(self.job_answer(request, status, &Job { state: 8, ..job }));
        }
        self.set_state(job.id, 5);
        let result = self.hand_over(&job.ticket, document);
        let (status, state) = match result {
            Ok(()) => (0, 9),
            Err((status, why)) => {
                eprintln!("[notvm] could not print \"{}\": {why}", job.ticket.title);
                (status, 8)
            }
        };
        self.set_state(job.id, state);
        Ok(self.job_answer(request, status, &Job { state, ..job }))
    }

    fn hand_over(&self, ticket: &Ticket, document: &mut impl Read) -> Result<(), (u16, String)> {
        let failed = |e: io::Error| (0x0500, e.to_string());
        let (held, mut file) = temporary().map_err(failed)?;
        // A document cut off on the way is an error here, so half of one is never printed.
        let size = io::copy(&mut document.take(MOST + 1), &mut file).map_err(failed)?;
        if size > MOST {
            return Err((0x0408, "the document is larger than 256 MB".into()));
        }
        // Told by what it begins with, whatever it is said to be: the Mac would take other things, as they come. Nothing
        // that is not a PDF, a JPEG, a PNG or raster that becomes a PDF goes any further.
        let mut start = [0; 12];
        let mut file = File::open(&held.0).map_err(failed)?;
        let read = file.read(&mut start).map_err(failed)?;
        if document_kind(&start[..read]).is_some() {
            return self.spool.print(ticket, &held.0).map_err(|e| (0x0500, e));
        }
        if read < 12 || &start != b"RaS2PwgRaste" {
            return Err((0x040a, "not a PDF, a JPEG, a PNG or PWG raster".into()));
        }
        let (pdf, out) = temporary().map_err(failed)?;
        let from = File::open(&held.0).map_err(failed)?;
        raster::to_pdf(&mut BufReader::new(from), &mut BufWriter::new(out)).map_err(|e| (0x0412, e.to_string()))?;
        self.spool.print(ticket, &pdf.0).map_err(|e| (0x0500, e))
    }

    fn describe_job(&self, answer: &mut Answer, job: &Job) {
        let reason = match job.state {
            4 => "job-incoming",
            7 => "job-canceled-by-user",
            8 => "aborted-by-system",
            9 => "job-completed-successfully",
            _ => "job-printing",
        };
        answer.group(JOB);
        answer.add("job-id", &[Value::Integer(job.id)]);
        answer.add("job-uri", &[Value::Uri(format!("ipp://{}:{PORT}/jobs/{}", self.host, job.id))]);
        answer.add("job-printer-uri", &[Value::Uri(self.uri(&job.ticket.printer))]);
        answer.add("job-name", &[Value::Name(job.ticket.title.clone())]);
        answer.add("job-state", &[Value::Enum(job.state)]);
        answer.add("job-state-reasons", &[Value::Keyword(reason.into())]);
        answer.add("job-originating-user-name", &[Value::Name("guest".into())]);
        // Times are not kept: everything happens as it is asked.
        let now = Value::Integer(self.up_time());
        for name in ["time-at-creation", "time-at-processing", "time-at-completed", "job-printer-up-time"] {
            answer.add(name, std::slice::from_ref(&now));
        }
    }

    fn up_time(&self) -> i32 {
        self.started.elapsed().as_secs() as i32 + 1
    }

    fn job_answer(&self, request: &Request, status: u16, job: &Job) -> Vec<u8> {
        let mut answer = Answer::new(request, status);
        // What is asked about one job is filtered; what making one answers is not.
        if let (0x0009, Some(names)) = (request.operation, wanted(request)) {
            answer.only(names);
        }
        self.describe_job(&mut answer, job);
        answer.finish()
    }

    fn describe_printer(&self, request: &Request, printer: &Option<String>) -> Vec<u8> {
        use Value::{Boolean, Charset, Collection, Enum, Integer, Keyword, Language, Mime, Name, Range, Resolution};
        use Value::{Scheme, Text, Uri};
        let mut answer = Answer::new(request, 0);
        answer.group(PRINTER);
        if let Some(names) = wanted(request) {
            answer.only(names);
        }
        let mut add = |name: &str, values: &[Value]| answer.add(name, values);
        let words = |list: &[&str]| list.iter().map(|w| Keyword(w.to_string())).collect::<Vec<_>>();
        let name = printer.clone().unwrap_or_else(|| self.spool.default_name());
        let queued = self.jobs.lock().unwrap().iter().filter(|j| j.state < 7).count();
        add("printer-uri-supported", &[Uri(self.uri(printer))]);
        add("uri-security-supported", &words(&["none"]));
        add("uri-authentication-supported", &words(&["none"]));
        add("printer-name", &[Name(name.clone())]);
        add("printer-info", &[Text(self.spool.describe(&name))]);
        add("printer-location", &[Text("On the Mac".into())]);
        add("printer-make-and-model", &[Text("notvm Mac printer".into())]);
        add("printer-device-id", &[Text("MFG:notvm;MDL:Mac printer;CMD:PDF,PWGRaster,JPEG;".into())]);
        // One per printer, the same from one start to the next.
        let mark = name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
        add("printer-uuid", &[Uri(format!("urn:uuid:6e6f7476-6d00-4000-8000-{:012x}", mark & 0xffff_ffff_ffff))]);
        add("printer-state", &[Enum(3)]);
        add("printer-state-reasons", &words(&["none"]));
        add("printer-is-accepting-jobs", &[Boolean(true)]);
        add("printer-up-time", &[Integer(self.up_time())]);
        add("printer-more-info", &[Uri(format!("http://{}:{PORT}/", self.host))]);
        add("pages-per-minute", &[Integer(10)]);
        add("pages-per-minute-color", &[Integer(8)]);
        add("identify-actions-default", &words(&["display"]));
        add("identify-actions-supported", &words(&["display"]));
        add("queued-job-count", &[Integer(queued as i32)]);
        add("ipp-versions-supported", &words(&["1.1", "2.0"]));
        let operations = [0x0002, 0x0004, 0x0005, 0x0006, 0x0008, 0x0009, 0x000a, 0x000b, 0x0039, 0x003b, 0x003c];
        add("operations-supported", &operations.map(Enum));
        add("charset-configured", &[Charset("utf-8".into())]);
        add("charset-supported", &[Charset("utf-8".into())]);
        add("natural-language-configured", &[Language("en".into())]);
        add("generated-natural-language-supported", &[Language("en".into())]);
        add("printer-get-attributes-supported", &words(&["document-format"]));
        add("uri-schemes-supported", &[Scheme("ipp".into())]);
        add("document-format-default", &[Mime("application/pdf".into())]);
        add("document-format-preferred", &[Mime("application/pdf".into())]);
        add("document-format-supported", &formats().map(|f| Mime(f.into())));
        add("pdl-override-supported", &words(&["attempted"]));
        add("compression-supported", &words(&["none"]));
        add("multiple-document-jobs-supported", &[Boolean(false)]);
        add("multiple-operation-time-out", &[Integer(IDLE.as_secs() as i32)]);
        add("which-jobs-supported", &words(&["completed", "not-completed"]));
        let attributes = ["copies", "media", "media-col", "sides", "print-color-mode", "orientation-requested"];
        add("job-creation-attributes-supported", &words(&attributes));
        add("copies-default", &[Integer(1)]);
        add("copies-supported", &[Range(1, 99)]);
        add("sides-default", &words(&["one-sided"]));
        add("sides-supported", &words(&["one-sided", "two-sided-long-edge", "two-sided-short-edge"]));
        add("color-supported", &[Boolean(true)]);
        add("print-color-mode-default", &words(&["auto"]));
        add("print-color-mode-supported", &words(&["auto", "color", "monochrome"]));
        add("print-quality-default", &[Enum(4)]);
        add("print-quality-supported", &[Enum(4)]);
        add("orientation-requested-default", &[Enum(3)]);
        add("orientation-requested-supported", &[Enum(3), Enum(4)]);
        add("finishings-default", &[Enum(3)]);
        add("finishings-supported", &[Enum(3)]);
        add("output-bin-default", &words(&["face-down"]));
        add("output-bin-supported", &words(&["face-down"]));
        add("printer-resolution-default", &[Resolution(300)]);
        add("printer-resolution-supported", &[Resolution(300)]);
        add("pwg-raster-document-resolution-supported", &[Resolution(300)]);
        add("pwg-raster-document-type-supported", &words(&["sgray_8", "srgb_8"]));
        add("pwg-raster-document-sheet-back", &words(&["normal"]));
        let size =
            |x: i32, y: i32| Collection(vec![("x-dimension", vec![Integer(x)]), ("y-dimension", vec![Integer(y)])]);
        let column = |&(media, x, y): &(&str, i32, i32)| {
            let mut members = vec![("media-key", vec![Keyword(media.into())]), ("media-size", vec![size(x, y)])];
            for edge in ["media-top-margin", "media-bottom-margin", "media-left-margin", "media-right-margin"] {
                members.push((edge, vec![Integer(MARGIN)]));
            }
            members.push(("media-source", vec![Keyword("auto".into())]));
            members.push(("media-type", vec![Keyword("stationery".into())]));
            Collection(members)
        };
        let media: Vec<Value> = PAPER.iter().map(|p| Keyword(p.0.into())).collect();
        add("media-default", &media[..1]);
        add("media-ready", &media[..1]);
        add("media-supported", &media);
        add("media-size-supported", &PAPER.map(|p| size(p.1, p.2)));
        add("media-col-default", &[column(&PAPER[0])]);
        add("media-col-ready", &[column(&PAPER[0])]);
        add("media-col-database", &PAPER.each_ref().map(column));
        let members = ["media-size", "media-top-margin", "media-bottom-margin", "media-left-margin"];
        let more = ["media-right-margin", "media-source", "media-type"];
        add("media-col-supported", &words(&[&members[..], &more].concat()));
        for edge in ["top", "bottom", "left", "right"] {
            add(&format!("media-{edge}-margin-supported"), &[Integer(MARGIN)]);
        }
        add("media-source-supported", &words(&["auto"]));
        add("media-type-supported", &words(&["stationery"]));
        answer.finish()
    }
}

/// The attributes a request names, unless it asks for all of them or for a whole group.
fn wanted(request: &Request) -> Option<Vec<String>> {
    let mut names = Vec::new();
    for name in request.values("requested-attributes") {
        let name = String::from_utf8_lossy(name).into_owned();
        if matches!(name.as_str(), "all" | "printer-description" | "job-template" | "job-description") {
            return None;
        }
        names.push(name);
    }
    (!names.is_empty()).then_some(names)
}

fn formats() -> [&'static str; 5] {
    ["application/pdf", "image/pwg-raster", "image/jpeg", "image/png", "application/octet-stream"]
}

fn respond(to: &mut TcpStream, status: &str, body: &[u8], close: bool) -> io::Result<()> {
    let close = if close { "Connection: close\r\n" } else { "" };
    let mut out =
        format!("HTTP/1.1 {status}\r\nContent-Type: application/ipp\r\nContent-Length: {}\r\n{close}\r\n", body.len())
            .into_bytes();
    out.extend_from_slice(body);
    to.write_all(&out)
}

#[cfg(test)]
mod tests;
