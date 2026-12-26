//! `notvm scorecard`: the usual virtualization detectors, run inside a running Linux machine, as a pass/fail table.
//! The checks are a shell script (`scripts/scorecard.sh`, built into this program) that the guest runs over ssh; it
//! prints one record per line, and this file finds the machine, runs it and makes the table. Nothing in the checks is
//! tuned: a FAIL is printed as a FAIL.
use crate::control;
use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const VERSION: &str = env!("NOTVM_VERSION");
const SCRIPT: &str = include_str!("../../../scripts/scorecard.sh");

pub const USAGE: &str = "usage: notvm scorecard --ssh <user>@<host>[:<port>] [--identity <key>] [options]
       notvm scorecard <disk> --user <name> [--identity <key>] [options]

Runs the virtualization detectors inside a running Linux machine and prints a Markdown table of PASS, FAIL and INFO
with the evidence line of each. Needs ssh in the guest, key login, and for the full set of checks passwordless sudo and
`apt install dmidecode pciutils usbutils virt-what` there (a missing tool is an INFO line that says so).

  --ssh <user>@<host>[:<port>]  where the guest's ssh is: a machine started with --forward 2222:22 is 127.0.0.1:2222
  <disk>                        a machine that runs with this disk: its ssh is reached by asking it, through `ctl`, to
                                forward a free port on the Mac's loopback to the guest's port 22 (until it stops);
                                needs --user
  --user <name>                 the guest's user, with <disk>
  --identity <key>              the ssh private key
  --profile-name <name>         what to call the machine's profile in the table (default: its SMBIOS vendor and product)
  --json                        print JSON instead of the table
  --out <file>                  write there instead of to standard output
  --script <file>               run this script instead of the built-in one (it must print the same records)

Windows detectors (pafish, al-khaser) are not run by this; they need a Windows machine and a person.";

#[derive(Debug, Default, PartialEq)]
struct Options {
    ssh: Option<String>,
    disk: Option<PathBuf>,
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

fn make(options: &Options) -> Result<String, String> {
    let (user, host, port) = match (&options.ssh, &options.disk) {
        (Some(target), _) => split_target(target)?,
        (None, Some(disk)) => {
            let port = forward_ssh(disk)?;
            eprintln!("notvm: forwarded 127.0.0.1:{port} to the guest's ssh, for as long as the machine runs");
            (options.user.clone().unwrap_or_default(), "127.0.0.1".to_string(), port)
        }
        _ => unreachable!("parse needs one of them"),
    };
    let script = match &options.script {
        Some(file) => std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?,
        None => SCRIPT.to_string(),
    };
    let text = run_in_guest(&user, &host, port, options.identity.as_deref(), &script)?;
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
