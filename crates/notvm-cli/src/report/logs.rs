//! What was written down: the ends of the machine's logs, the lines in them that are notvm's own, crash reports of
//! notvm's and of macOS's, and what macOS logged.

use super::facts;
use super::json;
use std::io::{Read, Seek, SeekFrom};
use std::iter::Peekable;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::str::Chars;
use std::time::{Duration, SystemTime};

/// The file at `path`, if it is one and no link to another: a machine's process may write where logs are kept, and what
/// it cannot read itself is not to get into a report that way. A pipe is not waited for.
fn open(path: &Path) -> Option<std::fs::File> {
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let file = std::fs::File::options().read(true).custom_flags(flags).open(path).ok()?;
    file.metadata().ok()?.is_file().then_some(file)
}

/// The last `most` bytes of the file at `path`, as whole lines of plain text. None if it cannot be read.
pub fn tail(path: &Path, most: u64) -> Option<String> {
    let mut file = open(path)?;
    let length = file.metadata().ok()?.len();
    // From a byte before, so that a line that begins just where the rest does is kept.
    let from = length.checked_sub(most + 1);
    file.seek(SeekFrom::Start(from.unwrap_or(0))).ok()?;
    let mut bytes = Vec::new();
    file.take(most + 1).read_to_end(&mut bytes).ok()?;
    if from.is_some() {
        let first = bytes.iter().position(|&b| b == b'\n').map_or(bytes.len(), |at| at + 1);
        bytes.drain(..first);
    }
    Some(clean(&String::from_utf8_lossy(&bytes)))
}

/// The first `most` bytes of the file at `path`, as plain text. None if it cannot be read.
pub fn head(path: &Path, most: u64) -> Option<String> {
    let mut bytes = Vec::new();
    open(path)?.take(most).read_to_end(&mut bytes).ok()?;
    Some(clean(&String::from_utf8_lossy(&bytes)))
}

/// The lines at the end of `text` that take no more than `most` bytes.
pub fn end_of(text: &str, most: usize) -> &str {
    let Some(mut from) = text.len().checked_sub(most + 1) else { return text };
    while !text.is_char_boundary(from) {
        from += 1;
    }
    text[from..].find('\n').map_or("", |at| &text[from + at + 1..])
}

/// Plain text: without what a terminal takes as orders, or other control characters.
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => while escape(&mut chars) {},
            '\n' | '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Pass over what follows an escape character, to the end of its sequence; a new line ends one that has no end. True
/// if another escape ended it, and so another sequence begins.
fn escape(chars: &mut Peekable<Chars>) -> bool {
    let Some(kind) = chars.next_if(|&c| c != '\n') else { return false };
    match kind {
        '[' => {
            while let Some(c) = chars.next_if(|&c| c != '\n') {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        }
        // A string, to a bell or to an escape and a backslash.
        ']' | 'P' | 'X' | '^' | '_' => {
            while let Some(c) = chars.next_if(|&c| c != '\n') {
                match c {
                    '\u{7}' => break,
                    '\u{1b}' => return chars.next_if_eq(&'\\').is_none(),
                    _ => {}
                }
            }
        }
        ' '..='/' => {
            while chars.next_if(|c| (' '..='/').contains(c)).is_some() {}
            chars.next_if(|c| ('0'..='~').contains(c));
        }
        _ => {}
    }
    false
}

/// What the lines notvm writes itself begin with, besides "[notvm] " and "notvm: ".
const OWN: [&str; 8] =
    ["[timing]", "[stats]", "[watchdog]", "[dump]", "[mmio]", "nvme: cannot", "flash: cannot", "tpm: cannot"];

/// "cpu0: …": what is said of one of the guest's processors.
fn of_a_processor(line: &str) -> bool {
    line.strip_prefix("cpu").is_some_and(|rest| {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        digits > 0 && rest[digits..].starts_with(':')
    })
}

/// The lines notvm wrote itself, each from where it begins: a guest's prompt may stand before it, unless only those
/// that begin with a mark are wanted (`at_start`), as when what the guest printed is not.
pub fn own_lines(text: &str, at_start: bool) -> Vec<&str> {
    let own = |line: &str| {
        ["[notvm] ", "notvm: "]
            .iter()
            // "…/notvm: " is the end of a path.
            .filter_map(|mark| line.match_indices(mark).map(|(at, _)| at).find(|&at| !line[..at].ends_with('/')))
            .filter(|&at| !at_start || at == 0)
            .min()
            .or_else(|| (OWN.iter().any(|start| line.starts_with(start)) || of_a_processor(line)).then_some(0))
    };
    text.lines().filter_map(|line| own(line).map(|at| &line[at..])).collect()
}

/// The last of notvm's `lines` that tells of a failure.
pub fn last_error<'a>(lines: &[&'a str]) -> Option<&'a str> {
    // What follows "notvm: " in lines that only tell how things are.
    const NEWS: [&str; 10] = [
        "the shared folder is at ",
        "to share the clipboard",
        "  ",
        "the Mac's default printer is at ",
        "the machine sent ",
        "a debugger can connect to ",
        "macOS is starting",
        "macOS is installed",
        "installing macOS, ",
        "reading ",
    ];
    let failure = |line: &&str| {
        line.strip_prefix("notvm: ").is_some_and(|said| {
            // That one begins with a count.
            !NEWS.iter().any(|news| said.starts_with(news)) && !said.contains(" pasted characters have no key ")
        })
    };
    lines.iter().rev().copied().find(failure)
}

