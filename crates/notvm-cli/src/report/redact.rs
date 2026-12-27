//! What is taken out of every text of a report before it is written: the owner's name and folders, this Mac's names and
//! numbers, the machine's files, and addresses that say where someone is. The rules run on each line, in order. What a
//! guest printed on its console can name things no rule knows of, so the report asks to be looked through.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::PathBuf;

/// What is private here: of this Mac, its user and the machine reported. Read only to be taken out.
#[derive(Default, Clone)]
pub struct Private {
    /// The home folder, in each of the ways it is written.
    pub homes: Vec<String>,
    /// The login name.
    pub user: Option<String>,
    pub full_name: Option<String>,
    pub computer_names: Vec<String>,
    pub mac_serial: Option<String>,
    pub hardware_uuid: Option<String>,
    pub wifi_names: Vec<String>,
    /// The machine's files, each with what stands for it.
    pub files: Vec<(PathBuf, String)>,
    pub disk_stems: Vec<String>,
    pub machine_names: Vec<String>,
    /// Serial numbers and MAC addresses the user typed.
    pub typed: Vec<String>,
    /// The serial numbers and addresses notvm made up for the machine.
    pub made_up: MadeUp,
    /// Take those out too, rather than mark them.
    pub hide_made_up: bool,
    /// What could not be read, and so may be left in.
    pub unreadable: Vec<&'static str>,
}

#[derive(Default, Clone)]
pub struct MadeUp {
    pub macs: Vec<[u8; 6]>,
    pub serials: Vec<String>,
}

/// What was taken out, for the report to count.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    CommandLine,
    GuestNames,
    Emails,
    Files,
    Home,
    Serials,
    Typed,
    Wifi,
    ComputerNames,
    UserNames,
    MachineNames,
    DiskNames,
    Paths,
    Macs,
    Addresses,
    Marked,
    Hidden,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::CommandLine => "command lines",
            Kind::GuestNames => "names of the guest's files",
            Kind::Emails => "email addresses",
            Kind::Files => "paths of the machine's files",
            Kind::Home => "your home folder",
            Kind::Serials => "this Mac's serial number and hardware UUID",
            Kind::Typed => "serial numbers and addresses you typed",
            Kind::Wifi => "Wi-Fi names",
            Kind::ComputerNames => "names of this Mac",
            Kind::UserNames => "your names",
            Kind::MachineNames => "machine names",
            Kind::DiskNames => "disk names",
            Kind::Paths => "other paths",
            Kind::Macs => "MAC addresses",
            Kind::Addresses => "IP addresses",
            Kind::Marked => "made-up serial numbers and addresses (kept, and marked)",
            Kind::Hidden => "made-up serial numbers and addresses",
        }
    }
}

/// Names too common to say anything of anyone, which would take words out of every log if they were looked for.
const GENERIC: &[&str] = &[
    "root",
    "admin",
    "administrator",
    "user",
    "test",
    "guest",
    "owner",
    "notvm",
    "mac",
    "macbook",
    "apple",
    "linux",
    "windows",
    "macos",
    "debian",
    "ubuntu",
    "fedora",
    "alpine",
    "arch",
    "kali",
    "home",
    "work",
    "default",
    "machine",
    "new machine",
    "vm",
    "demo",
    "disk",
    "data",
    // What the app calls the machines and installers it names itself.
    "windows 11",
    "arch linux",
    "debian (network install)",
    "ubuntu server 24.04 lts",
    "ubuntu server",
    "fedora server (network install)",
    "fedora server",
    "alpine linux (standard)",
    "alpine linux",
    "macos (newest for this mac)",
];

/// The endings of systemd's unit names, which would otherwise pass for the ends of email addresses.
const UNITS: &[&str] =
    &["service", "socket", "timer", "mount", "device", "slice", "target", "path", "scope", "swap", "automount"];

/// Folders of notvm's own under the home folder, whose names say nothing of anyone.
const OURS: &[&str] = &["~/Library/Application Support/notvm", "~/Library/Logs/notvm", "~/Library/Caches/notvm"];

/// What follows an option of notvm's.
enum Takes {
    Nothing,
    /// A value that names nothing.
    Kept,
    /// A file or folder, of which only the extension may be kept.
    Path {
        extension: bool,
    },
    /// Something replaced by this.
    Token(&'static str),
}

/// What the option `flag` takes, or None if notvm has no such option.
fn takes(flag: &str) -> Option<Takes> {
    Some(match flag {
        "--disposable"
        | "--discard-state"
        | "--no-tpm"
        | "--secure-boot"
        | "--no-net"
        | "--host-only"
        | "--local-clock"
        | "--block-ntp"
        | "--nested"
        | "--no-serial-console"
        | "--no-usb-display"
        | "--background"
        | "--battery-saver"
        | "--gdb-wait"
        | "--no-usb"
        | "--no-audio"
        | "--microphone"
        | "--camera"
        | "--helper"
        | "--printing"
        | "--print-open"
        | "--gpu"
        | "--balloon"
        | "--window"
        | "--fullscreen"
        | "--immersive"
        | "--command-as-control"
        | "--keys-by-character"
        | "--fill-notch"
        | "--timings"
        | "--verbose"
        | "--stealth"
        | "--password-stdin"
        | "--gamepad"
        | "--light-sensor"
        | "--fan-noise"
        | "--fingerprint"
        | "--fingerprint-ctl-only"
        | "--sandbox"
        | "--no-sandbox"
        | "--setup-screen"
        | "--no-setup-screen" => Takes::Nothing,
        "--mem" | "--cpus" | "--net-down" | "--net-up" | "--cores" | "--nic" | "--pointer" | "--guest-layout"
        | "--unicode-input" | "--forward" | "--bridge" | "--host-port" | "--serial-baud" | "--usb" | "--screen"
        | "--dpi" | "--refresh" | "--monitors" | "--shortcuts" | "--command-key" | "--midr" | "--share-quota"
        | "--share-file-max" | "--clock" | "--clock-run" | "--gamepad-kind" => Takes::Kept,
        "--kernel" | "--initrd" | "--disk" | "--second-disk" | "--firmware" | "--nvram" | "--serial-socket"
        | "--pcap" | "--vm-network" | "--usb-image" | "--screenshot" | "--profile" | "--install" => {
            Takes::Path { extension: true }
        }
        // A port or the path of a socket, and a device whose name, after a dot, can say whose it is.
        "--gdb" | "--serial-device" => Takes::Path { extension: false },
        "--share" | "--share-ro" | "--web-share" | "--web-share-ro" => Takes::Path { extension: false },
        "--title" => Takes::Token("<title>"),
        // The name of one of the Mac's printers, which can say whose it is.
        "--print-on" => Takes::Token("<printer>"),
        "--immersive-display" => Takes::Token("<display>"),
        "--mac" => Takes::Token("<MAC>"),
        // The Keychain item of an encrypted disk's password.
        "--password-keychain" => Takes::Token("<account>"),
        // Words the user wrote, which can be a password.
        "--cmdline" => Takes::Token("<cmdline>"),
        _ => return None,
    })
}

/// Where a piece of text has to stand to be the one looked for.
#[derive(Clone, Copy)]
enum Bound {
    Anywhere,
    /// With no letter or digit beside it.
    Word,
    /// As a whole folder: "/Users/sam" is no part of "/Users/sam-old".
    Folder,
}

enum Put {
    /// Left as it is, so that no shorter name is found in it.
    Keep,
    Token(String),
    /// Left, and marked as made up.
    Mark,
}

const MARK: &str = " [made up]";

/// What stands where the home folder was until the paths under it are cut, so that they are, whatever comes before:
/// a "~" already in the text is left alone after a letter. A character no text has a use for.
const HOME: &str = "\u{e000}";

/// A text looked for, whatever the case of its ASCII letters.
struct Needle {
    find: String,
    put: Put,
    kind: Kind,
    bound: Bound,
}

impl Needle {
    fn new(find: &str, put: Put, kind: Kind, bound: Bound) -> Needle {
        Needle { find: find.to_ascii_lowercase(), put, kind, bound }
    }

