//! Where a printed document goes on the Mac: to one of its printers (`Lp`, in the parent), or saved as a file and shown
//! in Preview, which needs no printer at all. [`Choice`] offers both, and sends what is printed on the guest's default
//! printer to the saved-file one unless the user chose a printer of the Mac's for it.

use super::{Spool, Ticket};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// The name of the printer that saves to files, as the guest sees it at `/printers/<name>`.
pub const PDF_PRINTER: &str = "Preview";

/// What a document is by its first bytes, or `None` if it is none of a PDF, a JPEG or a PNG. Nothing is handed on to
/// the Mac's print system, or saved to be opened, without this saying it is one of the three.
pub fn document_kind(start: &[u8]) -> Option<&'static str> {
    if start.starts_with(b"%PDF-") {
        Some("pdf")
    } else if start.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if start.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else {
        None
    }
}

/// A name for a file that is safe to make out of what a guest called its job.
fn file_name(title: &str) -> String {
    let kept: String =
        title.chars().map(|c| if c.is_alphanumeric() || " -_.()+,&".contains(c) { c } else { '_' }).take(80).collect();
    let kept = kept.trim().trim_start_matches('.').trim();
    if kept.is_empty() {
        "Document".into()
    } else {
        kept.to_string()
    }
}

/// The local time as it goes into a file's name, such as `2026-03-14 09.26.53`.
fn stamp() -> String {
    // SAFETY: `localtime_r` fills a `tm` that is ours, `strftime` writes at most the length of the buffer and says how
    // much it wrote.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        let mut text = [0u8; 40];
        let length = libc::strftime(text.as_mut_ptr().cast(), text.len(), c"%Y-%m-%d %H.%M.%S".as_ptr(), &tm);
        String::from_utf8_lossy(&text[..length]).into_owned()
    }
}

/// The most a machine may save in one run, so that a guest cannot fill the Mac's disk with print jobs.
const MOST_BYTES: u64 = 2 << 30;
/// The most jobs a machine may save in one run.
const MOST_JOBS: u32 = 200;
/// The most one saved document may be. Preview is asked to open nothing larger (see `MOST_OPENED`).
pub const MOST_JOB_BYTES: u64 = 64 << 20;
/// How long after Preview was asked to show a job the next one may be: the others are saved all the same.
const OPEN_EVERY: Duration = Duration::from_secs(5);

/// What a run has saved so far, and when Preview was last asked to show one.
#[derive(Default)]
struct Spent {
    bytes: u64,
    jobs: u32,
    opened: Option<Instant>,
}

/// A virtual printer: each job is saved as a file in a folder, and shown in Preview. A run saves at most
/// [`MOST_BYTES`] and [`MOST_JOBS`], and has Preview show one job in [`OPEN_EVERY`].
/// What shows a saved document in place of [`show_in_preview`], where this process may not start programs that way.
static OPENER: OnceLock<Opener> = OnceLock::new();
type Opener = Box<dyn Fn(&Path) + Send + Sync>;

/// Have `open` show saved documents from now on: a sandboxed process asks one outside to do it.
pub fn open_documents_with(open: impl Fn(&Path) + Send + Sync + 'static) {
    let _ = OPENER.set(Box::new(open));
}

/// Show the document at `path`, which is absolute and so cannot be taken for an option, in Preview.
pub fn show_in_preview(path: &Path) {
    if let Ok(mut child) = Command::new("/usr/bin/open")
        .args(["-a", "Preview"])
        .arg(path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        std::thread::spawn(move || child.wait());
    }
}

pub struct Saver {
    folder: PathBuf,
    open: bool,
    spent: Mutex<Spent>,
    most: (u64, u32),
    every: Duration,
    /// The most one document may be.
    most_each: u64,
}

impl Saver {
    /// Save into `folder`, which is made (private to the user, 0700) when the first job comes. Only with `open` does
    /// Preview show each one: that is a guest's document handed to the Mac's PDF and image code, so it is the user's
    /// choice (`--print-open`), never the default.
    pub fn new(folder: PathBuf, open: bool) -> Saver {
        Saver {
            folder,
            open,
            spent: Mutex::default(),
            most: (MOST_BYTES, MOST_JOBS),
            every: OPEN_EVERY,
            most_each: MOST_JOB_BYTES,
        }
    }

