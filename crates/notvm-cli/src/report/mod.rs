//! `notvm report`: what helps to find a fault, gathered into one zip with what is private taken out. Nothing is sent
//! anywhere: the owner looks it through and attaches it to an issue themselves.

mod bundle;
mod facts;
mod issue;
mod json;
mod logs;
mod machine;
mod redact;

use bundle::Bundle;
use facts::Facts;
use machine::Subject;
use notvm_core::crash;
use redact::{Private, Redactor};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const VERSION: &str = env!("NOTVM_VERSION");

pub const USAGE: &str = "usage: notvm report [<machine name | id | disk | machine.toml>] [--out <folder or .zip>] [--without settings,log,serial,crashes,system-crashes,system-log] [--hide-made-up] [--with-screenshot] [--title <text>] [--description <text> | --description-file <file or ->] [--log <file>] [--issue-url]";

/// How much of each kind a report takes. All of it together is far below the 25 MB GitHub takes.
const LOG: usize = 200 << 10;
const EARLIER_LOG: usize = 100 << 10;
/// notvm's own lines are looked for this far back.
const SEARCHED: u64 = 32 << 20;
const MESSAGES: usize = 500;
const CRASH: usize = 64 << 10;
const SYSTEM_CRASH: usize = 256 << 10;
const FORTNIGHT: Duration = Duration::from_secs(14 * 24 * 3600);

/// What can be left out of a report. The summary and what is said of the Mac are always in it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Settings,
    Log,
    /// What the guest printed: notvm's own lines stay.
    Serial,
    Crashes,
    SystemCrashes,
    SystemLog,
}

const PARTS: [(Part, &str); 6] = [
    (Part::Settings, "settings"),
    (Part::Log, "log"),
    (Part::Serial, "serial"),
    (Part::Crashes, "crashes"),
    (Part::SystemCrashes, "system-crashes"),
    (Part::SystemLog, "system-log"),
];

#[derive(Debug, PartialEq)]
enum Description {
    Text(String),
    /// A file's, or with "-" what is typed.
    File(PathBuf),
}

#[derive(Default, Debug)]
struct Options {
    machine: Option<String>,
    out: Option<PathBuf>,
    without: Vec<Part>,
    hide_made_up: bool,
    screenshot: bool,
    title: Option<String>,
    description: Option<Description>,
    log: Option<PathBuf>,
    issue_url: bool,
}

/// What a report is made from.
struct Env {
    home: PathBuf,
    /// The app's library, and whether it is another than its usual one.
    library: PathBuf,
    library_is_set: bool,
    facts: Facts,
    private: Private,
    system_log: fn() -> Option<String>,
}

struct Made {
    path: PathBuf,
    issue: Option<String>,
}

fn parse(args: &[String]) -> Result<Option<Options>, String> {
    let mut options = Options::default();
    let mut rest = args.iter();
    // After `--` every word is a machine, never an option: a machine may be called `-x`.
    let mut options_end = false;
    while let Some(arg) = rest.next() {
        let mut value = || rest.next().cloned().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--" if !options_end => options_end = true,
            machine if options_end => {
                if options.machine.replace(machine.to_string()).is_some() {
                    return Err("a report is about one machine".into());
                }
            }
            "--help" | "-h" => return Ok(None),
            "--out" => options.out = Some(value()?.into()),
            "--without" => {
                for name in value()?.split(',').map(str::trim) {
                    let part = PARTS.iter().find(|(_, part)| *part == name);
                    options.without.push(part.ok_or_else(|| format!("{name:?} is not a part of a report"))?.0);
                }
            }
            "--hide-made-up" => options.hide_made_up = true,
            "--with-screenshot" => options.screenshot = true,
            "--title" => options.title = Some(value()?),
            "--description" => options.description = Some(Description::Text(value()?)),
            "--description-file" => options.description = Some(Description::File(value()?.into())),
            "--log" => options.log = Some(value()?.into()),
            "--issue-url" => options.issue_url = true,
            flag if flag.starts_with('-') => return Err(format!("{flag} is not an option of notvm report")),
            machine => {
                if options.machine.replace(machine.to_string()).is_some() {
                    return Err("a report is about one machine".into());
                }
            }
        }
    }
    Ok(Some(options))
}

fn cannot_write(e: std::io::Error) -> String {
    format!("cannot write the report: {e}")
}

/// The report while it is gathered.
struct Report {
    bundle: Bundle,
    redactor: Redactor,
    /// What is not in it, and why.
    left_out: Vec<String>,
}