    /// Whether it may be what stands in `line` from `start`.
    fn fits(&self, line: &str, start: usize) -> bool {
        let end = start + self.find.len();
        let (before, after) = (line[..start].chars().next_back(), line[end..].chars().next());
        let letter = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        match self.bound {
            Bound::Anywhere => true,
            Bound::Word => !letter(before) && !letter(after),
            Bound::Folder => {
                let dotted = after == Some('.') && letter(line[end + 1..].chars().next());
                !letter(after) && !matches!(after, Some('_' | '-')) && !dotted
            }
        }
    }
}

/// `line` with what the needles find replaced, the longest that fits first.
fn replace(line: &str, needles: &[Needle], counts: &mut BTreeMap<Kind, usize>) -> String {
    let lower = line.to_ascii_lowercase();
    let mut out = String::with_capacity(line.len());
    let (mut copied, mut at) = (0, 0);
    while at < line.len() {
        // A needle is whole characters, so where one matches is where a character begins.
        let rest = &lower.as_bytes()[at..];
        let Some(needle) = needles.iter().find(|n| rest.starts_with(n.find.as_bytes()) && n.fits(line, at)) else {
            at += 1;
            continue;
        };
        let end = at + needle.find.len();
        let put = match &needle.put {
            Put::Keep => None,
            Put::Token(token) => Some(token.clone()),
            Put::Mark if line[end..].starts_with(MARK) => None,
            Put::Mark => Some(format!("{}{MARK}", &line[at..end])),
        };
        if let Some(put) = put {
            out.push_str(&line[copied..at]);
            out.push_str(&put);
            copied = end;
            *counts.entry(needle.kind).or_default() += 1;
        }
        at = end;
    }
    out.push_str(&line[copied..]);
    out
}

/// The address "aa:bb:cc:dd:ee:ff", "aa-bb-cc-dd-ee-ff" or "aabbccddeeff" writes out.
pub fn mac_of(text: &str) -> Option<[u8; 6]> {
    let digits: String = match text.len() {
        12 => text.to_string(),
        17 => {
            let bytes = text.as_bytes();
            let separator = bytes[2];
            let even = matches!(separator, b':' | b'-') && (2..17).step_by(3).all(|i| bytes[i] == separator);
            even.then(|| text.chars().filter(|&c| c != separator as char).collect())?
        }
        _ => return None,
    };
    if digits.len() != 12 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut address = [0; 6];
    for (i, byte) in address.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&digits[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(address)
}

/// The ways an address is written: macOS leaves out a pair's first zero, and some write three groups of four.
fn mac_forms(mac: [u8; 6]) -> [String; 5] {
    let pairs: Vec<String> = mac.iter().map(|byte| format!("{byte:02x}")).collect();
    let short: Vec<String> = mac.iter().map(|byte| format!("{byte:x}")).collect();
    let fours: Vec<String> = pairs.chunks(2).map(|two| two.concat()).collect();
    [pairs.join(":"), pairs.join("-"), pairs.concat(), short.join(":"), fours.join(".")]
}

/// The address written at `at` in `line`, and how many bytes it takes: six groups of one or two hex digits with the
/// same ':' or '-' between them, three of four with dots, or the twelve digits in a Linux name of an adapter. Not a
/// part of something longer.
fn mac_at(line: &str, at: usize) -> Option<(usize, [u8; 6])> {
    let bytes = line.as_bytes();
    let hex = |i: usize| bytes.get(i).is_some_and(u8::is_ascii_hexdigit);
    let run = |i: usize| bytes.get(i..).map_or(0, |rest| rest.iter().take_while(|b| b.is_ascii_hexdigit()).count());
    let joint = |i: usize| matches!(bytes.get(i), Some(b':' | b'-'));
    if !hex(at) || at > 0 && hex(at - 1) {
        return None;
    }
    // The digits of one that begins here, and where it ends.
    let groups = |count: usize, widths: std::ops::RangeInclusive<usize>, separators: &[u8]| {
        let (mut digits, mut end, mut between) = (String::new(), at, None);
        for group in 0..count {
            if group > 0 {
                let &found = bytes.get(end)?;
                if !separators.contains(&found) || *between.get_or_insert(found) != found {
                    return None;
                }
                end += 1;
            }
            let width = run(end);
            if !widths.contains(&width) {
                return None;
            }
            digits.extend(std::iter::repeat_n('0', widths.end() - width));
            digits.push_str(&line[end..end + width]);
            end += width;
        }
        let longer = between.is_some_and(|between| bytes.get(end) == Some(&between) && hex(end + 1));
        (!longer).then(|| Some((end - at, mac_of(&digits)?)))?
    };
    // Whether this is the rest of something longer: a group, as of an IPv6 address, or "::" stands before it. The
    // end of a word is no group, as in "src:" or "face:".
    let grouped = at > 1 && joint(at - 1) && {
        let before = &line[..at - 1];
        let rest = before.trim_end_matches(|c: char| c.is_ascii_hexdigit());
        let group = &before[rest.len()..];
        let number = group.len() <= 2 || group.bytes().any(|b| b.is_ascii_digit());
        bytes[at - 1] == b':' && before.ends_with(':')
            || !group.is_empty() && number && !rest.ends_with(char::is_alphanumeric)
    };
    let dotted = at > 1 && bytes[at - 1] == b'.' && hex(at - 2);
    let named = (line[..at].ends_with("enx") || line[..at].ends_with("wlx")) && run(at) == 12;
    (!grouped)
        .then(|| groups(6, 1..=2, b":-"))
        .flatten()
        .or_else(|| (!dotted).then(|| groups(3, 4..=4, b".")).flatten())
        .or_else(|| named.then(|| groups(1, 12..=12, b"")).flatten())
}

/// The extension of the last part of `path`, with its dot, when it looks like one.
pub fn extension(path: &str) -> &str {
    let last = path.rsplit('/').next().unwrap_or_default();
    match last.rfind('.') {
        Some(dot) if dot > 0 => {
            let end = &last[dot + 1..];
            if (1..=8).contains(&end.len()) && end.bytes().all(|b| b.is_ascii_alphanumeric()) {
                &last[dot..]
            } else {
                ""
            }
        }
        _ => "",
    }
}

/// Whether the quote at `at` closes something, and is not an apostrophe inside a name.
fn closes(text: &str, at: usize) -> bool {
    !text[at + 1..].starts_with(char::is_alphanumeric)
}

/// What is said after a path and a ": ", by the system and by notvm: the whole of it, to the end or to punctuation.
const SAID: &[&str] = &[
    "no such file",
    "no such file or directory",
    "no such device",
    "permission denied",
    "operation not permitted",
    "is a directory",
    "not a directory",
    "file exists",
    "file name too long",
    "resource busy",
    "no space left on device",
    "read-only file system",
    "input/output error",
    "not found",
    "denied",
    "missing",
    "gone",
    "ok",
    "not a notvm disk image of a version this notvm reads",
    "not a notvm disk image",
    "the image's size is not believable",
    "the image's table is damaged",
    "bad backing name",
    "the backing file's path is too long or not text",
    "too many images on top of each other",
    "the name of a notvm disk image ends in .ndisk",
];

/// Whether what follows a ':' shows that the path ended before it: nothing, or an error that is known. A file's name
/// can hold ": " too, and then the rest of it must go with the path.
fn said_after(after: &str) -> bool {
    if !after.chars().next().is_none_or(char::is_whitespace) {
        return false;
    }
    let said = after.trim().to_ascii_lowercase();
    // An error of the system's, as Rust writes one: with its number, and no other ':' or path before that.
    let numbered = said.find(" (os error ").is_some_and(|at| !said[..at].contains([':', '/']));
    // What a line of a settings file is complained of by.
    let line = said.strip_prefix("line ").is_some_and(|rest| {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        digits > 0 && rest[digits..].starts_with(':')
    });
    let known = SAID.iter().any(|known| {
        said.strip_prefix(known).is_some_and(|rest| {
            rest.is_empty() || rest.starts_with(" (") || rest.starts_with(['.', ',', ';', ')', '"', '\''])
        })
    });
    said.is_empty() || numbered || line || known
}

/// How long the path at the start of `text` is, `before` being what stands before it on its line. A quote ends it only
/// where one opened it, and a ':' only where an error follows: names hold both. Otherwise it is the rest of the line,
/// up to a ">" or a tab.
fn path_length(text: &str, before: &str) -> usize {
    let quote = before.chars().next_back();
    let backslashes = |text: &str| text.len() - text.trim_end_matches('\\').len();
    // How often the quote that opened it was itself escaped.
    let escaped = backslashes(&before[..before.len().saturating_sub(1)]);
    let mut past = 0;
    for (i, c) in text.char_indices() {
        if i < past {
            continue;
        }
        match c {
            // A "<disk>" an earlier rule put there is part of the path.
            '<' => match text[i..].find('>') {
                Some(close) if !text[i..i + close].contains('/') => past = i + close + 1,
                _ => {}
            },
            '>' | '\t' => return i,
            '\'' if quote == Some('\'') && closes(text, i) => return i,
            // Not one that is escaped, as a quote in a name is in Rust's and JSON's strings.
            '"' if quote == Some('"') && closes(text, i) => {
                let found = backslashes(&text[..i]);
                if escaped == 0 && found % 2 == 0 {
                    return i;
                }
                if escaped > 0 && found == escaped {
                    return i - escaped;
                }
            }
            ':' if said_after(&text[i + 1..]) => return i,
            _ => {}
        }
    }
    text.len()
}

/// Where in notvm's source, or a dependency's, `path` points: a ".rs" file and its line, from the crate's folder on.
/// The same for everyone, and what a crash is found by.
fn source(path: &str) -> Option<&str> {
    let file = path.find(".rs:")? + 3;
    let mut end = file;
    for _ in 0..2 {
        let digits = path[end..].strip_prefix(':')?.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            break;
        }
        end += 1 + digits;
        if !path[end..].starts_with(':') {
            break;
        }
    }
    let from = path[..file].rfind("/crates/").or_else(|| path[..file].rfind("/registry/src/"))?;
    (end > file).then(|| &path[from + 1..end])
}

/// What stands for the rest of a path, from its "/".
fn cut(rest: &str) -> String {
    match source(rest) {
        Some(source) => format!("/<...>/{source}"),
        None => format!("/<...>{}", extension(rest)),
    }
}

/// The path that begins at `at`, if it is one to cut short: where it ends, and what stands for it.
fn collapse(line: &str, at: usize) -> Option<(usize, String)> {
    let rest = &line[at..];
    let starts = |prefix: &str| rest.get(..prefix.len()).is_some_and(|start| start.eq_ignore_ascii_case(prefix));
    let before = line[..at].chars().next_back();
    for prefix in ["/private/var/folders/", "/var/folders/"] {
        if starts(prefix) {
            // The two folders under it are the user's own, of temporary files.
            let mut end = prefix.len();
            for part in rest[prefix.len()..].splitn(3, '/').take(2) {
                let length = part.find(|c: char| !(c.is_ascii_alphanumeric() || "_-+".contains(c)));
                end += length.unwrap_or(part.len());
                if length.is_some() || !rest[end..].starts_with('/') {
                    break;
                }
                end += 1;
            }
            let end = end - usize::from(rest[..end].ends_with('/'));
            return Some((at + end, "<tmp>".into()));
        }
    }
    let users = starts("/Users/");
    let volumes = starts("/Volumes/") && !line[..at].ends_with("/System");
    let typed = rest.starts_with("~/") && !before.is_some_and(char::is_alphanumeric);
    let home = typed || rest.strip_prefix(HOME).is_some_and(|under| under.starts_with('/'));
    let share = ["<share>/", "<share-ro>/", "<web-share>/", "<web-share-ro>/"].into_iter().find(|s| starts(s));
    if !(users || volumes || home || share.is_some()) {
        return None;
    }
    let length = path_length(rest, &line[..at]);
    let path = rest[..length].trim_end_matches([' ', ')', ']', ',', ';', '.']);
    let end = at + path.len();
    let put = if let Some(share) = share {
        let under = path.get(share.len() - 1..).filter(|under| under.len() > 1)?;
        format!("{}{}", &share[..share.len() - 1], cut(under))
    } else if home {
        // From the "/" after the "~", or what stands for it.
        let under = &path[path.find('/')?..];
        let ours = OURS.iter().filter_map(|folder| folder.strip_prefix('~')).any(|folder| {
            under.get(..folder.len()).is_some_and(|start| start.eq_ignore_ascii_case(folder))
                && matches!(under.as_bytes().get(folder.len()), None | Some(b'/'))
        });
        if ours || under.len() <= 1 {
            return None;
        }
        format!("~{}", cut(under))
    } else {
        let (root, shown) = if users { ("/Users/", "<someone>") } else { ("/Volumes/", "<volume>") };
        let after = path.get(root.len()..)?;
        // The name may be a token an earlier rule put there.
        let token = after.starts_with('<').then(|| after.find('>')).flatten().map(|close| close + 1);
        let name = &after[..token.unwrap_or_else(|| after.find('/').unwrap_or(after.len()))];
        // "USER" is what macOS itself puts in its crash reports.
        if name.is_empty() || users && (name.eq_ignore_ascii_case("Shared") || name == "USER") {
            return None;
        }
        let under = &after[name.len()..];
        if under.trim_matches('/').is_empty() {
            format!("{root}{shown}")
        } else {
            format!("{root}{shown}{}", cut(under))
        }
    };
    Some((end, put))
}

/// Whether an IPv4 address says where someone is: one of the Internet's, or of the space Tailscale and others use.
fn public_v4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    if a == 100 && (64..128).contains(&b) {
        return true;
    }
    !(address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_multicast()
        || address.is_broadcast()
        || address.is_documentation()
        || a == 0
        || a >= 240
        || (a == 198 && (b == 18 || b == 19))
        || (a == 192 && b == 0 && c == 0))
}

