use super::*;
use crate::printing::raster::tests::raster;

type Printed = Arc<Mutex<Vec<(Ticket, Vec<u8>)>>>;

/// The documents of the jobs that were made to fail.
static FAILED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// In place of `lp`: keeps what it is given.
struct Fake {
    printed: Printed,
    fails: bool,
}

impl Spool for Fake {
    fn printers(&self) -> Vec<String> {
        vec!["Office".into()]
    }

    fn print(&self, ticket: &Ticket, document: &Path) -> Result<(), String> {
        self.printed.lock().unwrap().push((ticket.clone(), fs::read(document).unwrap()));
        if self.fails {
            FAILED.lock().unwrap().push(document.to_path_buf());
            Err("no default destination".into())
        } else {
            Ok(())
        }
    }
}

fn server(fails: bool) -> (Printing, Printed) {
    let printed = Printed::default();
    let fake = Fake { printed: printed.clone(), fails };
    (Printing::start(Ipv4Addr::new(10, 0, 2, 2), Box::new(fake)).unwrap(), printed)
}

fn attribute(tag: u8, name: &str, value: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    for part in [name.as_bytes(), value] {
        out.extend_from_slice(&(part.len() as u16).to_be_bytes());
        out.extend_from_slice(part);
    }
    out
}

fn ipp(operation: u16, attributes: &[Vec<u8>], document: &[u8]) -> Vec<u8> {
    let mut out = vec![2, 0];
    out.extend_from_slice(&operation.to_be_bytes());
    out.extend_from_slice(&[0, 0, 0, 7, 1]);
    out.extend(attribute(0x47, "attributes-charset", b"utf-8"));
    out.extend(attribute(0x48, "attributes-natural-language", b"en"));
    out.extend(attribute(0x45, "printer-uri", b"ipp://10.0.2.2:631/ipp/print"));
    out.extend(attributes.concat());
    out.push(3);
    out.extend_from_slice(document);
    out
}

const HEAD: &str = "Host: 10.0.2.2:631\r\nContent-Type: application/ipp\r\n";

fn post(path: &str, head: &str, body: &[u8]) -> Vec<u8> {
    let head = format!("POST {path} HTTP/1.1\r\n{head}Connection: close\r\nContent-Length: {}\r\n\r\n", body.len());
    [head.as_bytes(), body].concat()
}

fn send(printing: &Printing, admitted: bool, request: &[u8]) -> Vec<u8> {
    let mut stream = TcpStream::connect(printing.address()).unwrap();
    if admitted {
        printing.admit(stream.local_addr().unwrap().port());
    }
    stream.write_all(request).unwrap();
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);
    answer
}

/// The IPP status of an answer.
fn status(answer: &[u8]) -> u16 {
    let text = String::from_utf8_lossy(answer);
    assert!(text.starts_with("HTTP/1.1 200"), "{text}");
    let body = &answer[answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4..];
    u16::from_be_bytes([body[2], body[3]])
}

fn has(answer: &[u8], what: &str) -> bool {
    answer.windows(what.len()).any(|w| w == what.as_bytes())
}

#[test]
fn a_document_is_handed_on_with_what_was_asked_of_it() {
    let (printing, printed) = server(false);
    let attributes = [
        attribute(0x42, "job-name", b"Letter\n"),
        attribute(0x21, "copies", &2i32.to_be_bytes()),
        attribute(0x44, "sides", b"two-sided-long-edge"),
        attribute(0x44, "print-color-mode", b"monochrome"),
        // The size of A4, as a collection within a collection.
        attribute(0x34, "media-col", b""),
        attribute(0x4a, "", b"media-size"),
        attribute(0x34, "", b""),
        attribute(0x4a, "", b"x-dimension"),
        attribute(0x21, "", &21000i32.to_be_bytes()),
        attribute(0x4a, "", b"y-dimension"),
        attribute(0x21, "", &29700i32.to_be_bytes()),
        attribute(0x37, "", b""),
        attribute(0x37, "", b""),
    ];
    let answer = send(&printing, true, &post("/ipp/print", HEAD, &ipp(2, &attributes, b"%PDF-1.4 here")));
    assert_eq!(status(&answer), 0);
    let expected = Ticket {
        printer: None,
        title: "Letter".into(),
        copies: 2,
        media: Some("iso_a4_210x297mm"),
        sides: Some("two-sided-long-edge"),
        colour: Some("monochrome"),
    };
    assert_eq!(*printed.lock().unwrap(), [(expected, b"%PDF-1.4 here".to_vec())]);
}

