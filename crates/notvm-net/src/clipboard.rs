//! The clipboard, shared with a guest that runs a small script for it: a web server on the gateway that hands out the
//! script, and the Mac's clipboard text. Nothing here is on unless the user asked for it.
//!
//! Anything in the guest can then read what the Mac has copied. A page in the guest's browser cannot: it may not set
//! the header asked for without the server's leave, which is never given, and a name that only resolves to the gateway
//! is not the address asked for in `Host`.

use std::collections::HashSet;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The gateway's port the server is found at.
pub const PORT: u16 = 81;
/// The most text that moves either way.
const MOST: u64 = 1 << 20;

/// The Mac's clipboard, or in tests something standing in for it.
pub trait Board: Send + Sync {
    fn get(&self) -> Vec<u8>;
    fn set(&self, text: &[u8]);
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
}

struct Served {
    board: Box<dyn Board>,
    /// The address the guest knows the server by.
    name: String,
    /// The source ports of connections the NAT has made here.
    ours: Mutex<HashSet<u16>>,
}

#[derive(Clone)]
pub struct Clipboard {
    served: Arc<Served>,
    address: SocketAddr,
}

impl Clipboard {
    /// Serve `board` to a guest whose gateway is `gateway`.
    pub fn start(gateway: Ipv4Addr, board: Box<dyn Board>) -> io::Result<Clipboard> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        let served = Arc::new(Served { board, name: format!("{gateway}:{PORT}"), ours: Mutex::default() });
        let all = served.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let served = all.clone();
                std::thread::spawn(move || {
                    let port = stream.peer_addr().map(|a| a.port());
                    let _ = served.answer(stream);
                    if let Ok(port) = port {
                        served.ours.lock().unwrap().remove(&port);
                    }
                });
            }
        });
        Ok(Clipboard { served, address })
    }

    /// Where it listens.
    pub fn address(&self) -> SocketAddr {
        self.address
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
        let mut from = BufReader::new(stream.try_clone()?.take(MOST + 16 * 1024));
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
        let (status, body) = if value("Host") != Some(self.name.as_str()) {
            ("403 Forbidden", Vec::new())
        } else {
            match (method, target) {
                ("GET", "/linux.sh") => ("200 OK", script(include_str!("clipboard/linux.sh"))),
                ("GET", "/windows.ps1") => ("200 OK", script(include_str!("clipboard/windows.ps1"))),
                (_, "/clipboard") if value("X-Notvm").is_none() => ("403 Forbidden", Vec::new()),
                ("GET", "/clipboard") => {
                    let mut text = self.board.get();
                    text.truncate(MOST as usize);
                    ("200 OK", text)
                }
                ("POST", "/clipboard") => match value("Content-Length").and_then(|l| l.parse::<u64>().ok()) {
                    Some(length) if length <= MOST => {
                        if value("Expect").is_some() {
                            stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
                        }
                        let mut text = vec![0; length as usize];
                        from.read_exact(&mut text)?;
                        self.board.set(&text);
                        ("200 OK", Vec::new())
                    }
                    _ => ("413 Content Too Large", Vec::new()),
                },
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

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Default)]
    struct Kept(Arc<Mutex<Vec<u8>>>);

    impl Board for Kept {
        fn get(&self) -> Vec<u8> {
            self.0.lock().unwrap().clone()
        }
        fn set(&self, text: &[u8]) {
            *self.0.lock().unwrap() = text.to_vec();
        }
    }

    fn ask(clipboard: &Clipboard, admitted: bool, request: &str) -> String {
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
        let clipboard = Clipboard::start(Ipv4Addr::new(10, 0, 2, 2), Box::new(kept.clone())).unwrap();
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
        assert!(script.contains("url=http://10.0.2.2:81/clipboard"));
    }
}
