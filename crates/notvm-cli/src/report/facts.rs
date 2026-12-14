//! What is read from the Mac: what a report says about it, and its owner's names and numbers, which are read only to be
//! taken out.

use super::redact::Private;
use std::ffi::{CStr, CString};
use std::io::Read;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

pub struct Facts {
    pub macos: String,
    pub build: String,
    pub model: String,
    pub chip: String,
    pub cores: u64,
    /// The performance and efficiency cores, on Apple silicon.
    pub performance: Option<u64>,
    pub efficiency: Option<u64>,
    /// In bytes.
    pub memory: u64,
    pub on_battery: bool,
    pub hypervisor: bool,
    pub in_a_vm: bool,
    /// Whether this program may use the hypervisor.
    pub signed: bool,
    /// The app this program is part of, if it is.
    pub app: Option<App>,
}

pub struct App {
    pub version: String,
    pub commit: Option<String>,
    /// The libraries it carries.
    pub libraries: Vec<String>,
}

impl Facts {
    pub fn gather() -> Facts {
        let text = |name| {
            let bytes = sysctl(name).unwrap_or_default();
            let text = String::from_utf8_lossy(&bytes).trim_end_matches('\0').trim().to_string();
            if text.is_empty() {
                "unknown".to_string()
            } else {
                text
            }
        };
        let number = |name| {
            let bytes = sysctl(name)?;
            match bytes.len() {
                4 => Some(u64::from(u32::from_ne_bytes(bytes.try_into().ok()?))),
                8 => Some(u64::from_ne_bytes(bytes.try_into().ok()?)),
                _ => None,
            }
        };
        let exe = std::env::current_exe().and_then(std::fs::canonicalize).ok();
        Facts {
            macos: text("kern.osproductversion"),
            build: text("kern.osversion"),
            model: text("hw.model"),
            chip: text("machdep.cpu.brand_string"),
            cores: number("hw.ncpu").unwrap_or(0),
            performance: number("hw.perflevel0.physicalcpu"),
            efficiency: number("hw.perflevel1.physicalcpu"),
            memory: number("hw.memsize").unwrap_or(0),
            on_battery: notvm_core::cores::on_battery(),
            hypervisor: number("kern.hv_support") == Some(1),
            in_a_vm: number("kern.hv_vmm_present") == Some(1),
            signed: exe.as_deref().is_some_and(signed),
            app: exe.as_deref().and_then(app_around),
        }
    }
}

fn sysctl(name: &str) -> Option<Vec<u8>> {
    let name = CString::new(name).ok()?;
    let mut length = 0;
    // SAFETY: asks only how long the value is.
    if unsafe { libc::sysctlbyname(name.as_ptr(), std::ptr::null_mut(), &mut length, std::ptr::null_mut(), 0) } != 0 {
        return None;
    }
    let mut value = vec![0u8; length];
    // SAFETY: `value` has room for `length` bytes.
    let done =
        unsafe { libc::sysctlbyname(name.as_ptr(), value.as_mut_ptr().cast(), &mut length, std::ptr::null_mut(), 0) };
    value.truncate(length);
    (done == 0).then_some(value)
}

/// Run a program of macOS's and take the last `most` bytes of what it prints, giving up after `patience`. The exit
/// code is None if it had to be stopped. None at all if it could not be started.
pub fn run(program: &str, args: &[&str], patience: Duration, most: usize) -> Option<(Option<i32>, Vec<u8>)> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut output = child.stdout.take()?;
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let mut chunk = vec![0; 64 << 10];
        while let Ok(length @ 1..) = output.read(&mut chunk) {
            if send.send(chunk[..length].to_vec()).is_err() {
                break;
            }
        }
    });
    let deadline = Instant::now() + patience;
    let mut taken = Vec::new();
    let done = loop {
        match receive.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(chunk) => {
                taken.extend(chunk);
                if taken.len() > 2 * most {
                    taken.drain(..taken.len() - most);
                }
            }
            Err(RecvTimeoutError::Disconnected) => break true,
            Err(RecvTimeoutError::Timeout) => break false,
        }
    };
    if !done {
        let _ = child.kill();
    }
    let status = child.wait().ok()?;
    taken.drain(..taken.len().saturating_sub(most));
    Some((if done && status.signal().is_none() { status.code() } else { None }, taken))
}

