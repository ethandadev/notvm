//! The machine a report is about: found by its id, its name or a file of it, and told by its settings and its disk.
//! Only the settings listed here are told, none of which names a file, the machine or its owner.

use super::json::{self, Value};
use super::redact::{self, MadeUp, Private, Redactor};
use crate::control;
use notvm_core::smbios::{Draw, HardwareProfile};
use std::ffi::{CString, OsString};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// A machine of the app's library.
#[derive(Clone)]
pub struct Listed {
    pub id: String,
    pub name: String,
    pub system: String,
    pub disk: PathBuf,
    entry: Value,
}

pub enum Subject {
    /// notvm and this Mac alone.
    Nothing,
    Listed(Box<Listed>),
    /// A machine run from the command line: its disk, and the options its settings file gives.
    Command {
        disk: Option<PathBuf>,
        options: Vec<String>,
    },
}

/// Lines of `name: value`, in the order they are written.
pub type Lines = Vec<(&'static str, String)>;

/// The machines of the app's library, as it keeps them in machines.json. There being none is no error.
pub fn list(library: &Path) -> Result<Vec<Listed>, String> {
    let cannot = |e: String| format!("the app's list of machines cannot be read: {e}");
    let text = match std::fs::read_to_string(library.join("machines.json")) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(cannot(e.to_string())),
    };
    let Value::Arr(entries) = json::parse(&text).map_err(cannot)? else {
        return Err(cannot("it is not a list".into()));
    };
    let machine = |entry: Value| {
        Some(Listed {
            id: entry.text("id")?.to_string(),
            name: entry.text("name")?.to_string(),
            system: entry.text("system").unwrap_or("not known").to_string(),
            disk: entry.text("disk").unwrap_or_default().into(),
            entry,
        })
    };
    Ok(entries.into_iter().filter_map(machine).collect())
}

/// What follows the last `flag` among `options`.
fn value_of<'a>(options: &'a [String], flag: &str) -> Option<&'a str> {
    let at = options.iter().rposition(|option| option == flag)?;
    options.get(at + 1).map(String::as_str)
}

/// The machine `argument` names: by id, by name or by its disk, or else a settings file or a disk of the command
/// line's.
pub fn resolve(argument: &str, machines: &[Listed]) -> Result<Subject, String> {
    let listed = |machine: &Listed| Ok(Subject::Listed(Box::new(machine.clone())));
    if let Some(machine) = machines.iter().find(|m| m.id.eq_ignore_ascii_case(argument)) {
        return listed(machine);
    }
    let wanted = argument.to_lowercase();
    let named: Vec<&Listed> = machines.iter().filter(|m| m.name.to_lowercase() == wanted).collect();
    match named[..] {
        [] => {}
        [machine] => return listed(machine),
        _ => {
            let ids: Vec<String> = named.iter().map(|m| format!("  {}  {}", m.id, m.system)).collect();
            return Err(format!("several machines are named {argument}; give one's id:\n{}", ids.join("\n")));
        }
    }
    let unknown = || format!("no machine named {argument}; `notvm report` alone reports on notvm and this Mac");
    let path = Path::new(argument);
    let real = std::fs::canonicalize(path).map_err(|_| unknown())?;
    if let Some(machine) = machines.iter().find(|m| std::fs::canonicalize(&m.disk).is_ok_and(|disk| disk == real)) {
        return listed(machine);
    }
    if !real.is_file() {
        return Err(unknown());
    }
    if path.extension().is_some_and(|extension| extension == "toml") {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{argument}: {e}"))?;
        let options = crate::config::arguments(&text).map_err(|e| format!("{argument}: {e}"))?;
        let disk = value_of(&options, "--disk").map(PathBuf::from);
        return Ok(Subject::Command { disk, options });
    }
    Ok(Subject::Command { disk: Some(path.to_path_buf()), options: Vec::new() })
}

/// What the machine on `disk` draws its own serial numbers and addresses from, if it has been given any.
fn seed_of(disk: &Path) -> Option<u64> {
    let mut file = OsString::from(disk);
    file.push(".identity");
    crate::stealth::parse(&std::fs::read_to_string(file).ok()?).map(|(seed, _)| seed)
}