/// What stands for an IPv6 address that says where, or what, someone is.
fn hidden_v6(address: Ipv6Addr) -> Option<&'static str> {
    let parts = address.segments();
    let v4 = |high: u16, low: u16| Ipv4Addr::from(u32::from(high) << 16 | u32::from(low));
    if let Some(mapped) = address.to_ipv4_mapped() {
        return public_v4(mapped).then_some("<public IP>");
    }
    if parts[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return public_v4(v4(parts[6], parts[7])).then_some("<public IP>");
    }
    // A link-local address is often made from the adapter's own.
    if parts[0] & 0xffc0 == 0xfe80 {
        return Some("<link-local IPv6>");
    }
    let documentation = parts[..2] == [0x2001, 0x0db8] || (parts[0] == 0x3fff && parts[1] & 0xf000 == 0);
    let tailscale = parts[..3] == [0xfd7a, 0x115c, 0xa1e0];
    (tailscale || (parts[0] & 0xe000 == 0x2000 && !documentation)).then_some("<public IP>")
}

/// What stands for the address `text` begins with, if it says where someone is, and how much of `text` that is.
fn address(text: &str) -> Option<(usize, &'static str)> {
    if let Ok(address) = text.parse::<IpAddr>() {
        let put = match address {
            IpAddr::V4(address) => public_v4(address).then_some("<public IP>"),
            IpAddr::V6(address) => hidden_v6(address),
        };
        return put.map(|put| (text.len(), put));
    }
    // An IPv4 address with its port.
    let (address, port) = text.split_once(':')?;
    port.parse::<u16>().ok()?;
    public_v4(address.parse().ok()?).then_some((address.len(), "<public IP>"))
}

