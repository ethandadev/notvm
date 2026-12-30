//! What the supervisor, which is not sandboxed, does for the sandboxed process that runs the machine.
//!
//! The control socket is the supervisor's. A request reaches it from outside the sandbox, so what files it names are
//! the user's to give: the supervisor makes a token for each, and passes the request on with them. The sandbox cannot
//! connect to the socket itself, nor make such tokens. In the other direction the machine's process can only ask for
//! three things: to have a printed document shown, which is checked here as anything from the guest would be, to have
//! a line about its window's place kept beside the disk, and to have a link opened, which the person at the Mac is
//! asked about first ([`weblink`]).

use crate::control::{self, Request};
use crate::{snapshot, weblink};
use notvm_core::sandbox::{self, Extension};
use notvm_display::place;
use notvm_net::printing::{self, Saver};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Set for a sandboxed child to the descriptor of its channel to the supervisor.
const BROKER_ENV: &str = "NOTVM_BROKER_FD";

/// The name of a machine's temporary folder, before its supervisor's process number.
const TEMPORARY: &str = "notvm-vmm-";

/// The most often a document is shown.
const SHOW_EVERY: Duration = Duration::from_secs(1);

/// What a line from the machine's process about its window starts with; the others are paths, which start with `/`.
const WINDOW: &str = "window ";

/// The name under which `path` is written before it is renamed into place by the process `pid`.
pub fn temporary(path: &Path, pid: u32) -> PathBuf {
    with_ending(path, &format!(".{pid}.tmp"))
}

fn with_ending(path: &Path, ending: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(ending);
    name.into()
}

/// The files that doing `request` needs, for a machine whose process is `pid`, and whether each is written.
fn needs(request: &Request, pid: u32) -> Vec<(PathBuf, bool)> {
    match request {
        Request::OnMonitor(_, request) => needs(request, pid),
        Request::Screenshot { path, .. } => vec![(path.clone(), true), (temporary(path, pid), true)],
        // As `notvm_display::record` names its unfinished file.
        Request::Record { path, .. } => {
            vec![(path.clone(), true), (with_ending(path, &format!(".{pid}.part.mp4")), true)]
        }
        Request::Attach(path) => vec![(path.clone(), true)],
        Request::Send(path) => vec![(path.clone(), false)],
        // Read to be copied into the stick, which is made in the machine's own temporary folder.
        Request::UsbStick { paths, .. } => paths.iter().map(|path| (path.clone(), false)).collect(),
        // The disk and the files beside it, and the names they have while they are being copied.
        Request::Fork(to) => std::iter::once(String::new())
            .chain(snapshot::STATE.iter().chain(&["suspend"]).map(|kind| format!(".{kind}")))
            .flat_map(|ending| {
                let made = with_ending(to, &ending);
                let part = made.file_name().map(|name| {
                    let mut part = std::ffi::OsString::from(".");
                    part.push(name);
                    part.push(".part");
                    made.with_file_name(part)
                });
                [Some(made), part].into_iter().flatten()
            })
            .chain([with_ending(to, ".suspend.partial")])
            .map(|path| (path, true))
            .collect(),
        _ => Vec::new(),
    }
}

/// The child of the moment: where requests for it go.
struct Child {
    channel: UnixStream,
    pid: u32,
}

/// The supervisor's side.
pub struct Broker {
    child: Arc<Mutex<Option<Child>>>,
    /// The temporary directory of the children, in place of the one every program of the user's shares.
    temporary: PathBuf,
    /// Where documents the guest prints are saved.
    prints: PathBuf,
    /// Where the window's place is kept.
    window: Option<PathBuf>,
    /// What the machine is called.
    name: String,
}