/// The serial numbers and addresses a hardware profile gives, as `--profile` reads it.
fn identity_values(text: &str) -> MadeUp {
    let mut values = MadeUp::default();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or_default();
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim().trim_matches('"'));
        match key {
            "serial_number" | "board_serial" | "chassis_serial" | "dimm_serial" => values.serials.push(value.into()),
            "disk_serial" => values.serials.extend([value.into(), crate::second_serial(value)]),
            "uuid" => {
                let hex: String = value.chars().filter(|&c| c != '-').collect();
                if let (32, Ok(number)) = (hex.len(), u128::from_str_radix(&hex, 16)) {
                    values.serials.extend(uuid_forms(number.to_be_bytes()));
                }
            }
            "mac" => values.macs.extend(redact::mac_of(value)),
            _ => {}
        }
    }
    values
}

/// A UUID as it is written in a profile, and as a guest shows it: with the bytes of its first three parts turned
/// about.
fn uuid_forms(mut bytes: [u8; 16]) -> [String; 2] {
    let written = |bytes: [u8; 16]| {
        let hex = |part: &[u8]| part.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
        [&bytes[..4], &bytes[4..6], &bytes[6..8], &bytes[8..10], &bytes[10..]].map(hex).join("-")
    };
    let plain = written(bytes);
    bytes[..4].reverse();
    bytes[4..6].reverse();
    bytes[6..8].reverse();
    [plain, written(bytes)]
}

/// The serial numbers and addresses notvm gives the machine. None of them is anyone's.
fn made_up(subject: &Subject, library: &Path) -> MadeUp {
    let mut made = MadeUp { macs: vec![notvm_net::nat::GW_MAC], serials: Vec::new() };
    let mut profiles = vec![HardwareProfile::default()];
    if let Some(seed) = subject.disk().and_then(seed_of) {
        let mut own = HardwareProfile::default();
        own.personalize(seed);
        profiles.push(own);
        made.macs.push(crate::stealth::lan(seed).gateway_mac);
        // The serial number of the USB display.
        made.serials.push(format!("{:012X}", Draw(seed).next() >> 16));
    }
    for profile in profiles {
        made.macs.extend([profile.nic_mac, crate::usb_mac(profile.nic_mac)]);
        made.serials.extend(uuid_forms(profile.uuid));
        made.serials.push(crate::second_serial(&profile.disk_serial));
        made.serials.extend([
            profile.serial_number,
            profile.board_serial,
            profile.chassis_serial,
            profile.dimm_serial,
            profile.disk_serial,
        ]);
    }
    // The app writes the hardware names a machine was given beside its list.
    if let Subject::Listed(machine) = subject {
        if let Ok(text) = std::fs::read_to_string(library.join(format!("{}.profile", machine.id))) {
            let values = identity_values(&text);
            made.macs.extend(values.macs.iter().flat_map(|&mac| [mac, crate::usb_mac(mac)]));
            made.serials.extend(values.serials);
        }
    }
    made
}

/// A name as the app writes it into a profile.
fn cleaned(text: &str) -> String {
    let kept: String = text.chars().filter(|&c| (' '..='~').contains(&c) && !"\"'\\#".contains(c)).collect();
    kept.trim().chars().take(64).collect()
}

/// The serial numbers and addresses the user gave the machine, which may be real ones.
fn typed(subject: &Subject) -> Vec<String> {
    let mut typed = Vec::new();
    let options = subject.options();
    typed.extend(value_of(&options, "--mac").map(str::to_string));
    let mut profiles: Vec<&str> = value_of(&options, "--profile").into_iter().collect();
    if let Subject::Listed(machine) = subject {
        let identity = machine.entry.get("identity");
        for key in ["serial", "diskSerial"] {
            if let Some(value) = identity.and_then(|identity| identity.text(key)) {
                typed.extend([value.to_string(), cleaned(value)]);
                if key == "diskSerial" {
                    typed.push(crate::second_serial(&cleaned(value)));
                }
            }
        }
        let developer = machine.entry.get("developer");
        typed.extend(developer.and_then(|d| d.text("mac")).map(str::to_string));
        profiles.extend(developer.and_then(|d| d.text("profile")));
    }
    for text in profiles.into_iter().filter_map(|file| std::fs::read_to_string(file).ok()) {
        let values = identity_values(&text);
        typed.extend(values.serials);
        typed.extend(values.macs.iter().map(|mac| mac.map(|byte| format!("{byte:02x}")).join(":")));
    }
    typed.retain(|value| !value.trim().is_empty());
    typed
}