/// What a program prints, when it ends well.
fn printed(program: &str, args: &[&str]) -> Option<String> {
    let (code, out) = run(program, args, Duration::from_secs(10), 1 << 20)?;
    (code == Some(0)).then(|| String::from_utf8_lossy(&out).into_owned())
}

fn signed(program: &Path) -> bool {
    let program = program.to_string_lossy();
    printed("/usr/bin/codesign", &["-d", "--entitlements", "-", "--xml", &program])
        .is_some_and(|entitlements| entitlements.contains("com.apple.security.hypervisor"))
}

/// The app `program` is in, as its Contents/Helpers holds it.
fn app_around(program: &Path) -> Option<App> {
    let helpers = program.parent()?;
    let contents = helpers.parent()?;
    let app = contents.parent()?;
    if helpers.file_name()? != "Helpers" || contents.file_name()? != "Contents" || app.extension()? != "app" {
        return None;
    }
    let list = contents.join("Info.plist").to_string_lossy().into_owned();
    let value = |key| {
        let value = printed("/usr/bin/plutil", &["-extract", key, "raw", "-o", "-", &list])?;
        Some(value.trim().to_string()).filter(|v| !v.is_empty())
    };
    let mut libraries: Vec<String> = std::fs::read_dir(contents.join("Frameworks"))
        .map(|files| files.flatten().map(|file| file.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    libraries.sort();
    Some(App {
        version: value("CFBundleShortVersionString").unwrap_or_else(|| "unknown".into()),
        commit: value("NotvmCommit"),
        libraries,
    })
}

/// The login name, the full name and the home folder of the user running this.
fn account() -> (Option<String>, Option<String>, Option<String>) {
    let text = |pointer: *const libc::c_char| {
        // SAFETY: a field of the entry, a string if it is there.
        let text = (!pointer.is_null()).then(|| unsafe { CStr::from_ptr(pointer) }.to_string_lossy().into_owned());
        text.filter(|t| !t.is_empty())
    };
    // SAFETY: the entry is read at once, before anything else could ask for another.
    unsafe {
        let entry = libc::getpwuid(libc::getuid());
        match entry.as_ref() {
            Some(entry) => (text(entry.pw_name), text(entry.pw_gecos), text(entry.pw_dir)),
            None => (None, None, None),
        }
    }
}

fn host_name() -> Option<String> {
    let mut name = [0u8; 256];
    // SAFETY: room for as much as is asked for.
    let done = unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len() - 1) };
    let name = CStr::from_bytes_until_nul(&name).ok()?.to_string_lossy().into_owned();
    (done == 0 && !name.is_empty()).then_some(name)
}

/// The value of `key` in what `ioreg` prints: `"key" = "value"`.
fn registry_value(printed: &str, key: &str) -> Option<String> {
    let line = printed.lines().find(|line| line.trim_start().starts_with(&format!("\"{key}\"")))?;
    let value = line.split_once('=')?.1.trim().trim_matches('"');
    Some(value.to_string()).filter(|v| !v.is_empty())
}

/// The devices of the Wi-Fi adapters among the ports `networksetup` lists.
fn wifi_devices(ports: &str) -> Vec<&str> {
    let mut wifi = false;
    let mut devices = Vec::new();
    for line in ports.lines() {
        if let Some(port) = line.strip_prefix("Hardware Port: ") {
            wifi = port == "Wi-Fi" || port == "AirPort";
        } else if let Some(device) = line.strip_prefix("Device: ").filter(|_| wifi) {
            devices.push(device.trim());
        }
    }
    devices
}