/// What a crash report says after "`name`: ".
pub fn field<'a>(report: &'a str, name: &str) -> Option<&'a str> {
    report.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(": "))
}

/// The last `most` lines of `text`.
pub fn last_lines(text: &str, most: usize) -> &str {
    let mut from = text.trim_end_matches('\n').len();
    for _ in 0..most {
        match text[..from].rfind('\n') {
            Some(at) => from = at,
            None => return text,
        }
    }
    &text[from + 1..]
}

/// `text` within `most` bytes, cut at the end of a line.
pub fn first_bytes(text: String, most: usize) -> String {
    if text.len() <= most {
        return text;
    }
    let mut end = most;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let end = text[..end].rfind('\n').map_or(end, |at| at + 1);
    format!("{}(cut short)\n", &text[..end])
}

/// Whether `name` is that of a crash report notvm wrote, "<disk>-YYYY-MM-DD-HHMMSS[-n].txt": the name of the disk,
/// the time, and which it is of those made in that second.
fn crash_name(name: &str) -> Option<(&str, &str, u32)> {
    let name = name.strip_suffix(".txt")?;
    let timed = |name: &str| {
        let at = name.len().checked_sub(17)?;
        let time = name.get(at..)?;
        let shaped = time.bytes().zip(b"0000-00-00-000000").all(|(byte, &shape)| match shape {
            b'0' => byte.is_ascii_digit(),
            _ => byte == shape,
        });
        (shaped && name[..at].ends_with('-')).then(|| (at - 1, at))
    };
    if let Some((disk, time)) = timed(name) {
        return Some((&name[..disk], &name[time..], 0));
    }
    let (rest, number) = name.rsplit_once('-')?;
    let (disk, time) = timed(rest)?;
    Some((&rest[..disk], &rest[time..], number.parse().ok()?))
}

/// notvm's crash reports in `folder`, the newest first: those of the machine whose disk is named `disk`, or all.
pub fn crash_reports(folder: &Path, disk: Option<&str>) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut found: Vec<(String, u32, PathBuf)> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let (of, time, number) = crash_name(&name)?;
            disk.is_none_or(|disk| disk == of).then(|| (time.to_string(), number, entry.path()))
        })
        .collect();
    found.sort_by(|a, b| (&b.0, b.1).cmp(&(&a.0, a.1)));
    found.into_iter().map(|(_, _, path)| path).collect()
}

/// The programs of notvm's whose crashes macOS reports, the longer of two names that begin alike first.
const PROGRAMS: [&str; 4] = ["virgl_render_server", "notvm-mac", "notvm", "Notvm"];