/// Add to what is private the machine's files and the names of every machine there is.
pub fn add_private(private: &mut Private, subject: &Subject, machines: &[Listed], library: &Path) {
    let stem = |disk: &Path| disk.file_stem().map(|stem| stem.to_string_lossy().into_owned());
    for machine in machines {
        private.machine_names.push(machine.name.clone());
        private.disk_stems.extend(stem(&machine.disk));
    }
    if let Some(disk) = subject.disk() {
        private.disk_stems.extend(stem(disk));
    }

    let mut files: Vec<(&str, String, bool)> = Vec::new();
    if let Some(disk) = subject.disk() {
        files.push(("disk", disk.to_string_lossy().into_owned(), true));
        if let Ok(notvm_devices::image::Info { backing: Some(backing), .. }) = notvm_devices::image::info(disk) {
            let beside = disk.parent().map_or_else(|| backing.clone(), |folder| folder.join(&backing));
            files.push(("backing disk", backing.to_string_lossy().into_owned(), true));
            files.push(("backing disk", beside.to_string_lossy().into_owned(), true));
        }
    }
    const OPTIONS: [(&str, &str, bool); 15] = [
        ("--second-disk", "second disk", true),
        ("--usb-image", "installer", true),
        ("--install", "installer", true),
        ("--share", "share", false),
        ("--share-ro", "share", false),
        ("--web-share", "share", false),
        ("--web-share-ro", "share", false),
        ("--pcap", "capture", true),
        ("--profile", "profile", true),
        ("--kernel", "kernel", true),
        ("--initrd", "initrd", true),
        ("--firmware", "firmware", true),
        ("--nvram", "nvram", true),
        ("--serial-socket", "serial socket", true),
        ("--screenshot", "screenshot", true),
    ];
    let options = subject.options();
    for pair in options.windows(2) {
        if let Some(&(_, kind, extension)) = OPTIONS.iter().find(|(flag, _, _)| *flag == pair[0]) {
            files.push((kind, pair[1].clone(), extension));
        }
    }
    if let Subject::Listed(machine) = subject {
        let developer = machine.entry.get("developer");
        for (kind, value, extension) in [
            ("installer", machine.entry.text("installer"), true),
            ("second disk", machine.entry.text("secondDisk"), true),
            ("share", machine.entry.text("share"), false),
            ("profile", developer.and_then(|d| d.text("profile")), true),
        ] {
            files.extend(value.map(|value| (kind, value.to_string(), extension)));
        }
    }
    for (kind, file, extension) in files.into_iter().filter(|(_, file, _)| !file.is_empty()) {
        let stands = format!("<{kind}>{}", if extension { redact::extension(&file) } else { "" });
        let real = std::fs::canonicalize(&file).ok();
        private.files.extend([Some(PathBuf::from(&file)), real].into_iter().flatten().map(|f| (f, stands.clone())));
    }

    private.typed.extend(typed(subject));
    private.made_up = made_up(subject, library);
}

/// Where the app keeps the machine's log, and the one before it. It kept them in the library, before it gave them a
/// folder of their own, and keeps them there still when the library is another than the usual.
pub fn logs_of(machine: &Listed, library: &Path, library_is_set: bool, logs: &Path) -> [PathBuf; 2] {
    let file = |name: String| {
        let new = logs.join("machines").join(&name);
        if library_is_set || !new.exists() {
            library.join(name)
        } else {
            new
        }
    };
    [file(format!("{}.log", machine.id)), file(format!("{}.previous.log", machine.id))]
}

fn yes(on: bool) -> String {
    if on { "yes" } else { "no" }.to_string()
}

fn gigabytes(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / f64::from(1 << 30))
}

/// What system an installer's file name says it holds.
fn looks_like(name: &str) -> Option<&'static str> {
    let name = name.rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
    if name.ends_with(".ipsw") {
        return Some("macOS");
    }
    // Whether a word may have letters after it, as "arch" in "archlinux".
    const WORDS: [(&str, &str, bool); 12] = [
        ("ubuntu", "Ubuntu", true),
        ("debian", "Debian", true),
        ("fedora", "Fedora", true),
        ("alpine", "Alpine", true),
        ("arch", "Arch", true),
        ("kali", "Kali", true),
        ("opensuse", "openSUSE", true),
        ("nixos", "NixOS", true),
        ("freebsd", "FreeBSD", true),
        ("windows", "Windows", true),
        ("win", "Windows", false),
        ("macos", "macOS", true),
    ];
    let letter = |c: char| c.is_ascii_alphabetic();
    let found = |word: &str, more: bool| {
        name.match_indices(word)
            .any(|(at, _)| !name[..at].ends_with(letter) && (more || !name[at + word.len()..].starts_with(letter)))
    };
    WORDS.iter().find(|(word, _, more)| found(word, *more)).map(|&(_, system, _)| system)
}