impl Broker {
    /// Prepare for sandboxed children of the machine called `name` on `disk`.
    pub fn start(disk: Option<&Path>, disposable: bool, name: &str) -> io::Result<Broker> {
        sweep(&std::env::temp_dir());
        let temporary = std::env::temp_dir().join(format!("{TEMPORARY}{}", std::process::id()));
        match std::os::unix::fs::DirBuilderExt::mode(&mut fs::DirBuilder::new(), 0o700).create(&temporary) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        let child = Arc::new(Mutex::new(None::<Child>));
        if let Some(disk) = disk {
            match control::bind(disk, !disposable) {
                Ok(Some(listener)) => relay(listener, child.clone()),
                Ok(None) => {}
                Err(e) => eprintln!("notvm: no control socket: {e}"),
            }
        }
        let window = disk.map(place::file_of);
        Ok(Broker { child, temporary, prints: Saver::folder_for(name), window, name: name.into() })
    }

    /// Give `command` what a sandboxed child is started with. The first of the two returned is its end of the
    /// channel, to be held until it has started.
    pub fn prepare(&self, command: &mut Command) -> io::Result<(OwnedFd, UnixStream)> {
        let (ours, theirs) = UnixStream::pair()?;
        let theirs = OwnedFd::from(theirs);
        let fd = theirs.as_raw_fd();
        command.env(BROKER_ENV, fd.to_string()).env("TMPDIR", &self.temporary);
        // SAFETY: only a call that is safe between `fork` and `exec`, on a descriptor that stays open until then.
        unsafe {
            command.pre_exec(move || match libc::fcntl(fd, libc::F_SETFD, 0) {
                -1 => Err(io::Error::last_os_error()),
                _ => Ok(()),
            });
        }
        Ok((theirs, ours))
    }

    /// The child `pid` has started: send it the requests, and answer it.
    pub fn serve(&self, channel: (OwnedFd, UnixStream), pid: u32) {
        let (theirs, ours) = channel;
        drop(theirs);
        let Ok(asked) = ours.try_clone() else { return };
        *self.child.lock().unwrap() = Some(Child { channel: ours, pid });
        let prints = self.prints.clone();
        let window = self.window.clone();
        let name = self.name.clone();
        std::thread::spawn(move || {
            let mut shown = None::<Instant>;
            let mut asked = BufReader::new(asked);
            let mut line = Vec::new();
            // No line is longer than a path, and none is kept that is.
            while let Ok(1..) = (&mut asked).take(4096).read_until(b'\n', &mut line) {
                if line.pop() == Some(b'\n') {
                    if let Some(file) = window.as_deref() {
                        if keep_line(file, &line) {
                            line.clear();
                            continue;
                        }
                    }
                    if let Some(link) = line.strip_prefix(weblink::LINK.as_bytes()) {
                        if let Ok(link) = std::str::from_utf8(link) {
                            weblink::ask(link, &name);
                        }
                        line.clear();
                        continue;
                    }
                    let path = PathBuf::from(<std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(
                        std::mem::take(&mut line),
                    ));
                    if is_print(&path, &prints) && shown.is_none_or(|at| at.elapsed() >= SHOW_EVERY) {
                        shown = Some(Instant::now());
                        printing::show_in_preview(&path);
                    }
                }
                line.clear();
            }
        });
    }
}

/// Keep `line` in `file` if it is about the window: only what [`place::write`] can read is written.
fn keep_line(file: &Path, line: &[u8]) -> bool {
    let Some(rest) = line.strip_prefix(WINDOW.as_bytes()) else { return false };
    if let Ok(rest) = std::str::from_utf8(rest) {
        keep(file, rest);
    }
    true
}

/// Keep a line about the window, or say why not.
fn keep(file: &Path, line: &str) {
    if let Err(e) = place::write(file, line) {
        eprintln!("notvm: cannot keep the window's place in {}: {e}", file.display());
    }
}

/// Keep the window's place beside `disk`, for a machine that is not sandboxed and writes the file itself.
pub fn keep_window(disk: &Path) {
    let file = place::file_of(disk);
    place::keep_in(file.clone(), move |line| keep(&file, line));
}