/// macOS's crash reports of notvm's programs written since `since`, the newest first, each with its program.
pub fn system_crashes(folder: &Path, since: SystemTime) -> Vec<(&'static str, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let dated = |rest: &str| {
        let start = rest.as_bytes().get(..5);
        start.is_some_and(|s| s[..4].iter().all(u8::is_ascii_digit) && s[4] == b'-')
    };
    let mut found: Vec<(SystemTime, &str, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let name = name.strip_suffix(".ips")?;
            let program = PROGRAMS
                .into_iter()
                .find(|program| name.strip_prefix(program).and_then(|r| r.strip_prefix('-')).is_some_and(dated))?;
            let changed = entry.metadata().ok()?.modified().ok()?;
            (changed >= since).then(|| (changed, program, entry.path()))
        })
        .collect();
    found.sort_by_key(|report| std::cmp::Reverse(report.0));
    found.into_iter().map(|(_, program, path)| (program, path)).collect()
}

/// The fields of macOS's reports that tell one Mac, one start of it, or one report from another.
const TELLING: [&str; 9] = [
    "crashReporterKey",
    "bootSessionUUID",
    "sleepWakeUUID",
    "incident",
    "incident_id",
    "userID",
    "trialInfo",
    "logWritingSignature",
    "deviceIdentifierForVendor",
];