/// Whether `word`, with which `text` begins, is a word before an address and not the first group of one: letters
/// alone, where `text` is not an address of a network's own.
fn label(word: &str, text: &str) -> bool {
    let local = |address: Ipv6Addr| {
        let first = address.segments()[0];
        first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80 || first & 0xff00 == 0xff00
    };
    !word.is_empty() && word.bytes().all(|b| b.is_ascii_alphabetic()) && !text.parse().is_ok_and(local)
}

pub struct Redactor {
    needles: Vec<Needle>,
    /// The made-up serial numbers and addresses, to mark or take out.
    made_up: Vec<Needle>,
    made_up_macs: Vec<[u8; 6]>,
    counts: BTreeMap<Kind, usize>,
    unreadable: Vec<&'static str>,
}

impl Redactor {
    /// `keep` are texts left as they are even where a name is found in them, as the name of the Mac's chip.
    pub fn new(private: &Private, keep: &[&str]) -> Redactor {
        let mut needles = Vec::new();
        let mut look = |find: &str, put: Put, kind: Kind, bound: Bound| {
            if !find.is_empty() {
                needles.push(Needle::new(find, put, kind, bound));
            }
        };
        let token = |token: &str| Put::Token(token.to_string());
        for text in keep {
            look(text, Put::Keep, Kind::UserNames, Bound::Word);
        }
        // Paths are written with and without the data volume's own folder before them.
        let forms = |path: &str| {
            let data = "/System/Volumes/Data";
            let mut forms = vec![path.to_string()];
            match path.strip_prefix(data) {
                Some(short) => forms.push(short.to_string()),
                None if path.starts_with('/') => forms.push(format!("{data}{path}")),
                None => {}
            }
            forms
        };
        for (path, stands) in &private.files {
            for form in forms(&path.to_string_lossy()).iter().filter(|form| form.len() >= 3) {
                look(form, token(stands), Kind::Files, Bound::Anywhere);
            }
        }
        for home in &private.homes {
            for form in forms(home.trim_end_matches('/')).iter().filter(|form| form.len() > 1) {
                look(form, token(HOME), Kind::Home, Bound::Folder);
            }
        }
        if let Some(serial) = &private.mac_serial {
            look(serial, token("<serial>"), Kind::Serials, Bound::Word);
        }
        if let Some(uuid) = &private.hardware_uuid {
            look(uuid, token("<hardware uuid>"), Kind::Serials, Bound::Word);
            look(&uuid.replace('-', ""), token("<hardware uuid>"), Kind::Serials, Bound::Word);
        }
        let mut typed = Vec::new();
        for value in private.typed.iter().map(|value| value.trim()).filter(|value| value.len() >= 3) {
            match mac_of(value) {
                Some(mac) => {
                    // And as the USB adapter would give it to the guest.
                    for mac in [mac, crate::usb_mac(mac)] {
                        typed.push(mac);
                        for form in mac_forms(mac) {
                            look(&form, token("<typed serial>"), Kind::Typed, Bound::Anywhere);
                        }
                    }
                }
                None => look(value, token("<typed serial>"), Kind::Typed, Bound::Word),
            }
        }
        let named = |name: &str, least: usize| {
            name.chars().count() >= least && !GENERIC.contains(&name.to_lowercase().as_str())
        };
        for name in private.wifi_names.iter().filter(|name| named(name, 4)) {
            look(name, token("<Wi-Fi>"), Kind::Wifi, Bound::Word);
        }
        for name in private.computer_names.iter().filter(|name| named(name, 3)) {
            for form in [name.replace('\u{2019}', "'"), name.replace('\'', "\u{2019}")] {
                look(&form, token("<Mac name>"), Kind::ComputerNames, Bound::Word);
            }
        }
        let full = private.full_name.as_deref().map(|full| full.split(',').next().unwrap_or_default().trim());
        let first = full.and_then(|full| full.split_whitespace().next());
        for name in [full, private.user.as_deref(), first].into_iter().flatten().filter(|name| named(name, 3)) {
            look(name, token("<user>"), Kind::UserNames, Bound::Word);
        }
        for name in private.machine_names.iter().filter(|name| named(name, 3)) {
            look(name, token("<machine>"), Kind::MachineNames, Bound::Word);
        }
        for name in private.disk_stems.iter().filter(|name| named(name, 3)) {
            look(name, token("<disk>"), Kind::DiskNames, Bound::Word);
        }
        // Longest first; among equals, as added.
        needles.sort_by_key(|needle| std::cmp::Reverse(needle.find.len()));

        // What the user typed is no longer made up, whatever else it is.
        let mark = || if private.hide_made_up { Put::Token("<made up>".into()) } else { Put::Mark };
        let kind = if private.hide_made_up { Kind::Hidden } else { Kind::Marked };
        let made_up_macs: Vec<[u8; 6]> =
            private.made_up.macs.iter().copied().filter(|mac| !typed.contains(mac)).collect();
        let mut made_up: Vec<Needle> = Vec::new();
        for mac in &made_up_macs {
            made_up.extend(mac_forms(*mac).iter().map(|form| Needle::new(form, mark(), kind, Bound::Anywhere)));
        }
        let own = |serial: &String| !private.typed.iter().any(|typed| typed.trim().eq_ignore_ascii_case(serial));
        for serial in private.made_up.serials.iter().filter(|serial| serial.len() >= 3 && own(serial)) {
            made_up.push(Needle::new(serial, mark(), kind, Bound::Word));
        }
        made_up.sort_by_key(|needle| std::cmp::Reverse(needle.find.len()));
        Redactor { needles, made_up, made_up_macs, counts: BTreeMap::new(), unreadable: private.unreadable.clone() }
    }

    /// `text` with what is private taken out.
    pub fn text(&mut self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for line in text.split_inclusive('\n') {
            let (line, end) = line.strip_suffix('\n').map_or((line, ""), |line| (line, "\n"));
            out.push_str(&self.line(line));
            out.push_str(end);
        }
        out
    }