impl Report {
    /// Write a text that has had what is private taken out.
    fn write(&mut self, name: &str, text: &str) -> Result<(), String> {
        self.bundle.add(name, text.as_bytes()).map_err(cannot_write)
    }

    /// Take out of `text` what is private, and write it.
    fn add(&mut self, name: &str, text: &str) -> Result<(), String> {
        let text = self.redactor.text(text);
        self.write(name, &text)
    }

    fn leave_out(&mut self, part: &str, why: &str) {
        self.left_out.push(format!("{part} ({why})"));
    }
}

/// The app's machines, by system.
fn counted(machines: &[machine::Listed]) -> String {
    let mut systems = BTreeMap::new();
    for machine in machines {
        let known = ["Windows", "macOS", "Linux", "Custom"].into_iter().find(|&s| s == machine.system);
        *systems.entry(known.unwrap_or("other")).or_insert(0) += 1;
    }
    let systems: Vec<String> = systems.iter().map(|(system, count)| format!("{count} {system}")).collect();
    match systems.is_empty() {
        true => "none".into(),
        false => format!("{} ({})", machines.len(), systems.join(", ")),
    }
}

fn gigabytes(bytes: u64) -> u64 {
    bytes >> 30
}

fn yes(on: bool) -> &'static str {
    if on {
        "yes"
    } else {
        "no"
    }
}

/// system.txt: what this Mac and this notvm are.
fn system(env: &Env, machines: &str) -> String {
    let facts = &env.facts;
    let mut text = format!("notvm: {VERSION}\n");
    match &facts.app {
        Some(app) => {
            let commit = app.commit.as_ref().map(|c| format!(" (commit {c})")).unwrap_or_default();
            text += &format!("app: {}{commit}\n", app.version);
            text += &format!("bundled libraries: {}\n", app.libraries.join(", "));
        }
        None => text += "app: not run from the app\n",
    }
    let cores = match (facts.performance, facts.efficiency) {
        (Some(p), Some(e)) => format!("{} cores ({p} performance, {e} efficiency)", facts.cores),
        _ => format!("{} cores", facts.cores),
    };
    text += &format!("macOS: {} ({})\n", facts.macos, facts.build);
    text += &format!("Mac: {}, {}, {cores}, {} GB\n", facts.model, facts.chip, gigabytes(facts.memory));
    text += &format!("power: {}\n", if facts.on_battery { "battery" } else { "AC" });
    text += &format!("hypervisor: {}\n", if facts.hypervisor { "available" } else { "not available" });
    text += &format!("macOS itself in a virtual machine: {}\n", yes(facts.in_a_vm));
    text += &format!("notvm signed to use the hypervisor: {}\n", yes(facts.signed));
    let library = if env.library_is_set { "another, set by NOTVM_LIBRARY" } else { "the usual one" };
    text += &format!("app's library: {library}\napp's machines: {machines}\n");
    text
}

/// What is told of the machine's logs, besides the logs themselves.
#[derive(Default)]
struct Logs {
    /// The last failure notvm told of, and whether that was in the run before.
    last_error: Option<(String, bool)>,
    debug: bool,
    there: bool,
}