/// The names in a list of preferred networks: one a line, each after a tab.
fn network_names(list: &str) -> impl Iterator<Item = String> + '_ {
    list.lines().filter_map(|line| line.strip_prefix('\t')).map(str::to_string).filter(|name| !name.is_empty())
}

/// The Wi-Fi networks this Mac has joined, by name.
fn wifi_names() -> Option<Vec<String>> {
    let networksetup = "/usr/sbin/networksetup";
    let ports = printed(networksetup, &["-listallhardwareports"])?;
    let mut names = Vec::new();
    for device in wifi_devices(&ports) {
        names.extend(network_names(&printed(networksetup, &["-listpreferredwirelessnetworks", device])?));
    }
    Some(names)
}

/// This Mac's and its user's names and numbers. What cannot be read is listed, for them to look for.
pub fn private() -> Private {
    let mut private = Private::default();
    let (user, full_name, home) = account();
    private.user = user;
    private.full_name = full_name;
    private.homes.extend(home);
    private.homes.extend(std::env::var("HOME").ok().filter(|home| !home.is_empty()));
    let real: Vec<String> = private
        .homes
        .iter()
        .filter_map(|home| Some(std::fs::canonicalize(home).ok()?.to_string_lossy().into_owned()))
        .collect();
    private.homes.extend(real);
    private.homes.sort();
    private.homes.dedup();
    if private.user.is_none() {
        private.unreadable.push("your user name");
    }

    if let Some(host) = host_name() {
        private.computer_names.extend(host.split('.').next().map(str::to_string));
        private.computer_names.push(host);
    }
    let scutil = |what| printed("/usr/sbin/scutil", &["--get", what]).map(|name| name.trim().to_string());
    match scutil("ComputerName") {
        Some(name) => private.computer_names.push(name),
        None => private.unreadable.push("this Mac's name"),
    }
    private.computer_names.extend(scutil("LocalHostName"));

    match printed("/usr/sbin/ioreg", &["-rd1", "-c", "IOPlatformExpertDevice"]) {
        Some(platform) => {
            private.mac_serial = registry_value(&platform, "IOPlatformSerialNumber");
            private.hardware_uuid = registry_value(&platform, "IOPlatformUUID");
        }
        None => private.unreadable.push("this Mac's serial number and hardware UUID"),
    }

    match wifi_names() {
        Some(names) => private.wifi_names = names,
        None => private.unreadable.push("Wi-Fi names"),
    }
    private
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_macos_prints_is_read() {
        let platform = "  {\n    \"IOPlatformUUID\" = \"ABC-123\"\n    \"IOPlatformSerialNumber\" = \"XYZ9\"\n  }\n";
        assert_eq!(registry_value(platform, "IOPlatformSerialNumber").as_deref(), Some("XYZ9"));
        assert_eq!(registry_value(platform, "IOPlatformUUID").as_deref(), Some("ABC-123"));
        assert_eq!(registry_value(platform, "model"), None);
        let ports = "Hardware Port: Ethernet\nDevice: en1\n\nHardware Port: Wi-Fi\nDevice: en0\nEthernet Address: x\n";
        assert_eq!(wifi_devices(ports), ["en0"]);
        let list = "Preferred networks on en0:\n\tCafe Net\n\t  spaced \n";
        assert_eq!(network_names(list).collect::<Vec<_>>(), ["Cafe Net", "  spaced "]);
    }

    #[test]
    fn a_program_that_takes_too_long_is_stopped_and_what_it_printed_kept() {
        let script = "echo begun; exec sleep 30";
        let started = Instant::now();
        let (code, out) = run("/bin/sh", &["-c", script], Duration::from_millis(500), 1 << 10).unwrap();
        assert!(started.elapsed() < Duration::from_secs(20));
        assert_eq!((code, out.as_slice()), (None, b"begun\n".as_slice()));
        let (code, out) = run("/bin/sh", &["-c", "printf 0123456789"], Duration::from_secs(10), 4).unwrap();
        assert_eq!((code, out.as_slice()), (Some(0), b"6789".as_slice()));
    }
}