#[test]
fn a_job_made_first_and_sent_in_pieces_is_printed_once() {
    let (printing, printed) = server(false);
    let mut stream = TcpStream::connect(printing.address()).unwrap();
    printing.admit(stream.local_addr().unwrap().port());
    // As CUPS does it: one connection, the document in chunks after being told to go on.
    let create = ipp(5, &[attribute(0x42, "job-name", b"two steps")], b"");
    let head = format!("POST /printers/Office HTTP/1.1\r\n{HEAD}Content-Length: {}\r\n\r\n", create.len());
    stream.write_all(&[head.as_bytes(), &create].concat()).unwrap();
    let last = [attribute(0x21, "job-id", &1i32.to_be_bytes()), attribute(0x22, "last-document", &[1])];
    let document = ipp(6, &last, &raster(1, 1, false, &[0, 0, 9]));
    let head = format!(
        "POST /printers/Office HTTP/1.1\r\n{HEAD}Expect: 100-continue\r\nTransfer-Encoding: chunked\r\n\
         Connection: close\r\n\r\n{:x}\r\n",
        document.len()
    );
    stream.write_all(&[head.as_bytes(), &document, b"\r\n0\r\n\r\n"].concat()).unwrap();
    let mut answers = Vec::new();
    stream.read_to_end(&mut answers).unwrap();
    assert!(has(&answers, "100 Continue"));
    assert!(has(&answers, "job-completed-successfully"), "{}", String::from_utf8_lossy(&answers));
    let printed = printed.lock().unwrap();
    assert_eq!(printed.len(), 1);
    assert_eq!(printed[0].0.printer.as_deref(), Some("Office"));
    assert_eq!(printed[0].0.title, "two steps");
    // The raster arrives as a PDF.
    assert!(printed[0].1.starts_with(b"%PDF-1.4"));
}

#[test]
fn only_the_guest_and_not_its_web_pages_prints() {
    let (printing, printed) = server(false);
    let job = ipp(2, &[], b"%PDF-1.4");
    assert!(send(&printing, false, &post("/ipp/print", HEAD, &job)).is_empty());
    for (head, refusal) in [
        // What a page may send without asking leave.
        ("Host: 10.0.2.2:631\r\nContent-Type: text/plain\r\n", "415"),
        ("Host: 10.0.2.2:631\r\nContent-Type: application/ipp\r\nOrigin: http://evil.example\r\n", "403"),
        ("Host: evil.example:631\r\nContent-Type: application/ipp\r\n", "403"),
        ("Host: localhost:631\r\nContent-Type: application/ipp\r\n", "403"),
    ] {
        let answer = send(&printing, true, &post("/ipp/print", head, &job));
        assert!(String::from_utf8_lossy(&answer).starts_with(&format!("HTTP/1.1 {refusal}")), "{head}");
    }
    let preflight = format!("OPTIONS /ipp/print HTTP/1.1\r\n{HEAD}\r\n");
    assert!(send(&printing, true, preflight.as_bytes()).starts_with(b"HTTP/1.1 404"));
    assert!(printed.lock().unwrap().is_empty());
}

#[test]
fn nothing_but_printing_is_done() {
    let (printing, printed) = server(false);
    let ask = |path: &str, body: Vec<u8>| status(&send(&printing, true, &post(path, HEAD, &body)));
    // CUPS's own operations: list printers, add one, delete one, set the default; and Pause-Printer and Print-URI.
    for operation in [0x4002, 0x4003, 0x4004, 0x400a, 0x0010, 0x0003] {
        assert_eq!(ask("/ipp/print", ipp(operation, &[], b"")), 0x0501, "{operation:#x}");
    }
    for path in ["/admin", "/admin/conf", "/printers/Elsewhere", "/printers/-x"] {
        assert_eq!(ask(path, ipp(2, &[], b"%PDF-1.4")), 0x0406, "{path}");
    }
    // What `lp` would print as it came, or take as a command.
    for document in [&b"%!PS-Adobe"[..], b"#CUPS-COMMAND\n", b"\x1bE", b""] {
        assert_eq!(ask("/ipp/print", ipp(2, &[], document)), 0x040a);
    }
    assert!(printed.lock().unwrap().is_empty());
}