    fn line(&mut self, line: &str) -> String {
        let line = self.command_line(line);
        let line = self.guest_names(&line);
        let line = self.emails(&line);
        let line = replace(&line, &self.needles, &mut self.counts);
        let line = self.ssids(&line);
        let line = self.paths(&line).replace(HOME, "~");
        let line = self.macs(&line);
        let line = self.addresses(&line);
        replace(&line, &self.made_up, &mut self.counts)
    }

    fn count(&mut self, kind: Kind) {
        *self.counts.entry(kind).or_default() += 1;
    }

    /// The summary's account of what was taken out, and of what could not be looked for.
    pub fn account(&self) -> String {
        let mut out = String::new();
        if self.counts.is_empty() {
            out.push_str("Nothing that is looked for was found.\n");
        }
        for (kind, count) in &self.counts {
            out.push_str(&format!("- {}: {count}\n", kind.label()));
        }
        if !self.unreadable.is_empty() {
            out.push_str(&format!("\nCould not be read, check by eye: {}.\n", self.unreadable.join(", ")));
        }
        out
    }

    /// A crash report's "Arguments:" line: the program and what it was given, spaces and all.
    fn command_line(&mut self, line: &str) -> String {
        let Some(arguments) = line.strip_prefix("Arguments: ") else { return line.to_string() };
        // The program's own path may hold spaces: it ends where the first option begins.
        let (program, options) = arguments.split_at(arguments.find(" --").unwrap_or(arguments.len()));
        let mut out = "Arguments: notvm".to_string();
        if program.contains(" run ") {
            out.push_str(" run <machine file>");
        }
        if !options.is_empty() {
            out.push(' ');
            out.push_str(&self.options(options));
        }
        if out != line {
            self.count(Kind::CommandLine);
        }
        out
    }

    /// Options written one after another, as "--flag value --flag": paths, titles and addresses are replaced. What
    /// looks like an option notvm does not have is taken as part of the value before it.
    pub fn options(&mut self, text: &str) -> String {
        let text = text.trim();
        let starts: Vec<usize> = text
            .match_indices("--")
            .map(|(at, _)| at)
            .filter(|&at| at == 0 || text.as_bytes()[at - 1] == b' ')
            .collect();
        let mut options: Vec<(&str, String)> = Vec::new();
        for (i, &start) in starts.iter().enumerate() {
            let piece = text[start..starts.get(i + 1).copied().unwrap_or(text.len())].trim_end();
            let (flag, value) = piece.split_once(' ').unwrap_or((piece, ""));
            match (takes(flag), options.last_mut()) {
                (None, Some((previous, before))) if !matches!(takes(previous), None | Some(Takes::Nothing)) => {
                    before.push(' ');
                    before.push_str(piece);
                }
                _ => options.push((flag, value.trim().to_string())),
            }
        }
        let mut words = Vec::new();
        // Words before the first option mean nothing to notvm, and could be anything.
        if starts.first().copied().unwrap_or(text.len()) > 0 && !text.is_empty() {
            words.push("<other>".to_string());
        }
        for (flag, value) in options {
            words.push(flag.to_string());
            if value.is_empty() {
                continue;
            }
            words.push(match takes(flag) {
                Some(Takes::Kept) => value,
                Some(Takes::Path { extension: keep }) => {
                    format!("<{}>{}", &flag[2..], if keep { extension(&value) } else { "" })
                }
                Some(Takes::Token(token)) => token.to_string(),
                Some(Takes::Nothing) | None => "<value>".to_string(),
            });
        }
        words.join(" ")
    }

    /// What a guest named, in notvm's messages about it.
    fn guest_names(&mut self, line: &str) -> String {
        const CASES: [(&str, Option<&str>, &str); 5] = [
            ("notvm: the machine sent ", None, "<a file>"),
            ("notvm: cannot keep ", Some(" from the machine"), "<a file>"),
            ("notvm: cannot compress ", Some(" to send it"), "<a folder>"),
            ("[notvm] could not print \"", Some("\": "), "<a document>"),
            ("notvm: print job saved as ", None, "<a file>"),
        ];
        for (before, after, stands) in CASES {
            let Some(at) = line.find(before) else { continue };
            let from = at + before.len();
            let to = after.and_then(|after| line[from..].rfind(after)).map_or(line.len(), |i| from + i);
            if to == from || &line[from..to] == stands {
                break;
            }
            self.count(Kind::GuestNames);
            return format!("{}{stands}{}", &line[..from], &line[to..]);
        }
        line.to_string()
    }

    fn emails(&mut self, line: &str) -> String {
        let local = |c: char| c.is_alphanumeric() || "._%+-".contains(c);
        let mut out = String::with_capacity(line.len());
        let mut copied = 0;
        for (at, _) in line.match_indices('@') {
            if at < copied {
                continue;
            }
            let before = line[copied..at].char_indices().rev().take_while(|&(_, c)| local(c)).last();
            let start = before.map_or(at, |(i, _)| copied + i);
            let after = &line[at + 1..];
            let length = after.find(|c: char| !(c.is_alphanumeric() || c == '.' || c == '-')).unwrap_or(after.len());
            let domain = after[..length].trim_end_matches(['.', '-']);
            let ending = domain.rsplit('.').next().unwrap_or_default();
            let address = start < at
                && domain.contains('.')
                && ending.len() >= 2
                && ending.chars().all(char::is_alphabetic)
                && !UNITS.contains(&ending.to_ascii_lowercase().as_str());
            if address {
                out.push_str(&line[copied..start]);
                out.push_str("<email>");
                copied = at + 1 + domain.len();
                self.count(Kind::Emails);
            }
        }
        out.push_str(&line[copied..]);
        out
    }

    /// A Wi-Fi network's name where a line says it is one, however short it is.
    fn ssids(&mut self, line: &str) -> String {
        let lower = line.to_ascii_lowercase();
        let mut out = String::with_capacity(line.len());
        let (mut copied, mut from) = (0, 0);
        while let Some(found) = lower[from..].find("ssid") {
            let after = from + found + 4;
            from = after;
            let rest = &line[after..];
            // `SSID=name`, `ssid: 'name'`, `"SSID": "name"` or `SSID "name"`.
            let value = match rest.trim_start_matches(['"', '\'', ' ']).strip_prefix(['=', ':']) {
                Some(value) => value.trim_start_matches(' '),
                None if rest.trim_start_matches(' ').starts_with(['"', '\'']) => rest.trim_start_matches(' '),
                None => continue,
            };
            let quote = value.chars().next().filter(|&c| c == '"' || c == '\'');
            let value = &value[usize::from(quote.is_some())..];
            let start = line.len() - value.len();
            let ends = |c: char| match quote {
                Some(quote) => c == quote,
                None => matches!(c, '"' | '\'' | ',' | ';'),
            };
            let length = value.char_indices().find(|&(i, c)| ends(c) && (matches!(c, ',' | ';') || closes(value, i)));
            let end = start + length.map_or(value.len(), |(i, _)| i);
            if end > start && &line[start..end] != "<Wi-Fi>" {
                out.push_str(&line[copied..start]);
                out.push_str("<Wi-Fi>");
                copied = end;
                from = end;
                self.count(Kind::Wifi);
            }
        }
        out.push_str(&line[copied..]);
        out
    }

