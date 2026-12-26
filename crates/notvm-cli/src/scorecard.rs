//! `notvm scorecard`: the usual virtualization detectors, run inside a running Linux machine, as a pass/fail table.
//! The checks are a shell script (`scripts/scorecard.sh`, built into this program) that the guest runs over ssh; it
//! prints one record per line, and this file finds the machine, runs it and makes the table. Nothing in the checks is
//! tuned: a FAIL is printed as a FAIL.
use crate::control;
use std::io::{BufRead, Read, Write};
use std::net::TcpListener;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const VERSION: &str = env!("NOTVM_VERSION");
const SCRIPT: &str = include_str!("../../../scripts/scorecard.sh");
/// `scripts/scorecard-counters.c`, built: what the script runs for the counters a shell cannot read.
const COUNTERS: &[u8] = include_bytes!("../../../scripts/scorecard-counters.bin");
/// The line of the script that takes it.
const COUNTERS_LINE: &str = "COUNTERS_B64=\n";

pub const USAGE: &str = "usage: notvm scorecard --ssh <user>@<host>[:<port>] [--identity <key>] [options]
       notvm scorecard <disk> --user <name> [--identity <key>] [options]
       notvm scorecard --serial <socket> [--user <name> --password-stdin] [options]

Runs the virtualization detectors inside a running Linux machine and prints a Markdown table of PASS, FAIL and INFO
with the evidence line of each. Needs ssh in the guest, key login, and for the full set of checks passwordless sudo and
`apt install dmidecode pciutils usbutils virt-what` there (a missing tool is an INFO line that says so). Over the
serial console the guest needs neither ssh nor a network.

  --ssh <user>@<host>[:<port>]  where the guest's ssh is: a machine started with --forward 2222:22 is 127.0.0.1:2222
  <disk>                        a machine that runs with this disk: its ssh is reached by asking it, through `ctl`, to
                                forward a free port on the Mac's loopback to the guest's port 22 (until it stops);
                                needs --user
  --user <name>                 the guest's user, with <disk>
  --identity <key>              the ssh private key
  --serial <socket>             the socket of a machine started with --serial-socket, whose system has a shell or a
                                login on its serial console; a shell that is already logged in needs nothing more
  --password-stdin              with --serial and --user: read the password to log in with from the first line of
                                standard input
  --profile-name <name>         what to call the machine's profile in the table (default: its SMBIOS vendor and product)
  --json                        print JSON instead of the table
  --out <file>                  write there instead of to standard output
  --script <file>               run this script instead of the built-in one (it must print the same records)

Windows detectors (pafish, al-khaser) are not run by this; they need a Windows machine and a person.";

#[derive(Debug, Default, PartialEq)]
struct Options {
    ssh: Option<String>,
    disk: Option<PathBuf>,
    serial: Option<PathBuf>,
    password_stdin: bool,
    user: Option<String>,
    identity: Option<PathBuf>,
    profile_name: Option<String>,
    json: bool,
    out: Option<PathBuf>,
    script: Option<PathBuf>,
}