#[test]
fn what_is_asked_cannot_add_to_the_command() {
    let (printing, printed) = server(false);
    let attributes = [
        attribute(0x44, "media", b"iso_a4_210x297mm raw"),
        attribute(0x44, "sides", b"one-sided job-sheets=secret"),
        attribute(0x21, "copies", &100_000i32.to_be_bytes()),
        attribute(0x42, "job-name", b"-o raw"),
    ];
    send(&printing, true, &post("/ipp/print", HEAD, &ipp(2, &attributes, &[0xff, 0xd8, 0xff, 0])));
    let ticket = printed.lock().unwrap()[0].0.clone();
    assert_eq!((ticket.media, ticket.sides, ticket.copies), (None, None, 99));
    let arguments = lp_arguments(&ticket, Path::new("/tmp/x"));
    assert_eq!(arguments, ["-t", "o raw", "-n", "99", "--", "/tmp/x"]);
    let ticket = Ticket { printer: Some("Office".into()), media: Some(PAPER[1].0), ..ticket };
    let arguments = lp_arguments(&ticket, Path::new("/tmp/x"));
    assert_eq!(arguments[..2], ["-d", "Office"]);
    assert_eq!(arguments[6..8], ["-o", "media=iso_a4_210x297mm"]);
}

#[test]
fn a_title_from_the_guest_is_plain_text_on_the_lp_command() {
    assert_eq!(lp_title("--o raw"), "o raw");
    assert_eq!(lp_title("a\u{202e}b/c;d$(x)`y`"), "a_b_c_d_(x)_y_");
    assert_eq!(lp_title("   "), "From notvm");
    assert_eq!(lp_title("---"), "From notvm");
    assert_eq!(lp_title(&"x".repeat(500)).len(), 80);
    let ticket = Ticket { title: "-n 1000 -o raw".into(), copies: 2, ..Ticket::default() };
    let arguments = lp_arguments(&ticket, Path::new("/tmp/x"));
    // Every word of the guest's is the value after `-t`, and is not an option.
    assert_eq!(arguments, ["-t", "n 1000 -o raw", "-n", "2", "--", "/tmp/x"]);
}

#[test]
fn a_printer_says_what_it_takes_and_a_failure_is_told() {
    let (printing, printed) = server(true);
    let answer = send(&printing, true, &post("/ipp/print", HEAD, &ipp(11, &[], b"")));
    assert_eq!(status(&answer), 0);
    for what in ["ipp://10.0.2.2:631/ipp/print", "image/pwg-raster", "media-col-database", "srgb_8"] {
        assert!(has(&answer, what), "{what}");
    }
    let answer = send(&printing, true, &post("/ipp/print", HEAD, &ipp(2, &[], b"%PDF-1.4")));
    assert_eq!(status(&answer), 0x0500);
    assert!(has(&answer, "aborted-by-system"));
    // And the document is not left behind.
    assert_eq!(printed.lock().unwrap().len(), 1);
    assert!(!FAILED.lock().unwrap()[0].exists());
}

#[test]
fn the_guest_reaches_it_on_the_gateway() {
    use crate::nat::{Nat, GUEST_IP, GW_IP, GW_MAC};
    use crate::pkt::*;
    let (printing, _) = server(false);
    let (tx, frames) = std::sync::mpsc::sync_channel(256);
    let nat = Nat::new(tx, [2; 6]);
    nat.printing(printing);
    let segment = |seq: u32, ack: u32, flags: u8, data: &[u8]| {
        let tcp = tcp_segment(GUEST_IP, GW_IP, 40000, PORT, seq, ack, flags, 65535, &[], data);
        let packet = ipv4_packet(GUEST_IP, GW_IP, PROTO_TCP, &tcp);
        nat.from_guest(&eth_frame(GW_MAC, [2; 6], ETH_IPV4, &packet));
    };
    let next = || {
        let frame: Vec<u8> = frames.recv_timeout(Duration::from_secs(5)).expect("no frame");
        let tcp = parse_ipv4(&frame).unwrap().payload.to_vec();
        (tcp[13], u32::from_be_bytes(tcp[4..8].try_into().unwrap()), tcp[usize::from(tcp[12] >> 4) * 4..].to_vec())
    };
    segment(100, 0, TCP_SYN, &[]);
    let (flags, theirs, _) = next();
    assert_eq!(flags, TCP_SYN | TCP_ACK);
    segment(101, theirs + 1, TCP_ACK, &post("/ipp/print", HEAD, &ipp(11, &[], b"")));
    let mut got = Vec::new();
    while !has(&got, "notvm Mac printer") {
        got.extend(next().2);
    }
}