    fn paths(&mut self, line: &str) -> String {
        let mut out = String::with_capacity(line.len());
        let (mut copied, mut at) = (0, 0);
        while at < line.len() {
            match line.is_char_boundary(at).then(|| collapse(line, at)).flatten() {
                Some((end, put)) => {
                    if line[at..end] != put {
                        self.count(Kind::Paths);
                    }
                    out.push_str(&line[copied..at]);
                    out.push_str(&put);
                    copied = end;
                    at = end;
                }
                None => at += 1,
            }
        }
        out.push_str(&line[copied..]);
        out
    }

    fn macs(&mut self, line: &str) -> String {
        let mut out = String::with_capacity(line.len());
        let (mut copied, mut at) = (0, 0);
        while at < line.len() {
            match mac_at(line, at) {
                Some((length, mac)) => {
                    if !self.made_up_macs.contains(&mac) {
                        out.push_str(&line[copied..at]);
                        out.push_str("<MAC>");
                        copied = at + length;
                        self.count(Kind::Macs);
                    }
                    at += length;
                }
                None => at += 1,
            }
        }
        out.push_str(&line[copied..]);
        out
    }

    fn addresses(&mut self, line: &str) -> String {
        let bytes = line.as_bytes();
        let part = |byte: &u8| byte.is_ascii_hexdigit() || matches!(byte, b':' | b'.');
        let letter = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let mut out = String::with_capacity(line.len());
        let (mut copied, mut at) = (0, 0);
        while at < bytes.len() {
            if !part(&bytes[at]) {
                at += 1;
                continue;
            }
            let run = at + bytes[at..].iter().take_while(|b| part(b)).count();
            let mut start = at;
            at = run;
            loop {
                // Without the punctuation of a sentence, but with the "::" an IPv6 address may begin or end with.
                let mut text = line[start..run].trim_start_matches('.');
                if text.starts_with(':') && !text.starts_with("::") {
                    text = &text[1..];
                }
                let from = run - text.len();
                text = text.trim_end_matches('.');
                if text.ends_with(':') && !text.ends_with("::") {
                    text = &text[..text.len() - 1];
                }
                let to = from + text.len();
                if text.is_empty() {
                    break;
                }
                let joined = letter(line[..from].chars().next_back());
                if !joined && !letter(line[to..].chars().next()) {
                    if let Some((length, put)) = address(text) {
                        out.push_str(&line[copied..from]);
                        out.push_str(put);
                        copied = from + length;
                        self.count(Kind::Addresses);
                        break;
                    }
                }
                // A word's end and its colon before the address, as the "c:" of "src:1.2.3.4" or all of "face:…".
                let Some((word, _)) = text.split_once(':') else { break };
                if !(joined || label(word, text)) {
                    break;
                }
                start = from + word.len() + 1;
            }
        }
        out.push_str(&line[copied..]);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An invented Mac and machine.
    fn private() -> Private {
        Private {
            homes: vec!["/Users/sam".into()],
            user: Some("sam".into()),
            full_name: Some("Sam Taylor".into()),
            computer_names: vec![
                "Sam\u{2019}s MacBook Pro".into(),
                "Sams-MacBook-Pro".into(),
                "Sams-MacBook-Pro.local".into(),
            ],
            mac_serial: Some("C02XK0ZZJG5J".into()),
            hardware_uuid: Some("1A2B3C4D-5E6F-7A8B-9C0D-1E2F3A4B5C6D".into()),
            wifi_names: vec!["Taylor Home Net".into(), "abc".into(), "Home".into()],
            files: vec![
                ("/Users/sam/VMs/Work Laptop.img".into(), "<disk>.img".into()),
                ("/Users/sam/VMs/Work Laptop data.ndisk".into(), "<second-disk>.ndisk".into()),
                ("/Volumes/Backup/debian-13.iso".into(), "<installer>.iso".into()),
                ("/Users/sam/For the guest".into(), "<share>".into()),
            ],
            disk_stems: vec!["Work Laptop".into()],
            machine_names: vec!["Work Laptop".into(), "Linux".into()],
            ..Private::default()
        }
    }

    fn redact(private: &Private, text: &str) -> String {
        Redactor::new(private, &[]).text(text)
    }

    #[test]
    fn a_command_line_keeps_no_path_title_or_address() {
        let line = "Arguments: /Applications/My Apps/Notvm.app/Contents/Helpers/notvm \
                    --firmware /Applications/My Apps/Notvm.app/Contents/Resources/edk2.fd \
                    --disk /Users/bob/My VMs/Secret Plans.img --cpus 4 --title Secret --cool Plans \
                    --share-ro /Users/bob/Photos.2026 --mac aa:bb:cc:dd:ee:ff --forward 2222:22 --window";
        assert_eq!(
            redact(&Private::default(), line),
            "Arguments: notvm --firmware <firmware>.fd --disk <disk>.img --cpus 4 --title <title> \
             --share-ro <share-ro> --mac <MAC> --forward 2222:22 --window"
        );
        assert_eq!(
            redact(&Private::default(), "Arguments: /usr/bin/notvm run /Users/bob/x/secret.toml --verbose"),
            "Arguments: notvm run <machine file> --verbose"
        );
    }

    #[test]
    fn the_name_of_a_serial_device_is_not_told() {
        let mut redactor = Redactor::new(&Private::default(), &[]);
        assert_eq!(redactor.options("--serial-device /dev/cu.SamsBuds --gpu"), "--serial-device <serial-device> --gpu");
    }

    #[test]
    fn options_typed_by_hand_keep_no_values_they_should_not() {
        let mut redactor = Redactor::new(&Private::default(), &[]);
        assert_eq!(redactor.options("--no-audio --shar /Users/bob/x"), "--no-audio --shar <value>");
        assert_eq!(redactor.options("secrets --gpu more"), "<other> --gpu <value>");
        assert_eq!(redactor.options(""), "");
    }

    /// Every option notvm takes must be known here, or its value would be taken for part of the one before.
    #[test]
    fn every_option_of_notvm_is_known() {
        let parser = [
            include_str!("../options/mod.rs"),
            include_str!("../options/machine.rs"),
            include_str!("../options/storage.rs"),
            include_str!("../options/network.rs"),
            include_str!("../options/sharing.rs"),
            include_str!("../options/devices.rs"),
            include_str!("../options/display.rs"),
            include_str!("../options/run.rs"),
        ]
        .concat();
        let flags: Vec<&str> = parser
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with("\"--") && line.contains("=>"))
            .flat_map(|line| line.split("=>").next().unwrap().split('|'))
            .map(|flag| flag.trim().trim_matches('"'))
            .collect();
        assert!(flags.len() > 40, "{flags:?}");
        for flag in flags {
            assert!(takes(flag).is_some(), "{flag}");
        }
    }

    #[test]
    fn names_of_guest_files_in_notvms_messages_go() {
        let text = "sam@vm:~$ notvm: the machine sent /Users/bob/Downloads/tax return.pdf\n\
                    notvm: cannot keep payslip from the machine.docx from the machine: File name too long\n\
                    notvm: cannot compress /Users/bob/Divorce to send it\n\
                    [notvm] could not print \"Letter to the bank\": lp: no default destination\n\
                    notvm: print job saved as /Users/bob/Documents/notvm Prints/Laptop/2026-03-14 09.26.53 Divorce papers.pdf\n";
        assert_eq!(
            redact(&Private::default(), text),
            "sam@vm:~$ notvm: the machine sent <a file>\n\
             notvm: cannot keep <a file> from the machine: File name too long\n\
             notvm: cannot compress <a folder> to send it\n\
             [notvm] could not print \"<a document>\": lp: no default destination\n\
             notvm: print job saved as <a file>\n"
        );
    }