fn parse(args: &[String]) -> Result<Option<Options>, String> {
    let mut options = Options::default();
    let mut words = args.iter();
    while let Some(word) = words.next() {
        let mut value = |what: &str| words.next().cloned().ok_or(format!("{word} needs {what}"));
        match word.as_str() {
            "-h" | "--help" => return Ok(None),
            "--ssh" => options.ssh = Some(value("user@host[:port]")?),
            "--user" => options.user = Some(value("a user name")?),
            "--serial" => options.serial = Some(value("the machine's serial socket")?.into()),
            "--password-stdin" => options.password_stdin = true,
            "--identity" | "-i" => options.identity = Some(value("a key file")?.into()),
            "--profile-name" => options.profile_name = Some(value("a name")?),
            "--out" => options.out = Some(value("a file")?.into()),
            "--script" => options.script = Some(value("a file")?.into()),
            "--json" => options.json = true,
            other if other.starts_with('-') => return Err(format!("unknown option {other}")),
            disk if options.disk.is_none() => options.disk = Some(disk.into()),
            extra => return Err(format!("unexpected {extra}")),
        }
    }
    if options.password_stdin && (options.serial.is_none() || options.user.is_none()) {
        return Err("--password-stdin is for --serial with --user".into());
    }
    if options.serial.is_some() {
        if options.ssh.is_some() || options.disk.is_some() || options.identity.is_some() {
            return Err("--serial goes without --ssh, --identity and a disk".into());
        }
        return Ok(Some(options));
    }
    if options.ssh.is_none() && options.disk.is_none() {
        return Err(
            "say where the machine is: --ssh <user>@<host>:<port>, or the disk of a running machine with --user".into(),
        );
    }
    if options.ssh.is_some() && options.disk.is_some() {
        return Err("give either --ssh or a disk, not both".into());
    }
    if options.ssh.is_none() && options.user.is_none() {
        return Err(
            "a disk needs --user <the guest's user> (the machine's ssh is reached through `ctl forward`)".into()
        );
    }
    Ok(Some(options))
}

/// `user@host:port`, the port being 22 when it is left out.
pub(crate) fn split_target(target: &str) -> Result<(String, String, u16), String> {
    let (user, rest) = target.split_once('@').ok_or("--ssh takes <user>@<host>[:<port>]")?;
    let (host, port) = match rest.rsplit_once(':') {
        Some((host, port)) => (host, port.parse::<u16>().map_err(|_| format!("{port} is not a port"))?),
        None => (rest, 22),
    };
    if user.is_empty() || host.is_empty() || user.starts_with('-') || host.starts_with('-') {
        return Err("--ssh takes <user>@<host>[:<port>]".into());
    }
    Ok((user.to_string(), host.to_string(), port))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Verdict {
    Pass,
    Fail,
    Info,
}

impl Verdict {
    fn word(self) -> &'static str {
        match self {
            Verdict::Pass => "PASS",
            Verdict::Fail => "FAIL",
            Verdict::Info => "INFO",
        }
    }
}

#[derive(Debug, PartialEq)]
struct Check {
    id: String,
    verdict: Verdict,
    title: String,
    evidence: String,
}

#[derive(Debug, Default, PartialEq)]
struct Findings {
    meta: Vec<(String, String)>,
    checks: Vec<Check>,
}

impl Findings {
    fn meta(&self, key: &str) -> &str {
        self.meta.iter().find(|(k, _)| k == key).map_or("", |(_, v)| v.as_str())
    }
    fn count(&self, verdict: Verdict) -> usize {
        self.checks.iter().filter(|c| c.verdict == verdict).count()
    }
}

/// The records the script printed. What is not a record (a banner, a warning) is ignored.
fn read_records(text: &str) -> Findings {
    let mut found = Findings::default();
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields[..] {
            ["META", key, value] => found.meta.push((key.to_string(), value.to_string())),
            ["CHECK", id, verdict, title, evidence] => {
                let verdict = match verdict {
                    "PASS" => Verdict::Pass,
                    "FAIL" => Verdict::Fail,
                    "INFO" => Verdict::Info,
                    _ => continue,
                };
                found.checks.push(Check { id: id.into(), verdict, title: title.into(), evidence: evidence.into() });
            }
            _ => {}
        }
    }
    found
}

/// The civil date of a count of days since 1970-01-01 (Howard Hinnant's algorithm).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn date_of(epoch: u64) -> String {
    let (y, m, d) = civil((epoch / 86_400) as i64);
    format!("{y:04}-{m:02}-{d:02}")
}

fn cell(text: &str) -> String {
    text.replace('|', "\\|").replace('`', "'")
}