#[test]
fn what_is_not_a_document_never_reaches_the_mac_s_print_system() {
    let (printing, printed) = server(false);
    let junk: [&[u8]; 7] = [
        b"<html>hello</html>",
        b"%!PS-Adobe-3.0\n",
        b"\x1b%-12345X@PJL ENTER LANGUAGE=PCL\r\n",
        b"%PDF",
        b"\xff\xd8",
        b"RaS2",
        b"",
    ];
    for document in junk {
        let answer = send(&printing, true, &post("/ipp/print", HEAD, &ipp(2, &[], document)));
        assert_eq!(status(&answer), 0x040a, "{document:?}");
        assert!(has(&answer, "aborted-by-system"), "{document:?}");
    }
    assert!(printed.lock().unwrap().is_empty());
    // A JPEG with a JFIF header and one with Exif both pass, and so does a PDF.
    for document in [&b"%PDF-1.7"[..], b"\xff\xd8\xff\xe0\0\x10JFIF\0", b"\xff\xd8\xff\xe1\0\x10Exif\0"] {
        let answer = send(&printing, true, &post("/ipp/print", HEAD, &ipp(2, &[], document)));
        assert_eq!(status(&answer), 0, "{document:?}");
    }
    assert_eq!(printed.lock().unwrap().len(), 3);
}

#[test]
fn a_printer_that_saves_pdfs_is_what_the_guest_gets_by_default() {
    let dir = std::env::temp_dir().join(format!("notvm-printing-saves-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let choice = Choice::new(
        Box::new(Fake { printed: Printed::default(), fails: false }),
        Box::new(Saver::new(dir.join("Prints/Machine"), false)),
        None,
    );
    let printing = Printing::start(Ipv4Addr::new(10, 0, 2, 2), Box::new(choice)).unwrap();
    // It says what it is, and is also at its own name.
    let answer = send(&printing, true, &post("/ipp/print", HEAD, &ipp(11, &[], b"")));
    assert_eq!(status(&answer), 0);
    assert!(has(&answer, "Preview") && has(&answer, "saved as a PDF on the Mac"));
    assert!(!has(&answer, "shown in Preview"), "nothing is opened unless it was asked for");
    assert!(!has(&answer, "/Users/"), "nothing of the Mac's own folders is told");
    let attributes = [attribute(0x42, "job-name", b"Bank statement")];
    let answer = send(&printing, true, &post("/ipp/print", HEAD, &ipp(2, &attributes, b"%PDF-1.4 page")));
    assert_eq!(status(&answer), 0);
    let saved: Vec<_> = fs::read_dir(dir.join("Prints/Machine")).unwrap().flatten().collect();
    assert_eq!(saved.len(), 1);
    assert!(saved[0].file_name().to_string_lossy().ends_with(" Bank statement.pdf"));
    assert_eq!(fs::read(saved[0].path()).unwrap(), b"%PDF-1.4 page");
    // The Mac's printers are still there by name.
    let answer = send(&printing, true, &post("/printers/Office", HEAD, &ipp(11, &[], b"")));
    assert_eq!(status(&answer), 0);
    let answer = send(&printing, true, &post("/printers/Preview", HEAD, &ipp(11, &[], b"")));
    assert_eq!(status(&answer), 0);
    let answer = send(&printing, true, &post("/printers/Nothing", HEAD, &ipp(11, &[], b"")));
    assert_eq!(status(&answer), 0x0406);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_guest_prints_only_so_many_jobs() {
    let (printing, printed) = server(false);
    let job = post("/ipp/print", HEAD, &ipp(2, &[], b"%PDF-1.4 again"));
    for _ in 0..JOBS_A_MINUTE {
        assert_eq!(status(&send(&printing, true, &job)), 0);
    }
    assert_eq!(status(&send(&printing, true, &job)), 0x0507, "too many at once: come back");
    assert_eq!(printed.lock().unwrap().len(), JOBS_A_MINUTE);

    let start = Instant::now();
    let minute = Duration::from_secs(60);
    let mut jobs = Allowance::default();
    for _ in 0..JOBS_A_MINUTE {
        assert_eq!(jobs.take(start), Ok(()));
    }
    // Said in the log once, however often it is asked.
    assert_eq!(jobs.take(start + minute / 2), Err((0x0507, true)));
    assert_eq!(jobs.take(start + minute / 2), Err((0x0507, false)));
    assert_eq!(jobs.take(start + minute), Ok(()));
    let mut now = start;
    for _ in jobs.taken..JOBS_A_RUN {
        now += minute;
        assert_eq!(jobs.take(now), Ok(()));
    }
    assert_eq!(jobs.take(now + minute), Err((0x0506, true)), "and no more in this run, however long it waits");
    assert_eq!(jobs.take(now + minute * 100), Err((0x0506, false)));
}