impl Subject {
    pub fn disk(&self) -> Option<&Path> {
        match self {
            Subject::Nothing => None,
            Subject::Listed(machine) => Some(machine.disk.as_path()).filter(|disk| !disk.as_os_str().is_empty()),
            Subject::Command { disk, .. } => disk.as_deref(),
        }
    }

    /// The system it runs, where that is known.
    pub fn system(&self) -> Option<&str> {
        match self {
            Subject::Listed(machine) => Some(&machine.system),
            _ => None,
        }
    }

    fn engine(&self) -> &'static str {
        if self.system() == Some("macOS") {
            "Apple Virtualization"
        } else {
            "notvm"
        }
    }

    /// The options of the command line it is run with, as far as they are known.
    fn options(&self) -> Vec<String> {
        match self {
            Subject::Nothing => Vec::new(),
            Subject::Listed(machine) => {
                let typed = machine.entry.get("developer").and_then(|d| d.text("options")).unwrap_or_default();
                typed.split_whitespace().map(str::to_string).collect()
            }
            Subject::Command { options, .. } => options.clone(),
        }
    }

    /// Whether the guest is shown an identity of its own, as `--stealth` does.
    pub fn disguised(&self) -> bool {
        match self {
            Subject::Listed(machine) => machine.entry.flag("stealth") && machine.system != "macOS",
            _ => self.options().iter().any(|option| option == "--stealth"),
        }
    }

    /// Whether the machine writes a debug log: by its settings, or as its log shows.
    pub fn debug_log(&self, log: &str) -> bool {
        let set = match self {
            Subject::Listed(machine) => machine.entry.get("developer").is_some_and(|d| d.flag("debugLog")),
            _ => false,
        };
        set || self.options().iter().any(|option| option == "--verbose") || log.contains("[notvm] debug ")
    }

    /// Whether it runs, as it says itself, or is saved.
    pub fn state(&self) -> &'static str {
        let Some(disk) = self.disk() else { return "not known" };
        if let Ok(answer) = control::socket_of(disk).and_then(|socket| control::ask(&socket, "status")) {
            if answer.starts_with("paused ") {
                return "paused";
            }
            if answer.starts_with("running ") {
                return "running";
            }
        }
        let mut saved = OsString::from(disk);
        saved.push(".suspend");
        if Path::new(&saved).exists() {
            "suspended"
        } else if self.engine() == "notvm" {
            "not running"
        } else {
            // A machine on Apple's framework has no socket to ask.
            "not known"
        }
    }

    /// Write a picture of the machine's screen to `to`: from the machine if it runs, or else the last one the app
    /// kept.
    pub fn picture(&self, library: &Path, to: &Path) {
        let words = ["screenshot".to_string(), to.to_string_lossy().into_owned(), "1920".to_string()];
        if let (Some(disk), Some(request)) = (self.disk(), control::line_for(&words)) {
            if let Ok(socket) = control::socket_of(disk) {
                let _ = control::ask(&socket, &request);
            }
        }
        if let (false, Subject::Listed(machine)) = (to.exists(), self) {
            // Copied by its contents, so that the copy has the report's own permissions.
            if let Ok(mut kept) = std::fs::File::open(library.join(format!("{}.png", machine.id))) {
                if let Ok(mut copy) = std::fs::File::options().write(true).create_new(true).mode(0o600).open(to) {
                    let _ = std::io::copy(&mut kept, &mut copy);
                }
            }
        }
    }

    /// The summary's account of the machine, and the features it has on: None if that is not known, as of a machine
    /// whose disk is all there is to go by.
    pub fn headline(&self) -> (String, Option<Vec<&'static str>>) {
        let (mut words, mut on) = (Vec::new(), Vec::new());
        match self {
            Subject::Nothing => {}
            Subject::Listed(machine) => {
                let entry = &machine.entry;
                words.extend([machine.system.clone(), self.engine().to_string()]);
                words.extend(entry.number("cpus").map(|n| format!("{n} cores")));
                words.extend(entry.number("memoryGB").map(|n| format!("{n} GB")));
                if let (Some(width), Some(height)) = (entry.number("width"), entry.number("height")) {
                    words.push(format!("{width}x{height}"));
                }
                let named = |key: &str| entry.get(key).is_some_and(|value| *value != Value::Null);
                on.extend(
                    [
                        ("sound", entry.flag("sound")),
                        ("microphone", entry.flag("microphone")),
                        ("camera", entry.flag("camera")),
                        ("3D acceleration", entry.flag("acceleration")),
                        ("network", !entry.flag("offline")),
                        ("shared folder", named("share")),
                        ("clipboard helper", entry.flag("helper")),
                        ("printing", entry.flag("printing")),
                        ("disposable", entry.flag("disposable")),
                        ("throwaway", entry.flag("throwaway")),
                        ("return memory", entry.flag("returnMemory")),
                        ("disguise", self.disguised()),
                        ("custom hardware names", named("identity")),
                        ("background", entry.flag("background")),
                        ("battery saver", entry.flag("batterySaver")),
                        ("full screen", entry.flag("fullScreen")),
                        ("immersive", entry.flag("immersive")),
                    ]
                    .into_iter()
                    .filter_map(|(name, on)| on.then_some(name)),
                );
            }
            Subject::Command { options, .. } => {
                words.extend(["not in the app's list".to_string(), self.engine().to_string()]);
                words.extend(value_of(options, "--cpus").map(|n| format!("{n} cores")));
                words.extend(value_of(options, "--mem").map(|n| format!("{n} MiB")));
                words.extend(value_of(options, "--screen").map(str::to_string));
                let has = |flag: &str| options.iter().any(|option| option == flag);
                let shares = ["--share", "--share-ro", "--web-share", "--web-share-ro"];
                on.extend(
                    [
                        ("sound", !has("--no-audio")),
                        ("microphone", has("--microphone")),
                        ("camera", has("--camera")),
                        ("3D acceleration", has("--gpu")),
                        ("network", !has("--no-net")),
                        ("shared folder", shares.into_iter().any(has)),
                        ("clipboard helper", has("--helper")),
                        ("printing", has("--printing")),
                        ("disposable", has("--disposable")),
                        ("return memory", has("--balloon")),
                        ("disguise", self.disguised()),
                        ("background", has("--background")),
                        ("battery saver", has("--battery-saver")),
                        ("full screen", has("--fullscreen")),
                        ("immersive", has("--immersive")),
                    ]
                    .into_iter()
                    .filter_map(|(name, on)| on.then_some(name)),
                );
                if options.is_empty() {
                    return (words.join(", "), None);
                }
            }
        }
        (words.join(", "), Some(on))
    }

    /// The settings a report may tell, in the order it tells them.
    pub fn settings(&self, redactor: &mut Redactor) -> Lines {
        match self {
            Subject::Nothing => Vec::new(),
            Subject::Listed(machine) => listed_settings(self, machine, redactor),
            Subject::Command { options, .. } => {
                let mut facts = vec![("system", "not known".to_string()), ("engine", self.engine().to_string())];
                let options = match options.is_empty() {
                    true => "not known".to_string(),
                    false => redactor.options(&options.join(" ")),
                };
                facts.push(("options", options));
                facts
            }
        }
    }
}