/// Put in the logs, and find what the summary says of them.
fn add_logs(report: &mut Report, options: &Options, env: &Env, subject: &Subject) -> Result<Logs, String> {
    let without = |part| options.without.contains(&part);
    let logs_folder = env.home.join("Library/Logs/notvm");
    // One that was named may be a link; one that is looked for may not.
    let named = options.log.as_ref().map(|log| log.canonicalize().unwrap_or_else(|_| log.clone()));
    let [current, previous] = match subject {
        Subject::Listed(listed) => {
            let [current, previous] = machine::logs_of(listed, &env.library, env.library_is_set, &logs_folder);
            [Some(named.unwrap_or(current)), Some(previous)]
        }
        _ => [named, None],
    };
    let asked_for = options.log.is_some();
    let read = |file: &Option<PathBuf>| file.as_deref().and_then(|file| logs::tail(file, SEARCHED));
    let (current, previous) = (read(&current), read(&previous));
    if let (true, None, Some(file)) = (asked_for, &current, &options.log) {
        return Err(format!("cannot read {}", file.display()));
    }
    // Without the serial console, a line that only holds one of notvm's marks may be the guest's.
    let strict = without(Part::Serial);
    let own = |text| logs::own_lines(text, strict);
    let mine = current.as_deref().map(own).unwrap_or_default();
    let mine_before = previous.as_deref().map(own).unwrap_or_default();
    let mut found = Logs {
        debug: subject.debug_log(current.as_deref().unwrap_or_default()),
        there: current.is_some() || previous.is_some(),
        ..Logs::default()
    };
    if without(Part::Log) {
        report.leave_out("log", "asked");
        return Ok(found);
    }
    found.last_error = logs::last_error(&mine)
        .map(|line| (line, false))
        .or_else(|| logs::last_error(&mine_before).map(|line| (line, true)))
        .map(|(line, before)| (report.redactor.text(line), before));
    if !found.there {
        report.leave_out("log", if matches!(subject, Subject::Nothing) { "no machine" } else { "none found" });
        return Ok(found);
    }
    if without(Part::Serial) {
        report.leave_out("serial", "asked");
    } else {
        for (name, text, most) in [("log.txt", &current, LOG), ("log-previous.txt", &previous, EARLIER_LOG)] {
            if let Some(text) = text.as_deref().filter(|text| !text.is_empty()) {
                report.add(&format!("machine/{name}"), logs::end_of(text, most))?;
            }
        }
    }
    let messages: Vec<&str> = mine_before.iter().chain(&mine).copied().collect();
    if !messages.is_empty() {
        let last = &messages[messages.len().saturating_sub(MESSAGES)..];
        report.add("machine/notvm-messages.txt", &format!("{}\n", last.join("\n")))?;
    }
    Ok(found)
}

/// Put in notvm's crash reports, and give the newest one's time and account of the fault, if it is recent: an old one
/// says little of what is wrong now.
fn add_crashes(
    report: &mut Report,
    env: &Env,
    subject: &Subject,
    now: SystemTime,
) -> Result<[Option<String>; 3], String> {
    let folder = env.home.join("Library/Logs/notvm");
    // Reports are named after the disk, or "notvm" where there was none.
    let disk = match subject {
        Subject::Nothing => None,
        _ => {
            let stem = subject.disk().and_then(Path::file_stem);
            Some(stem.map_or_else(|| "notvm".into(), |stem| stem.to_string_lossy().into_owned()))
        }
    };
    let most = if disk.is_some() { 5 } else { 3 };
    let mut newest = [None, None, None];
    let mut count = 0;
    for file in logs::crash_reports(&folder, disk.as_deref()) {
        if count == most {
            break;
        }
        let Some(text) = logs::head(&file, 1 << 20) else { continue };
        let text = report.redactor.text(&text);
        count += 1;
        // A time yet to come is a clock that was put back.
        let recent = || {
            let written = std::fs::metadata(&file).and_then(|file| file.modified());
            written.is_ok_and(|at| now.duration_since(at).map_or(true, |age| age <= FORTNIGHT))
        };
        if count == 1 && recent() {
            newest = ["Time", "Problem", "Where"].map(|name| logs::field(&text, name).map(str::to_string));
        }
        report.write(&format!("crashes/crash-{count}.txt"), &logs::first_bytes(text, CRASH))?;
    }
    if count == 0 {
        report.leave_out("crashes", "none found");
    }
    Ok(newest)
}

/// Put in macOS's own reports of notvm's crashes.
fn add_system_crashes(report: &mut Report, env: &Env, now: SystemTime) -> Result<(), String> {
    let folder = env.home.join("Library/Logs/DiagnosticReports");
    let since = now.checked_sub(FORTNIGHT).unwrap_or(SystemTime::UNIX_EPOCH);
    let mut count = 0;
    let found = logs::system_crashes(&folder, since);
    if found.is_empty() {
        report.leave_out("system-crashes", "none found");
    }
    for (program, file) in found {
        if count == 3 {
            break;
        }
        // Cut short, it would not read, and then what is in it would not be known.
        let whole = std::fs::metadata(&file).is_ok_and(|file| file.len() <= 4 << 20);
        let text = whole.then(|| std::fs::read_to_string(&file).ok()).flatten();
        match text.and_then(|text| logs::scrub_report(&text)) {
            Some(text) => {
                count += 1;
                let text = report.redactor.text(&text);
                let name = format!("system-crashes/{program}-{count}.ips.txt");
                report.write(&name, &logs::first_bytes(text, SYSTEM_CRASH))?;
            }
            None => report.leave_out(&format!("a system crash report of {program}"), "could not be read"),
        }
    }
    Ok(())
}