    /// Room for a job of `bytes`, which is taken from what is left, or why there is none.
    fn reserve(&self, bytes: u64) -> Result<(), String> {
        let mut spent = self.spent.lock().unwrap();
        if spent.jobs >= self.most.1 {
            return Err(format!("{} print jobs have been saved: no more in this run", self.most.1));
        }
        if spent.bytes.saturating_add(bytes) > self.most.0 {
            return Err("the print jobs saved in this run have taken all the room they may".into());
        }
        spent.jobs += 1;
        spent.bytes += bytes;
        Ok(())
    }

    /// Whether Preview is to be asked to show a job now, which counts as asking if it is.
    fn open_due(&self, now: Instant) -> bool {
        let mut spent = self.spent.lock().unwrap();
        if spent.opened.is_some_and(|at| now.saturating_duration_since(at) < self.every) {
            return false;
        }
        spent.opened = Some(now);
        true
    }

    /// `~/Documents/notvm Prints/<machine>`, or with `NOTVM_PRINTS` that folder.
    pub fn folder_for(machine: &str) -> PathBuf {
        match std::env::var_os("NOTVM_PRINTS") {
            Some(folder) => PathBuf::from(folder),
            None => PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join("Documents/notvm Prints")
                .join(file_name(machine)),
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Whether saved documents are shown in Preview.
    pub fn opens(&self) -> bool {
        self.open
    }

    /// A new file in the folder for a document of `title`, like it if the name is taken.
    fn create(&self, title: &str, ending: &str) -> io::Result<(PathBuf, File)> {
        // A folder that is made here is the user's alone; one that was there keeps the mode it has.
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&self.folder)?;
        let base = format!("{} {}", stamp(), file_name(title));
        for number in 1..1000 {
            let name = if number == 1 { format!("{base}.{ending}") } else { format!("{base} {number}.{ending}") };
            let path = self.folder.join(name);
            // What the guest printed is the user's to read, as a document they wrote would be.
            match File::options().write(true).create_new(true).mode(0o600).open(&path) {
                Ok(file) => return Ok((path, file)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }
}

impl Spool for Saver {
    fn printers(&self) -> Vec<String> {
        Vec::new()
    }

    fn default_name(&self) -> String {
        PDF_PRINTER.into()
    }

    fn describe(&self, _name: &str) -> String {
        if self.open {
            "saved as a PDF on the Mac, in Documents/notvm Prints, and shown in Preview".into()
        } else {
            "saved as a PDF on the Mac, in Documents/notvm Prints".into()
        }
    }

    fn print(&self, ticket: &Ticket, document: &Path) -> Result<(), String> {
        let mut from = File::open(document).map_err(|e| e.to_string())?;
        let mut start = [0; 8];
        let read = from.read(&mut start).map_err(|e| e.to_string())?;
        let Some(ending) = document_kind(&start[..read]) else { return Err("not a PDF, a JPEG or a PNG".into()) };
        let length = from.metadata().map_err(|e| e.to_string())?.len();
        if length > self.most_each {
            return Err(format!("a document of more than {} MiB is not saved", self.most_each >> 20));
        }
        self.reserve(length)?;
        let (path, mut file) = self.create(&ticket.title, ending).map_err(|e| e.to_string())?;
        // What is copied is no more than what was counted.
        let copied = File::open(document).and_then(|again| io::copy(&mut again.take(length), &mut file));
        if let Err(e) = copied {
            let _ = fs::remove_file(&path);
            return Err(e.to_string());
        }
        eprintln!("notvm: print job saved as {}", path.display());
        if self.open && self.open_due(Instant::now()) {
            match OPENER.get() {
                Some(open) => open(&path),
                None => show_in_preview(&path),
            }
        }
        Ok(())
    }
}

/// The Mac's printers and a saving printer together. The guest's default printer (`/ipp/print`) is the saving one, or
/// with `default_on`, a printer of the Mac's; `/printers/Preview` is always the saving one, and every other name is a
/// printer of the Mac's.
pub struct Choice {
    mac: Box<dyn Spool>,
    saver: Box<dyn Spool>,
    /// The Mac printer the default printer prints on, where `Some(None)` is the Mac's own default one.
    default_on: Option<Option<String>>,
}

impl Choice {
    pub fn new(mac: Box<dyn Spool>, saver: Box<dyn Spool>, default_on: Option<Option<String>>) -> Choice {
        Choice { mac, saver, default_on }
    }

    /// For a machine called `machine`: saving into its folder of prints, with the Mac's printers beside it. `print_on`
    /// is the Mac printer for the default one: a name `lpstat -e` lists, or "default" for the Mac's default printer.
    /// `open` has Preview show each saved document (`--print-open`); without it nothing is opened.
    pub fn standard(machine: &str, print_on: Option<&str>, open: bool) -> Choice {
        let mac: Box<dyn Spool> = Box::new(super::Lp);
        let default_on = match print_on {
            None => None,
            Some("default") => Some(None),
            Some(name) if !name.starts_with('-') && mac.printers().iter().any(|p| p == name) => {
                Some(Some(name.to_string()))
            }
            Some(name) => {
                eprintln!("notvm: the Mac has no printer called {name}: printing is saved as files");
                None
            }
        };
        // `NOTVM_PREVIEW=0` still turns opening off, whatever was asked.
        let open = open && std::env::var_os("NOTVM_PREVIEW").is_none_or(|v| v != "0");
        Choice::new(mac, Box::new(Saver::new(Saver::folder_for(machine), open)), default_on)
    }
}

impl Spool for Choice {
    fn printers(&self) -> Vec<String> {
        let mut names = vec![PDF_PRINTER.to_string()];
        names.extend(self.mac.printers().into_iter().filter(|p| p != PDF_PRINTER));
        names
    }

    fn default_name(&self) -> String {
        match &self.default_on {
            None => self.saver.default_name(),
            Some(_) => self.mac.default_name(),
        }
    }

    fn describe(&self, name: &str) -> String {
        let saving = name == PDF_PRINTER || (name == self.default_name() && self.default_on.is_none());
        if saving {
            self.saver.describe(name)
        } else {
            self.mac.describe(name)
        }
    }

    fn print(&self, ticket: &Ticket, document: &Path) -> Result<(), String> {
        match (&ticket.printer, &self.default_on) {
            (Some(name), _) if name == PDF_PRINTER => self.saver.print(ticket, document),
            (Some(_), _) => self.mac.print(ticket, document),
            (None, None) => self.saver.print(ticket, document),
            (None, Some(on)) => self.mac.print(&Ticket { printer: on.clone(), ..ticket.clone() }, document),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn only_a_pdf_or_a_jpeg_is_one() {
        assert_eq!(document_kind(b"%PDF-1.7\n"), Some("pdf"));
        assert_eq!(document_kind(&[0xff, 0xd8, 0xff, 0xe0, 0, 0x10, b'J', b'F', b'I', b'F']), Some("jpg"));
        assert_eq!(document_kind(&[0xff, 0xd8, 0xff, 0xe1]), Some("jpg"), "Exif is a JPEG too");
        assert_eq!(document_kind(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"), Some("png"));
        assert_eq!(document_kind(b"\x89PNG\r\n"), None, "a PNG signature is eight bytes");
        for not in [
            &b"%!PS-Adobe-3.0"[..],
            b"<html>",
            b"\x1b%-12345X@PJL",
            b"RaS2PwgRaster",
            b"PDF-1.4",
            b"",
            b"%PDF",
            b"\xff\xd8",
        ] {
            assert_eq!(document_kind(not), None, "{not:?}");
        }
    }

    #[test]
    fn a_new_print_is_private_to_the_user() {
        use std::os::unix::fs::MetadataExt;
        let root = std::env::temp_dir().join(format!("notvm-print-mode-{}", std::process::id()));
        let saver = Saver::new(root.join("Prints"), false);
        let (path, _file) = saver.create("report", "pdf").unwrap();
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_folder_for_prints_is_private_when_it_is_made_and_a_big_job_is_refused() {
        use std::os::unix::fs::MetadataExt;
        let root = folder("private");
        let mut saver = Saver::new(root.join("Prints/Machine"), false);
        let pdf = document(&root, b"%PDF-1.4 the page");
        saver.print(&ticket(None, "a"), &pdf).unwrap();
        for dir in [saver.folder().to_path_buf(), root.join("Prints")] {
            assert_eq!(fs::metadata(&dir).unwrap().mode() & 0o777, 0o700, "{}", dir.display());
        }
        let file = fs::read_dir(saver.folder()).unwrap().next().unwrap().unwrap().path();
        assert_eq!(fs::metadata(&file).unwrap().mode() & 0o777, 0o600);
        saver.most_each = 10;
        let said = saver.print(&ticket(None, "b"), &pdf).unwrap_err();
        assert!(said.contains("not saved"), "{said}");
        assert_eq!(fs::read_dir(saver.folder()).unwrap().count(), 1);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_png_is_saved_as_one() {
        let root = folder("png");
        let saver = Saver::new(root.join("Prints"), false);
        let png = document(&root, b"\x89PNG\r\n\x1a\n....");
        saver.print(&ticket(None, "pic"), &png).unwrap();
        assert!(fs::read_dir(saver.folder()).unwrap().next().unwrap().unwrap().path().extension().unwrap() == "png");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_name_from_a_guest_stays_a_name() {
        assert_eq!(file_name("Report 2026 (final).docx"), "Report 2026 (final).docx");
        assert_eq!(file_name("../../etc/passwd"), "_.._etc_passwd");
        assert_eq!(file_name("a/b\\c\0d\ne"), "a_b_c_d_e");
        assert_eq!(file_name(".hidden"), "hidden");
        assert_eq!(file_name("   "), "Document");
        assert_eq!(file_name(&"x".repeat(500)).len(), 80);
        assert_eq!(file_name("日本語 ✓"), "日本語 _");
    }

    #[test]
    fn the_time_in_a_name_is_a_time() {
        let text = stamp();
        let shape: Vec<char> = text.chars().map(|c| if c.is_ascii_digit() { '9' } else { c }).collect();
        assert_eq!(shape.iter().collect::<String>(), "9999-99-99 99.99.99", "{text}");
    }

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("notvm-sink-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    fn document(folder: &Path, text: &[u8]) -> PathBuf {
        fs::create_dir_all(folder).unwrap();
        let path = folder.join("incoming");
        fs::write(&path, text).unwrap();
        path
    }

    fn ticket(printer: Option<&str>, title: &str) -> Ticket {
        Ticket { printer: printer.map(str::to_string), title: title.into(), copies: 1, ..Ticket::default() }
    }

    #[test]
    fn a_job_is_saved_in_the_machines_folder_and_never_over_another() {
        let root = folder("saver");
        let saver = Saver::new(root.join("Prints/My machine"), false);
        let pdf = document(&root, b"%PDF-1.4 the page");
        saver.print(&ticket(None, "Quarterly report"), &pdf).unwrap();
        saver.print(&ticket(None, "Quarterly report"), &pdf).unwrap();
        let jpeg = document(&root, &[0xff, 0xd8, 0xff, 0xe0, 1, 2, 3]);
        saver.print(&ticket(None, "A photo"), &jpeg).unwrap();
        let mut names: Vec<String> = fs::read_dir(saver.folder())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names.len(), 3, "{names:?}");
        assert!(names.iter().any(|n| n.ends_with(" Quarterly report.pdf")), "{names:?}");
        assert!(names.iter().any(|n| n.ends_with(" Quarterly report 2.pdf")), "{names:?}");
        assert!(names.iter().any(|n| n.ends_with(" A photo.jpg")), "{names:?}");
        let saved = fs::read(saver.folder().join(names.iter().find(|n| n.ends_with("report.pdf")).unwrap())).unwrap();
        assert_eq!(saved, b"%PDF-1.4 the page");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_run_saves_only_so_many_jobs_and_bytes() {
        let root = folder("caps");
        let pdf = document(&root, b"%PDF-1.4 the page");
        let mut saver = Saver::new(root.join("Prints"), false);
        saver.most = (u64::MAX, 3);
        for n in 0..3 {
            saver.print(&ticket(None, &format!("job {n}")), &pdf).unwrap();
        }
        assert!(saver.print(&ticket(None, "one more"), &pdf).is_err());
        assert_eq!(fs::read_dir(saver.folder()).unwrap().count(), 3);

        let mut saver = Saver::new(root.join("Bytes"), false);
        saver.most = (40, u32::MAX);
        saver.print(&ticket(None, "a"), &pdf).unwrap();
        saver.print(&ticket(None, "b"), &pdf).unwrap();
        assert!(saver.print(&ticket(None, "c"), &pdf).is_err(), "17 + 17 + 17 is more than 40");
        assert_eq!(fs::read_dir(saver.folder()).unwrap().count(), 2);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn preview_is_asked_to_show_a_job_only_now_and_then() {
        let saver = Saver::new(PathBuf::from("/nonexistent"), true);
        let start = Instant::now();
        assert!(saver.open_due(start));
        assert!(!saver.open_due(start + Duration::from_secs(1)));
        assert!(!saver.open_due(start + Duration::from_millis(4999)));
        assert!(saver.open_due(start + Duration::from_secs(5)));
        assert!(!saver.open_due(start + Duration::from_secs(6)));
    }

    #[test]
    fn what_is_not_a_document_is_not_saved_or_opened() {
        let root = folder("refuse");
        let saver = Saver::new(root.join("Prints"), false);
        let junk = document(&root, b"<script>alert(1)</script>");
        assert!(saver.print(&ticket(None, "x"), &junk).is_err());
        assert!(!root.join("Prints").exists(), "not even the folder is made");
        fs::remove_dir_all(&root).unwrap();
    }

    type Seen = Arc<Mutex<Vec<(&'static str, Option<String>)>>>;

    #[derive(Clone, Default)]
    struct Marked(Seen, &'static str);

    impl Spool for Marked {
        fn printers(&self) -> Vec<String> {
            vec!["Office".into(), PDF_PRINTER.into()]
        }
        fn print(&self, ticket: &Ticket, _: &Path) -> Result<(), String> {
            self.0.lock().unwrap().push((self.1, ticket.printer.clone()));
            Ok(())
        }
    }

    #[test]
    fn the_default_printer_saves_unless_a_mac_printer_was_chosen() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (mac, saver) = (Marked(seen.clone(), "mac"), Marked(seen.clone(), "saver"));
        let path = Path::new("/nonexistent");
        let route = |on: Option<Option<String>>, printer: Option<&str>| {
            let choice = Choice::new(Box::new(mac.clone()), Box::new(saver.clone()), on);
            seen.lock().unwrap().clear();
            choice.print(&ticket(printer, "t"), path).unwrap();
            let seen = seen.lock().unwrap().clone();
            seen
        };
        assert_eq!(route(None, None), [("saver", None)]);
        assert_eq!(route(None, Some(PDF_PRINTER)), [("saver", Some(PDF_PRINTER.to_string()))]);
        assert_eq!(route(None, Some("Office")), [("mac", Some("Office".to_string()))]);
        assert_eq!(route(Some(None), None), [("mac", None)], "the Mac's own default");
        assert_eq!(route(Some(Some("Office".into())), None), [("mac", Some("Office".to_string()))]);
        assert_eq!(route(Some(None), Some(PDF_PRINTER)), [("saver", Some(PDF_PRINTER.to_string()))]);
        // The saving printer is listed once, first, whatever the Mac has.
        let choice = Choice::new(Box::new(mac), Box::new(saver), None);
        assert_eq!(choice.printers(), [PDF_PRINTER, "Office"]);
    }
}