fn listed_settings(subject: &Subject, machine: &Listed, redactor: &mut Redactor) -> Lines {
    let entry = &machine.entry;
    let number = |key| entry.number(key).map_or_else(|| "not known".to_string(), |n| n.to_string());
    let flag = |key| yes(entry.flag(key));
    let file = |key| entry.text(key).filter(|file| !file.is_empty());
    let kind = |file: &str| {
        let extension = redact::extension(file).trim_start_matches('.').to_ascii_lowercase();
        if extension.is_empty() {
            "yes".to_string()
        } else {
            extension
        }
    };

    let network = if entry.flag("offline") {
        "offline".to_string()
    } else {
        let mut network = "on".to_string();
        for (key, way) in [("downloadLimit", "download"), ("uploadLimit", "upload")] {
            if let Some(limit) = entry.number(key) {
                network += &format!(", {way} limited to {limit} Mbit/s");
            }
        }
        network
    };
    let shared = match file("share") {
        None => "no",
        Some(_) if entry.flag("shareWritable") => "writable",
        Some(_) => "read only",
    };
    let installer = file("installer").map_or_else(
        || "no".to_string(),
        |file| match looks_like(file) {
            Some(system) => format!("{}, looks like {system}", kind(file)),
            None => kind(file),
        },
    );
    let pointer = match (entry.flag("touchpad"), entry.flag("captureMouse")) {
        (true, _) => "touchpad",
        (false, true) => "mouse",
        (false, false) => "tablet",
    };
    let cores = match entry.text("cores") {
        Some("performance") => "performance",
        Some("efficiency") => "efficiency",
        _ => "any",
    };
    let graphics =
        format!("graphics {}, acceleration {}, Vulkan {}", flag("graphics"), flag("acceleration"), flag("vulkan"));
    let mut facts: Lines = vec![
        ("system", machine.system.clone()),
        ("engine", subject.engine().to_string()),
        ("cores", number("cpus")),
        ("memory", format!("{} GB", number("memoryGB"))),
        ("screen", format!("{}x{}", number("width"), number("height"))),
        ("sound", flag("sound")),
        ("microphone", flag("microphone")),
        ("camera", flag("camera")),
        ("3D", graphics),
        ("network", network),
        ("shared folder", shared.to_string()),
        ("clipboard helper", flag("helper")),
        ("printing", flag("printing")),
        ("installer", installer),
        ("second disk", file("secondDisk").map_or_else(|| "no".to_string(), kind)),
        ("disposable", flag("disposable")),
        ("throwaway", flag("throwaway")),
        ("return memory", flag("returnMemory")),
        ("disguise", flag("stealth")),
        ("custom hardware names", yes(entry.get("identity").is_some_and(|value| *value != Value::Null))),
        ("cores choice", cores.to_string()),
        ("background", flag("background")),
        ("battery saver", flag("batterySaver")),
        ("pointer", pointer.to_string()),
        ("full screen", flag("fullScreen")),
        ("immersive", flag("immersive")),
    ];
    if machine.system == "Custom" {
        let custom = entry.get("custom");
        let part = |key| yes(custom.is_some_and(|custom| custom.flag(key)));
        let adapter = custom.and_then(|custom| custom.text("network"));
        let adapter = ["Intel Ethernet", "USB Ethernet", "None"].into_iter().find(|&name| adapter == Some(name));
        facts.extend([
            ("network adapter", adapter.unwrap_or("not known").to_string()),
            ("secure boot", part("secureBoot")),
            ("TPM", part("tpm")),
            ("USB", part("usb")),
        ]);
    }
    let developer = entry.get("developer");
    let text = |key| developer.and_then(|d| d.text(key)).unwrap_or_default().trim();
    let on = |key| yes(developer.is_some_and(|d| d.flag(key)));
    let forwards = text("forward").split([',', ' ']).filter(|pair| !pair.is_empty()).count();
    let is_id = |id: &str| (1..=4).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit());
    let usb = match text("usbDevice") {
        "" => "none".to_string(),
        device => match device.split_once(':') {
            Some((vendor, product)) if is_id(vendor) && is_id(product) => device.to_string(),
            _ => "set".to_string(),
        },
    };
    let options = match text("options") {
        "" => "none".to_string(),
        options => redactor.options(options),
    };
    facts.extend([
        ("forwarded ports", forwards.to_string()),
        ("capture", on("capture")),
        ("timings", on("timings")),
        ("MAC address set", yes(!text("mac").is_empty())),
        ("hardware profile", yes(!text("profile").is_empty())),
        ("USB device passed through", usb),
        ("more options", options),
    ]);
    facts
}

