//! A running machine listens on a Unix socket, so that it can be asked about and stopped from outside the terminal
//! it runs in: `notvm ps`, `notvm ctl`, and the app. The socket is named for the disk, in a directory only this user
//! can enter. A request is one line, and so is the answer.
use std::fs::{self, DirBuilder};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The directory of the sockets. It is under `/tmp` because the path of a socket may be only about a hundred bytes.
fn directory() -> io::Result<PathBuf> {
    // SAFETY: always succeeds.
    let user = unsafe { libc::getuid() };
    let directory = PathBuf::from(format!("/tmp/notvm-{user}"));
    match DirBuilder::new().mode(0o700).create(&directory) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    // Anyone may make a directory in /tmp first. Use it only if it is ours and closed to others.
    let found = fs::symlink_metadata(&directory)?;
    if !found.is_dir() || found.uid() != user || found.mode() & 0o077 != 0 {
        return Err(io::Error::other(format!("{} is not a private directory of ours", directory.display())));
    }
    Ok(directory)
}

/// FNV-1a. The app computes the same name from the same path.
fn name_of(path: &[u8]) -> String {
    let hash = path.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    format!("{hash:016x}.sock")
}

fn socket_of(disk: &Path) -> io::Result<PathBuf> {
    let real = fs::canonicalize(disk)?;
    Ok(directory()?.join(name_of(real.as_os_str().as_encoded_bytes())))
}

/// What a running machine can be asked to do.
pub struct Actions {
    pub shut_down: Box<dyn Fn() + Send>,
    pub stop: Box<dyn Fn() + Send>,
    /// Change the size of the screen. False where the display adapter cannot.
    pub resize: Box<dyn Fn(u32, u32) -> bool + Send>,
}

/// Answer requests about the machine running `disk` until the process ends. A second machine on the same disk (a
/// disposable one) is left without a socket rather than taking over the first one's.
pub fn listen(disk: &Path, actions: Actions) -> io::Result<()> {
    let socket = socket_of(disk)?;
    if UnixStream::connect(&socket).is_ok() {
        return Ok(());
    }
    // What an earlier machine left behind.
    let _ = fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)?;
    let disk = fs::canonicalize(disk)?;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = answer(stream, &disk, &actions);
        }
    });
    Ok(())
}

fn answer(stream: UnixStream, disk: &Path, actions: &Actions) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    let mut request = String::new();
    BufReader::new(io::Read::take(&stream, 64)).read_line(&mut request)?;
    let mut out = &stream;
    match request.trim() {
        "status" => writeln!(out, "running {} {}", std::process::id(), disk.display()),
        "shutdown" => {
            (actions.shut_down)();
            writeln!(out, "ok")
        }
        "stop" => {
            writeln!(out, "ok")?;
            (actions.stop)();
            Ok(())
        }
        other => match other.strip_prefix("resize ").and_then(size) {
            Some((width, height)) if (actions.resize)(width, height) => writeln!(out, "ok"),
            Some(_) => writeln!(out, "this machine's screen cannot change size"),
            None => writeln!(out, "unknown request"),
        },
    }
}

/// `<width>x<height>`
fn size(text: &str) -> Option<(u32, u32)> {
    let (width, height) = text.split_once('x')?;
    Some((width.parse().ok()?, height.parse().ok()?))
}

fn ask(socket: &Path, request: &str) -> io::Result<String> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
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
                println!("{}", machine.strip_prefix("running ").unwrap_or(&machine));
            }
            std::process::exit(0);
        }
        Err(e) => {
            eprintln!("notvm: {e}");
            std::process::exit(1);
        }
    }
}

/// `notvm ctl <disk> status|shutdown|stop|resize <W>x<H>`
pub fn command(args: &[String]) -> ! {
    let (disk, request) = match args {
        [disk, request] if ["status", "shutdown", "stop"].contains(&request.as_str()) => (disk, request.clone()),
        [disk, request, to] if request == "resize" && size(to).is_some() => (disk, format!("resize {to}")),
        _ => {
            eprintln!("usage: notvm ctl <disk> status|shutdown|stop|resize <width>x<height>");
            std::process::exit(2);
        }
    };
    match socket_of(Path::new(disk)).and_then(|socket| ask(&socket, &request)) {
        Ok(answer) => {
            println!("{answer}");
            std::process::exit(0);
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
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[test]
    fn a_running_machine_answers() {
        // The same value as the app's test of its own copy of this.
        assert_eq!(name_of(b"/tmp/a.img"), "48c497b38b6d3742.sock");
        let disk = std::env::temp_dir().join(format!("notvm-control-{}", std::process::id()));
        fs::write(&disk, "").unwrap();
        let pressed = Arc::new(AtomicUsize::new(0));
        let count = pressed.clone();
        let actions = Actions {
            shut_down: Box::new(move || {
                count.fetch_add(1, Ordering::SeqCst);
            }),
            stop: Box::new(|| {}),
            resize: Box::new(|width, _| width == 800),
        };
        listen(&disk, actions).unwrap();
        let socket = socket_of(&disk).unwrap();
        assert!(ask(&socket, "status").unwrap().starts_with(&format!("running {} ", std::process::id())));
        assert_eq!(ask(&socket, "shutdown").unwrap(), "ok");
        assert_eq!(pressed.load(Ordering::SeqCst), 1);
        assert_eq!(ask(&socket, "resize 800x600").unwrap(), "ok");
        assert!(ask(&socket, "resize 801x600").unwrap().contains("cannot"));
        assert_eq!(ask(&socket, "format the disk").unwrap(), "unknown request");
        fs::remove_file(socket).unwrap();
        fs::remove_file(disk).unwrap();
    }
}