    #[test]
    fn email_addresses_go_and_systemd_units_stay() {
        assert_eq!(
            redact(&Private::default(), "from a.b+c@example.co.uk, git@github.com:x/y."),
            "from <email>, <email>:x/y."
        );
        let units = "user@1000.service getty@tty1.service blockdev@dev-sda.target pkg@1.2.3 root@host";
        assert_eq!(redact(&Private::default(), units), units);
    }

    #[test]
    fn the_machines_files_become_tokens_the_longest_first() {
        let text = "\"/Users/sam/VMs/Work Laptop data.ndisk\" \"/users/SAM/vms/work laptop.img\" \
                    \"/System/Volumes/Data/Users/sam/VMs/Work Laptop.img.nvram\" /Volumes/Backup/debian-13.iso: \
                    \"/Users/sam/For the guest/Taxes/2026.pdf\"";
        assert_eq!(
            redact(&private(), text),
            "\"<second-disk>.ndisk\" \"<disk>.img\" \"<disk>.img.nvram\" <installer>.iso: \"<share>/<...>.pdf\""
        );
    }

    #[test]
    fn the_home_folder_becomes_a_tilde_in_any_case() {
        assert_eq!(redact(&private(), "\"/Users/sam\" and /USERS/SAM: gone"), "\"~\" and ~: gone");
        assert_eq!(redact(&private(), "/System/Volumes/Data/Users/sam/x.iso: missing"), "~/<...>.iso: missing");
        assert_eq!(redact(&private(), "/Users/sam-old/x"), "/Users/<someone>/<...>");
    }

    #[test]
    fn the_macs_serial_number_and_hardware_uuid_go() {
        assert_eq!(
            redact(&private(), "serial C02XK0ZZJG5J, uuid 1a2b3c4d-5e6f-7a8b-9c0d-1e2f3a4b5c6d."),
            "serial <serial>, uuid <hardware uuid>."
        );
    }

    #[test]
    fn names_of_the_user_and_the_mac_go_only_as_whole_words() {
        let text = "sam and SAM, not sample or Sams; Sam Taylor; Sams-MacBook-Pro.local; Sam\u{2019}s MacBook Pro; \
                    Sam's MacBook Pro";
        assert_eq!(
            redact(&private(), text),
            "<user> and <user>, not sample or Sams; <user>; <Mac name>; <Mac name>; <Mac name>"
        );
        let generic = Private { user: Some("admin".into()), ..Private::default() };
        assert_eq!(redact(&generic, "the admin"), "the admin");
    }

    #[test]
    fn a_name_within_the_chips_name_leaves_it_whole() {
        let private = Private { user: Some("max".into()), ..Private::default() };
        let out = Redactor::new(&private, &["Apple M2 Max"]).text("Apple M2 Max of Max");
        assert_eq!(out, "Apple M2 Max of <user>");
    }

    #[test]
    fn machine_and_disk_names_go_unless_generic() {
        assert_eq!(redact(&private(), "Work Laptop runs Linux"), "<machine> runs Linux");
        let other = Private { disk_stems: vec!["payroll".into(), "disk".into()], ..Private::default() };
        assert_eq!(redact(&other, "payroll.img on disk"), "<disk>.img on disk");
    }

    #[test]
    fn wifi_names_go_when_listed_or_said_to_be_one() {
        assert_eq!(redact(&private(), "joined taylor home net at Home, abc"), "joined <Wi-Fi> at Home, abc");
        let text = "SSID=\"abc\" ssid: Cafe 5, up; \"SSID\": \"x\" SSID 'Sam's' ssid_len=5";
        assert_eq!(
            redact(&Private::default(), text),
            "SSID=\"<Wi-Fi>\" ssid: <Wi-Fi>, up; \"SSID\": \"<Wi-Fi>\" SSID '<Wi-Fi>' ssid_len=5"
        );
    }

    #[test]
    fn other_paths_say_nothing_of_whose_they_are() {
        for (text, out) in [
            ("\"/Users/alice/Secret/plan.img\"", "\"/Users/<someone>/<...>.img\""),
            ("/Users/alice", "/Users/<someone>"),
            ("/Users/Shared/a.img: ok", "/Users/Shared/a.img: ok"),
            ("/Volumes/My Passport/a.img: denied", "/Volumes/<volume>/<...>.img: denied"),
            ("/private/var/folders/ab/cd12ef/T/x", "<tmp>/T/x"),
            ("(/var/folders/ab/cd12ef)", "(<tmp>)"),
            ("~/Documents/x y.iso: no such file", "~/<...>.iso: no such file"),
            ("'~/a b'c/d.img' gone", "'~/<...>.img' gone"),
            ("~/Library/CloudStorage/GoogleDrive-a@b.com/x.img", "~/<...>.img"),
            ("~/Library/Logs/notvm/Debian-2026-01-02-030405.txt", "~/Library/Logs/notvm/Debian-2026-01-02-030405.txt"),
            ("~/Library/Application Support/notvm/1.log: ok", "~/Library/Application Support/notvm/1.log: ok"),
            ("~/Library/Logs/notvm-old/x", "~/<...>"),
            (
                "Where: /Users/alice/notvm/crates/notvm-core/src/machine.rs:482:20",
                "Where: /Users/<someone>/<...>/crates/notvm-core/src/machine.rs:482:20",
            ),
        ] {
            assert_eq!(redact(&Private::default(), text), out, "{text}");
        }
    }

    #[test]
    fn real_mac_addresses_go_and_made_up_ones_stay() {
        let private = Private {
            made_up: MadeUp { macs: vec![[0x52, 0x55, 0x0a, 0x00, 0x02, 0x02]], serials: Vec::new() },
            ..Private::default()
        };
        assert_eq!(
            redact(
                &private,
                "aa:bb:cc:dd:ee:ff: up, AA-BB-CC-DD-EE-01, at 12:34:56, 52:55:0A:00:02:02 aa:bb:cc:dd:ee:ff:00:11"
            ),
            "<MAC>: up, <MAC>, at 12:34:56, 52:55:0A:00:02:02 [made up] aa:bb:cc:dd:ee:ff:00:11"
        );
    }

    #[test]
    fn public_addresses_go_and_private_ones_stay() {
        assert_eq!(
            redact(
                &Private::default(),
                "93.184.216.34:443. 2600:1f18::1%en0 [2600::]:80 ::ffff:8.8.8.8 fe80::5054:ff:fe12:3456/64 \
                 100.101.1.2 fd7a:115c:a1e0::1"
            ),
            "<public IP>:443. <public IP>%en0 [<public IP>]:80 <public IP> <link-local IPv6>/64 <public IP> \
             <public IP>"
        );
        let kept = "10.0.2.15, 192.168.1.2, fd00:a::2, 10.0.26100.1, core::machine, std::fmt, 127.0.0.1:22, \
                    224.0.0.251, 255.255.255.0, 2001:db8::1, ::1, 1.2.3, v6.12.0 and 10:20:30.456";
        assert_eq!(redact(&Private::default(), kept), kept);
    }