/// The file system `path` is on, and the room left there.
fn file_system(path: &Path) -> Option<(String, u64)> {
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: plain data, which the call fills in.
    let mut found: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: a string, and room for the answer.
    if unsafe { libc::statfs(path.as_ptr(), &mut found) } != 0 {
        return None;
    }
    let name = found.f_fstypename.iter().take_while(|&&c| c != 0).map(|&c| c as u8 as char).collect();
    Some((name, found.f_bavail.saturating_mul(u64::from(found.f_bsize))))
}

/// What a report says of a disk: never its name, only its kind, its sizes and what it is kept on.
pub fn disk_facts(disk: &Path) -> Lines {
    let Ok(meta) = std::fs::metadata(disk) else { return vec![("disk", "missing".to_string())] };
    let kind = redact::extension(&disk.to_string_lossy()).trim_start_matches('.').to_ascii_lowercase();
    let mut facts = vec![("disk", if kind.is_empty() { "no extension".to_string() } else { kind })];
    match notvm_devices::image::info(disk) {
        Ok(info) => {
            facts.push(("disk size", gigabytes(info.size)));
            facts.push(("disk has a backing file", yes(info.backing.is_some())));
        }
        Err(e) => facts.push(("disk size", format!("cannot be read ({})", e.kind()))),
    }
    facts.push(("disk space taken", gigabytes(meta.blocks() * 512)));
    if let Some((name, free)) = file_system(disk) {
        facts.push(("file system", name));
        facts.push(("free space", gigabytes(free)));
    }
    let mut snapshots = OsString::from(disk);
    snapshots.push(".snapshots");
    let count = std::fs::read_dir(snapshots)
        .map_or(0, |entries| entries.flatten().filter(|entry| !entry.file_name().as_bytes().starts_with(b".")).count());
    facts.push(("snapshots", count.to_string()));
    facts
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A library of invented machines, as the app writes one. `disk` is the first one's.
    pub fn library(folder: &Path, disk: &Path) -> Vec<Listed> {
        let disk = disk.to_string_lossy().replace('/', "\\/");
        let list = format!(
            r#"[
  {{ "id": "11111111-2222-3333-4444-555555555555", "name": "Secret Plans", "system": "Linux", "disk": "{disk}",
     "cpus": 4, "memoryGB": 8, "width": 1920, "height": 1200, "sound": true, "graphics": true, "acceleration": false,
     "installer": "\/Users\/sam\/Downloads\/debian-13.1.0-arm64-netinst.iso", "share": "\/Users\/sam\/Zebra Folder",
     "secondDisk": "\/Users\/sam\/Second Zebra.ndisk", "notes": "my password is zebra-notes",
     "identity": {{ "serial": "TYPEDSERIAL77", "diskSerial": "TYPEDDISK88", "maker": "Zebra Corp" }},
     "developer": {{ "forward": "2222:22, 8080:80", "capture": true, "timings": false, "mac": "02:aa:bb:cc:dd:ee",
                    "usbDevice": "1d6b:0002", "options": "--verbose --share-ro \/Users\/sam\/Zebra" }} }},
  {{ "id": "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE", "name": "work", "system": "macOS", "disk": "\/nowhere\/a.img" }},
  {{ "id": "BBBBBBBB-BBBB-CCCC-DDDD-EEEEEEEEEEEE", "name": "Work", "system": "Windows", "disk": "\/nowhere\/b.img" }}
]"#
        );
        std::fs::write(folder.join("machines.json"), list).unwrap();
        super::list(folder).unwrap()
    }

    pub fn temporary(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("notvm-report-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::canonicalize(folder).unwrap()
    }

    fn found(argument: &str, machines: &[Listed]) -> String {
        match resolve(argument, machines) {
            Ok(Subject::Listed(machine)) => machine.id,
            Ok(Subject::Command { disk, options }) => format!("{disk:?} {options:?}"),
            Ok(Subject::Nothing) => "nothing".into(),
            Err(e) => e,
        }
    }

    #[test]
    fn a_machine_is_found_by_id_name_or_disk() {
        let folder = temporary("resolve");
        let disk = folder.join("plans.img");
        std::fs::write(&disk, "disk").unwrap();
        let machines = library(&folder, &disk);
        let first = "11111111-2222-3333-4444-555555555555";
        assert_eq!(found(first, &machines), first);
        assert_eq!(found("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee", &machines), "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE");
        assert_eq!(found("secret PLANS", &machines), first);
        let ambiguous = found("work", &machines);
        assert!(ambiguous.contains("AAAAAAAA-") && ambiguous.contains("BBBBBBBB-"), "{ambiguous}");
        assert_eq!(found(&disk.to_string_lossy(), &machines), first);

        let other = folder.join("other.img");
        std::fs::write(&other, "disk").unwrap();
        assert_eq!(found(&other.to_string_lossy(), &machines), format!("{:?} []", Some(&other)));
        let toml = folder.join("m.toml");
        std::fs::write(&toml, "disk = \"x.img\"\ncpus = 2\n").unwrap();
        let expected = format!("{:?} {:?}", Some(Path::new("x.img")), ["--disk", "x.img", "--cpus", "2"]);
        assert_eq!(found(&toml.to_string_lossy(), &machines), expected);
        for unknown in ["nothing like it", "/nowhere/c.img", &folder.to_string_lossy()] {
            assert!(found(unknown, &machines).starts_with("no machine named "), "{unknown}");
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn settings_say_nothing_private() {
        let folder = temporary("settings");
        let disk = folder.join("Secret Disk.img");
        std::fs::write(&disk, "disk").unwrap();
        let machines = library(&folder, &disk);
        let subject = resolve("Secret Plans", &machines).unwrap();
        let mut private = Private::default();
        add_private(&mut private, &subject, &machines, &folder);
        let mut redactor = Redactor::new(&private, &[]);
        let mut facts = subject.settings(&mut redactor);
        facts.extend(disk_facts(&disk));
        let text: String = facts.iter().map(|(name, value)| format!("{name}: {value}\n")).collect();
        for private in ["Secret", "zebra", "Zebra", "TYPED", "02:aa", "/Users", "sam", "debian-13", "password"] {
            assert!(!text.contains(private), "{private} in\n{text}");
        }
        for line in [
            "system: Linux\n",
            "engine: notvm\n",
            "cores: 4\n",
            "memory: 8 GB\n",
            "screen: 1920x1200\n",
            "installer: iso, looks like Debian\n",
            "second disk: ndisk\n",
            "shared folder: read only\n",
            "custom hardware names: yes\n",
            "forwarded ports: 2\n",
            "MAC address set: yes\n",
            "USB device passed through: 1d6b:0002\n",
            "more options: --verbose --share-ro <share-ro>\n",
            "disk: img\n",
            "snapshots: 0\n",
        ] {
            assert!(text.contains(line), "{line} not in\n{text}");
        }
        assert!(subject.debug_log(""));
        assert_eq!(subject.state(), "not running");
        // What was typed is taken out, and not taken for one of notvm's own.
        let out = redactor.text("TYPEDSERIAL77 TYPEDDISK88 02:AA:BB:CC:DD:EE PF3K7RQ2");
        assert_eq!(out, "<typed serial> <typed serial> <typed serial> PF3K7RQ2 [made up]");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_disguised_machines_identity_is_known_as_made_up() {
        let folder = temporary("disguise");
        let disk = folder.join("d.img");
        std::fs::write(&disk, "disk").unwrap();
        std::fs::write(folder.join("d.img.identity"), "0123456789abcdef\n").unwrap();
        let subject = Subject::Command { disk: Some(disk.clone()), options: vec!["--stealth".into()] };
        let made = made_up(&subject, &folder);
        let mut own = HardwareProfile::default();
        own.personalize(0x0123_4567_89ab_cdef);
        assert!(made.serials.contains(&own.serial_number) && made.serials.contains(&own.disk_serial));
        assert!(made.macs.contains(&own.nic_mac));
        assert!(made.macs.contains(&crate::stealth::lan(0x0123_4567_89ab_cdef).gateway_mac));
        // The UUID of the profile notvm comes with, as a Linux guest shows it.
        assert!(made.serials.contains(&"e02c418a-175b-934d-a60f-71d23c88b51e".to_string()));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn logs_are_looked_for_where_the_app_keeps_them() {
        let folder = temporary("logs");
        let logs = folder.join("Logs");
        std::fs::create_dir_all(logs.join("machines")).unwrap();
        let machines = library(&folder, &folder.join("a.img"));
        let id = &machines[0].id;
        let old = [folder.join(format!("{id}.log")), folder.join(format!("{id}.previous.log"))];
        assert_eq!(logs_of(&machines[0], &folder, false, &logs), old);
        let new = logs.join("machines").join(format!("{id}.log"));
        std::fs::write(&new, "").unwrap();
        assert_eq!(logs_of(&machines[0], &folder, false, &logs), [new, old[1].clone()]);
        assert_eq!(logs_of(&machines[0], &folder, true, &logs), old);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_installers_name_says_what_it_likely_holds() {
        for (name, system) in [
            ("Win11_25H2_English_Arm64.iso", Some("Windows")),
            ("26100.1.windows.iso", Some("Windows")),
            ("Fedora-Server-netinst-aarch64-43.iso", Some("Fedora")),
            ("archlinux-2026.01.01-x86_64.iso", Some("Arch")),
            ("ubuntu-24.04-live-server-arm64.iso", Some("Ubuntu")),
            ("UniversalMac_26.1_Restore.ipsw", Some("macOS")),
            ("darwin.iso", None),
            ("window.iso", None),
            ("aarch64.iso", None),
        ] {
            assert_eq!(looks_like(name), system, "{name}");
        }
    }
}