/// Take away the temporary folders of supervisors that were killed, and with them what their machines had there,
/// such as the image of a USB stick. A sandboxed machine sees only its own folder, so it cannot do this itself.
fn sweep(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let pid = name.to_str().and_then(|n| n.strip_prefix(TEMPORARY)).and_then(|n| n.parse::<libc::pid_t>().ok());
        let Some(pid) = pid.filter(|&pid| pid > 0) else { continue };
        // SAFETY: signal 0 only asks whether the process is there.
        let gone =
            unsafe { libc::kill(pid, 0) } == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        // Not through a link, which is no folder of ours.
        if gone && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

impl Drop for Broker {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.temporary);
    }
}

/// Whether `path` is a document in the folder of prints, and no link out of it.
fn is_print(path: &Path, prints: &Path) -> bool {
    let document = path.extension().is_some_and(|e| e == "pdf" || e == "jpg" || e == "png");
    document
        && fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() <= printing::MOST_JOB_BYTES)
        && path.parent().is_some_and(|parent| sandbox::resolved(parent) == sandbox::resolved(prints))
        && has_document_start(path)
}

/// Whether the file begins like a PDF, a JPEG or a PNG: a name is the sandboxed process's to choose, the bytes are the
/// guest's, and neither is taken for what Preview is shown. Opened without following a link.
fn has_document_start(path: &Path) -> bool {
    use std::os::unix::fs::OpenOptionsExt;
    let Ok(mut file) = fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(path) else {
        return false;
    };
    let mut start = [0; 8];
    let read = file.read(&mut start).unwrap_or(0);
    printing::document_kind(&start[..read]).is_some()
}

/// Pass each request on `listener` to the child, with the tokens for what it names, and its answer back.
fn relay(listener: UnixListener, child: Arc<Mutex<Option<Child>>>) {
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let child = child.clone();
            std::thread::spawn(move || {
                let _ = pass_on(client, &child);
            });
        }
    });
}

fn pass_on(client: UnixStream, child: &Mutex<Option<Child>>) -> io::Result<()> {
    client.set_read_timeout(Some(Duration::from_secs(1)))?;
    let line = control::request_line(&mut BufReader::new(&client))?;
    let (mut ours, theirs) = UnixStream::pair()?;
    let tokens = {
        let child = child.lock().unwrap();
        let child = child.as_ref().ok_or_else(|| io::Error::other("no machine yet"))?;
        let needs = control::parse(&line).map(|request| needs(&request, child.pid)).unwrap_or_default();
        let tokens = needs.iter().filter_map(|(path, write)| sandbox::issue(path, *write).ok());
        let tokens = tokens.collect::<Vec<_>>().join("\t");
        send_descriptor(&child.channel, theirs.as_raw_fd())?;
        tokens
    };
    // Our copy of the child's end is held until the child says it has its own: macOS can take a socket that is only
    // on its way in a message for one nothing can reach, and shut it.
    ours.set_read_timeout(Some(Duration::from_secs(10)))?;
    ours.read_exact(&mut [0])?;
    ours.set_read_timeout(None)?;
    drop(theirs);
    writeln!(ours, "{tokens}\n{line}")?;
    io::copy(&mut ours, &mut &client).map(drop)
}

/// The child's end of the channel, if this process has one.
pub fn inherited() -> Option<UnixStream> {
    let fd: RawFd = std::env::var(BROKER_ENV).ok()?.parse().ok()?;
    // SAFETY: the supervisor left this descriptor open for us, and nothing else here takes it.
    let channel = UnixStream::from(unsafe { OwnedFd::from_raw_fd(fd) });
    // Not for the programs this one starts.
    // SAFETY: an open descriptor of ours.
    unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    Some(channel)
}

/// Have documents the guest prints shown by the supervisor, since the sandbox may not start Preview.
fn show_through(channel: Arc<Mutex<UnixStream>>) {
    printing::open_documents_with(move |path| {
        let mut line = path.as_os_str().as_encoded_bytes().to_vec();
        if !line.contains(&b'\n') {
            line.push(b'\n');
            let _ = channel.lock().unwrap().write_all(&line);
        }
    });
}