/// One of macOS's crash reports, which is a line of JSON and then more of it, without what tells this Mac apart. None
/// if it does not read, as then what is in it is not known.
pub fn scrub_report(text: &str) -> Option<String> {
    let (header, body) = text.split_once('\n')?;
    let mut out = String::new();
    for part in [header, body] {
        let mut value = json::parse(part).ok()?;
        value.remove(&TELLING);
        out.push_str(&value.to_pretty());
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    Some(out)
}

/// How a `log show` ended, and what it printed. The code is None if it had to be stopped.
type Shown = Option<(Option<i32>, String)>;

/// What is of use of the last hour's log, and of the last few minutes' for when the hour took too long to read.
fn logged(hour: Shown, minutes: Shown) -> Option<String> {
    // The first line names the columns, and is all there is where the log may not be read.
    let any = |printed: &str| printed.lines().filter(|line| !line.is_empty()).count() > 1;
    // What had to be stopped may have been stopped in the middle of a line.
    let whole = |(code, mut printed): (Option<i32>, String)| {
        if code.is_none() {
            printed.truncate(printed.rfind('\n').map_or(0, |end| end + 1));
        }
        (code, printed)
    };
    let (code, mut text) = whole(hour?);
    match code {
        Some(0) if any(&text) => {}
        None => {
            let recent = minutes.map(whole).filter(|(code, recent)| matches!(code, Some(0) | None) && any(recent));
            if !any(&text) && recent.is_none() {
                return None;
            }
            // The hour is read from its start, so what was not reached is its newest part.
            text.push_str("(cut off)\n");
            if let Some((_, recent)) = recent {
                text.push_str("The last five minutes:\n");
                text.push_str(&recent);
            }
        }
        _ => return None,
    }
    Some(last_lines(&clean(&text), 2000).to_string())
}

/// Which lines of macOS's log are wanted: from notvm's own programs, the errors and what the app logs; and from
/// what starts and stops programs, what names notvm. The app's subsystem alone is not enough, as its tests log under it
/// too, from programs that are not notvm.
fn wanted() -> String {
    let own = PROGRAMS.map(|program| format!("\"{program}\"")).join(",");
    format!(
        "(process IN {{{own}}} AND (subsystem == \"dev.ethanda.notvm\" OR messageType == error OR messageType == fault)) \
         OR (process IN {{\"kernel\",\"amfid\",\"syspolicyd\"}} AND eventMessage CONTAINS[c] \"notvm\")"
    )
}

/// What macOS logged about notvm in the last hour. None if it cannot be had, as for accounts that are not
/// administrators.
pub fn system_log() -> Option<String> {
    let what = wanted();
    let what = what.as_str();
    let show = |last: &'static str| -> Shown {
        let args = ["show", "--style", "compact", "--info", "--last", last, "--predicate", what];
        let (code, printed) = facts::run("/usr/bin/log", &args, Duration::from_secs(20), 4 << 20)?;
        Some((code, String::from_utf8_lossy(&printed).into_owned()))
    };
    // Read at the same time, so that waiting for both is no longer than waiting for one.
    std::thread::scope(|scope| {
        let minutes = scope.spawn(move || show("5m"));
        logged(show("1h"), minutes.join().ok().flatten())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::machine::tests::temporary;

    #[test]
    fn a_link_in_the_place_of_a_log_is_not_followed() {
        let folder = temporary("link");
        let (other, log) = (folder.join("other"), folder.join("log"));
        std::fs::write(&other, "of no machine\n").unwrap();
        std::os::unix::fs::symlink(&other, &log).unwrap();
        assert_eq!((tail(&log, 100), head(&log, 100)), (None, None));
        assert_eq!(tail(&other, 100).unwrap(), "of no machine\n");
        assert_eq!(tail(&folder, 100), None);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_end_of_a_log_is_whole_lines_of_plain_text() {
        let folder = temporary("tail");
        let log = folder.join("log");
        std::fs::write(&log, "first line\nsecond line\n\x1b[1;31mred\x1b[0m\r\n\x1b]0;title\x07\x1b(Bdone\x08\n")
            .unwrap();
        assert_eq!(tail(&log, 1 << 20).unwrap(), "first line\nsecond line\nred\ndone\n");
        assert_eq!(tail(&log, 46).unwrap(), "red\ndone\n");
        // A line that begins just where the end does is whole.
        std::fs::write(&log, "one\ntwo\n").unwrap();
        assert_eq!(tail(&log, 4).unwrap(), "two\n");
        assert_eq!(tail(&log, 3).unwrap(), "");
        assert_eq!(tail(&folder.join("none"), 4), None);
        std::fs::remove_dir_all(folder).unwrap();
        assert_eq!(clean("a\x1b]0;\x1b[31mb\x1b]unending\nc\x1b"), "ab\nc");
        assert_eq!(clean(&"\x1b]".repeat(100_000)), "");
    }

    #[test]
    fn only_notvms_own_lines_are_taken() {
        let text = "[    0.0] Linux version 6\n\
                    sam@vm:~$ notvm: the machine sent x\n\
                    [notvm] debug 10:00:00.000 psci: cpu 1 on\n\
                    cpu0: exception\n\
                    cpu: MHz\n\
                    [timing] boot 3 s\n\
                    ls: /opt/notvm: No such file\n\
                    my password is hunter2\n\
                    notvm: cannot write the disk out: full\n\
                    notvm: to share the clipboard and files, run in the guest:\n\
                    notvm:   Linux    curl -s http://10.0.2.4/linux.sh | sh\n";
        let own = own_lines(text, false);
        // Without what the guest printed, nothing that follows something else on its line.
        assert_eq!(own_lines(text, true), own[1..]);
        assert_eq!(own_lines("guest$ echo notvm: api_token=x\nsh: [notvm] y\n[notvm] z\n", true), ["[notvm] z"]);
        assert_eq!(
            own,
            [
                "notvm: the machine sent x",
                "[notvm] debug 10:00:00.000 psci: cpu 1 on",
                "cpu0: exception",
                "[timing] boot 3 s",
                "notvm: cannot write the disk out: full",
                "notvm: to share the clipboard and files, run in the guest:",
                "notvm:   Linux    curl -s http://10.0.2.4/linux.sh | sh",
            ]
        );
        assert_eq!(last_error(&own), Some("notvm: cannot write the disk out: full"));
        assert_eq!(last_error(&own[..1]), None);
        let pasted = "notvm: 3 pasted characters have no key on the guest's layout (--guest-layout) and were left out";
        assert_eq!(last_error(&["notvm: no room", pasted]), Some("notvm: no room"));
    }

    #[test]
    fn crash_reports_are_told_apart_by_their_disks_and_times() {
        let folder = temporary("crashes");
        for name in [
            "Debian-2026-01-02-030405.txt",
            "Debian-2026-01-02-030405-2.txt",
            "Debian-2025-12-31-235959.txt",
            "Debian-2-2026-01-03-030405.txt",
            "Debian-2026-01-02.txt",
            "notes.txt",
            "Fedora-2026-02-02-030405.txt",
        ] {
            std::fs::write(folder.join(name), "report").unwrap();
        }
        let names = |disk| {
            let found = crash_reports(&folder, disk);
            found.iter().map(|path| path.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>()
        };
        assert_eq!(
            names(Some("Debian")),
            ["Debian-2026-01-02-030405-2.txt", "Debian-2026-01-02-030405.txt", "Debian-2025-12-31-235959.txt"]
        );
        assert_eq!(names(Some("Debian-2")), ["Debian-2-2026-01-03-030405.txt"]);
        assert_eq!(names(None).len(), 5);
        assert_eq!(names(None)[0], "Fedora-2026-02-02-030405.txt");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn macos_crash_reports_lose_what_tells_this_mac_apart() {
        let folder = temporary("ips");
        for name in [
            "notvm-2026-01-01-000000.ips",
            "notvm-mac-2026-01-01-000001.ips",
            "notvm-1a2b3c-2026.ips",
            "Safari-2026-01-01-000000.ips",
            "Notvm-2026-01-01-000002.txt",
        ] {
            std::fs::write(folder.join(name), "{}").unwrap();
        }
        let since = SystemTime::now() - Duration::from_secs(60);
        let mut programs: Vec<&str> = system_crashes(&folder, since).iter().map(|(program, _)| *program).collect();
        programs.sort_unstable();
        assert_eq!(programs, ["notvm", "notvm-mac"]);
        assert_eq!(system_crashes(&folder, SystemTime::now() + Duration::from_secs(60)), []);
        std::fs::remove_dir_all(folder).unwrap();

        let report = "{\"app_name\":\"notvm\",\"incident_id\":\"A1\"}\n{\"userID\": 501, \"crashReporterKey\": \"K\",\n \
                      \"threads\": [{\"trialInfo\": {}, \"id\": 7, \"bootSessionUUID\": \"B\"}], \"procPath\": \"\\/x\"}";
        let out = scrub_report(report).unwrap();
        assert_eq!(
            out,
            "{\n  \"app_name\": \"notvm\"\n}\n{\n  \"threads\": [\n    {\n      \"id\": 7\n    }\n  ],\n  \
             \"procPath\": \"/x\"\n}\n"
        );
        assert_eq!(scrub_report("{}\nnot json"), None);
        assert_eq!(scrub_report("{}"), None);
    }

    #[test]
    fn the_apps_lines_are_taken_from_notvms_programs_alone() {
        assert_eq!(
            wanted(),
            "(process IN {\"virgl_render_server\",\"notvm-mac\",\"notvm\",\"Notvm\"} AND \
             (subsystem == \"dev.ethanda.notvm\" OR messageType == error OR messageType == fault)) \
             OR (process IN {\"kernel\",\"amfid\",\"syspolicyd\"} AND eventMessage CONTAINS[c] \"notvm\")"
        );
    }

    #[test]
    fn logs_are_cut_to_size() {
        assert_eq!(last_lines("a\nb\nc\n", 2), "b\nc\n");
        assert_eq!(last_lines("a\nb\nc", 5), "a\nb\nc");
        assert_eq!(first_bytes("ab\ncd\n".into(), 6), "ab\ncd\n");
        assert_eq!((end_of("ab\ncd\n", 6), end_of("ab\ncd\n", 3), end_of("ab\ncd\n", 2)), ("ab\ncd\n", "cd\n", ""));
        assert_eq!(first_bytes("ab\ncd\n".into(), 5), "ab\n(cut short)\n");
        let shown = |code, text: &str| Some((code, text.to_string()));
        assert_eq!(logged(shown(Some(0), "Timestamp Ty Process\n"), None), None);
        assert_eq!(logged(shown(Some(1), "names\nb\n"), None), None);
        assert_eq!(logged(shown(Some(0), "names\nold\n"), shown(Some(0), "names\nnew\n")).unwrap(), "names\nold\n");
        assert_eq!(
            logged(shown(None, "names\nold\n"), shown(Some(0), "names\nnew\n")).unwrap(),
            "names\nold\n(cut off)\nThe last five minutes:\nnames\nnew\n"
        );
        assert_eq!(logged(shown(None, "names\nold\nha"), None).unwrap(), "names\nold\n(cut off)\n");
        assert_eq!(logged(shown(None, "names\nha"), None), None);
        assert_eq!(logged(shown(None, "names\n"), shown(None, "")), None);
        assert_eq!(field("notvm crash report\nProblem: oh\nWhere: x.rs:1\n", "Problem"), Some("oh"));
    }
}