/// The first 64 KiB of `from` as text, whatever bytes are in it.
fn read_text(from: impl Read) -> std::io::Result<String> {
    const MOST: u64 = 64 << 10;
    let mut bytes = Vec::new();
    from.take(MOST).read_to_end(&mut bytes)?;
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    // Cut in the middle of a character, the end of it is no part of the text.
    if bytes.len() as u64 == MOST && text.ends_with('\u{fffd}') {
        text.pop();
    }
    Ok(text)
}

/// What happened, as the user tells it.
fn described(description: &Option<Description>) -> Result<String, String> {
    Ok(match description {
        None => String::new(),
        Some(Description::Text(text)) => text.clone(),
        Some(Description::File(file)) => {
            let read = if file.as_os_str() == "-" {
                read_text(std::io::stdin())
            } else {
                std::fs::File::open(file).and_then(read_text)
            };
            read.map_err(|e| format!("cannot read {}: {e}", file.display()))?
        }
    })
}

fn make(options: &Options, env: &Env) -> Result<Made, String> {
    let now = SystemTime::now();
    let name = format!("notvm-report-{}", crash::stamp(now, "%Y-%m-%d-%H%M%S"));
    let out = options.out.clone().unwrap_or_else(|| format!("{name}.zip").into());
    let out = std::path::absolute(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    bundle::check_free(&out)?;

    let (machines, unlisted) = match machine::list(&env.library) {
        Ok(machines) => (machines, None),
        Err(why) => (Vec::new(), Some(why)),
    };
    let subject = match &options.machine {
        Some(argument) => machine::resolve(argument, &machines).map_err(|e| match &unlisted {
            Some(why) => format!("{e}\n({why})"),
            None => e,
        })?,
        None => Subject::Nothing,
    };
    let without = |part| options.without.contains(&part);

    let mut private = env.private.clone();
    private.hide_made_up = options.hide_made_up;
    machine::add_private(&mut private, &subject, &machines, &env.library);
    // The names of the chip and the model stay whole, even for someone called "Max".
    let redactor = Redactor::new(&private, &[&env.facts.chip, &env.facts.model]);
    let bundle = Bundle::new(&name).map_err(cannot_write)?;
    let mut report = Report { bundle, redactor, left_out: Vec::new() };

    let description = report.redactor.text(described(&options.description)?.trim());
    let title = options.title.as_deref().map(|title| report.redactor.text(title));

    let listed = unlisted.map_or_else(|| counted(&machines), |_| "the list of them could not be read".into());
    report.add("system.txt", &system(env, &listed))?;

    let settings = if without(Part::Settings) {
        report.leave_out("settings", "asked");
        None
    } else if matches!(subject, Subject::Nothing) {
        report.leave_out("settings", "no machine");
        None
    } else {
        let mut lines = subject.settings(&mut report.redactor);
        lines.extend(subject.disk().map(machine::disk_facts).unwrap_or_default());
        let text: String = lines.iter().map(|(name, value)| format!("{name}: {value}\n")).collect();
        let text = report.redactor.text(&text);
        report.write("machine/settings.txt", &text)?;
        Some(text)
    };

    let logs = add_logs(&mut report, options, env, &subject)?;

    if options.screenshot {
        const PICTURE: &str = "machine/screen.png";
        if !matches!(subject, Subject::Nothing) {
            subject.picture(&env.library, &report.bundle.path(PICTURE).map_err(cannot_write)?);
        }
        if !report.bundle.take(PICTURE).map_err(cannot_write)? {
            report.leave_out("screenshot", "no picture");
        }
    }

    let [mut crashed, mut problem, mut place] = [None, None, None];
    if without(Part::Crashes) {
        report.leave_out("crashes", "asked");
    } else {
        [crashed, problem, place] = add_crashes(&mut report, env, &subject, now)?;
    }
    if without(Part::SystemCrashes) {
        report.leave_out("system-crashes", "asked");
    } else {
        add_system_crashes(&mut report, env, now)?;
    }
    if without(Part::SystemLog) {
        report.leave_out("system-log", "asked");
    } else {
        match (env.system_log)() {
            Some(text) => report.add("system-log.txt", &text)?,
            None => report.leave_out("system-log", "macOS log: not available"),
        }
    }

    let facts = &env.facts;
    let app = facts.app.as_ref().map(|app| format!(", app {}", app.version)).unwrap_or_default();
    let cores = match (facts.performance, facts.efficiency) {
        (Some(p), Some(e)) => format!("{} cores ({p} + {e})", facts.cores),
        _ => format!("{} cores", facts.cores),
    };
    let mac = format!("{}, {}, {} GB", facts.model, facts.chip, gigabytes(facts.memory));
    let mut summary = format!(
        "# notvm report\n\nMade {} by `notvm report`. Not sent anywhere: look it through before sharing.\n\n\
         ## What happened\n\n{}\n\n## Versions\n\n- notvm {VERSION}{app}\n- macOS {} ({})\n\
         - {}, {}, {cores}, {} GB, {}\n",
        crash::stamp(now, "%Y-%m-%d %H:%M %z"),
        if description.is_empty() { "(not said)" } else { &description },
        facts.macos,
        facts.build,
        facts.model,
        facts.chip,
        gigabytes(facts.memory),
        if facts.on_battery { "battery" } else { "AC" },
    );
    if !matches!(subject, Subject::Nothing) {
        let (headline, on) = subject.headline();
        let headline = report.redactor.text(&headline);
        // Of a machine known only by its disk, no log leaves this unknown too.
        let debug = match (logs.debug, on.is_some() || logs.there) {
            (true, _) => "on",
            (false, true) => "off",
            (false, false) => "not known",
        };
        let on = match on {
            None => "not known, as its options were not given".to_string(),
            Some(on) if on.is_empty() => "nothing".to_string(),
            Some(on) => on.join(", "),
        };
        summary += &format!("\n## Machine\n\n- {headline}, {}\n- On: {on}. Debug log: {debug}\n", subject.state());
    }
    summary += "\n## Last error\n\n";
    summary += &match &logs.last_error {
        Some((line, false)) => format!("{line}\n"),
        Some((line, true)) => format!("{line} (from the run before)\n"),
        None if without(Part::Log) => "(the log was left out)\n".into(),
        None if !logs.there => "(no log)\n".into(),
        None => "(none)\n".into(),
    };
    // With when it was, as it may be of another run than the error's.
    let crashed = crashed.filter(|_| problem.is_some() || place.is_some());
    for (name, value) in [("Crash report of", &crashed), ("Problem", &problem), ("Where", &place)] {
        if let Some(value) = value {
            summary += &format!("{name}: {value}\n");
        }
    }
    let files: String = std::iter::once("summary.txt")
        .chain(report.bundle.files().iter().map(String::as_str))
        .map(|file| format!("- {file}\n"))
        .collect();
    let left_out = if report.left_out.is_empty() { "nothing".to_string() } else { report.left_out.join(", ") };
    summary += &format!("\n## Taken out\n\n{}\n## Files\n\n{files}\nLeft out: {left_out}\n", report.redactor.account());
    report.write("summary.txt", &summary)?;

    let issue = options.issue_url.then(|| {
        issue::url(&issue::Fields {
            title: issue::title(title.as_deref(), &description, problem.as_deref()),
            what_happened: description.clone(),
            version: VERSION.into(),
            macos: format!("{} ({})", facts.macos, facts.build),
            mac,
            guest: subject.system().unwrap_or_default().into(),
            how: facts.app.as_ref().map_or_else(|| "command line".into(), |app| format!("notvm app {}", app.version)),
            settings: settings.unwrap_or_default(),
        })
    });
    report.bundle.finish(&out)?;
    Ok(Made { path: out, issue })
}

impl Env {
    fn here() -> Result<Env, String> {
        let set = |name| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
        let home = set("HOME").ok_or("HOME is not set")?;
        let library = set("NOTVM_LIBRARY");
        Ok(Env {
            library_is_set: library.is_some(),
            library: library.unwrap_or_else(|| home.join("Library/Application Support/notvm")),
            home,
            facts: Facts::gather(),
            private: facts::private(),
            system_log: logs::system_log,
        })
    }
}

/// `notvm report …`
pub fn command(args: &[String]) -> ! {
    let options = match parse(args) {
        Ok(Some(options)) => options,
        Ok(None) => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
        Err(e) => {
            eprintln!("notvm: {e}\n{USAGE}");
            std::process::exit(2);
        }
    };
    match Env::here().and_then(|env| make(&options, &env)) {
        Ok(made) => {
            // These two lines are what the app reads.
            println!("report: {}", made.path.display());
            if let Some(issue) = made.issue {
                println!("issue: {issue}");
            }
            eprintln!("Nothing was sent. Look the report through, then attach it at {}", issue::NEW_ISSUE);
            std::process::exit(0);
        }
        Err(e) => {
            eprintln!("notvm: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests;