fn markdown(found: &Findings, profile: &str, date: &str) -> String {
    let mut out = String::new();
    out.push_str("# notvm scorecard\n\n");
    out.push_str(&format!("- notvm: {VERSION}\n- date: {date} (UTC)\n- profile: {}\n", cell(profile)));
    out.push_str(&format!("- kernel: {}\n", cell(found.meta("kernel"))));
    out.push_str(&format!(
        "- guest: {}, {} logical processors, {}\n\n",
        cell(found.meta("arch")),
        cell(found.meta("cpus")),
        cell(found.meta("os"))
    ));
    out.push_str(&format!(
        "**{} PASS, {} FAIL, {} INFO**\n\n",
        found.count(Verdict::Pass),
        found.count(Verdict::Fail),
        found.count(Verdict::Info)
    ));
    out.push_str("| Result | Check | Evidence |\n|---|---|---|\n");
    for c in &found.checks {
        out.push_str(&format!("| {} | {} | `{}` |\n", c.verdict.word(), cell(&c.title), cell(&c.evidence)));
    }
    out
}

fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn json(found: &Findings, profile: &str, date: &str) -> String {
    let meta =
        found.meta.iter().map(|(k, v)| format!("    {}: {}", json_string(k), json_string(v))).collect::<Vec<_>>();
    let checks = found
        .checks
        .iter()
        .map(|c| {
            format!(
                "    {{\"id\": {}, \"result\": {}, \"check\": {}, \"evidence\": {}}}",
                json_string(&c.id),
                json_string(c.verdict.word()),
                json_string(&c.title),
                json_string(&c.evidence)
            )
        })
        .collect::<Vec<_>>();
    format!(
        "{{\n  \"notvm\": {},\n  \"date\": {},\n  \"profile\": {},\n  \"kernel\": {},\n  \"summary\": {{\"pass\": {}, \"fail\": {}, \"info\": {}}},\n  \"guest\": {{\n{}\n  }},\n  \"checks\": [\n{}\n  ]\n}}\n",
        json_string(VERSION),
        json_string(date),
        json_string(profile),
        json_string(found.meta("kernel")),
        found.count(Verdict::Pass),
        found.count(Verdict::Fail),
        found.count(Verdict::Info),
        meta.join(",\n"),
        checks.join(",\n")
    )
}

/// Ask the running machine of `disk` to forward a free loopback port to its ssh, and say which.
pub(crate) fn forward_ssh(disk: &Path) -> Result<u16, String> {
    let socket = control::socket_of(disk).map_err(|e| format!("{}: {e}", disk.display()))?;
    match control::ask(&socket, "status") {
        Ok(state) if state.starts_with("running ") || state.starts_with("paused ") => {}
        _ => {
            return Err(format!(
                "no machine is running {}; start it (with --forward 2222:22 to use --ssh <user>@127.0.0.1:2222)",
                disk.display()
            ))
        }
    }
    let port = TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr()).map_err(|e| e.to_string())?.port();
    match control::ask(&socket, &format!("forward {port}:22")) {
        Ok(answer) if answer == "ok" => Ok(port),
        Ok(answer) => Err(format!("the machine would not forward a port to its ssh: {answer}")),
        Err(e) => Err(format!("the machine does not answer: {e}")),
    }
}

/// What the guest runs: the script is written to a file there, so that nothing it runs can read the rest of it.
const REMOTE: &str = "t=$(mktemp) && cat >\"$t\" && sh \"$t\" \"$0\" </dev/null; r=$?; rm -f \"$t\"; exit $r";