/// Answer the requests the supervisor passes on about the machine running `disk`.
pub fn serve(channel: UnixStream, disk: &Path, actions: control::Actions) -> io::Result<()> {
    // One writer at a time, so that two lines are never mixed.
    let up = Arc::new(Mutex::new(channel.try_clone()?));
    show_through(up.clone());
    let places = up.clone();
    place::keep_in(place::file_of(disk), move |line| {
        let _ = places.lock().unwrap().write_all(format!("{WINDOW}{line}\n").as_bytes());
    });
    let links = up;
    notvm_display::live::open_links_with(move |link| {
        if !link.contains('\n') {
            let _ = links.lock().unwrap().write_all(format!("{}{link}\n", weblink::LINK).as_bytes());
        }
    });
    let (disk, actions) = (Arc::new(fs::canonicalize(disk)?), Arc::new(actions));
    std::thread::spawn(move || {
        while let Ok(request) = receive_descriptor(&channel) {
            let (disk, actions) = (disk.clone(), actions.clone());
            std::thread::spawn(move || {
                let _ = answer(UnixStream::from(request), &disk, &actions);
            });
        }
    });
    Ok(())
}

fn answer(mut stream: UnixStream, disk: &Path, actions: &control::Actions) -> io::Result<()> {
    // The socket is here: the supervisor may close its copy.
    stream.write_all(&[0])?;
    let mut stream = BufReader::new(stream);
    // Not held to the length of a request: each file a request names has a token here, which is longer than its path.
    let mut tokens = String::new();
    stream.read_line(&mut tokens)?;
    let tokens = tokens.trim_end_matches('\n');
    let granted: Vec<Extension> =
        tokens.split('\t').filter(|t| !t.is_empty()).filter_map(|t| Extension::consume(t).ok()).collect();
    // What goes on using its files after the answer keeps them: a recording, a drive, a file on its way to the guest.
    // A screenshot is done with by then, and the app asks for one every other second.
    let mut peek = stream.fill_buf()?;
    let done_with = peek.read_line(&mut String::new()).is_ok() && stream.buffer().starts_with(b"screenshot ");
    let answered = control::answer(stream, disk, actions);
    if !done_with {
        granted.into_iter().for_each(Extension::keep);
    }
    answered
}

/// Room for one descriptor in a message's control data.
#[repr(C, align(8))]
struct Control([u8; 32]);

fn message(byte: &mut u8, part: &mut libc::iovec, control: &mut Control) -> libc::msghdr {
    *part = libc::iovec { iov_base: (byte as *mut u8).cast(), iov_len: 1 };
    // SAFETY: a header of zeroes is one with nothing in it.
    let mut header: libc::msghdr = unsafe { std::mem::zeroed() };
    header.msg_iov = part;
    header.msg_iovlen = 1;
    header.msg_control = control.0.as_mut_ptr().cast();
    // SAFETY: only arithmetic.
    header.msg_controllen = unsafe { libc::CMSG_SPACE(size_of::<RawFd>() as u32) };
    header
}