    #[test]
    fn a_word_and_its_colon_do_not_hide_a_public_address() {
        for (text, out) in [
            ("src:93.184.216.36", "src:<public IP>"),
            ("public:93.184.216.35:443, source:93.184.216.34.", "public:<public IP>:443, source:<public IP>."),
            ("remote:2600:1f18:1234::9 up", "remote:<public IP> up"),
            ("dead:2600:1f18:1234::9 face:93.184.216.33", "dead:<public IP> face:<public IP>"),
            ("eth0:93.184.216.34 addr::ffff:8.8.8.8", "eth0:<public IP> addr::ffff:<public IP>"),
            ("cafe:2600:1f18:1:2:3:4:5:6", "cafe:<public IP>"),
        ] {
            assert_eq!(redact(&Private::default(), text), out, "{text}");
        }
        let kept = "src:10.0.2.15, face:192.168.1.2, core::machine std::fmt Vec::add v93.184.216.34 \
                    fdab:2600::1 2001:db8:2600::1 source:1.2.3";
        assert_eq!(redact(&Private::default(), kept), kept);
    }

    #[test]
    fn mac_addresses_go_however_they_are_written() {
        for (text, out) in [
            ("at 0:1b:21:3a:5c:7e on en0", "at <MAC> on en0"),
            ("0-1B-21-3A-5C-7E", "<MAC>"),
            ("001b.213a.5c7e.", "<MAC>."),
            ("enx9c1ebf123456: link up, wlx9c1ebf123456", "enx<MAC>: link up, wlx<MAC>"),
            ("src:aa:bb:cc:dd:ee:ff eth0:aa:bb:cc:dd:ee:ff", "src:<MAC> eth0:<MAC>"),
            ("face:aa:bb:cc:dd:ee:ff", "face:<MAC>"),
            // Addresses of the Internet's and of a link, which are not MAC addresses with something before them.
            ("2600:1f18:1:2:3:4:5:6 fe80::1:2:3:4:5:6", "<public IP> <link-local IPv6>"),
        ] {
            assert_eq!(redact(&Private::default(), text), out, "{text}");
        }
        let kept = "12:34:56 10:20:30.456 [0:0:0:0] aa:bb:cc:dd:ee:ff:00:11 1:2:3:4:5:6:7 2026-01-02-030405 \
                    001b.213a.5c7e.0001 6.12.0 enx9c1ebf1234567 1-2:3-4:5-6";
        assert_eq!(redact(&Private::default(), kept), kept);
        let made_up = MadeUp { macs: vec![[0x00, 0x1b, 0x21, 0x3a, 0x5c, 0x0e]], serials: Vec::new() };
        let mut private = Private { made_up, ..Private::default() };
        let text = "0:1b:21:3a:5c:e 001b.213a.5c0e";
        let marked = "0:1b:21:3a:5c:e [made up] 001b.213a.5c0e [made up]";
        assert_eq!(redact(&private, text), marked);
        assert_eq!(redact(&private, marked), marked);
        private.hide_made_up = true;
        assert_eq!(redact(&private, text), "<made up> <made up>");
    }

    #[test]
    fn the_kernels_command_line_is_not_told() {
        let mut redactor = Redactor::new(&Private::default(), &[]);
        let options = "--cmdline console=ttyAMA0 root_password=Hunter2Secret -- --token=x --gpu";
        assert_eq!(redactor.options(options), "--cmdline <cmdline> --gpu");
        assert_eq!(
            redactor.text("Arguments: notvm --cmdline root_password=Hunter2Secret --cpus 2"),
            "Arguments: notvm --cmdline <cmdline> --cpus 2"
        );
    }

    #[test]
    fn a_path_under_home_is_cut_whatever_stands_before_it() {
        for (text, out) in [
            ("-I/Users/sam/MergerWithAcme/include", "-I~/<...>"),
            ("--sysroot=x/Users/sam/ClientList.xlsx", "--sysroot=x~/<...>.xlsx"),
            ("x/Users/sam/Library/Logs/notvm/a.txt", "x~/Library/Logs/notvm/a.txt"),
            ("in x/Users/sam", "in x~"),
            // A "~" that was in the text is left alone after a letter.
            ("a~/b", "a~/b"),
        ] {
            assert_eq!(redact(&private(), text), out, "{text}");
        }
    }

    #[test]
    fn a_path_takes_the_whole_of_a_name_with_a_colon_or_a_quote() {
        for (text, out) in [
            ("/Users/sam/Bob's taxes: 2026 audit.pdf", "~/<...>.pdf"),
            ("/Users/alice/Secret: plans for merger.pdf", "/Users/<someone>/<...>.pdf"),
            ("open /Users/alice/a \"b\" secrets.img", "open /Users/<someone>/<...>.img"),
            (r#"Problem: "/Users/alice/a \"b\" secrets.img": bad"#, r#"Problem: "/Users/<someone>/<...>.img": bad"#),
            (
                r#"{\"at\": \"/Users/alice/a \\\"b.img\", \"n\": 1}"#,
                r#"{\"at\": \"/Users/<someone>/<...>.img\", \"n\": 1}"#,
            ),
            ("\"/Users/alice/x.img\", \"n\": 1", "\"/Users/<someone>/<...>.img\", \"n\": 1"),
            (
                "/Users/alice/Secret: plans.img: No such file or directory (os error 2)",
                "/Users/<someone>/<...>.img: No such file or directory (os error 2)",
            ),
            ("~/a: b.img: Input/output error (os error 5)", "~/<...>.img: Input/output error (os error 5)"),
            ("/Users/alice/vm.toml: line 3: cpus", "/Users/<someone>/<...>.toml: line 3: cpus"),
            ("/Users/alice/Secret: missing plans.pdf", "/Users/<someone>/<...>.pdf"),
        ] {
            assert_eq!(redact(&private(), text), out, "{text}");
        }
    }

    #[test]
    fn made_up_identity_is_marked_or_hidden_and_typed_always_taken_out() {
        let mut private = Private {
            made_up: MadeUp {
                macs: vec![[0x00, 0x1b, 0x21, 0x3a, 0x5c, 0x7e]],
                serials: vec!["PF3K7RQ2".into(), "L1HF38S04LE".into()],
            },
            typed: vec!["MYSERIAL9".into(), "02:11:22:33:44:55".into()],
            ..Private::default()
        };
        let text = "PF3K7RQ2 L1HF38S04LE 00:1b:21:3a:5c:7e enx001b213a5c7e myserial9 02-11-22-33-44-55";
        let marked = "PF3K7RQ2 [made up] L1HF38S04LE [made up] 00:1b:21:3a:5c:7e [made up] \
                      enx001b213a5c7e [made up] <typed serial> <typed serial>";
        assert_eq!(redact(&private, text), marked);
        assert_eq!(redact(&private, marked), marked);
        private.hide_made_up = true;
        assert_eq!(redact(&private, text), "<made up> <made up> <made up> enx<made up> <typed serial> <typed serial>");
        // A serial number the user typed is theirs, even if it is also the one notvm makes up.
        private.typed.push("PF3K7RQ2".into());
        assert_eq!(redact(&private, "PF3K7RQ2"), "<typed serial>");
    }

    #[test]
    fn what_is_taken_out_is_counted_and_what_could_not_be_read_is_said() {
        let private = Private { unreadable: vec!["Wi-Fi names"], ..Private::default() };
        let mut redactor = Redactor::new(&private, &[]);
        redactor.text("aa:bb:cc:dd:ee:ff\naa:bb:cc:dd:ee:00 x@y.org\n");
        let account = redactor.account();
        assert!(account.contains("- MAC addresses: 2\n"), "{account}");
        assert!(account.contains("- email addresses: 1\n"), "{account}");
        assert!(account.contains("Could not be read, check by eye: Wi-Fi names."), "{account}");
    }
}