fn run_in_guest(user: &str, host: &str, port: u16, identity: Option<&Path>, script: &str) -> Result<String, String> {
    let epoch = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut ssh = Command::new("/usr/bin/ssh");
    ssh.args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=10", "-o", "LogLevel=ERROR", "-p", &port.to_string()]);
    if let Some(key) = identity {
        ssh.arg("-i").arg(key).args(["-o", "IdentitiesOnly=yes"]);
    }
    // The Mac's own loopback is a different machine at every start: its host key is not worth remembering.
    if host == "127.0.0.1" || host == "localhost" || host == "::1" {
        ssh.args(["-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null"]);
    }
    ssh.arg(format!("{user}@{host}")).arg("sh").arg("-c").arg(format!("'{REMOTE}'")).arg(epoch.to_string());
    let mut child = ssh
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run /usr/bin/ssh: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let text = script.to_string();
    // From another thread: the guest may print before it has read it all.
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(text.as_bytes());
    });
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = writer.join();
    if !output.status.success() && !String::from_utf8_lossy(&output.stdout).contains("CHECK\t") {
        let why = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ssh to {user}@{host}:{port} failed: {}", why.trim()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The script with the counters program in it.
fn with_counters(script: &str) -> String {
    script.replacen(COUNTERS_LINE, &format!("COUNTERS_B64={}\n", base64(COUNTERS)), 1)
}

fn base64(bytes: &[u8]) -> String {
    const SET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() { SET[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

fn epoch_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// A serial console: what is typed into it, and what has come from it since the last thing that was waited for.
struct Console<T> {
    line: T,
    heard: Vec<u8>,
}

impl<T: Read + Write> Console<T> {
    fn say(&mut self, text: &str) -> Result<(), String> {
        // A little at a time: a console has no way to say that it is full.
        for piece in text.as_bytes().chunks(512) {
            self.line.write_all(piece).map_err(|e| format!("the serial console: {e}"))?;
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }

    /// Read until one of `marks` comes, and say which with what came before it; `None` after `patience`.
    fn wait(&mut self, marks: &[&str], patience: Duration) -> Result<Option<(usize, String)>, String> {
        let end = Instant::now() + patience;
        let mut buffer = [0u8; 4096];
        loop {
            let text = String::from_utf8_lossy(&self.heard).into_owned();
            let first = marks.iter().enumerate().filter_map(|(i, m)| text.find(m).map(|at| (at, i, m.len()))).min();
            if let Some((at, which, length)) = first {
                self.heard = text.as_bytes()[at + length..].to_vec();
                return Ok(Some((which, text[..at].to_string())));
            }
            if Instant::now() >= end {
                return Ok(None);
            }
            match self.line.read(&mut buffer) {
                Ok(0) => return Err("the serial console closed; is the machine still running?".into()),
                Ok(n) => self.heard.extend_from_slice(&buffer[..n]),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(e) => return Err(format!("the serial console: {e}")),
            }
        }
    }

    /// Get a shell that answers, logging in where the console asks for it. Says whether it logged in.
    fn shell(&mut self, user: Option<&str>, password: Option<&str>, patience: Duration) -> Result<bool, String> {
        // What the echo of this looks like is not what it prints.
        const PROBE: &str = "stty -echo; echo NOTVM-\"U\"P\r";
        self.say("\r")?;
        let mut logged_in = false;
        if self.wait(&["login: "], patience)?.is_some() {
            let user = user.ok_or("the console asks for a login: give --user (and --password-stdin)")?;
            self.say(&format!("{user}\r"))?;
            if self.wait(&["assword:"], patience)?.is_some() {
                let password = password.ok_or("the console asks for a password: give --password-stdin")?;
                self.say(&format!("{password}\r"))?;
            }
            logged_in = true;
            // The shell takes a moment to start, and what is typed before it does may be thrown away.
            std::thread::sleep(patience.min(Duration::from_secs(2)));
        }
        // A plain `sh` in whatever shell that is: it does not echo each of the script's lines back, as readline does.
        self.say("sh\r")?;
        self.say(PROBE)?;
        match self.wait(&["NOTVM-UP", "Login incorrect"], patience.max(Duration::from_secs(1)) * 4)? {
            Some((0, _)) => Ok(logged_in),
            Some(_) => Err("the console refused the login".into()),
            None => Err("no shell answers on the serial console".into()),
        }
    }

    /// Put the script in a file in the guest, run it and give what it printed.
    fn run(&mut self, script: &str, patience: Duration) -> Result<String, String> {
        let mut text = String::from("t=$(mktemp) && base64 -d >\"$t\" <<'NOTVM'\r");
        for line in base64(script.as_bytes()).as_bytes().chunks(76) {
            text.push_str(&String::from_utf8_lossy(line));
            text.push('\r');
        }
        text.push_str("NOTVM\r");
        self.say(&text)?;
        self.say(&format!(
            "sh \"$t\" {} </dev/null >\"$t.out\" 2>/dev/null; echo NOTVM-\"B\"EGIN; cat \"$t.out\"; \
             echo NOTVM-\"E\"ND; rm -f \"$t\" \"$t.out\"; stty echo\r",
            epoch_now()
        ))?;
        let silent = || "the script did not finish on the serial console".to_string();
        self.wait(&["NOTVM-BEGIN"], patience)?.ok_or_else(silent)?;
        let (_, printed) = self.wait(&["NOTVM-END"], patience)?.ok_or_else(silent)?;
        Ok(printed.replace('\r', ""))
    }
}

fn run_on_serial(options: &Options, socket: &Path, script: &str) -> Result<String, String> {
    let password = match options.password_stdin {
        true => {
            let mut line = String::new();
            std::io::stdin().lock().read_line(&mut line).map_err(|e| format!("standard input: {e}"))?;
            Some(line.trim_end_matches(['\r', '\n']).to_string())
        }
        false => None,
    };
    let line = UnixStream::connect(socket).map_err(|e| format!("{}: {e}", socket.display()))?;
    line.set_read_timeout(Some(Duration::from_millis(200))).map_err(|e| e.to_string())?;
    let mut console = Console { line, heard: Vec::new() };
    let logged_in = console.shell(options.user.as_deref(), password.as_deref(), Duration::from_secs(3))?;
    let printed = console.run(script, Duration::from_secs(600));
    // Out of the `sh` it was run in, and out of the login this made.
    console.say("exit\r")?;
    if logged_in {
        console.say("exit\r")?;
    }
    printed
}

/// What the guest printed, over whichever way was asked for.
fn run(options: &Options, script: &str) -> Result<String, String> {
    if let Some(socket) = &options.serial {
        return run_on_serial(options, socket, script);
    }
    let (user, host, port) = match (&options.ssh, &options.disk) {
        (Some(target), _) => split_target(target)?,
        (None, Some(disk)) => {
            let port = forward_ssh(disk)?;
            eprintln!("notvm: forwarded 127.0.0.1:{port} to the guest's ssh, for as long as the machine runs");
            (options.user.clone().unwrap_or_default(), "127.0.0.1".to_string(), port)
        }
        _ => unreachable!("parse needs one of them"),
    };
    run_in_guest(&user, &host, port, options.identity.as_deref(), script)
}

fn make(options: &Options) -> Result<String, String> {
    let script = match &options.script {
        Some(file) => std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?,
        None => with_counters(SCRIPT),
    };
    let text = run(options, &script)?;
    let found = read_records(&text);
    if found.checks.is_empty() {
        return Err("the guest printed no results; is it a Linux machine with `sh`?".into());
    }
    let epoch = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let profile = options.profile_name.clone().unwrap_or_else(|| {
        let name = format!("{} {}", found.meta("dmi_vendor"), found.meta("dmi_product"));
        if name.trim().is_empty() {
            "unknown (the guest has no SMBIOS name)".to_string()
        } else {
            name
        }
    });
    let date = date_of(epoch);
    Ok(if options.json { json(&found, &profile, &date) } else { markdown(&found, &profile, &date) })
}

/// `notvm scorecard …`
pub fn command(args: &[String]) -> ! {
    let options = match parse(args) {
        Ok(Some(options)) => options,
        Ok(None) => {
            println!("{USAGE}");
            std::process::exit(0);
        }
        Err(e) => {
            eprintln!("notvm: {e}\n{USAGE}");
            std::process::exit(2);
        }
    };
    match make(&options) {
        Ok(text) => {
            match &options.out {
                Some(file) => {
                    if let Err(e) = std::fs::write(file, &text) {
                        eprintln!("notvm: {}: {e}", file.display());
                        std::process::exit(1);
                    }
                }
                None => print!("{text}"),
            }
            std::process::exit(0);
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

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn options_say_what_is_missing() {
        assert!(parse(&words("")).unwrap_err().contains("--ssh"));
        assert!(parse(&words("disk.img")).unwrap_err().contains("--user"));
        assert!(parse(&words("disk.img --ssh a@b")).unwrap_err().contains("not both"));
        assert!(parse(&words("--bogus")).unwrap_err().contains("--bogus"));
        assert!(parse(&words("--ssh")).unwrap_err().contains("needs"));
        assert!(parse(&words("--help")).unwrap().is_none());
        let o = parse(&words("--ssh lab@127.0.0.1:2241 -i key --json --profile-name x --out o.md")).unwrap().unwrap();
        assert_eq!(o.ssh.as_deref(), Some("lab@127.0.0.1:2241"));
        assert!(o.json);
        assert_eq!(o.profile_name.as_deref(), Some("x"));
        let o = parse(&words("disk.img --user lab")).unwrap().unwrap();
        assert_eq!((o.disk, o.user.as_deref()), (Some("disk.img".into()), Some("lab")));
    }

    #[test]
    fn targets_split_into_user_host_and_port() {
        assert_eq!(split_target("lab@127.0.0.1:2241").unwrap(), ("lab".into(), "127.0.0.1".into(), 2241));
        assert_eq!(split_target("a@host").unwrap(), ("a".into(), "host".into(), 22));
        assert!(split_target("host:22").is_err());
        assert!(split_target("a@h:notaport").is_err());
        assert!(split_target("-oProxyCommand=x@h").is_err());
        assert!(split_target("a@-h").is_err());
    }

    /// A console that says the next of `answers` each time something that ends a line has been typed.
    struct Guest {
        answers: Vec<&'static str>,
        typed: String,
        waiting: Vec<u8>,
    }

    impl Read for Guest {
        fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
            if self.waiting.is_empty() {
                return Err(std::io::ErrorKind::WouldBlock.into());
            }
            let n = self.waiting.len().min(into.len());
            into[..n].copy_from_slice(&self.waiting[..n]);
            self.waiting.drain(..n);
            Ok(n)
        }
    }

    impl Write for Guest {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.typed.push_str(&String::from_utf8_lossy(bytes));
            // Each line of the script's heredoc ends one too, which no answer waits for.
            let line = bytes.ends_with(b"\r") && !self.typed.contains("base64") || self.typed.ends_with("stty echo\r");
            if line && !self.answers.is_empty() {
                self.waiting.extend_from_slice(self.answers.remove(0).as_bytes());
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn console(answers: &[&'static str]) -> Console<Guest> {
        let line = Guest { answers: answers.to_vec(), typed: String::new(), waiting: Vec::new() };
        Console { line, heard: Vec::new() }
    }

    #[test]
    fn the_serial_console_logs_in_where_asked_and_returns_what_the_script_printed() {
        let brief = Duration::from_millis(20);
        let mut c = console(&["\r\ndebian login: ", "Password: ", "$ ", "$ ", "NOTVM-UP\r\n$ "]);
        assert!(c.shell(Some("lab"), Some("pw"), brief).unwrap());
        assert!(c.line.typed.starts_with("\rlab\rpw\r"), "{}", c.line.typed);
        c.line.answers = vec!["> > NOTVM-BEGIN\r\nMETA\tend\t1\r\nCHECK\ta\tPASS\tt\te\r\nNOTVM-END\r\n$ "];
        let printed = c.run("#!/bin/sh\n", brief).unwrap();
        assert_eq!(read_records(&printed).checks.len(), 1);
        assert!(c.line.typed.contains("IyEvYmluL3NoCg=="));
        // A shell that is there already is not logged in to again.
        let mut c = console(&["$ ", "$ ", "NOTVM-UP\r\n"]);
        assert!(!c.shell(None, None, brief).unwrap());
        // What is missing is named.
        assert!(console(&["login: "]).shell(None, None, brief).unwrap_err().contains("--user"));
        let mut c = console(&["login: ", "Password: "]);
        assert!(c.shell(Some("lab"), None, brief).unwrap_err().contains("--password-stdin"));
    }

    #[test]
    fn the_script_takes_the_counters_program_in_base64() {
        for (bytes, text) in [(&b""[..], ""), (b"f", "Zg=="), (b"fo", "Zm8="), (b"foo", "Zm9v"), (b"foob", "Zm9vYg==")]
        {
            assert_eq!(base64(bytes), text);
        }
        assert_eq!(&COUNTERS[..4], b"\x7fELF");
        let script = with_counters(SCRIPT);
        assert!(script.contains("\nCOUNTERS_B64=f0VMR"), "the line that takes it is in the script");
        let o = parse(&words("--serial s.sock --user lab --password-stdin")).unwrap().unwrap();
        assert!(o.password_stdin && o.serial.is_some());
        assert!(parse(&words("--serial s.sock --ssh a@b")).is_err());
        assert!(parse(&words("--ssh a@b --password-stdin")).is_err());
    }

    #[test]
    fn records_are_read_and_noise_is_not() {
        let text = "banner\nMETA\tkernel\tLinux 6.12\nCHECK\tvirt-what\tPASS\tvirt-what prints nothing\t(nothing)\n\
                    CHECK\tdmesg\tFAIL\tno KVM\t2 matching lines\nCHECK\tx\tMAYBE\tt\te\nCHECK\ttoo\tfew\nCHECK\ti\tINFO\tt\te\n";
        let found = read_records(text);
        assert_eq!(found.meta("kernel"), "Linux 6.12");
        assert_eq!(found.meta("missing"), "");
        assert_eq!(found.checks.len(), 3);
        assert_eq!((found.count(Verdict::Pass), found.count(Verdict::Fail), found.count(Verdict::Info)), (1, 1, 1));
        assert_eq!(found.checks[1].evidence, "2 matching lines");
    }

    #[test]
    fn dates_are_civil() {
        assert_eq!(date_of(0), "1970-01-01");
        assert_eq!(date_of(951_782_400), "2000-02-29");
        assert_eq!(date_of(1_797_000_000), "2026-12-11");
    }

    #[test]
    fn the_table_keeps_failures_and_escapes_pipes() {
        let found =
            read_records("META\tkernel\tLinux 6\nCHECK\ta\tFAIL\tthe title\tone|two `x`\nCHECK\tb\tPASS\tt2\tfine\n");
        let table = markdown(&found, "ThinkPad", "2026-12-17");
        assert!(table.contains("**1 PASS, 1 FAIL, 0 INFO**"));
        assert!(table.contains("| FAIL | the title | `one\\|two 'x'` |"));
        assert!(table.contains("- profile: ThinkPad"));
        assert!(table.contains(VERSION));
    }

    #[test]
    fn json_is_escaped_and_counts() {
        let found = read_records("CHECK\ta\tFAIL\tt\tsaid \"hi\"\\\n");
        let text = json(&found, "p", "2026-12-17");
        assert!(text.contains("\"fail\": 1"));
        assert!(text.contains("said \\\"hi\\\"\\\\"));
        assert_eq!(json_string("a\tb\u{1}"), "\"a\\tb\\u0001\"");
    }

    #[test]
    fn the_built_in_script_prints_the_records_this_reads() {
        assert!(SCRIPT.starts_with("#!/bin/sh"));
        for id in [
            "systemd-detect-virt",
            "virt-what",
            "dmidecode",
            "dmi-sysfs",
            "lscpu-hypervisor",
            "names-agree",
            "dmesg",
            "acpi-oem",
            "battery",
            "thermal",
            "mac-oui",
            "disk",
            "timing-mmio",
            "acpi-aml",
            "smbios-types",
            "smbios-agree",
            "efi-boot",
            "nvme-id",
            "tpm",
            "pcie-cap",
            "usb-desc",
            "cpufreq",
            "laptop-hw",
            "identity",
        ] {
            assert!(SCRIPT.contains(&format!("check {id} ")), "{id}");
        }
    }
}