fn send_descriptor(channel: &UnixStream, fd: RawFd) -> io::Result<()> {
    let (mut byte, mut control) = (0u8, Control([0; 32]));
    let mut part = libc::iovec { iov_base: std::ptr::null_mut(), iov_len: 0 };
    let header = message(&mut byte, &mut part, &mut control);
    // SAFETY: the control data has room for a header and one descriptor, and the message's parts outlive the call.
    let sent = unsafe {
        let first = libc::CMSG_FIRSTHDR(&header);
        (*first).cmsg_level = libc::SOL_SOCKET;
        (*first).cmsg_type = libc::SCM_RIGHTS;
        (*first).cmsg_len = libc::CMSG_LEN(size_of::<RawFd>() as u32);
        std::ptr::write_unaligned(libc::CMSG_DATA(first).cast::<RawFd>(), fd);
        libc::sendmsg(channel.as_raw_fd(), &header, 0)
    };
    if sent == 1 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn receive_descriptor(channel: &UnixStream) -> io::Result<OwnedFd> {
    let (mut byte, mut control) = (0u8, Control([0; 32]));
    let mut part = libc::iovec { iov_base: std::ptr::null_mut(), iov_len: 0 };
    let mut header = message(&mut byte, &mut part, &mut control);
    // SAFETY: as in sending; what arrives is checked before it is taken for a descriptor, which is then ours.
    unsafe {
        if libc::recvmsg(channel.as_raw_fd(), &mut header, 0) != 1 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let first = libc::CMSG_FIRSTHDR(&header);
        if first.is_null() || (*first).cmsg_type != libc::SCM_RIGHTS {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let fd = std::ptr::read_unaligned(libc::CMSG_DATA(first).cast::<RawFd>());
        libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        Ok(OwnedFd::from_raw_fd(fd))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_descriptor_goes_over_the_channel() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let (mut held, passed) = UnixStream::pair().unwrap();
        send_descriptor(&ours, passed.as_raw_fd()).unwrap();
        drop(passed);
        let mut got = UnixStream::from(receive_descriptor(&theirs).unwrap());
        got.write_all(b"through").unwrap();
        let mut read = [0; 7];
        held.read_exact(&mut read).unwrap();
        assert_eq!(&read, b"through");
        drop(ours);
        assert!(receive_descriptor(&theirs).is_err());
    }

    #[test]
    fn only_a_line_about_the_window_is_kept() {
        let dir = std::env::temp_dir().join(format!("notvm-broker-window-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("disk.window");
        assert!(!keep_line(&file, b"/a/print.pdf") && !file.exists());
        assert!(keep_line(&file, b"window anything at all") && !file.exists());
        assert!(keep_line(&file, b"window told"));
        assert_eq!(fs::read_to_string(&file).unwrap(), "told\n");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_what_a_request_names_is_needed() {
        let paths = |line: &str| needs(&control::parse(line).unwrap(), 7);
        assert!(paths("shutdown").is_empty() && paths("detach /d/a.img").is_empty());
        assert_eq!(paths("send /d/file"), [("/d/file".into(), false)]);
        assert_eq!(paths("usb-stick ro /d/a b\t/e"), [("/d/a b".into(), false), ("/e".into(), false)]);
        assert!(paths("usb-stick eject").is_empty());
        assert_eq!(paths("screenshot 0 /d/s.png"), [("/d/s.png".into(), true), ("/d/s.png.7.tmp".into(), true)]);
        assert_eq!(paths("record 0 /d/r.mp4")[1].0, Path::new("/d/r.mp4.7.part.mp4"));
        assert_eq!(paths("record monitor=1 0 /d/r.mp4"), paths("record 0 /d/r.mp4"));
        let fork: Vec<PathBuf> = paths("fork /d/new.img").into_iter().map(|(path, _)| path).collect();
        for name in [
            "new.img",
            ".new.img.part",
            "new.img.tpm",
            ".new.img.nvram.part",
            "new.img.fingerprint",
            ".new.img.fingerprint.part",
            "new.img.suspend.partial",
        ] {
            assert!(fork.contains(&Path::new("/d").join(name)), "{name}");
        }
    }

    #[test]
    fn a_request_for_many_files_arrives_whole_with_its_longer_tokens() {
        let dir = std::env::temp_dir().join(format!("notvm-broker-many-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("disk"), "").unwrap();
        // Real files: a token is only made for what is there.
        let files: Vec<String> = (0..500)
            .map(|n| {
                let file = dir.join(format!("holiday-{n:03}"));
                fs::write(&file, "").unwrap();
                file.to_str().unwrap().to_string()
            })
            .collect();
        let request = format!("usb-stick ro {}", files.join("\t"));
        assert!(request.len() < 64 << 10);

        let (channel, childs) = UnixStream::pair().unwrap();
        let actions = control::Actions {
            perform: Box::new(|request| match request {
                Request::UsbStick { paths, .. } if paths.len() == 500 => Ok(()),
                _ => Err("not the request that was made".into()),
            }),
            paused: Box::new(|| false),
            ports: Box::new(Vec::new),
            helper: Box::new(|| None),
            memory: Box::new(|| None),
        };
        serve(childs, &dir.join("disk"), actions).unwrap();
        let child = Mutex::new(Some(Child { channel, pid: std::process::id() }));
        let (mut client, supervisors) = UnixStream::pair().unwrap();
        let passing = std::thread::spawn(move || pass_on(supervisors, &child));
        writeln!(client, "{request}").unwrap();
        let mut answer = String::new();
        BufReader::new(client).read_line(&mut answer).unwrap();
        assert_eq!(answer, "ok\n");
        passing.join().unwrap().unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn no_request_is_lost_while_other_sockets_are_closed() {
        let dir = std::env::temp_dir().join(format!("notvm-broker-lost-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("disk"), "").unwrap();
        let (channel, childs) = UnixStream::pair().unwrap();
        let actions = control::Actions {
            perform: Box::new(|_| Ok(())),
            paused: Box::new(|| false),
            ports: Box::new(Vec::new),
            helper: Box::new(|| None),
            memory: Box::new(|| None),
        };
        serve(childs, &dir.join("disk"), actions).unwrap();
        let child = Arc::new(Mutex::new(Some(Child { channel, pid: std::process::id() })));
        // macOS looks for sockets that nothing can reach any more when one is closed while another is on its way in a
        // message, and takes one that only this process still held for such.
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let others: Vec<_> = (0..4)
            .map(|_| {
                let done = done.clone();
                std::thread::spawn(move || {
                    while !done.load(std::sync::atomic::Ordering::Relaxed) {
                        drop(UnixStream::pair());
                    }
                })
            })
            .collect();
        let lost = (0..5000)
            .filter(|_| {
                let (mut client, supervisors) = UnixStream::pair().unwrap();
                writeln!(client, "status").unwrap();
                let passed = pass_on(supervisors, &child);
                let mut answer = String::new();
                let _ = BufReader::new(client).read_line(&mut answer);
                passed.is_err() || !answer.starts_with("running ")
            })
            .count();
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        others.into_iter().for_each(|other| other.join().unwrap());
        assert_eq!(lost, 0);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_folders_of_killed_machines_are_taken_away() {
        let dir = std::env::temp_dir().join(format!("notvm-sweep-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        // Above any process number macOS gives. Nothing is started for one that has ended: a test's program holds the
        // other tests' locks for a moment.
        let dead = dir.join(format!("{TEMPORARY}{}", libc::pid_t::MAX));
        let live = dir.join(format!("{TEMPORARY}{}", std::process::id()));
        let other = dir.join(format!("{TEMPORARY}x"));
        for folder in [&dead, &live, &other] {
            fs::create_dir_all(folder).unwrap();
            fs::write(folder.join("notvm-usb-stick-1-1.img"), "stick").unwrap();
        }
        sweep(&dir);
        assert!(!dead.exists() && live.exists() && other.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_a_saved_print_is_shown() {
        let dir = std::env::temp_dir().join(format!("notvm-broker-{}", std::process::id()));
        fs::create_dir_all(dir.join("prints/below")).unwrap();
        let prints = dir.join("prints");
        for name in ["prints/a.pdf", "prints/below/c.pdf", "outside.pdf"] {
            fs::write(dir.join(name), "%PDF-1.4").unwrap();
        }
        fs::write(prints.join("b.command"), "%PDF-1.4").unwrap();
        // The name says PDF; the bytes do not.
        fs::write(prints.join("fake.pdf"), "<html>").unwrap();
        fs::write(prints.join("fake.png"), "%PDF-1.4").unwrap();
        fs::write(prints.join("real.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        fs::write(prints.join("empty.jpg"), "").unwrap();
        std::os::unix::fs::symlink(dir.join("outside.pdf"), prints.join("link.pdf")).unwrap();
        assert!(is_print(&prints.join("a.pdf"), &prints));
        assert!(is_print(&prints.join("real.png"), &prints));
        for name in ["b.command", "below/c.pdf", "link.pdf", "../outside.pdf", "gone.pdf", "fake.pdf", "empty.jpg"] {
            assert!(!is_print(&prints.join(name), &prints), "{name}");
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
