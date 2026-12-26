mod broker;
mod completions;
mod config;
mod confine;
mod control;
mod gdb;
mod guest;
mod img;
mod password;
mod privileges;
mod report;
mod scorecard;
mod setup;
mod shot;
mod snapshot;
mod ssh;
mod stealth;
mod stick;
mod supervisor;
mod suspend;
mod touch;

use notvm_core::boot;
use notvm_core::bus::Bus;
use notvm_core::fb::Framebuffer;
use notvm_core::machine::{Boot, Machine};
use notvm_core::mem::{self, GuestRam};
use notvm_core::smbios::Draw;
use notvm_devices::balloon;
use notvm_devices::chipset::Quiet;
use notvm_devices::e1000::E1000;
use notvm_devices::encrypted;
use notvm_devices::flash::Flash;
use notvm_devices::hda::Hda;
use notvm_devices::image::Image;
use notvm_devices::nvme::Nvme;
use notvm_devices::pci::PciFunction;
use notvm_devices::pci::{
    Ecam, MmioWindow, PciHost, ECAM_BASE, ECAM_SIZE, IO_BASE, IO_SIZE, MMIO64_BASE, MMIO64_SIZE, MMIO_BASE, MMIO_SIZE,
};
use notvm_devices::pl011::Pl011;
use notvm_devices::pl031::Pl031;
use notvm_devices::tpm::libtpms::Libtpms;
use notvm_devices::tpm::Tpm;
use notvm_devices::usb_camera::UsbCamera;
use notvm_devices::usb_display::UsbDisplay;
use notvm_devices::usb_fingerprint::{Finger, UsbFingerprint};
use notvm_devices::usb_net::UsbNet;
use notvm_devices::virtio_gpu::VirtioGpu;
use notvm_devices::virtiofs;
use notvm_devices::xhci::Xhci;
use notvm_hv::{ffi::*, Gic, Vm};
use notvm_net::dav::Dav;
use notvm_net::helper::{Helper, Pasteboard};
use notvm_net::nat::{HostAccess, Nat};
use notvm_net::printing::{Choice, Printing};
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

/// Whether the window is the one in front, for the gamepad: what is held on it stays with the Mac otherwise.
static FOCUSED: std::sync::LazyLock<Arc<AtomicBool>> = std::sync::LazyLock::new(|| Arc::new(AtomicBool::new(true)));

/// The machine, for the console's way of quitting, which is set up before there is one.
static RUNNING: std::sync::OnceLock<Arc<Machine>> = std::sync::OnceLock::new();

struct Args {
    kernel: String,
    initrd: Option<String>,
    cmdline: String,
    mem_mb: usize,
    cpus: u32,
    /// Whether `--cpus` and `--mem` were given, which a laptop profile's defaults must not override.
    cpus_given: bool,
    mem_given: bool,
    /// `--midr profile`: the guest's `MIDR_EL1` is the one of the laptop profile's processor, not an Apple core's.
    midr_profile: bool,
    disk: Option<String>,
    /// Run on a copy of the disk that is thrown away.
    disposable: bool,
    /// Throw away a suspended machine's saved state and start it afresh.
    discard_state: bool,
    /// Where the password of an encrypted disk comes from.
    password: password::From,
    firmware: Option<String>,
    nvram: Option<String>,
    tpm: bool,
    secure_boot: bool,
    net: bool,
    /// (host port, guest port) pairs forwarded to the guest.
    forwards: Vec<(u16, u16)>,
    /// Ports of the Mac's own loopback the guest may reach at the gateway.
    host_ports: Vec<u16>,
    /// The network has nothing beyond the Mac.
    host_only: bool,
    /// The directory of a network between machines, which takes the place of the usual network.
    vm_network: Option<String>,
    /// The Mac's interface (en0) whose network the guest is put on, through vmnet, in place of the usual network.
    bridge: Option<String>,
    usb: bool,
    /// The pointer is a tablet, which follows the Mac's, rather than a mouse that has to be captured.
    tablet: bool,
    /// The pointer is a touchpad, which is given the fingers on the Mac's trackpad and moves the guest's own.
    touchpad: bool,
    /// The network adapter is a USB one rather than the Intel card.
    usb_nic: bool,
    audio: bool,
    microphone: bool,
    /// Download and upload speed limits, in megabits a second.
    net_down: Option<u32>,
    net_up: Option<u32>,
    background: bool,
    /// Which of the Mac's cores the machine runs on, and whether it keeps to the efficiency ones on battery power.
    cores: notvm_core::cores::Cores,
    battery_saver: bool,
    camera: bool,
    /// A USB gamepad, fed from the Mac's game controller and `notvm ctl`.
    gamepad: bool,
    /// A folder of the Mac for the guest, and whether it may only be read.
    share: Option<(String, bool)>,
    /// The most the files of `--share` may add up to, in bytes: `--share-quota <MiB>`. No limit without it.
    share_quota: Option<u64>,
    /// The longest one file of `--share` may be made, in bytes: `--share-file-max <MiB>`, 0 for no limit.
    share_file_max: u64,
    /// A folder served to the guest over its network, and whether only to read.
    web_share: Option<(String, bool)>,
    /// The guest may share the Mac's clipboard and exchange files with it, with a script it gets from the gateway.
    helper: bool,
    /// The guest may print on the Mac's printers, offered to it as a network printer.
    printing: bool,
    /// The Mac's printer the guest's default printer prints on, or "default" for the Mac's own default one; without it
    /// the default printer saves PDFs on the Mac and opens them in Preview.
    print_on: Option<String>,
    /// Show each document the guest prints to the PDF printer in Preview. Off unless asked for: it is a guest's file
    /// handed to the Mac's PDF and image code.
    print_open: bool,
    /// The machine has a fingerprint reader (USB), whose finger is the Mac's Touch ID.
    fingerprint: bool,
    /// The reader's fingers come only from `notvm ctl <disk> finger`: Touch ID is never asked for.
    fingerprint_ctl_only: bool,
    /// A hidden machine is given no USB display adapter: its system draws on the firmware's screen.
    no_usb_display: bool,
    /// The firmware's tables name no serial console, as a laptop's do not, so systems put theirs on the screen.
    no_serial_console: bool,
    /// Give the guest the hypervisor's level (EL2), so that it can run machines of its own.
    nested: bool,
    /// The hardware clock shows the Mac's local time rather than UTC.
    local_clock: bool,
    /// The moment the hardware clock starts at, in seconds since 1970 in UTC, and whether it stays there.
    clock: Option<i64>,
    clock_frozen: Option<bool>,
    /// The guest may ask no time server the time.
    block_ntp: bool,
    /// Devices of the Mac to give the guest, by vendor and product ID.
    usb_devices: Vec<(u16, u16)>,
    /// Where to record the guest's network traffic.
    pcap: Option<String>,
    /// Image files to give the guest as USB drives.
    usb_images: Vec<String>,
    gpu: bool,
    /// Give memory the guest frees back to the Mac.
    balloon: bool,
    timings: bool,
    verbose: bool,
    screen: Option<(u32, u32)>,
    /// The dots per inch the screen says it has.
    dpi: Option<u32>,
    /// The frames a second the screen says it takes, rather than as many as the window's screen shows.
    refresh: Option<u32>,
    screenshot: Option<String>,
    window: bool,
    /// What the window is called, and whether it starts filling the screen.
    title: String,
    fullscreen: bool,
    /// Open in immersive mode, on the display of this name, with these host shortcuts.
    immersive: bool,
    immersive_display: Option<String>,
    fill_notch: bool,
    shortcuts: notvm_display::Shortcuts,
    /// Command is the guest's Control key, and Control its Super key.
    swap_command: bool,
    /// A Unix socket that the serial console is also reachable through.
    serial_socket: Option<String>,
    /// A serial device of the Mac's that the console is also on, and its speed.
    serial_device: Option<String>,
    serial_baud: Option<u32>,
    /// A second NVMe drive.
    second_disk: Option<String>,
    /// The keyboard layout set inside the guest, for typing text into it.
    guest_layout: notvm_display::Layout,
    unicode_input: bool,
    keys_by_character: bool,
    profile: notvm_core::smbios::HardwareProfile,
    /// With `--stealth`, what this machine's serial numbers and network are drawn from.
    stealth: Option<u64>,
    /// What a machine is shown that is its own without `--stealth`: made after the hidden hardware became the default
    /// (see `stealth::identity`). Always there with `--stealth`.
    own: Option<stealth::Own>,
    /// A port on 127.0.0.1 for GDB's remote protocol, and whether the processors wait for it before they start.
    gdb: Option<gdb::At>,
    gdb_wait: bool,
    /// Whether to sandbox the process, if `--sandbox` or `--no-sandbox` says; see `confine`.
    sandbox: Option<bool>,
    /// `--setup-screen` and `--no-setup-screen`: whether the setup screen is shown before the guest starts. Without
    /// either, it is when the machine has a window.
    setup_screen: Option<bool>,
    /// What the setup screen kept for this disk (`<disk>.setup`), and the settings before it was put on.
    setup_saved: setup::Saved,
    setup_base: notvm_core::setup::Settings,
}

/// What a machine that passes for an Arm laptop (`preset` in `--profile`) gets where nothing was asked for: the
/// laptop's number of processors and its memory, cut to what this Mac has, and SMBIOS's memory size follows the
/// machine's. A machine with no laptop is not touched.
fn laptop_defaults(a: &mut Args) {
    let Some(laptop) = a.profile.laptop else { return };
    if !a.cpus_given {
        let host = std::thread::available_parallelism().map_or(1, |n| n.get() as u32);
        a.cpus = laptop.default_cpus.min(host).clamp(1, boot::MAX_CPUS);
    }
    if !a.mem_given {
        let host_mib = sysctl_number("hw.memsize").map_or(8 << 10, |bytes| (bytes >> 20) as usize);
        a.mem_mb = (laptop.default_mem_mib as usize).min(host_mib / 2).max(128);
    }
    a.profile.ram_bytes = (a.mem_mb as u64) << 20;
}

fn sysctl_number(name: &str) -> Option<u64> {
    let out = std::process::Command::new("/usr/sbin/sysctl").args(["-n", name]).output().ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

/// Refuse a number of processors that this Mac or the machine's memory map has no room for. `host` is the most the
/// hypervisor gives one machine.
fn check_cpus(cpus: u32, host: u32) -> Result<(), String> {
    let most = host.min(boot::MAX_CPUS);
    if (1..=most).contains(&cpus) {
        return Ok(());
    }
    Err(format!("--cpus takes 1 to {most} on this Mac, not {cpus}"))
}

fn list_usb() -> ! {
    match notvm_devices::libusb::list() {
        Ok(lines) if lines.is_empty() => println!("no USB devices are plugged in"),
        Ok(lines) => lines.iter().for_each(|l| println!("{l}")),
        Err(e) => {
            eprintln!("notvm: {e}");
            std::process::exit(1);
        }
    }
    std::process::exit(0);
}

/// What to say when the clock of `--clock` can be put right over the network: a guest's time service would undo it.
fn clock_warning(a: &Args) -> Option<String> {
    let at = a.clock?;
    if !a.net || a.host_only {
        return None;
    }
    let date = notvm_core::date::format_rfc3339(at);
    Some(if a.bridge.is_some() || a.vm_network.is_some() {
        format!(
            "the clock starts at {date}, but the guest's network does not pass the NAT, which alone can drop time \
             servers: the guest may set its clock right"
        )
    } else if !a.block_ntp {
        format!(
            "the clock starts at {date}, but the guest can ask a time server and set it right: --block-ntp drops \
             what it sends them (or turn time sync off in the guest)"
        )
    } else {
        return None;
    })
}

/// Whether `--bridge` can go with the rest of what is asked for. The guest on the Mac's own network has its own address
/// there and meets the real router, so what the NAT is for (its gateway, its ports, its made-up router) has no place.
fn check_bridge(a: &Args) -> Result<(), String> {
    let Some(interface) = &a.bridge else { return Ok(()) };
    notvm_net::bridge::validate_name(interface).map_err(|e| format!("--bridge: {e}"))?;
    let gateway = "it is served at the NAT's gateway address, which a bridged guest does not have";
    let refused: [(bool, &str, String); 10] = [
        (!a.net, "--no-net", "--bridge is a network, which --no-net leaves out".into()),
        (a.vm_network.is_some(), "--vm-network", "both are a network in place of the usual one".into()),
        (a.host_only, "--host-only", "a bridged guest is on your network, with everything beyond it".into()),
        (
            !a.forwards.is_empty(),
            "--forward",
            "a bridged guest has an address of its own on your network: connect to that, there is no NAT to forward from".into(),
        ),
        (!a.host_ports.is_empty(), "--host-port", "it opens the Mac's ports at the NAT's gateway address, which a bridged guest does not have".into()),
        (a.web_share.is_some(), "--web-share", gateway.into()),
        (a.helper, "--helper", gateway.into()),
        (a.printing, "--printing", gateway.into()),
        (a.block_ntp, "--block-ntp", "a bridged guest's traffic does not pass the NAT that drops it".into()),
        (
            a.stealth.is_some(),
            "--stealth",
            "its network is a router and a LAN made up by the NAT, and a bridged guest meets the real ones".into(),
        ),
    ];
    match refused.into_iter().find(|(given, ..)| *given) {
        Some((_, option, why)) => Err(format!("--bridge cannot go with {option}: {why}")),
        None => Ok(()),
    }
}

/// Say which option was not understood. The line about it comes last, where the app looks for a reason.
fn refuse(option: &str) -> ! {
    eprintln!("{USAGE}");
    eprintln!("notvm: {option} is not an option, or what follows it is not something it takes");
    std::process::exit(2);
}

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}

fn yes_no(on: bool) -> &'static str {
    if on {
        "yes"
    } else {
        "no"
    }
}

/// The debug log's first line: what the machine is made of, with no name or path in it.
fn log_start(args: &Args) {
    notvm_core::debug!(
        "start",
        "notvm {}, cpus {}, memory {} MiB, screen {}, firmware {}, TPM {}, secure boot {}, network {}, USB {}, \
         audio {}, 3D {}, balloon {}, disposable {}, stealth {}, window {}, forwarded ports {}",
        env!("NOTVM_VERSION"),
        args.cpus,
        args.mem_mb,
        args.screen.map_or("none".to_string(), |(width, height)| format!("{width}x{height}")),
        yes_no(args.firmware.is_some()),
        yes_no(args.firmware.is_some() && args.tpm),
        yes_no(args.secure_boot),
        match (args.net, args.usb_nic) {
            (false, _) => "none",
            (true, true) => "usb",
            (true, false) => "intel",
        },
        yes_no(args.usb),
        yes_no(args.audio),
        yes_no(args.gpu),
        yes_no(args.balloon),
        yes_no(args.disposable),
        yes_no(args.stealth.is_some()),
        yes_no(args.window),
        args.forwards.len(),
    );
}

const USAGE: &str = "usage: notvm --kernel <Image> [--initrd <file>] [--cmdline <str>] [--mem <MiB>] [--cpus <n>] [--disk <raw, .ndisk or .nenc image> [--disposable] [--discard-state] [--password-stdin | --password-keychain <account>]] [--second-disk <raw or .ndisk image>] [--firmware <edk2.fd> [--nvram <file>] [--no-tpm] [--secure-boot]] [--no-net] [--nested] [--local-clock] [--clock <RFC 3339 date> [--clock-run running|frozen]] [--block-ntp] [--no-serial-console] [--serial-socket <path>] [--serial-device </dev/cu.name> [--serial-baud <rate>]] [--no-usb-display] [--fingerprint [--fingerprint-ctl-only]] [--net-down <Mbit/s>] [--net-up <Mbit/s>] [--background] [--cores any|performance|efficiency] [--battery-saver] [--gdb <port or socket path> [--gdb-wait]] [--nic intel|usb] [--pointer tablet|mouse|touchpad] [--guest-layout us|gb|de|fr|fr-windows|es|es-windows|jp] [--unicode-input ctrl-shift-u|off] [--forward <host port>:<guest port>]... [--host-port <port>]... [--host-only] [--vm-network <directory>] [--bridge <interface>] [--pcap <file>] [--no-usb] [--no-audio] [--microphone] [--camera] [--gamepad] [--share DIR | --share-ro DIR [--share-quota <MiB>] [--share-file-max <MiB>]] [--web-share DIR | --web-share-ro DIR] [--helper] [--printing [--print-on <printer>|default] [--print-open]] [--usb <vendor>:<product>|list]... [--usb-image <file>]... [--gpu] [--balloon] [--screen <W>x<H> [--dpi <n>]] [--refresh <50-120>] [--screenshot <file.png>] [--window [--title <name>] [--fullscreen] [--immersive] [--immersive-display <name>] [--fill-notch] [--shortcuts immersive=ctrl+option+return,pause=ctrl+option+p,shutdown=ctrl+option+q] [--command-as-control] [--keys-by-character]] [--timings] [--verbose] [--mac aa:bb:cc:dd:ee:ff] [--profile <file>] [--midr apple|profile] [--stealth] [--sandbox | --no-sandbox] [--setup-screen | --no-setup-screen]
       notvm run <machine file> [options]   or   notvm run <name of a machine in the app>
       notvm snapshot <disk> save|restore|delete|duplicate|fork|list|tree …
       notvm img create|convert|import|info|grow|passwd ...
       notvm ps
       notvm completions zsh|bash|fish
       notvm report [<machine or disk>] [options]
       notvm ssh [<user>@]<machine> [-- <ssh arguments>]
       notvm scorecard --ssh <user>@<host>[:<port>] | <disk> --user <name> [options]
       notvm guest x86-setup --ssh <user>@<host>[:<port>] | <disk> --user <name> [--engine box64|fex] [--yes]
       notvm --version
       notvm --help   or   notvm <command> --help
       notvm ctl <disk> status|shutdown|stop|pause|resume|fork|attach|detach|record|resize|forward|replug|pressure|log|type|key|move|click|screenshot …";

/// The address of the USB adapter. The profile's default is one of Intel's, which a TP-Link adapter would not have.
fn usb_mac(configured: [u8; 6]) -> [u8; 6] {
    match configured {
        [0x00, 0x1b, 0x21, a, b, c] => [0x50, 0xc7, 0xbf, a, b, c],
        other => other,
    }
}

/// Bind a Unix socket that no one else can connect to from the moment it exists: the file is made under a mask that
/// takes every right from the group and others, rather than made open and closed afterwards.
fn bind_private(path: &str) -> std::io::Result<std::os::unix::net::UnixListener> {
    // SAFETY: sets the mask of new files and puts it back; no other thread is making a file for this socket.
    let before = unsafe { libc::umask(0o077) };
    let bound = std::os::unix::net::UnixListener::bind(path);
    // SAFETY: as above.
    unsafe { libc::umask(before) };
    bound
}

/// Make the serial console reachable through a Unix socket at `path` as well: what the guest prints goes to every
/// program attached, and what they send is typed into it.
fn serial_socket(path: &str, uart: Arc<Mutex<Pl011>>) -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    // A socket left by an earlier run is replaced; anything else at that path is left alone.
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if !meta.file_type().is_socket() {
            return Err(format!("--serial-socket: {path} is there already and is not a socket").into());
        }
        std::fs::remove_file(path)?;
    }
    let listener = bind_private(path).map_err(|e| format!("--serial-socket {path}: {e}"))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    let clients = Arc::new(Mutex::new(Vec::new()));
    uart.lock().unwrap().share(clients.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            // A program that stops reading is let go rather than holding the console up.
            let _ = stream.set_write_timeout(Some(std::time::Duration::from_millis(100)));
            let Ok(mut reader) = stream.try_clone() else { continue };
            clients.lock().unwrap().push(stream);
            let uart = uart.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 256];
                while let Ok(n @ 1..) = reader.read(&mut buf) {
                    let mut uart = uart.lock().unwrap();
                    for &b in &buf[..n] {
                        uart.push_rx(b);
                    }
                }
            });
        }
    });
    Ok(())
}

/// Put the serial console on the serial device at `path` as well, at `baud`.
fn serial_device(path: &str, baud: u32, uart: Arc<Mutex<Pl011>>) -> std::io::Result<()> {
    let line = notvm_devices::serial_line::open(path.as_ref(), baud)?;
    let typed = uart.clone();
    let output = notvm_devices::serial_line::connect(line, move |bytes| {
        let mut uart = typed.lock().unwrap();
        bytes.iter().for_each(|&b| uart.push_rx(b));
    })?;
    uart.lock().unwrap().share_line(output);
    Ok(())
}

/// The guest's clock stands still while the Mac sleeps, so afterwards it is behind. When the Mac has slept, pull the
/// network cable out for a moment and put it back, as a laptop's network goes and comes back when it wakes: a time
/// service in the guest that watches the link (systemd-timesyncd) then asks its server again. A guest without one, or
/// that cannot reach its server, needs the helper script's `clock` service, which goes by the real-time clock.
fn replug_after_sleep(cable: notvm_devices::e1000::Cable) {
    let clock = |id| {
        let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        // SAFETY: reads a clock into `t`.
        unsafe { libc::clock_gettime(id, &mut t) };
        std::time::Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
    };
    // How long the Mac has slept since it started: the clock that counts sleep less the one that does not.
    let asleep = move || clock(libc::CLOCK_MONOTONIC).saturating_sub(clock(libc::CLOCK_UPTIME_RAW));
    std::thread::spawn(move || {
        let mut before = asleep();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            let now = asleep();
            if now.saturating_sub(before) > std::time::Duration::from_secs(30) {
                cable.replug();
            }
            before = now;
        }
    });
}

/// Whether `--nested` can be done: the Mac has to offer the hypervisor's level (`supported`); the debugger reads only
/// the registers of the guest's own level, so it cannot go with it; and nor can the UEFI firmware, which at EL2 never
/// gets its timer's interrupt from the hypervisor and stops at its boot menu.
fn check_nested(supported: bool, gdb: bool, firmware: bool) -> Result<(), String> {
    if !supported {
        return Err(
            "--nested: this Mac cannot give a machine nested virtualization, which needs an Apple M3 or newer \
                    and macOS 15 or later"
                .into(),
        );
    }
    if gdb {
        return Err("--nested and --gdb cannot go together: the debugger does not know the hypervisor's level".into());
    }
    if firmware {
        return Err("--nested needs --kernel (and --initrd): the UEFI firmware does not start at EL2 under this \
                    hypervisor"
            .into());
    }
    Ok(())
}

/// The serial number of a second drive of the same make: bought together, so the same but for the last digits.
fn second_serial(first: &str) -> String {
    // The last run of digits, before any letters that end the number.
    let letters = first.chars().rev().take_while(|c| !c.is_ascii_digit()).count();
    let (rest, suffix) = first.split_at(first.len() - letters);
    let digits = rest.chars().rev().take_while(char::is_ascii_digit).count().min(4);
    let (stem, tail) = rest.split_at(rest.len() - digits);
    match tail.parse::<u32>() {
        Ok(n) => format!("{stem}{:0digits$}{suffix}", (n + 7) % 10u32.pow(digits as u32)),
        Err(_) => format!("{first}2"),
    }
}

/// `text` as it may stand in a URL's path.
fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Before anything is opened for writing: no other program's disk image is to be attached as a raw disk.
fn check_disks(args: &Args) -> std::io::Result<()> {
    // A `.ndisk` or `.nenc` is read by its own header, which turns down anything else.
    let disks = args.disk.iter().chain(&args.second_disk).map(std::path::Path::new);
    for disk in disks.filter(|disk| !notvm_devices::image::is_cow(disk) && !encrypted::is_encrypted(disk)) {
        notvm_devices::import::refuse_packed(disk)?;
    }
    Ok(())
}

/// The last half of a network address made from `of` (FNV-1a).
fn address_of(of: &str) -> [u8; 3] {
    let hash = of.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    let [.., a, b, c] = hash.to_be_bytes();
    [a, b, c]
}

/// Open the forwarded ports into the guest.
fn forward(nat: &Nat, forwards: &[(u16, u16)]) {
    for &(from, to) in forwards {
        // Not fatal: the usual cause is a second VM, which should still start.
        if let Err(e) = nat.forward(from, to) {
            eprintln!("notvm: cannot forward port {from}: {e}");
        }
    }
}

/// Put the adapter's network on the Mac's own network through `link`, held to the speeds asked for and recorded if
/// `--pcap` says so. What the NAT would serve is not set up: `check_bridge` has refused everything that needs it.
fn put_on_bridge(nat: &Nat, link: &Arc<dyn notvm_net::bridge::Link>, args: &Args, mac: [u8; 6]) -> Result<(), String> {
    nat.limit(args.net_down, args.net_up);
    if let Some(path) = &args.pcap {
        capture(nat, path)?;
    }
    nat.bridge(link.clone());
    // What scripts look for to find the guest on the network (scripts/lab-vm.sh bridge-ip).
    eprintln!(
        "notvm: the guest is on {} with the MAC {}",
        args.bridge.as_deref().unwrap_or("the bridge"),
        mac.map(|b| format!("{b:02x}")).join(":")
    );
    Ok(())
}

/// Record the guest's network traffic in the pcap file at `path`.
fn capture(nat: &Nat, path: &str) -> Result<(), String> {
    nat.capture(notvm_net::pcap::Pcap::open(path.as_ref()).map_err(|e| format!("{path}: {e}"))?);
    Ok(())
}

fn parse_forward(s: &str) -> Option<(u16, u16)> {
    let (host, guest) = s.split_once(':')?;
    Some((host.parse().ok().filter(|&p| p != 0)?, guest.parse().ok().filter(|&p| p != 0)?))
}

fn parse_args(arguments: Vec<String>) -> Args {
    let mut a = Args {
        kernel: String::new(),
        initrd: None,
        cmdline: "console=ttyAMA0 earlycon=pl011,0x201000000".into(),
        mem_mb: 2048,
        cpus: 1,
        cpus_given: false,
        mem_given: false,
        midr_profile: false,
        disk: None,
        disposable: false,
        discard_state: false,
        password: password::From::default(),
        firmware: None,
        nvram: None,
        tpm: true,
        secure_boot: false,
        net: true,
        forwards: Vec::new(),
        host_ports: Vec::new(),
        host_only: false,
        vm_network: None,
        bridge: None,
        usb: true,
        tablet: true,
        touchpad: false,
        usb_nic: false,
        audio: true,
        microphone: false,
        net_down: None,
        net_up: None,
        background: false,
        cores: notvm_core::cores::Cores::Any,
        battery_saver: false,
        camera: false,
        gamepad: false,
        share: None,
        share_quota: None,
        share_file_max: virtiofs::FILE_MAX,
        web_share: None,
        helper: false,
        printing: false,
        print_on: None,
        print_open: false,
        nested: false,
        local_clock: false,
        clock: None,
        clock_frozen: None,
        block_ntp: false,
        no_serial_console: false,
        fingerprint: false,
        fingerprint_ctl_only: false,
        no_usb_display: false,
        usb_devices: Vec::new(),
        usb_images: Vec::new(),
        pcap: None,
        gpu: false,
        balloon: false,
        timings: false,
        verbose: false,
        screen: None,
        dpi: None,
        refresh: None,
        screenshot: None,
        window: false,
        title: "notvm".into(),
        fullscreen: false,
        immersive: false,
        immersive_display: None,
        fill_notch: false,
        shortcuts: notvm_display::Shortcuts::default(),
        swap_command: false,
        serial_socket: None,
        serial_device: None,
        serial_baud: None,
        second_disk: None,
        guest_layout: notvm_display::Layout::default(),
        unicode_input: false,
        keys_by_character: false,
        profile: notvm_core::smbios::HardwareProfile::default(),
        stealth: None,
        own: None,
        gdb: None,
        gdb_wait: false,
        sandbox: None,
        setup_screen: None,
        setup_saved: setup::Saved::default(),
        setup_base: notvm_core::setup::Settings::default(),
    };
    // Known before the rest is read, so that what `--profile` and `--mac` say goes over the machine's own identity.
    let stealthy = arguments.iter().any(|a| a == "--stealth");
    let disk = arguments.iter().rposition(|a| a == "--disk").and_then(|at| arguments.get(at + 1));
    a.own = stealth::identity(disk.map(std::path::Path::new), stealthy).unwrap_or_else(|e| {
        eprintln!("notvm: cannot keep this machine's identity: {e}");
        std::process::exit(1)
    });
    if let Some(own) = a.own {
        a.profile.personalize(own.seed);
        a.profile.set_hardware(own.hardware);
        a.stealth = stealthy.then_some(own.seed);
    }
    let mut it = arguments.into_iter();
    while let Some(k) = it.next() {
        let mut val = || it.next().unwrap_or_else(|| refuse(&k));
        match k.as_str() {
            "--kernel" => a.kernel = val(),
            "--initrd" => a.initrd = Some(val()),
            "--cmdline" => a.cmdline = val(),
            "--mem" => {
                a.mem_mb = val().parse().unwrap_or_else(|_| refuse(&k));
                a.mem_given = true;
            }
            "--disk" => a.disk = Some(val()),
            "--disposable" => a.disposable = true,
            "--discard-state" => a.discard_state = true,
            "--firmware" => a.firmware = Some(val()),
            "--nvram" => a.nvram = Some(val()),
            "--no-tpm" => a.tpm = false,
            "--secure-boot" => a.secure_boot = true,
            "--no-net" => a.net = false,
            "--nic" => match val().as_str() {
                "intel" => a.usb_nic = false,
                "usb" => a.usb_nic = true,
                _ => refuse(&k),
            },
            "--pointer" => match val().as_str() {
                "tablet" => (a.tablet, a.touchpad) = (true, false),
                "mouse" => (a.tablet, a.touchpad) = (false, false),
                "touchpad" => (a.tablet, a.touchpad) = (false, true),
                _ => refuse(&k),
            },
            "--forward" => a.forwards.push(parse_forward(&val()).unwrap_or_else(|| refuse(&k))),
            "--host-port" => a.host_ports.push(val().parse().ok().filter(|&p| p != 0).unwrap_or_else(|| refuse(&k))),
            "--host-only" => a.host_only = true,
            "--vm-network" => a.vm_network = Some(val()),
            "--bridge" => a.bridge = Some(val()),
            "--gpu" => a.gpu = true,
            "--balloon" => a.balloon = true,
            "--no-usb" => a.usb = false,
            "--no-audio" => a.audio = false,
            "--microphone" => a.microphone = true,
            "--background" => a.background = true,
            "--cores" => a.cores = notvm_core::cores::Cores::parse(&val()).unwrap_or_else(|| refuse(&k)),
            "--battery-saver" => a.battery_saver = true,
            "--net-down" => a.net_down = Some(val().parse().unwrap_or_else(|_| refuse(&k))),
            "--net-up" => a.net_up = Some(val().parse().unwrap_or_else(|_| refuse(&k))),
            "--camera" => a.camera = true,
            "--share" => a.share = Some((val(), false)),
            "--share-ro" => a.share = Some((val(), true)),
            "--share-quota" => a.share_quota = Some(mebibytes(&val()).unwrap_or_else(|| refuse(&k))),
            "--share-file-max" => {
                a.share_file_max = mebibytes(&val()).map_or_else(|| refuse(&k), |v| if v == 0 { u64::MAX } else { v })
            }
            "--no-usb-display" => a.no_usb_display = true,
            "--fingerprint" => a.fingerprint = true,
            "--fingerprint-ctl-only" => (a.fingerprint, a.fingerprint_ctl_only) = (true, true),
            "--no-serial-console" => a.no_serial_console = true,
            "--nested" => a.nested = true,
            "--local-clock" => a.local_clock = true,
            "--clock" => {
                a.clock = Some(notvm_core::date::parse_rfc3339(&val()).unwrap_or_else(|e| {
                    eprintln!("notvm: --clock: {e}");
                    std::process::exit(2)
                }))
            }
            "--clock-run" => match val().as_str() {
                "running" => a.clock_frozen = Some(false),
                "frozen" => a.clock_frozen = Some(true),
                _ => refuse(&k),
            },
            "--block-ntp" => a.block_ntp = true,
            "--helper" => a.helper = true,
            "--printing" => a.printing = true,
            "--print-on" => a.print_on = Some(val()),
            "--print-open" => a.print_open = true,
            "--web-share" => a.web_share = Some((val(), false)),
            "--web-share-ro" => a.web_share = Some((val(), true)),
            "--usb" => match val().as_str() {
                "list" => list_usb(),
                id => a.usb_devices.push(notvm_devices::libusb::parse_id(id).unwrap_or_else(|| refuse(&k))),
            },
            "--usb-image" => a.usb_images.push(val()),
            "--pcap" => a.pcap = Some(val()),
            "--timings" => a.timings = true,
            "--verbose" => a.verbose = true,
            "--dpi" => {
                a.dpi = Some(val().parse().unwrap_or_else(|_| {
                    eprintln!("notvm: --dpi needs a number");
                    std::process::exit(2);
                }))
            }
            "--refresh" => {
                a.refresh = Some(val().parse().ok().filter(|hz| (50..=120).contains(hz)).unwrap_or_else(|| {
                    eprintln!("notvm: --refresh needs a rate from 50 to 120");
                    std::process::exit(2);
                }))
            }
            "--screen" => {
                let v = val();
                let size = v.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
                a.screen = Some(
                    size.filter(|&(w, h)| (320..=4096).contains(&w) && (200..=2160).contains(&h))
                        .unwrap_or_else(|| refuse(&k)),
                );
            }
            "--screenshot" => a.screenshot = Some(val()),
            "--window" => a.window = true,
            "--title" => a.title = val(),
            "--fullscreen" => a.fullscreen = true,
            "--immersive" => a.immersive = true,
            "--immersive-display" => a.immersive_display = Some(val()),
            "--fill-notch" => a.fill_notch = true,
            "--command-as-control" => a.swap_command = true,
            "--serial-socket" => a.serial_socket = Some(val()),
            "--serial-device" => a.serial_device = Some(val()),
            "--serial-baud" => {
                a.serial_baud = Some(val().parse().ok().filter(|&b| b != 0).unwrap_or_else(|| refuse(&k)));
            }
            "--second-disk" => a.second_disk = Some(val()),
            "--gamepad" => a.gamepad = true,
            "--password-stdin" => a.password = password::From::Stdin,
            "--password-keychain" => a.password = password::From::Keychain(val()),
            "--shortcuts" => {
                a.shortcuts = notvm_display::Shortcuts::parse(&val()).unwrap_or_else(|e| {
                    eprintln!("notvm: {e}");
                    std::process::exit(2)
                });
            }
            "--guest-layout" => {
                a.guest_layout = notvm_display::Layout::parse(&val()).unwrap_or_else(|e| {
                    eprintln!("notvm: {e}");
                    std::process::exit(2)
                });
            }
            "--unicode-input" => match val().as_str() {
                "ctrl-shift-u" => a.unicode_input = true,
                "off" => a.unicode_input = false,
                _ => refuse(&k),
            },
            "--keys-by-character" => a.keys_by_character = true,
            "--mac" => {
                let parts: Vec<u8> = val().split(':').filter_map(|h| u8::from_str_radix(h, 16).ok()).collect();
                a.profile.nic_mac = parts.try_into().unwrap_or_else(|_| refuse(&k));
            }
            // Read above.
            "--stealth" => {}
            "--profile" => {
                let path = val();
                let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
                    eprintln!("notvm: cannot read {path}: {e}");
                    std::process::exit(2)
                });
                if let Err(e) = a.profile.apply_overrides(&text) {
                    eprintln!("notvm: {path}: {e}");
                    std::process::exit(2);
                }
            }
            "--cpus" => {
                a.cpus = val().parse().unwrap_or_else(|_| refuse(&k));
                a.cpus_given = true;
            }
            "--midr" => match val().as_str() {
                "profile" => a.midr_profile = true,
                "apple" => a.midr_profile = false,
                _ => refuse(&k),
            },
            "--gdb" => a.gdb = Some(gdb::At::parse(&val()).unwrap_or_else(|| refuse(&k))),
            "--gdb-wait" => a.gdb_wait = true,
            "--sandbox" => a.sandbox = Some(true),
            "--no-sandbox" => a.sandbox = Some(false),
            "--setup-screen" => a.setup_screen = Some(true),
            "--no-setup-screen" => a.setup_screen = Some(false),
            _ => refuse(&k),
        }
    }
    laptop_defaults(&mut a);
    if a.stealth.is_some() {
        // Each of these is a device that says what it is. The display adapter is let through when it is asked for:
        // 3D needs it, and it cannot be disguised, so the one line below says so.
        if let Some(flag) = stealth::refused(a.share.is_some(), a.balloon) {
            eprintln!("notvm: --stealth cannot go with {flag}, which a guest sees is virtual");
            std::process::exit(2);
        }
        if a.gpu {
            eprintln!("{}", stealth::GPU_NOTICE);
        }
        // A laptop's network is not a desktop card from 2002.
        a.usb_nic = a.usb;
    }
    // What the setup screen kept for this disk comes after the command line and the app.
    a.setup_base = setup::settings_of(&a);
    if let Some(disk) = a.disk.clone() {
        a.setup_saved = setup::load(&disk);
        let saved = a.setup_saved.clone();
        saved.apply(&mut a);
    }
    if a.fingerprint && !a.usb {
        eprintln!("notvm: --fingerprint is a USB device, which --no-usb leaves no place for");
        usage();
    }
    if a.gamepad && !a.usb {
        eprintln!("notvm: --gamepad is a USB device, which --no-usb leaves no place for");
        usage();
    }
    if a.touchpad && !a.usb {
        eprintln!("notvm: --pointer touchpad is a USB device, which --no-usb leaves no place for");
        usage();
    }
    if a.touchpad && a.stealth.is_some() {
        eprintln!("notvm: --stealth cannot go with --pointer touchpad, which a guest sees is virtual");
        std::process::exit(2);
    }
    if a.gamepad && a.stealth.is_some() {
        eprintln!("notvm: --stealth cannot go with --gamepad, which a guest sees is virtual");
        std::process::exit(2);
    }
    if a.usb_nic && !a.usb {
        eprintln!("notvm: --nic usb needs the USB controller, which --no-usb takes away");
        usage();
    }
    if a.host_only && !a.net {
        eprintln!("notvm: --host-only is a kind of network, which --no-net leaves out");
        usage();
    }
    if let Err(e) = check_bridge(&a) {
        eprintln!("notvm: {e}");
        std::process::exit(2);
    }
    if a.vm_network.is_some() {
        // All of these are the usual network's, which this one is in place of.
        let usual = [
            (!a.net, "--no-net"),
            (a.host_only, "--host-only"),
            (!a.forwards.is_empty(), "--forward"),
            (!a.host_ports.is_empty(), "--host-port"),
            (a.web_share.is_some(), "--web-share"),
            (a.helper, "--helper"),
            (a.printing, "--printing"),
            (a.net_down.is_some(), "--net-down"),
            (a.net_up.is_some(), "--net-up"),
            (a.block_ntp, "--block-ntp"),
        ];
        if let Some((_, option)) = usual.iter().find(|(given, _)| *given) {
            eprintln!("notvm: --vm-network cannot go with {option}");
            std::process::exit(2);
        }
    }
    if a.vm_network.is_some() || a.bridge.is_some() {
        // Every machine is made with the same address, and two on one network cannot be told apart. One made from
        // the disk stays the same from start to start, which a router's lease for a bridged guest wants too.
        if a.profile.nic_mac == notvm_core::smbios::HardwareProfile::default().nic_mac {
            let of = a.disk.as_ref().and_then(|d| std::fs::canonicalize(d).ok());
            let of = of.map_or_else(|| std::process::id().to_string(), |p| p.to_string_lossy().into_owned());
            a.profile.nic_mac[3..].copy_from_slice(&address_of(&of));
        }
    }
    if a.clock_frozen.is_some() && a.clock.is_none() {
        eprintln!("notvm: --clock-run says how the clock of --clock goes, which is not given");
        usage();
    }
    if let Some(warning) = clock_warning(&a) {
        eprintln!("notvm: {warning}");
    }
    if let Some(at) = a.clock {
        // No firmware is released after the day the machine is started on.
        if let Some(earlier) = notvm_core::date::firmware_date_before(&a.profile.bios_date, at) {
            a.profile.bios_date = earlier;
        }
    }
    if a.serial_baud.is_some() && a.serial_device.is_none() {
        eprintln!("notvm: --serial-baud is the speed of --serial-device, which is not given");
        usage();
    }
    if a.screenshot.is_some() || a.window || a.gpu {
        a.screen.get_or_insert((1920, 1200));
    }
    if a.refresh.is_some() && !a.gpu {
        eprintln!("notvm: --refresh is the rate of the screen --gpu gives, which is not given");
        usage();
    }
    if (a.share_quota.is_some() || a.share_file_max != virtiofs::FILE_MAX) && a.share.is_none() {
        eprintln!(
            "notvm: --share-quota and --share-file-max limit what the guest writes into --share, which is not given"
        );
        usage();
    }
    if a.print_open && !a.printing {
        eprintln!("notvm: --print-open goes with --printing");
        usage();
    }
    if a.gdb_wait && a.gdb.is_none() {
        eprintln!("notvm: --gdb-wait goes with --gdb <port or socket path>");
        usage();
    }
    if a.kernel.is_empty() && a.firmware.is_none() || a.disposable && a.disk.is_none() {
        usage();
    }
    a
}

/// Puts the host terminal in raw mode so keystrokes reach the guest; restores it on drop/exit.
static SAVED_TERMIOS: Mutex<Option<libc::termios>> = Mutex::new(None);

fn raw_mode() {
    unsafe {
        let mut t: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(0, &mut t) != 0 {
            return; // not a tty
        }
        *SAVED_TERMIOS.lock().unwrap() = Some(t);
        libc::cfmakeraw(&mut t);
        t.c_oflag |= libc::OPOST; // keep \n -> \r\n on output
        libc::tcsetattr(0, libc::TCSANOW, &t);
    }
}

/// The TPM, with its state beside the disk (`<disk>.tpm`). None, with a note, where libtpms is not installed.
fn open_tpm(args: &Args) -> Result<Option<Tpm>, Box<dyn std::error::Error>> {
    let file = args.disk.as_ref().map(|d| format!("{d}.tpm").into());
    match Libtpms::open(file, !args.disposable) {
        Ok(engine) => Ok(Some(Tpm::new(boot::TPM_BASE, Box::new(engine)))),
        Err(e) if e.contains("not installed") => {
            eprintln!("[notvm] no TPM: {e}");
            Ok(None)
        }
        Err(e) => Err(e.into()),
    }
}

/// The flash holding the UEFI variables. It is kept in `--nvram`, by default beside the disk, so that boot entries
/// and keys survive a power cycle. A disposable VM starts from that file and leaves it alone.
fn nvram_flash(args: &Args) -> Result<Flash, Box<dyn std::error::Error>> {
    let path = args.nvram.clone().or_else(|| args.disk.as_ref().map(|d| format!("{d}.nvram")));
    use std::os::unix::fs::OpenOptionsExt;
    // A new file is the user's alone: what the guest keeps in it is not for others. One that is there keeps its mode.
    let open =
        |p: &str, create: bool| std::fs::File::options().read(true).write(true).create(create).mode(0o600).open(p);
    let file = match &path {
        Some(p) if args.disposable => {
            let copy = format!("{p}.disposable-{}", std::process::id());
            if std::path::Path::new(p).exists() {
                std::fs::copy(p, &copy)?;
            }
            let file = open(&copy, true)?;
            std::fs::remove_file(&copy)?;
            Some(file)
        }
        Some(p) => Some(open(p, true).map_err(|e| format!("{p}: {e}"))?),
        None => None,
    };
    // What the setup screen set for the boot order, a one-time boot device and Secure Boot being off goes into the
    // variables before the firmware reads them.
    if let Some(file) = &file {
        match setup::patch_nvram(file, &args.setup_saved) {
            Ok(done) => notvm_core::debug!("setup", "the firmware's variables: {done:?}"),
            Err(e) => eprintln!("notvm: cannot put the setup screen's settings into the firmware's variables: {e}"),
        }
        // A one-time device is for one start.
        if args.setup_saved.boot_once.is_some() {
            if let Some(disk) = &args.disk {
                setup::forget_boot_once(disk);
            }
        }
    }
    let mem = GuestRam::new(boot::NVRAM_BASE, boot::NVRAM_SIZE as usize);
    let (host, ipa, size) = (mem.host_ptr() as usize, mem.base, mem.size);
    let map = move |readable: bool| {
        // `Vm` is a handle to this process's only VM; it must not be dropped here.
        let vm = std::mem::ManuallyDrop::new(Vm);
        let done = if readable {
            // SAFETY: the flash owns `mem` for as long as it can be mapped, which is the life of the process.
            unsafe { vm.map(host as *mut u8, ipa, size, HV_MEMORY_READ | HV_MEMORY_EXEC) }
        } else {
            vm.unmap(ipa, size)
        };
        done.expect("remapping the variable flash");
    };
    Ok(Flash::new(mem, file, Box::new(map))?)
}

/// Called on every way out of the process, so it also finishes a recording, which could not be played otherwise.
fn restore_terminal() {
    notvm_display::record::finish();
    if let Some(t) = SAVED_TERMIOS.lock().unwrap().as_ref() {
        unsafe { libc::tcsetattr(0, libc::TCSANOW, t) };
    }
}

fn main() {
    if let Err(e) = run() {
        // As every other complaint is written, which is how the app finds it among the console's lines.
        eprintln!("notvm: {e}");
        std::process::exit(1);
    }
}

/// A number of MiB as bytes, or `None` if it is not a number or too big to count in bytes.
fn mebibytes(text: &str) -> Option<u64> {
    text.trim().parse::<u64>().ok()?.checked_mul(1 << 20)
}

/// Whether the files a machine is made from can be read, so that a mistyped name is said at once, by name, before
/// anything is made beside it.
fn readable(what: &str, path: &str) -> Result<(), String> {
    std::fs::File::open(path).map(drop).map_err(|e| format!("cannot open the {what} {path}: {e}"))
}

/// The text to print when help is asked for: all of notvm's, or that of the command before it. Only right after the
/// command: further on, the word may be a machine's name or an argument for ssh.
fn help_for(arguments: &[String]) -> Option<&'static str> {
    let asks = |word: &str| matches!(word, "--help" | "-h");
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match words[..] {
        ["help"] => Some(USAGE),
        [word, ..] if asks(word) => Some(USAGE),
        ["help", command] => usage_of(command),
        [command, word, ..] if asks(word) => usage_of(command),
        _ => None,
    }
}

fn usage_of(command: &str) -> Option<&'static str> {
    Some(match command {
        "snapshot" => snapshot::USAGE,
        "ctl" => control::USAGE,
        "img" => img::USAGE,
        "report" => report::USAGE,
        "scorecard" => scorecard::USAGE,
        "guest" => guest::USAGE,
        "ssh" => ssh::USAGE,
        "completions" => completions::USAGE,
        "run" | "ps" => USAGE,
        _ => return None,
    })
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1).collect::<Vec<_>>();
    if let Some(text) = help_for(&arguments) {
        // Not `println`, which panics where the reader, such as `head`, has gone.
        let _ = std::io::Write::write_all(&mut std::io::stdout(), format!("{text}\n").as_bytes());
        return Ok(());
    }
    match arguments.first().map(String::as_str) {
        Some("snapshot") => snapshot::command(&arguments[1..]),
        Some("ps") => control::list(),
        Some("ctl") => control::command(&arguments[1..]),
        Some("img") => img::command(&arguments[1..]),
        Some("report") => report::command(&arguments[1..]),
        Some("scorecard") => scorecard::command(&arguments[1..]),
        Some("guest") => guest::command(&arguments[1..]),
        Some("ssh") => ssh::command(&arguments[1..]),
        Some("completions") => completions::command(&arguments[1..]),
        // The process that does vmnet's part of `--bridge` as root, started by the one the user ran.
        Some(privileges::RELAY_COMMAND) => return privileges::relay(&arguments[1..]).map_err(Into::into),
        Some("--version" | "version") => {
            println!("notvm {}", env!("NOTVM_VERSION"));
            return Ok(());
        }
        // The file's options come first, so that those after it on the command line override them.
        Some("run") => {
            // `notvm run -- -x`: after `--` the word is the machine's name, whatever it begins with.
            if arguments.get(1).is_some_and(|a| a == "--") {
                arguments.remove(1);
            }
            let path = arguments.get(1).cloned().unwrap_or_else(|| usage());
            // A name, not a file: a machine of the app's library, which the app starts as it would itself.
            if !std::path::Path::new(&path).exists() && !path.contains('/') && !path.ends_with(".toml") {
                let link = format!("notvm://start/{}", percent_encode(&path));
                let opened = std::process::Command::new("/usr/bin/open").arg(&link).status();
                return match opened {
                    Ok(status) if status.success() => Ok(()),
                    _ => Err(format!("{path}: no such file, and the notvm app could not be asked to start it").into()),
                };
            }
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
            let mut all = config::arguments(&text).map_err(|e| format!("{path}: {e}"))?;
            all.extend(arguments.drain(2..));
            arguments = all;
        }
        _ => {}
    }
    let args = parse_args(arguments);
    // Before the supervisor, whose own lines it covers too.
    notvm_core::log::set_debug(args.verbose || notvm_core::log::wanted(std::env::var("NOTVM_LOG").ok().as_deref()));
    check_cpus(args.cpus, notvm_hv::max_vcpu_count()?)?;
    if args.nested {
        check_nested(notvm_hv::el2_supported()?, args.gdb.is_some(), args.firmware.is_some())?;
    }
    if args.mem_mb < 128 {
        return Err("--mem is in MiB, and takes 128 or more".into());
    }
    let kernel = Some(&args.kernel).filter(|k| !k.is_empty());
    let files = [("disk", args.disk.as_ref()), ("firmware", args.firmware.as_ref()), ("kernel", kernel)];
    for (what, path) in files.into_iter().chain([("initramfs", args.initrd.as_ref())]) {
        if let Some(path) = path {
            readable(what, path)?;
        }
    }
    check_disks(&args)?;
    let sealed = args.disk.as_ref().is_some_and(|disk| encrypted::is_encrypted(disk.as_ref()));
    if !sealed && args.password != password::From::Terminal {
        return Err("--password-stdin and --password-keychain are for an encrypted (.nenc) --disk".into());
    }
    // With --bridge under sudo: vmnet goes to a small process that keeps root, and this one stops being root.
    privileges::bridge(&args)?;
    let confined = confine::decide(&args);
    // Returns only in the process that runs the VM.
    supervisor::enter(
        args.disk.as_deref().map(std::path::Path::new),
        args.disposable,
        sealed.then_some(&args.password),
        confined.is_ok().then_some(args.title.as_str()),
    );
    if let Err(why) = &confined {
        confine::say_unconfined(why);
    }
    let key = sealed.then(supervisor::inherited_key).transpose()?;
    // Only the arguments, as given: nothing of the environment.
    let disk = args.disk.as_deref().map(std::path::Path::new);
    notvm_core::crash::install(env!("NOTVM_VERSION"), disk, std::env::args().collect());
    log_start(&args);
    if let Some(disk) = args.disk.as_ref().filter(|_| !args.setup_saved.is_empty()) {
        eprintln!(
            "notvm: the setup screen's settings apply ({}): {}",
            setup::path_of(disk).display(),
            args.setup_saved.summary()
        );
    }
    // Before any thread that does the machine's work starts, so that each starts on the right cores.
    notvm_core::cores::configure(args.cores, args.background, args.battery_saver);
    if args.battery_saver {
        notvm_core::cores::watch_battery();
    }
    notvm_core::timing::init(args.timings || notvm_core::log::enabled());
    let kernel = if args.kernel.is_empty() { Vec::new() } else { std::fs::read(&args.kernel)? };
    let initrd = args.initrd.as_ref().map(std::fs::read).transpose()?;

    // GPU memory is put where the guest asks, on its own 4 KiB pages.
    let fine = std::env::var_os("NOTVM_FINE_PAGES").is_some() || std::env::var_os("NOTVM_VULKAN").is_some();
    let vm = Vm::configured(fine, args.nested)?;
    notvm_core::timing::mark("VM created");
    let messages = (boot::GIC_MSI_BASE, boot::MSI_INTID_BASE, boot::MSI_INTID_COUNT);
    let gic = Gic::new(boot::GIC_DIST_BASE, boot::GIC_REDIST_BASE, messages)?;

    let total = args.mem_mb << 20;
    // A machine waiting to be resumed has its memory laid out as when it was saved.
    let saved_low = args
        .disk
        .as_deref()
        .filter(|_| !args.disposable && !args.discard_state && !sealed)
        .and_then(|disk| suspend::low_memory(disk.as_ref()))
        .map(|mb| (mb << 20) as usize);
    // Firmware boots get some memory low down as well, for boot loaders that look for it there. A kernel loaded
    // directly is given one block.
    let fresh_low = if args.firmware.is_some() { boot::low_ram_size(total) } else { 0 };
    let low = saved_low.filter(|&low| low < total).unwrap_or(fresh_low);
    let ram = Arc::new(mem::GuestRam::with_low(boot::RAM_BASE, total, boot::LOW_RAM_BASE, low));
    ram.map_into(&vm)?;

    // The framebuffer is a second, separate mapping; it stays alive as long as the machine runs.
    let screen = args.screen.map(|(w, h)| Arc::new(Framebuffer::new(w, h)));
    if let Some(fb) = &screen {
        unsafe { vm.map(fb.mem.host_ptr(), fb.mem.base, fb.mem.size, HV_MEMORY_READ | HV_MEMORY_WRITE)? };
    }

    let mut pcie_irqs = Vec::new();
    if args.disk.is_some() {
        pcie_irqs.push((boot::PCIE_NVME_DEV, boot::PCIE_NVME_SPI));
    }
    if args.second_disk.is_some() {
        pcie_irqs.push((boot::PCIE_NVME2_DEV, boot::PCIE_NVME2_SPI));
    }
    let web_share = match &args.web_share {
        Some(_) if !args.net => {
            eprintln!("notvm: --web-share needs the network, which --no-net leaves out");
            None
        }
        Some((dir, read_only)) => Some(Dav::start(dir.as_ref(), !read_only).map_err(|e| format!("{dir}: {e}"))?),
        None => None,
    };
    if web_share.is_some() {
        let gateway = args.stealth.map_or(std::net::Ipv4Addr::new(10, 0, 2, 2), |seed| stealth::lan(seed).gateway);
        eprintln!("notvm: the shared folder is at http://{gateway}/ in the guest");
    }
    let gateway = args.stealth.map_or(std::net::Ipv4Addr::new(10, 0, 2, 2), |seed| stealth::lan(seed).gateway);
    let helper = match args.helper {
        true if !args.net => {
            eprintln!("notvm: --helper needs the network, which --no-net leaves out");
            None
        }
        true => {
            let at = format!("http://{gateway}:{}", notvm_net::helper::PORT);
            eprintln!("notvm: to share the clipboard and files, run in the guest:");
            eprintln!("notvm:   Linux    curl -s {at}/linux.sh | sh");
            eprintln!("notvm:   Windows  irm {at}/windows.ps1 | iex");
            // Files from the guest go where downloads go.
            let downloads = std::env::var_os("NOTVM_DOWNLOADS").map_or_else(
                || std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Downloads"),
                std::path::PathBuf::from,
            );
            Some(Helper::start(gateway, Box::new(Pasteboard), downloads)?)
        }
        false => None,
    };
    let printing = match args.printing {
        true if !args.net => {
            eprintln!("notvm: --printing needs the network, which --no-net leaves out");
            None
        }
        true => {
            let at = format!("ipp://{gateway}:{}/ipp/print", notvm_net::printing::PORT);
            let choice = Choice::standard(&args.title, args.print_on.as_deref(), args.print_open);
            match args.print_on {
                Some(_) => eprintln!("notvm: the Mac's printer is at {at} in the guest"),
                None if args.print_open => {
                    eprintln!("notvm: a PDF printer, saved on the Mac and shown in Preview, is at {at} in the guest")
                }
                None => {
                    eprintln!("notvm: a PDF printer, saved on the Mac (not opened), is at {at} in the guest")
                }
            }
            Some(Printing::start(gateway, Box::new(choice))?)
        }
        false => None,
    };
    // The machine's network, for ports forwarded while it runs.
    let mut network: Option<Nat> = None;
    let mut cable = None;
    if args.net && !args.usb_nic {
        pcie_irqs.push((boot::PCIE_NIC_DEV, boot::PCIE_NIC_SPI));
    }
    if args.usb {
        pcie_irqs.push((boot::PCIE_XHCI_DEV, boot::PCIE_XHCI_SPI));
    }
    if args.gpu {
        pcie_irqs.push((boot::PCIE_GPU_DEV, boot::PCIE_GPU_SPI));
    }
    if args.audio {
        pcie_irqs.push((boot::PCIE_AUDIO_DEV, boot::PCIE_AUDIO_SPI));
    }
    if args.share.is_some() {
        pcie_irqs.push((boot::PCIE_SHARE_DEV, boot::PCIE_SHARE_SPI));
    }
    if args.balloon {
        pcie_irqs.push((boot::PCIE_BALLOON_DEV, boot::PCIE_BALLOON_SPI));
    }
    notvm_core::timing::mark("RAM mapped");
    // Firmware boots get our ACPI tables and SMBIOS data through a table pack in RAM (see `tablepack`).
    // The TPM is for firmware boots: something has to start it before the OS looks.
    let tpm = match &args.firmware {
        Some(_) if args.tpm => open_tpm(&args)?,
        _ => None,
    };
    let pack = args.firmware.as_ref().map(|_| {
        let base = boot::RAM_BASE + boot::TABLES_OFFSET;
        let mut tables = notvm_core::acpi::tables_for(args.cpus, tpm.is_some(), &args.profile);
        if args.no_serial_console {
            tables.retain(|t| !t.starts_with(b"SPCR"));
        }
        notvm_core::tablepack::build(&tables, &args.profile.with_cores(args.cpus), base)
    });
    if let Some(dpi) = args.dpi {
        notvm_devices::virtio_gpu::edid::set_density(dpi);
    }
    let bootcfg = boot::BootConfig {
        kernel: &kernel,
        initrd: initrd.as_deref(),
        cmdline: &args.cmdline,
        cpus: args.cpus,
        pcie_irqs: pcie_irqs.clone(),
        // The graphics adapter's Vulkan window does not fit under 4 GiB.
        pcie64: std::env::var_os("NOTVM_VULKAN").is_some(),
        nested: args.nested,
        dist_size: gic.dist_size as u64,
        redist_size: gic.redist_size as u64,
        tables: pack.as_deref(),
        screen: args.screen,
        nvram: args.firmware.is_some(),
        tpm: tpm.is_some(),
        secure_boot: args.secure_boot,
    };
    // A suspended machine's state is beside its disk. One run on a throwaway copy of the disk leaves it alone, and
    // the memory of an encrypted disk's machine is never written down.
    let disk = args.disk.as_deref().filter(|_| !args.disposable && !sealed).map(std::path::Path::new);
    let shape = suspend::Shape {
        cpus: args.cpus,
        memory_mb: args.mem_mb as u64,
        screen: args.screen.unwrap_or_default(),
        firmware: args.firmware.is_some(),
        tpm: bootcfg.tpm,
        accelerated: std::env::var_os("NOTVM_3D").is_some_and(|v| v == "1"),
        vulkan: std::env::var_os("NOTVM_VULKAN").is_some(),
        low_mb: (low >> 20) as u64,
        second: args.second_disk.as_ref().map(Into::into),
    };
    if let Some(disk) = disk {
        suspend::remove_unfinished(disk);
    }
    let saved = match disk {
        Some(disk) if args.discard_state => match std::fs::remove_file(suspend::file_of(disk)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => None,
        },
        Some(disk) => suspend::open(disk, &shape)?,
        None => None,
    };
    if args.nested && saved.is_some() {
        return Err("the machine was suspended without --nested: resume it without, or add --discard-state to \
                    start afresh"
            .into());
    }
    // Memory that is to be filled from a saved state must not be touched first.
    let entry = match (&saved, &args.firmware) {
        (Some(_), _) => (0, 0),
        (None, Some(fw)) => {
            let img = std::fs::read(fw)?;
            let info = boot::load_firmware(&ram, &img, &bootcfg)?;
            (info.entry, info.dtb)
        }
        (None, None) => {
            let info = boot::load(&ram, &bootcfg)?;
            (info.entry, info.dtb)
        }
    };

    notvm_core::timing::mark("kernel + DTB loaded");
    let uart = Arc::new(Mutex::new(Pl011::new(32 + boot::UART_SPI)));
    let mut bus = Bus::default();
    bus.add(boot::UART_BASE, 0x1000, uart.clone());
    let mut clock = if args.local_clock { Pl031::showing_local_time() } else { Pl031::new() };
    if let Some(at) = args.clock {
        // A resumed machine carries on with the clock it was suspended with, which restoring puts back over this.
        clock = clock.starting_at(at as u32, args.clock_frozen == Some(true));
    }
    bus.add(boot::RTC_BASE, 0x1000, Arc::new(Mutex::new(clock)));
    bus.add(
        boot::BATTERY_BASE,
        0x1000,
        Arc::new(Mutex::new({
            let battery = notvm_devices::battery::Battery::of_host(args.cpus as u32);
            match args.profile.laptop {
                Some(laptop) => battery.with_full(laptop.battery.full_mwh),
                None => battery,
            }
        })),
    );

    if args.firmware.is_some() {
        let nvram = nvram_flash(&args)?;
        bus.add(boot::NVRAM_BASE, boot::NVRAM_SIZE, Arc::new(Mutex::new(nvram)));
    }

    if let Some(tpm) = tpm {
        bus.add(boot::TPM_BASE, notvm_devices::tpm::SIZE, Arc::new(Mutex::new(tpm)));
    }

    let mut host = PciHost::default();
    if let Some(path) = &args.disk {
        let file = supervisor::inherited_disk()?;
        let mut nvme = Nvme::new(
            ram.clone(),
            Image::open_with(file, path.as_ref(), key.as_ref()).map_err(|e| format!("{path}: {e}"))?,
            32 + boot::PCIE_NVME_SPI,
            Gic::send_msi,
            &args.profile.disk_model,
            &args.profile.disk_serial,
            args.profile.disk_bytes,
        )?;
        nvme.set_hardware(args.profile.hardware);
        host.add(boot::PCIE_NVME_DEV as u8, Box::new(nvme));
    }
    if let Some(path) = &args.second_disk {
        if args.disposable {
            return Err("--second-disk and --disposable: the second disk would be changed for good".into());
        }
        let file = snapshot::open_locked(path.as_ref()).map_err(|e| format!("{path}: {e}"))?;
        let mut nvme = Nvme::new(
            ram.clone(),
            Image::open(file, path.as_ref()).map_err(|e| format!("{path}: {e}"))?,
            32 + boot::PCIE_NVME2_SPI,
            Gic::send_msi,
            &args.profile.disk_model,
            &second_serial(&args.profile.disk_serial),
            0,
        )?;
        nvme.set_hardware(args.profile.hardware);
        host.add(boot::PCIE_NVME2_DEV as u8, Box::new(nvme));
    }
    if args.own.is_some_and(|own| own.chipset) {
        host.add(0, Box::new(Quiet::host_bridge()));
        // Where Intel has it, and where the card this leaves out would be: only with `--stealth`, which moves the
        // network to USB. Without, the Intel network card is in that place, and the guest would lose its network.
        // With `--gpu` the guest has an adapter that works, and a second one that does nothing would be one more
        // thing to explain.
        if args.stealth.is_some() && !args.gpu && (!args.net || args.usb_nic) {
            host.add(boot::PCIE_NIC_DEV as u8, Box::new(Quiet::display()));
        }
    }
    // Before the adapter: it is vmnet that says whether the guest may be on the network, and it should be said before
    // anything else is made.
    let bridge = match &args.bridge {
        Some(interface) if args.net => {
            Some(notvm_net::bridge::attach(interface).map_err(|e| format!("--bridge {interface}: {e}"))?)
        }
        _ => None,
    };
    if args.net && !args.usb_nic {
        let nic = E1000::new(ram.clone(), 32 + boot::PCIE_NIC_SPI, args.profile.nic_mac);
        network = Some(nic.nat().clone());
        cable = Some(nic.cable());
        replug_after_sleep(nic.cable());
        if let Some(link) = &bridge {
            put_on_bridge(nic.nat(), link, &args, args.profile.nic_mac)?;
        } else {
            forward(nic.nat(), &args.forwards);
            nic.nat().host_access(HostAccess::Ports(args.host_ports.clone()));
            if args.host_only {
                nic.nat().host_only();
            }
            if args.block_ntp {
                nic.nat().block_time_sync();
            }
            nic.nat().limit(args.net_down, args.net_up);
            if let Some(dav) = &web_share {
                nic.nat().share(dav.clone());
            }
            if let Some(helper) = &helper {
                nic.nat().helper(helper.clone());
            }
            if let Some(printing) = &printing {
                nic.nat().printing(printing.clone());
            }
            if let Some(path) = &args.pcap {
                capture(nic.nat(), path)?;
            }
            if let Some(directory) = &args.vm_network {
                nic.nat().join(directory.as_ref()).map_err(|e| format!("--vm-network {directory}: {e}"))?;
            }
        }
        host.add(boot::PCIE_NIC_DEV as u8, Box::new(nic));
    }
    if let Some(fb) = screen.as_ref().filter(|_| args.gpu) {
        if let (Some(name), Some(id)) = (args.profile.gpu_renderer(), args.profile.gpu_pci_id()) {
            notvm_devices::virgl::set_renderer_name(name, id);
        }
        let gpu = VirtioGpu::new(ram.clone(), fb.clone(), 32 + boot::PCIE_GPU_SPI);
        if let Some(hz) = args.refresh {
            gpu.pin_refresh(hz);
        }
        host.add(boot::PCIE_GPU_DEV as u8, Box::new(gpu));
    }
    // Where the window's keyboard and mouse go (nowhere with --no-usb).
    let typing = notvm_display::Typing { layout: args.guest_layout, unicode: args.unicode_input };
    let mut window_input = UsbInput(None, typing);
    let mut finger: Option<Finger> = None;
    if args.usb {
        let (mut xhci, input) = Xhci::new(ram.clone(), 32 + boot::PCIE_XHCI_SPI);
        xhci.set_hardware(args.profile.hardware);
        if args.net && args.usb_nic {
            let nic = UsbNet::new(usb_mac(args.profile.nic_mac));
            if let Some(seed) = args.stealth {
                nic.nat().set_lan(stealth::lan(seed));
            }
            network = Some(nic.nat().clone());
            if let Some(link) = &bridge {
                put_on_bridge(nic.nat(), link, &args, usb_mac(args.profile.nic_mac))?;
            } else {
                forward(nic.nat(), &args.forwards);
                nic.nat().host_access(HostAccess::Ports(args.host_ports.clone()));
                if args.host_only {
                    nic.nat().host_only();
                }
                if args.block_ntp {
                    nic.nat().block_time_sync();
                }
                nic.nat().limit(args.net_down, args.net_up);
                if let Some(dav) = &web_share {
                    nic.nat().share(dav.clone());
                }
                if let Some(helper) = &helper {
                    nic.nat().helper(helper.clone());
                }
                if let Some(printing) = &printing {
                    nic.nat().printing(printing.clone());
                }
                if let Some(path) = &args.pcap {
                    capture(nic.nat(), path)?;
                }
                if let Some(directory) = &args.vm_network {
                    nic.nat().join(directory.as_ref()).map_err(|e| format!("--vm-network {directory}: {e}"))?;
                }
            }
            if !xhci.attach(Arc::new(nic)) {
                return Err("no free USB port for the network adapter".into());
            }
        }
        // In place of the adapter this leaves out: a display that is a real product, which Linux drives itself. Not with
        // `--gpu`, which is the guest's display already.
        if let (Some(seed), Some(fb), false) = (args.stealth, &screen, args.no_usb_display || args.gpu) {
            if !xhci.attach(Arc::new(UsbDisplay::new(fb.clone(), Draw(seed).next() >> 16))) {
                return Err("no free USB port for the display adapter".into());
            }
        }
        if args.fingerprint {
            let reader = UsbFingerprint::new(
                // Its serial number differs from machine to machine and stays the same for one.
                u32::from_be_bytes(args.profile.nic_mac[2..].try_into().unwrap()),
                args.disk.as_ref().map(|d| format!("{d}.fingerprint").into()),
            );
            if !args.fingerprint_ctl_only {
                if !notvm_devices::touch_id::LocalAuth::available() {
                    eprintln!("notvm: Touch ID is not available on this Mac: the guest's reader answers only `notvm ctl <disk> finger`");
                } else {
                    reader.finger().set_prompt(notvm_devices::touch_id::prompt(
                        Arc::new(notvm_devices::touch_id::LocalAuth),
                        notvm_devices::touch_id::COOLDOWN,
                    ));
                }
            }
            finger = Some(reader.finger());
            if !xhci.attach(Arc::new(reader)) {
                return Err("no free USB port for the fingerprint reader".into());
            }
        }
        if args.camera && !xhci.attach(Arc::new(UsbCamera::new())) {
            eprintln!("notvm: no USB port is free for the camera");
        }
        if args.gamepad && !xhci.add_gamepad() {
            eprintln!("notvm: no USB port is free for the gamepad");
        }
        for path in &args.usb_images {
            let drive = notvm_devices::usb_disk::UsbDisk::open(path.as_ref()).map_err(|e| format!("{path}: {e}"))?;
            if !xhci.attach(Arc::new(drive)) {
                return Err("no free USB port for another device".into());
            }
        }
        // Real devices last: ours then keep their ports even if one of these is not there any more.
        for &(vendor, product) in &args.usb_devices {
            let device = match notvm_devices::libusb::UsbDevice::open(vendor, product) {
                Ok(device) => device,
                // A suspended machine carries on without it, as if it had been pulled out.
                Err(e) if saved.is_some() => {
                    eprintln!("notvm: {e}");
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            if !xhci.attach(Arc::new(device)) {
                return Err("no free USB port for another device".into());
            }
        }
        if args.touchpad {
            xhci.use_touchpad();
        } else if args.tablet {
            xhci.use_tablet();
        }
        if args.own.is_some_and(|own| own.chipset) {
            // The part this one mimics by default is what VirtualBox and VMware present.
            xhci.config().set_ids(0x8086, 0x51ed, 0x17aa, 0x2315);
        }
        host.add(boot::PCIE_XHCI_DEV as u8, Box::new(xhci));
        window_input = UsbInput(Some(input.clone()), typing);
        let _ = MOUSE.set(input.clone());
        if args.gamepad && args.window {
            let pad = input.clone();
            notvm_devices::gamepad::watch(FOCUSED.clone(), move |state| {
                pad.gamepad(state);
            });
        } else if args.gamepad {
            eprintln!("notvm: the Mac's own controller is only read with --window; `notvm ctl … gamepad` works");
        }
        // NOTVM_USB_TYPE="text" types text on the virtual USB keyboard (used by tests until a display exists).
        if let Ok(text) = std::env::var("NOTVM_USB_TYPE") {
            std::thread::spawn(move || usb_type(input, &text));
        }
    }
    // What makes the sound card beep, for the setup screen.
    let mut beeper = None;
    if args.audio {
        let line = Box::new(|level| Gic::set_spi(32 + boot::PCIE_AUDIO_SPI, level));
        let mut audio = Hda::new(ram.clone(), line, args.microphone);
        beeper = Some(audio.beeper());
        if args.own.is_some_and(|own| own.chipset) {
            // The default is QEMU's.
            audio.config().set_ids(0x8086, 0x51ca, 0x17aa, 0x2315);
        }
        host.add(boot::PCIE_AUDIO_DEV as u8, Box::new(audio));
    }
    if let Some((dir, read_only)) = &args.share {
        let line = Box::new(|level| Gic::set_spi(32 + boot::PCIE_SHARE_SPI, level));
        let limits = virtiofs::Limits { quota: args.share_quota, file_max: args.share_file_max };
        match virtiofs::new_with_limits(ram.clone(), dir.as_ref(), *read_only, limits, line) {
            Ok(fs) => host.add(boot::PCIE_SHARE_DEV as u8, Box::new(fs)),
            Err(e) => {
                eprintln!("[notvm] cannot share {dir}: {e}");
                std::process::exit(1);
            }
        }
    }
    if args.balloon {
        let line = Box::new(|level| Gic::set_spi(32 + boot::PCIE_BALLOON_SPI, level));
        host.add(boot::PCIE_BALLOON_DEV as u8, Box::new(balloon::new(ram.clone(), line)));
    }
    if !pcie_irqs.is_empty() {
        let host = Arc::new(Mutex::new(host));
        bus.add(ECAM_BASE, ECAM_SIZE, Arc::new(Mutex::new(Ecam(host.clone()))));
        bus.add(MMIO_BASE, MMIO_SIZE, Arc::new(Mutex::new(MmioWindow::memory(host.clone()))));
        bus.add(MMIO64_BASE, MMIO64_SIZE, Arc::new(Mutex::new(MmioWindow::memory64(host.clone()))));
        bus.add(IO_BASE, IO_SIZE, Arc::new(Mutex::new(MmioWindow::io(host))));
    }

    let flush_uart = uart.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(5));
        flush_uart.lock().unwrap().flush();
    });

    // Host stdin -> guest UART. Ctrl-A x quits.
    raw_mode();
    let rx_uart = uart.clone();
    std::thread::spawn(move || {
        let mut prev = 0u8;
        let mut stdin = std::io::stdin().lock();
        let mut buf = [0u8; 256];
        while let Ok(n) = stdin.read(&mut buf) {
            if n == 0 {
                break;
            }
            for &b in &buf[..n] {
                // Ctrl-A p presses the power button, so that the guest shuts itself down.
                if prev == 0x01 && b == b'p' {
                    press_power_button();
                    prev = 0;
                    continue;
                }
                if prev == 0x01 && b == b'x' {
                    if let Some(machine) = RUNNING.get() {
                        machine.bus.power_down();
                    }
                    restore_terminal();
                    println!("\r\nnotvm: quit");
                    std::process::exit(0);
                }
                prev = b;
                rx_uart.lock().unwrap().push_rx(b);
            }
        }
    });

    if let Some(path) = &args.serial_socket {
        serial_socket(path, uart.clone())?;
    }
    if let Some(path) = &args.serial_device {
        serial_device(path, args.serial_baud.unwrap_or(115_200), uart.clone())
            .map_err(|e| format!("--serial-device {path}: {e}"))?;
    }

    let exit_uart = uart.clone();
    // NOTVM_DUMP_RAM=<file>: debugging aid. On exit, write the last 16 MiB of guest RAM (firmware debugging).
    let dump_ram = std::env::var("NOTVM_DUMP_RAM").ok().map(|f| (f, ram.clone()));
    let shot = screen.clone().zip(args.screenshot.clone());
    if let Some((fb, path)) = shot.clone() {
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            save_screenshot(&fb, &path);
        });
    }
    let machine = Machine::new(
        bus,
        ram.clone(),
        Box::new(move || {
            exit_uart.lock().unwrap().flush();
            restore_terminal();
            if let Some((fb, path)) = &shot {
                save_screenshot(fb, path);
            }
            if let Some((f, ram)) = &dump_ram {
                let [(base, size), _] = ram.banks();
                let len = (16usize << 20).min(size);
                let mut buf = vec![0u8; len];
                ram.read(base + (size - len) as u64, &mut buf);
                let _ = std::fs::write(f, buf);
            }
        }),
    );
    let machine = if args.midr_profile {
        match args.profile.laptop {
            Some(laptop) => machine.midr(laptop.midr),
            None => {
                eprintln!(
                    "notvm: --midr profile needs a laptop profile (preset = ... in a --profile file); keeping Apple's"
                );
                machine
            }
        }
    } else {
        machine
    };
    let machine = Arc::new(if args.nested { machine.nested() } else { machine });
    let _ = RUNNING.set(machine.clone());
    if let Some(nat) = &network {
        let asked = Arc::downgrade(&machine);
        nat.paused_when(move || asked.upgrade().is_some_and(|machine| machine.paused()));
    }
    if let Some(at) = &args.gdb {
        let debugger = Arc::new(notvm_core::debug::Debugger::new(args.cpus as usize, ram.clone(), args.gdb_wait));
        machine.attach_debugger(debugger.clone());
        let killed = machine.clone();
        let kill = Box::new(move || {
            killed.bus.power_down();
            restore_terminal();
            std::process::exit(0);
        });
        gdb::listen(at, machine.clone(), debugger, kill).map_err(|e| format!("--gdb {at}: {e}"))?;
        let waiting = if args.gdb_wait { "; the machine waits for it to start" } else { "" };
        eprintln!("notvm: a debugger can connect to {at}{waiting}\r");
    }
    let how = match saved {
        // The counter says nothing about how long the Mac has been up: it starts at zero, as a machine's does.
        None => Boot::Fresh { entry: entry.0, x0: entry.1, counter_from_zero: true },
        Some(saved) => {
            let path = suspend::file_of(disk.expect("a saved state belongs to a disk"));
            // Devices stay quiet until the interrupt controller has been put back.
            machine.bus.freeze();
            // SAFETY: nothing runs yet, so the memory is ours alone.
            let processors = unsafe {
                let mut memories = vec![ram.bytes()];
                memories.extend(screen.as_ref().map(|fb| fb.mem.bytes()));
                saved.restore(&machine.bus, &mut memories)?
            };
            // Given up before the guest runs: it must never be used twice.
            let devices = machine.clone();
            let cable_after_resume = cable.clone();
            Boot::Saved(
                processors,
                Box::new(move || {
                    std::fs::remove_file(path).map_err(|e| e.to_string())?;
                    devices.bus.thaw();
                    // The guest's clock is behind by the time it was saved, and its network is not what it left:
                    // as after the Mac's sleep, a cable that goes and comes back makes it ask again.
                    if let Some(cable) = cable_after_resume {
                        std::thread::spawn(move || {
                            std::thread::sleep(std::time::Duration::from_secs(1));
                            cable.replug();
                        });
                    }
                    Ok(())
                }),
            )
        }
    };
    // What `notvm ctl … suspend` and `fork` need.
    let remote = Arc::new(AtomicU8::new(0));
    let suspender = disk.map(|disk| Suspender {
        disk: disk.to_path_buf(),
        shape: shape.clone(),
        ram: ram.clone(),
        screen: screen.clone(),
        busy: AtomicBool::new(false),
        unforkable: if args.second_disk.is_some() {
            Some("the second disk would be shared by both machines")
        } else if args.nvram.is_some() {
            Some("the UEFI variables are not beside the disk (--nvram)")
        } else {
            None
        },
    });
    // Requests from `notvm ctl` and the app.
    if let Some(disk) = &args.disk {
        let window = args.window.then(|| remote.clone());
        let actions = actions(
            &machine,
            screen.clone(),
            window_input.0.clone(),
            typing,
            suspender,
            window,
            Offers {
                helper: helper.clone(),
                nat: network.clone(),
                cable: cable.clone(),
                own_disks: args.disk.iter().chain(&args.second_disk).map(Into::into).collect(),
                finger: finger.clone(),
                sealed,
            },
        );
        // A sandboxed machine's requests come through the supervisor, which can give it the files they name.
        let listening = match broker::inherited() {
            Some(channel) => broker::serve(channel, disk.as_ref(), actions),
            None => control::listen(disk.as_ref(), actions, !args.disposable),
        };
        if let Err(e) = listening {
            eprintln!("notvm: no control socket: {e}");
        }
    }
    notvm_core::debug!(
        "devices",
        "NVMe disks {}, USB drives {}, shared folder {}, clipboard helper {}, printing {}",
        usize::from(args.disk.is_some()) + usize::from(args.second_disk.is_some()),
        if args.usb { args.usb_images.len() } else { 0 },
        yes_no(args.share.is_some() || web_share.is_some()),
        yes_no(helper.is_some()),
        yes_no(printing.is_some()),
    );
    // The last thing before the guest runs: everything that is opened once is open by now.
    if confined.is_ok() {
        confine::apply(&args)?;
    }
    // The setup screen is shown before a machine that starts afresh begins, and over for one that is resumed.
    let stage = match (&how, &screen, &window_input.0) {
        (Boot::Fresh { .. }, Some(fb), Some(usb)) => make_stage(&args, fb, usb, beeper),
        _ => None,
    };
    if let Some(fb) = screen.filter(|_| args.window) {
        // The window needs the main thread; the VM gets its own.
        let cpus = args.cpus;
        let close_machine = machine.clone();
        let pause_machine = machine.clone();
        std::thread::spawn(move || {
            if let Some(stage) = stage {
                stage.run();
            }
            if let Err(e) = machine.run(cpus, how) {
                restore_terminal();
                eprintln!("notvm: {e}");
                std::process::exit(1);
            }
            restore_terminal();
            std::process::exit(0);
        });
        let close_uart = uart.clone();
        let mut asked: Option<std::time::Instant> = None;
        let title = args.title.clone();
        let looks = notvm_display::Looks {
            title: args.title.clone(),
            fullscreen: args.fullscreen,
            immersive: args.immersive,
            display: args.immersive_display.clone(),
            fill_notch: args.fill_notch,
            shortcuts: args.shortcuts,
            swap_command: args.swap_command,
            by_character: args.keys_by_character,
            remote,
        };
        let on_close = move || {
            // The first close presses the power button. A guest that does not answer is closed by a second close
            // soon after, which is like cutting the power. Much later, a close is a first one again: the system may
            // have asked whether to shut down and been told no.
            if asked.is_none_or(|at| at.elapsed() > std::time::Duration::from_secs(120)) {
                asked = Some(std::time::Instant::now());
                // A paused system cannot hear the button.
                close_machine.resume();
                press_power_button();
                return format!("{title} (shutting down; close again to cut the power)");
            }
            close_uart.lock().unwrap().flush();
            restore_terminal();
            std::process::exit(0);
        };
        let dropped = helper.clone();
        let sandboxed = confined.is_ok();
        let stick_usb = window_input.0.clone().filter(|_| args.usb);
        // Asked of the machine, which `notvm ctl` may have paused.
        notvm_display::run(
            fb,
            looks,
            window_input,
            on_close,
            move || {
                if pause_machine.paused() {
                    pause_machine.resume();
                } else {
                    pause_machine.pause();
                }
                pause_machine.paused()
            },
            move |paths: Vec<std::path::PathBuf>| {
                // The sandbox lets a file's name be looked up but not its contents be read, and nothing gives a
                // dropped file to the process, so the guest would be offered a file that cannot be served.
                let kept_out = sandboxed && !paths.iter().all(|path| confine::readable(path));
                match (&dropped, &stick_usb) {
                    (Some(_), _) if kept_out => {
                        "The sandbox keeps the machine out of files it was not given. Drop it on this machine's page in notvm, send it with notvm ctl send, or turn the sandbox off"
                            .to_string()
                    }
                    // Each is given; what is said of the last is shown.
                    (Some(helper), _) => {
                        let said: Vec<String> =
                            paths.iter().map(|path| helper.give(path).unwrap_or_else(|why| why)).collect();
                        said.into_iter().next_back().unwrap_or_default()
                    }
                    // Without the helper, the files go in on a USB stick, which needs nothing in the guest.
                    (None, Some(_)) if kept_out => {
                        "The sandbox keeps the machine out of files it was not given. Make a USB stick of them with notvm ctl usb-stick, or turn the sandbox off"
                            .to_string()
                    }
                    (None, Some(usb)) => match stick::plan(&paths, false) {
                        Ok(planned) => {
                            let what = format!("Plugging in {}", planned.describe());
                            stick::make_later(usb.clone(), planned);
                            what
                        }
                        Err(why) => format!("No USB stick: {why}"),
                    },
                    (None, None) => "This window takes no files: turn on sharing of the clipboard and files".to_string(),
                }
            },
        )?;
    } else {
        if let Some(stage) = stage {
            stage.run();
        }
        machine.run(args.cpus, how)?;
    }
    restore_terminal();
    drop(vm);
    Ok(())
}

/// The setup screen before the guest starts, with what ends it.
struct Setup {
    stage: setup::Stage,
    usb: notvm_devices::xhci::XhciInput,
    active: Arc<AtomicBool>,
}

impl Setup {
    /// Show the screen until it is over, then give the keyboard back to the guest. If the settings were kept, the
    /// machine is started again, as a guest's reset does: the supervisor starts a new one, which reads them.
    fn run(self) {
        let end = self.stage.run();
        self.active.store(false, Ordering::SeqCst);
        self.usb.tap_keys(None);
        if end == setup::End::Restart {
            restore_terminal();
            std::process::exit(notvm_core::machine::RESET_EXIT_CODE);
        }
    }
}

/// The setup screen for this machine, if it is to be shown: asked for with `--setup-screen`, or not turned off with
/// `--no-setup-screen` and the machine has a window; a machine that starts from firmware, has a screen and a USB
/// keyboard to type on. The prompt is left out by a machine whose settings say so, but a machine that has nothing to
/// start from always says so.
fn make_stage(
    args: &Args,
    fb: &Arc<Framebuffer>,
    usb: &notvm_devices::xhci::XhciInput,
    beeper: Option<notvm_devices::hda::Beeper>,
) -> Option<Setup> {
    if !args.setup_screen.unwrap_or(args.window) || args.firmware.is_none() {
        return None;
    }
    let no_boot = setup::nothing_to_boot(args);
    if args.setup_saved.delay == Some(0) && !no_boot && args.setup_screen != Some(true) {
        return None;
    }
    let view = setup::view_of(args);
    let base = setup::base_for(args, &view);
    let screen = setup::screen_for(args, &view, no_boot, false);
    let (sender, keys) = channel();
    let active = Arc::new(AtomicBool::new(true));
    usb.tap_keys(Some(setup::key_tap(sender, active.clone())));
    let disk = args.disk.clone();
    let keep = move |settings: &notvm_core::setup::Settings| {
        let disk = disk.as_ref().ok_or("the machine has no disk file to keep them beside")?;
        setup::store(disk, &setup::merge(&base, settings)).map_err(|e| e.to_string())
    };
    let beep = beeper.map(|b| Box::new(move |pattern: &[(u32, u32)]| b.play(pattern)) as setup::BeepFn);
    Some(Setup {
        stage: setup::Stage { screen, fb: fb.clone(), keys, beep, keep: Box::new(keep) },
        usb: usb.clone(),
        active,
    })
}

/// What is needed to write the running machine down.
struct Suspender {
    disk: std::path::PathBuf,
    shape: suspend::Shape,
    ram: Arc<mem::GuestRam>,
    screen: Option<Arc<Framebuffer>>,
    /// Set while the machine is being written down, and from then on if it was.
    busy: AtomicBool,
    /// Why this machine cannot be copied while it runs, if it cannot.
    unforkable: Option<&'static str>,
}

impl Suspender {
    /// Stop the machine and write it to its file. On failure it carries on as it was.
    fn suspend(&self, machine: &Machine) -> Result<(), String> {
        // Each request has its own thread. A second one must not reach the code below, whose answer to a failure is
        // to set the machine running again, under the feet of the first.
        if self.busy.swap(true, Ordering::SeqCst) {
            return Err("the machine is already being suspended".into());
        }
        notvm_core::debug!("suspend", "saving");
        let began = std::time::Instant::now();
        let done = self.write_down(machine, |processors, memories| {
            suspend::write(&self.disk, &self.shape, processors, &machine.bus, memories)
        });
        match &done {
            Ok(()) => notvm_core::debug!("suspend", "saved in {} ms", began.elapsed().as_millis()),
            // What went wrong may name the file beside the disk.
            Err(e) => {
                notvm_core::debug!("suspend", "not saved: {}", e.replace(&self.disk.display().to_string(), "<disk>"))
            }
        }
        if done.is_err() {
            self.busy.store(false, Ordering::SeqCst);
        }
        done
    }

    /// Hold the machine, save it as the state of a new one at `to` with a copy of its disk, and let it carry on.
    fn fork(&self, machine: &Machine, to: &std::path::Path) -> Result<(), String> {
        if let Some(why) = self.unforkable {
            return Err(format!("this machine cannot be forked while it runs: {why}"));
        }
        if self.busy.swap(true, Ordering::SeqCst) {
            return Err("the machine is already being suspended".into());
        }
        let done = self.write_down(machine, |processors, memories| {
            snapshot::fork_running(&self.disk, to, |prepare| {
                suspend::write_after(to, &self.shape, processors, &machine.bus, memories, prepare)
            })
        });
        // Written or not, this machine carries on: what it does next is not in the copy.
        if done.is_ok() {
            machine.bus.thaw();
            machine.abandon_suspend();
        }
        self.busy.store(false, Ordering::SeqCst);
        done
    }

    /// Hold the machine and have `write` save it. It stays held if that works, and carries on if it does not.
    fn write_down(
        &self,
        machine: &Machine,
        write: impl FnOnce(&notvm_core::cpus::Processors, &[&[u8]]) -> Result<(), String>,
    ) -> Result<(), String> {
        let processors = match machine.suspend(&|| machine.bus.freeze()) {
            Ok(p) => p,
            Err(e) => {
                machine.bus.thaw();
                machine.abandon_suspend();
                return Err(e);
            }
        };
        // SAFETY: the processors are held and the devices frozen.
        let written = unsafe {
            let mut memories: Vec<&[u8]> = vec![self.ram.bytes()];
            memories.extend(self.screen.as_ref().map(|fb| &*fb.mem.bytes()));
            write(&processors, &memories)
        };
        if written.is_err() {
            machine.bus.thaw();
            machine.abandon_suspend();
        }
        written
    }
}

/// What the machine's network and disks offer that `notvm ctl` can use.
struct Offers {
    helper: Option<Helper>,
    nat: Option<Nat>,
    cable: Option<notvm_devices::e1000::Cable>,
    /// The machine's NVMe disks, which are not to be attached a second time as USB drives.
    own_disks: Vec<std::path::PathBuf>,
    /// The fingerprint reader's fingers, with `--fingerprint`.
    finger: Option<Finger>,
    /// The disk is encrypted, so the memory is not to be written to a file.
    sealed: bool,
}

/// What `notvm ctl` and the app can ask of the running machine.
fn actions(
    machine: &Arc<Machine>,
    screen: Option<Arc<Framebuffer>>,
    usb: Option<notvm_devices::xhci::XhciInput>,
    typing: notvm_display::Typing,
    suspender: Option<Suspender>,
    window: Option<Arc<AtomicU8>>,
    offers: Offers,
) -> control::Actions {
    let Offers { helper, nat, cable, own_disks, finger, sealed } = offers;
    use control::Request;
    let paused = machine.clone();
    let machine = machine.clone();
    let listed = nat.clone();
    let helping = helper.clone();
    let perform = move |request| {
        let screen = || screen.as_ref().ok_or("this machine has no screen");
        let usb = || usb.as_ref().ok_or("this machine has no USB keyboard or pointer");
        match request {
            Request::Immersive(on) => {
                let what = if on { notvm_display::IMMERSIVE_ON } else { notvm_display::IMMERSIVE_OFF };
                window.as_ref().ok_or("this machine has no window")?.store(what, Ordering::SeqCst);
            }
            Request::Shutdown => {
                // A held system cannot hear the button.
                machine.resume();
                press_power_button();
            }
            Request::Stop => {
                machine.bus.power_down();
                restore_terminal();
                std::process::exit(0);
            }
            Request::Suspend | Request::Fork(_) if sealed => {
                return Err("the disk is encrypted, and suspending or forking would write the memory, its secrets \
                            included, to a file in the clear"
                    .into());
            }
            Request::Suspend => {
                suspender.as_ref().ok_or("a disposable machine cannot be suspended")?.suspend(&machine)?;
                // Once the answer has gone out. The machine stays held, and its disk as the file says.
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    restore_terminal();
                    std::process::exit(0);
                });
            }
            Request::Fork(to) => {
                if usb().is_ok_and(|usb| usb.writable_drives()) {
                    return Err("this machine cannot be forked while it runs with a writable USB drive".into());
                }
                suspender.as_ref().ok_or("a disposable machine cannot be forked")?.fork(&machine, &to)?;
            }
            Request::Record { path, seconds, sound } => {
                let length = seconds.map(|s| std::time::Duration::from_secs(s.into()));
                notvm_display::record::begin(screen()?.clone(), &path, length, sound)?;
            }
            Request::RecordStop => notvm_display::record::end()?,
            Request::Gamepad { state, tap } => {
                let usb = usb()?.clone();
                answer(in_turn(move || {
                    if !usb.gamepad(state) {
                        return Err("this machine has no gamepad (--gamepad)".into());
                    }
                    if tap {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        usb.gamepad(Default::default());
                    }
                    Ok(())
                }))?
            }
            Request::Attach(path) => attach(usb()?, &path, &own_disks)?,
            Request::Detach(path) => {
                detach(usb()?, &path)?;
                stick::detached(&path);
            }
            Request::UsbStick { paths, writable } => stick::make(usb()?, &stick::plan(&paths, writable)?)?,
            Request::UsbStickEject => stick::eject_all(usb()?)?,
            Request::Forward(host, guest) => {
                let nat = nat.as_ref().ok_or("this machine has no network")?;
                nat.forward(host, guest).map_err(|e| format!("cannot forward port {host}: {e}"))?;
            }
            Request::Replug => cable.as_ref().ok_or("this machine has no Intel network card")?.replug(),
            Request::Log(on) => {
                notvm_core::log::set_debug(on);
                notvm_core::debug!("ctl", "the debug log is on");
            }
            Request::Pressure(on) => notvm_core::cores::set_pressure(on),
            Request::Send(path) => {
                helper.as_ref().ok_or("this machine was not started with --helper")?.give(&path)?;
            }
            Request::Pause => machine.pause(),
            Request::Resume => machine.resume(),
            Request::Resize(width, height) => {
                if !screen()?.resize(width, height) {
                    return Err("this machine's screen cannot change size".into());
                }
            }
            Request::Type(text) => {
                let usb = usb()?.clone();
                let (strokes, skipped) = typing.keystrokes(&text);
                if skipped > 0 {
                    let layout = typing.layout.name();
                    let hint = if typing.unicode { "" } else { " (--unicode-input types them by code)" };
                    return Err(format!(
                        "{skipped} characters are not on the {layout} layout{hint}; nothing was typed"
                    ));
                }
                in_turn(move || type_strokes(&usb, &strokes));
            }
            Request::Key(chord) => {
                let usb = usb()?.clone();
                let keys = typing.chord(&chord).ok_or("no such key")?;
                answer(in_turn(move || {
                    keys.iter().for_each(|&key| usb.key(key, true));
                    keys.iter().rev().for_each(|&key| usb.key(key, false));
                    Ok(())
                }))?
            }
            Request::Move { x, y } => {
                let (screen, usb) = (screen()?.clone(), usb()?.clone());
                answer(in_turn(move || point(&screen, &usb, (x, y), 0, 0)))?
            }
            Request::Click { x, y, button, count } => {
                let (screen, usb) = (screen()?.clone(), usb()?.clone());
                answer(in_turn(move || point(&screen, &usb, (x, y), button, count)))?
            }
            Request::Push { dx, dy } => {
                let usb = usb()?.clone();
                answer(in_turn(move || {
                    if !usb.absolute() {
                        return Err("only a tablet has a mouse beside it to push with (--pointer tablet)".into());
                    }
                    push_steps(dx, dy).for_each(|(x, y)| usb.push(x, y));
                    Ok(())
                }))?
            }
            Request::Finger(matched) => {
                let finger = finger.as_ref().ok_or("this machine has no fingerprint reader (--fingerprint)")?;
                finger.touch(matched, notvm_devices::usb_fingerprint::ASK_WAIT)?;
            }
            Request::Touch(touch) => {
                let usb = usb()?.clone();
                answer(in_turn(move || {
                    if !usb.has_touchpad() {
                        return Err("this machine has no touchpad (--pointer touchpad)".into());
                    }
                    for frame in touch.frames() {
                        usb.touchpad(&frame.fingers, frame.button);
                        std::thread::sleep(std::time::Duration::from_millis(touch::FRAME_MS * frame.frames));
                    }
                    Ok(())
                }))?
            }
            Request::Screenshot { path, width } => {
                let picture = screen()?.picture_within(width.unwrap_or(u32::MAX));
                shot::keep(&path, &picture, |png| write_whole(&path, png))
                    .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
            }
        }
        Ok(())
    };
    control::Actions {
        perform: Box::new(perform),
        paused: Box::new(move || paused.paused()),
        ports: Box::new(move || listed.as_ref().map(Nat::forwards).unwrap_or_default()),
        helper: Box::new(move || helping.as_ref().map(Helper::answering)),
    }
}

/// Plug the drive image at `path` into the running machine.
fn attach(
    usb: &notvm_devices::xhci::XhciInput,
    path: &std::path::Path,
    own_disks: &[std::path::PathBuf],
) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let file = |p: &std::path::Path| std::fs::metadata(p).map(|m| (m.dev(), m.ino()));
    let wanted = file(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if own_disks.iter().any(|disk| file(disk).is_ok_and(|disk| disk == wanted)) {
        return Err("that is one of this machine's own disks".into());
    }
    if suspend::file_of(path).exists() {
        return Err(format!("{} is the disk of a suspended machine, which writing to it would spoil", path.display()));
    }
    // Said before the image is opened: its own lock on the file would read as another program's.
    if usb.is_attached(wanted.0, wanted.1) {
        return Err("that file is already attached".into());
    }
    let drive = notvm_devices::usb_disk::UsbDisk::open(path).map_err(|e| e.to_string())?;
    usb.plug(Arc::new(drive))
}

/// Pull out the drive made from the image at `path`.
fn detach(usb: &notvm_devices::xhci::XhciInput, path: &std::path::Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let file = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    usb.unplug(file.dev(), file.ino())
}

/// Put the pointer on a pixel of the guest's screen, and click there `count` times.
fn point(
    screen: &Framebuffer,
    usb: &notvm_devices::xhci::XhciInput,
    (x, y): (u32, u32),
    button: u8,
    count: u8,
) -> Result<(), String> {
    if !usb.absolute() {
        return Err("this machine has a mouse, which cannot be told where to go (--pointer tablet)".into());
    }
    let (width, height) = screen.picture_size();
    if x >= width || y >= height {
        return Err(format!("the screen is {width}x{height}"));
    }
    // The middle of the pixel, so that rounding in the guest lands on it.
    let along = |at: u32, size: u32| {
        ((u64::from(at) * 2 + 1) * u64::from(notvm_display::POINTER_MAX) / (u64::from(size) * 2)) as u16
    };
    let (x, y) = (along(x, width), along(y, height));
    usb.pointer(x, y, 0, 0, 0);
    let pause = std::time::Duration::from_millis(30);
    for _ in 0..count {
        std::thread::sleep(pause);
        usb.pointer(x, y, button, 0, 0);
        std::thread::sleep(pause);
        usb.pointer(x, y, 0, 0, 0);
    }
    Ok(())
}

/// A motion cut into the steps a mouse report holds.
fn push_steps(mut dx: i32, mut dy: i32) -> impl Iterator<Item = (i8, i8)> {
    std::iter::from_fn(move || {
        if (dx, dy) == (0, 0) {
            return None;
        }
        let (x, y) = (dx.clamp(-127, 127), dy.clamp(-127, 127));
        (dx, dy) = (dx - x, dy - y);
        Some((x as i8, y as i8))
    })
}

/// A new file at `tmp`, to be renamed over `target`: private to the user (the screen may show anything), unless
/// `target` is there already, whose mode it takes so that replacing a file does not change who can read it.
fn create_private(tmp: &std::path::Path, target: &std::path::Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(tmp)?;
    if let Ok(old) = std::fs::metadata(target) {
        file.set_permissions(std::fs::Permissions::from_mode(old.permissions().mode() & 0o7777))?;
    }
    Ok(file)
}

/// Write a file in one step, so that readers never see half of it.
fn write_whole(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    // One at a time, as they share the name, which a sandboxed process has to be given beforehand.
    static ONE: Mutex<()> = Mutex::new(());
    let _guard = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = broker::temporary(path, std::process::id());
    // Never through a link someone else left at that name.
    let _ = std::fs::remove_file(&tmp);
    create_private(&tmp, path)?.write_all(bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Press and release the guest's power button, which its operating system takes as a request to shut down.
fn press_power_button() {
    // A system that has switched its display off takes the next press as "wake up" and does nothing more, so it is
    // woken first, as a person would, by moving the mouse.
    if let Some(usb) = MOUSE.get().cloned() {
        std::thread::spawn(move || {
            usb.nudge();
            std::thread::sleep(std::time::Duration::from_secs(2));
            pulse_power_button();
        });
    } else {
        pulse_power_button();
    }
}

/// The virtual USB mouse, if the machine has USB.
static MOUSE: std::sync::OnceLock<notvm_devices::xhci::XhciInput> = std::sync::OnceLock::new();

fn pulse_power_button() {
    Gic::set_spi(32 + boot::POWER_BUTTON_SPI, true);
    Gic::set_spi(32 + boot::POWER_BUTTON_SPI, false);
}

/// The window's input, delivered to the virtual USB keyboard and mouse.
struct UsbInput(Option<notvm_devices::xhci::XhciInput>, notvm_display::Typing);

impl notvm_display::Input for UsbInput {
    fn key(&self, usage: u8, down: bool) {
        if let Some(usb) = &self.0 {
            usb.key(usage, down);
        }
    }

    fn mouse(&self, dx: i8, dy: i8, buttons: u8, wheel: i16) {
        if let Some(usb) = &self.0 {
            usb.mouse(dx, dy, buttons, wheel);
        }
    }

    fn absolute(&self) -> bool {
        self.0.as_ref().is_some_and(|usb| usb.absolute())
    }

    fn pointer(&self, x: u16, y: u16, buttons: u8, wheel: i16, pan: i16) {
        if let Some(usb) = &self.0 {
            usb.pointer(x, y, buttons, wheel, pan);
        }
    }

    fn push(&self, dx: i8, dy: i8) {
        if let Some(usb) = &self.0 {
            usb.push(dx, dy);
        }
    }

    fn touchpad(&self) -> bool {
        self.0.as_ref().is_some_and(|usb| usb.has_touchpad())
    }

    fn touch(&self, fingers: &[notvm_display::Finger], button: bool) {
        use notvm_devices::xhci::usb::Contact;
        if let Some(usb) = &self.0 {
            let contacts: Vec<Contact> = fingers.iter().map(|f| Contact { id: f.id, x: f.x, y: f.y }).collect();
            usb.touchpad(&contacts, button);
        }
    }

    fn typing(&self) -> notvm_display::Typing {
        self.1
    }

    fn key_in_order(&self, usage: u8, down: bool) {
        if let Some(usb) = self.0.clone() {
            in_turn(move || usb.key(usage, down));
        }
    }

    fn focus(&self, focused: bool) {
        FOCUSED.store(focused, Ordering::SeqCst);
    }

    fn type_keys(&self, strokes: Vec<notvm_display::Stroke>) {
        if let Some(usb) = self.0.clone() {
            in_turn(move || type_strokes(&usb, &strokes));
        }
    }
}

/// Write the screen to `path` as PNG, replacing the file in one step so readers never see half a picture.
fn save_screenshot(fb: &Framebuffer, path: &str) {
    static LOCK: Mutex<()> = Mutex::new(()); // the periodic writer and the exit handler share the temporary file
    let _guard = LOCK.lock().unwrap();
    let tmp = format!("{path}.tmp");
    // Made anew: a link left under that name, in a folder others can write to, is not followed.
    let _ = std::fs::remove_file(&tmp);
    let write = |png: &[u8]| {
        let mut file = create_private(std::path::Path::new(&tmp), std::path::Path::new(path))?;
        std::io::Write::write_all(&mut file, png)?;
        std::fs::rename(&tmp, path)
    };
    if let Err(e) = shot::keep(std::path::Path::new(path), &fb.picture_within(u32::MAX), write) {
        eprintln!("notvm: cannot write {path}: {e}");
    }
}

/// Type `text` on the virtual USB keyboard after the guest has had time to boot.
fn usb_type(input: notvm_devices::xhci::XhciInput, text: &str) {
    let delay: u64 = std::env::var("NOTVM_USB_DELAY").ok().and_then(|v| v.parse().ok()).unwrap_or(40);
    // NOTVM_USB_REPEAT=<secs> repeats the text periodically (handy for tests that can't time a single press).
    let repeat: Option<u64> = std::env::var("NOTVM_USB_REPEAT").ok().and_then(|v| v.parse().ok());
    std::thread::sleep(std::time::Duration::from_secs(delay));
    loop {
        type_once(&input, text);
        match repeat {
            Some(r) => std::thread::sleep(std::time::Duration::from_secs(r)),
            None => return,
        }
    }
}

fn type_once(input: &notvm_devices::xhci::XhciInput, text: &str) {
    let (input, strokes) = (input.clone(), notvm_display::keystrokes(text).0);
    let _ = in_turn(move || type_strokes(&input, &strokes)).recv();
}

/// Do `job` after the input asked for before it: typed text, keys and clicks reach the guest from one thread, so a
/// key or click sent during a long paste comes after it, not in the middle of it. The receiver gets what `job`
/// returns, for whoever wants to wait.
fn in_turn<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    type Job = Box<dyn FnOnce() + Send>;
    static QUEUE: std::sync::OnceLock<Sender<Job>> = std::sync::OnceLock::new();
    let queue = QUEUE.get_or_init(|| {
        let (queue, jobs) = channel::<Job>();
        std::thread::spawn(move || jobs.into_iter().for_each(|job| job()));
        queue
    });
    let (done, result) = channel();
    // The thread lasts as long as the process, so the job is taken. Nobody may be waiting for what it returns.
    let _ = queue.send(Box::new(move || drop(done.send(job()))));
    result
}

/// What to tell whoever asked for input. It is waited for briefly, not until a long paste ahead of it is over:
/// they would give up first and take the machine for hung. It happens all the same.
fn answer(result: Receiver<Result<(), String>>) -> Result<(), String> {
    result.recv_timeout(std::time::Duration::from_secs(1)).unwrap_or(Ok(()))
}

/// Between typed characters. A guest program that is busy for a moment keeps only so much unread input (a Linux
/// console, some ten characters' worth) and silently drops the rest; at this pace it can be away for a tenth of a
/// second, and a long command still arrives in under one.
const KEY_PACE: std::time::Duration = std::time::Duration::from_millis(10);

/// Press and release keys one after another, `KEY_PACE` apart.
fn type_strokes(input: &notvm_devices::xhci::XhciInput, strokes: &[notvm_display::Stroke]) {
    for events in notvm_display::key_events(strokes) {
        for (usage, down) in events {
            input.key(usage, down);
        }
        std::thread::sleep(KEY_PACE);
    }
}

#[cfg(test)]
mod link_tests {
    #[test]
    fn names_are_encoded_for_links() {
        assert_eq!(super::percent_encode("Arch Linux"), "Arch%20Linux");
        assert_eq!(super::percent_encode("é/x"), "%C3%A9%2Fx");
    }

    #[test]
    fn a_long_push_is_sent_in_steps_a_mouse_report_holds() {
        let steps = |dx, dy| super::push_steps(dx, dy).collect::<Vec<_>>();
        assert_eq!(steps(0, 0), []);
        assert_eq!(steps(-5, 3), [(-5, 3)]);
        assert_eq!(steps(300, -130), [(127, -127), (127, -3), (46, 0)]);
    }

    #[test]
    fn a_second_drive_has_a_neighbouring_serial() {
        assert_eq!(super::second_serial("S5H7NS0N123456"), "S5H7NS0N123463");
        assert_eq!(super::second_serial("S5H7NS0N129998"), "S5H7NS0N120005");
        assert_eq!(super::second_serial("S4EVNM0R603821J"), "S4EVNM0R603828J");
        assert_eq!(super::second_serial("ABC"), "ABC2");
    }
}

#[cfg(test)]
mod input_tests {
    use super::{answer, in_turn};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    #[test]
    fn input_keeps_its_order_and_nobody_waits_out_a_long_paste() {
        let done = Arc::new(Mutex::new(Vec::new()));
        let (first, second) = (done.clone(), done.clone());
        let asked = Instant::now();
        in_turn(move || {
            std::thread::sleep(Duration::from_secs(3));
            first.lock().unwrap().push("paste");
        });
        let key = in_turn(move || {
            second.lock().unwrap().push("key");
            Ok(())
        });
        // Within the two seconds the app waits.
        assert_eq!(answer(key), Ok(()));
        assert!(asked.elapsed() < Duration::from_secs(2));
        // It still happens, after the paste.
        in_turn(|| ()).recv().unwrap();
        assert_eq!(*done.lock().unwrap(), ["paste", "key"]);
        assert_eq!(answer(in_turn(|| Err("off the screen".to_string()))), Err("off the screen".to_string()));
    }
}

#[cfg(test)]
mod socket_tests {
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_serial_socket_is_closed_to_others_from_the_moment_it_exists() {
        let path = std::env::temp_dir().join(format!("notvm-serial-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = super::bind_private(path.to_str().unwrap()).unwrap();
        // No chmod has been done: the mask alone shut it.
        assert_eq!(std::fs::symlink_metadata(&path).unwrap().permissions().mode() & 0o077, 0);
        drop(listener);
        std::fs::remove_file(&path).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_is_given_where_it_is_asked_for() {
        let help = |line: &str| help_for(&line.split_whitespace().map(String::from).collect::<Vec<_>>());
        for line in ["--help", "-h", "help", "run --help", "run -h", "help run"] {
            assert_eq!(help(line), Some(USAGE), "{line}");
        }
        for command in ["snapshot", "ctl", "img", "report", "scorecard", "guest", "ssh", "completions"] {
            let text = help(&format!("{command} --help")).unwrap();
            assert!(text.starts_with(&format!("usage: notvm {command}")), "{command}: {text}");
            assert_eq!(help(&format!("help {command}")), Some(text));
        }
        // A machine may be called that, and ssh has a -h of its own.
        for line in
            ["", "run", "run -- --help", "ssh me@web -- -h", "ctl disk.img type --help", "help nonsense", "--disk a"]
        {
            assert_eq!(help(line), None, "{line}");
        }
    }

    #[test]
    fn a_screenshot_is_private_and_replacing_one_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("notvm-cli-shot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("screen.png");
        write_whole(&path, b"one").unwrap();
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_whole(&path, b"two").unwrap();
        assert_eq!((std::fs::read(&path).unwrap(), mode(&path)), (b"two".to_vec(), 0o644));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn processors_past_what_the_mac_gives_a_machine_are_refused() {
        assert!(check_cpus(1, 64).is_ok());
        assert!(check_cpus(17, 64).is_ok());
        assert!(check_cpus(64, 64).is_ok());
        assert_eq!(check_cpus(65, 64).unwrap_err(), "--cpus takes 1 to 64 on this Mac, not 65");
        assert_eq!(check_cpus(0, 64).unwrap_err(), "--cpus takes 1 to 64 on this Mac, not 0");
        // More than there is room for between the redistributors and the UART.
        assert!(check_cpus(121, 512).is_err());
    }

    #[test]
    fn a_qcow2_or_vmdk_file_is_refused_as_a_disk_and_left_alone() {
        let path = std::env::temp_dir().join(format!("notvm-cli-{}.img", std::process::id()));
        std::fs::write(&path, b"QFI\xfb\0\0\0\x03").unwrap();
        for option in ["--disk", "--second-disk"] {
            let line = ["--kernel", "k", option, path.to_str().unwrap()];
            let args = parse_args(line.map(String::from).to_vec());
            let said = check_disks(&args).unwrap_err().to_string();
            assert!(said.contains("qcow2") && said.contains("notvm img import"), "{option}: {said}");
        }
        assert_eq!(std::fs::read(&path).unwrap(), b"QFI\xfb\0\0\0\x03");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn each_machine_on_a_network_between_machines_has_an_address_of_its_own() {
        let mac = |pid_or_disk: &str| address_of(pid_or_disk);
        assert_eq!(mac("/a.img"), mac("/a.img"));
        assert_ne!(mac("/a.img"), mac("/b.img"));
        let line = ["--kernel", "k", "--vm-network", "d"];
        let parsed = parse_args(line.map(String::from).to_vec());
        assert_ne!(parsed.profile.nic_mac, notvm_core::smbios::HardwareProfile::default().nic_mac);
    }

    fn with_laptop(more: &[&str]) -> Args {
        let path = std::env::temp_dir().join(format!("notvm-laptop-{}-{}.profile", std::process::id(), more.len()));
        std::fs::write(&path, "preset = \"thinkpad-t14s-gen-6\"\n").unwrap();
        let mut line: Vec<String> =
            ["--kernel", "k", "--profile", path.to_str().unwrap()].iter().chain(more).map(|s| s.to_string()).collect();
        let args = parse_args(std::mem::take(&mut line));
        std::fs::remove_file(path).unwrap();
        args
    }

    #[test]
    fn a_laptop_profile_sets_the_defaults_that_were_not_asked_for_and_nothing_for_other_machines() {
        let laptop = notvm_core::laptops::by_id("thinkpad-t14s-gen-6").unwrap();
        let host = std::thread::available_parallelism().unwrap().get() as u32;
        let args = with_laptop(&[]);
        assert_eq!(args.cpus, laptop.default_cpus.min(host));
        assert!(args.mem_mb >= 128 && args.mem_mb <= laptop.default_mem_mib as usize);
        assert_eq!(args.profile.ram_bytes, (args.mem_mb as u64) << 20);
        assert!(!args.midr_profile, "the processor ID stays Apple's unless --midr profile asks");
        // What the user gives counts.
        let args = with_laptop(&["--cpus", "2", "--mem", "1024", "--midr", "profile"]);
        assert_eq!((args.cpus, args.mem_mb, args.midr_profile), (2, 1024, true));
        assert_eq!(args.profile.ram_bytes, 1024 << 20);
        // A machine with no laptop: the old defaults, and the old memory in SMBIOS.
        let plain = parse_args(["--kernel", "k"].map(String::from).to_vec());
        assert_eq!((plain.cpus, plain.mem_mb), (1, 2048));
        assert_eq!(plain.profile.ram_bytes, notvm_core::smbios::HardwareProfile::default().ram_bytes);
    }

    #[test]
    fn the_hardware_a_machine_is_shown_is_the_revision_beside_its_disk() {
        use notvm_core::hardware::{CURRENT, V0_9};
        let dir = std::env::temp_dir().join(format!("notvm-revision-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let machine = |name: &str, identity: Option<&str>, more: &[&str]| {
            let disk = dir.join(name);
            std::fs::write(&disk, "data").unwrap();
            if let Some(text) = identity {
                std::fs::write(dir.join(format!("{name}.identity")), text).unwrap();
            }
            let mut line = vec!["--kernel", "k", "--disk", disk.to_str().unwrap()];
            line.extend_from_slice(more);
            parse_args(line.into_iter().map(String::from).collect())
        };
        // Nothing beside the disk: v0.9.0's hardware, and no identity either.
        let none = machine("none.img", None, &[]);
        assert_eq!((none.profile.hardware, none.own), (V0_9, None));
        assert!(!none.profile.has_own_hardware());
        // Files of 0.8 (--stealth) and of 0.9 (the mark): the same as then.
        let eight = machine("eight.img", Some("00000000000000ab\n"), &["--stealth"]);
        assert_eq!((eight.profile.hardware, eight.profile.has_own_hardware()), (V0_9, false));
        let nine = machine("nine.img", Some("00000000000000ab\ndefault\n"), &[]);
        assert_eq!((nine.profile.hardware, nine.profile.has_own_hardware()), (V0_9, false));
        assert_eq!(nine.profile.gpu_renderer(), None);
        // One made now, and one that was given the line.
        let now = machine("now.img", Some("00000000000000ab\ndefault\nhardware 2\n"), &[]);
        assert_eq!((now.profile.hardware, now.profile.has_own_hardware()), (CURRENT, true));
        assert!(now.profile.gpu_renderer().is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn bridged(more: &[&str]) -> Args {
        let line: Vec<String> =
            ["--kernel", "k", "--bridge", "en0"].iter().chain(more).map(|s| s.to_string()).collect();
        parse_args(line)
    }

    #[test]
    fn a_machine_name_that_begins_with_a_dash_is_a_value_and_never_an_option() {
        let parse = |more: &[&str]| {
            let line: Vec<String> = ["--kernel", "k"].iter().chain(more).map(|s| s.to_string()).collect();
            parse_args(line)
        };
        for name in ["-x", "--window", "--share", "-", "--", "--sandbox"] {
            let args = parse(&["--title", name]);
            assert_eq!(args.title, name);
            assert!(!args.window && args.share.is_none() && args.sandbox.is_none(), "{name}");
        }
        assert_eq!(percent_encode("-x"), "-x", "in a notvm:// address it is part of the path");
    }

    #[test]
    fn a_share_has_no_quota_unless_asked_and_a_cap_on_one_file() {
        let parse = |more: &[&str]| {
            let line: Vec<String> = ["--kernel", "k"].iter().chain(more).map(|s| s.to_string()).collect();
            parse_args(line)
        };
        let plain = parse(&["--share", "/x"]);
        assert_eq!((plain.share_quota, plain.share_file_max), (None, 1 << 40));
        let limited = parse(&["--share", "/x", "--share-quota", "512", "--share-file-max", "64"]);
        assert_eq!((limited.share_quota, limited.share_file_max), (Some(512 << 20), 64 << 20));
        assert_eq!(parse(&["--share", "/x", "--share-file-max", "0"]).share_file_max, u64::MAX);
        assert_eq!(mebibytes("18446744073709551615"), None, "too big for bytes");
        assert_eq!(mebibytes("x"), None);
    }

    #[test]
    fn a_printed_document_is_opened_only_when_asked() {
        let parse = |more: &[&str]| {
            let line: Vec<String> = ["--kernel", "k"].iter().chain(more).map(|s| s.to_string()).collect();
            parse_args(line)
        };
        assert!(!parse(&["--printing"]).print_open, "off unless asked for");
        assert!(!parse(&[]).print_open);
        let asked = parse(&["--printing", "--print-open"]);
        assert!(asked.printing && asked.print_open);
    }

    #[test]
    fn a_bridge_is_parsed_and_gives_the_machine_an_address_of_its_own() {
        let args = bridged(&["--net-down", "100", "--net-up", "20", "--pcap", "x.pcap", "--nic", "usb"]);
        assert_eq!(args.bridge.as_deref(), Some("en0"));
        assert!(check_bridge(&args).is_ok(), "limits, capture and the USB adapter go with a bridge");
        // Not the one every machine is made with: two on one LAN would clash.
        assert_ne!(args.profile.nic_mac, notvm_core::smbios::HardwareProfile::default().nic_mac);
        // One that was asked for stays.
        let mine = bridged(&["--mac", "02:00:00:aa:bb:cc"]);
        assert_eq!(mine.profile.nic_mac, [2, 0, 0, 0xaa, 0xbb, 0xcc]);
        assert!(parse_args(["--kernel", "k"].map(String::from).to_vec()).bridge.is_none());
    }

    #[test]
    fn a_bridge_refuses_what_only_the_nat_has_and_says_why() {
        type Change = fn(&mut Args);
        let changes: [(&str, Change); 9] = [
            ("--no-net", |a| a.net = false),
            ("--vm-network", |a| a.vm_network = Some("d".into())),
            ("--host-only", |a| a.host_only = true),
            ("--forward", |a| a.forwards = vec![(2222, 22)]),
            ("--host-port", |a| a.host_ports = vec![8080]),
            ("--web-share", |a| a.web_share = Some(("/x".into(), true))),
            ("--helper", |a| a.helper = true),
            ("--printing", |a| a.printing = true),
            ("--block-ntp", |a| a.block_ntp = true),
        ];
        for (option, change) in changes {
            let mut args = bridged(&[]);
            change(&mut args);
            let said = check_bridge(&args).unwrap_err();
            assert!(said.starts_with("--bridge cannot go with ") && said.contains(option), "{option}: {said}");
            assert!(said.len() > option.len() + 30, "{option} is refused without a reason: {said}");
        }
        let mut stealthy = bridged(&[]);
        stealthy.stealth = Some(1);
        let said = check_bridge(&stealthy).unwrap_err();
        assert!(said.contains("--stealth") && said.contains("router"), "{said}");
    }

    #[test]
    fn a_machine_can_start_at_a_date() {
        let parse =
            |more: &[&str]| parse_args(["--kernel", "k"].iter().chain(more).map(|s| s.to_string()).collect::<Vec<_>>());
        let a = parse(&["--clock", "2019-03-01T09:30:00Z", "--block-ntp"]);
        assert_eq!((a.clock, a.clock_frozen, a.block_ntp), (Some(1_551_432_600), None, true));
        assert_eq!(clock_warning(&a), None);
        // The firmware is made older than the date, and without one it is left as it is.
        let released = notvm_core::date::parse_smbios(&a.profile.bios_date).unwrap();
        assert!(released < 1_551_432_600 / 86_400, "{}", a.profile.bios_date);
        assert_eq!(parse(&[]).profile.bios_date, notvm_core::smbios::HardwareProfile::default().bios_date);
        assert_eq!(parse(&["--clock", "2019-03-01", "--clock-run", "frozen"]).clock_frozen, Some(true));
        assert_eq!(parse(&["--clock", "2019-03-01", "--clock-run", "running"]).clock_frozen, Some(false));
    }

    #[test]
    fn a_clock_the_network_can_put_right_is_warned_of() {
        let parse = |more: &[&str]| {
            parse_args(["--kernel", "k", "--clock", "2019-03-01"].iter().chain(more).map(|s| s.to_string()).collect())
        };
        let said = clock_warning(&parse(&[])).unwrap();
        assert!(said.contains("2019-03-01T00:00:00Z") && said.contains("--block-ntp"), "{said}");
        // Where nothing can be reached there is nothing to warn of.
        assert_eq!(clock_warning(&parse(&["--no-net"])), None);
        assert_eq!(clock_warning(&parse(&["--host-only"])), None);
        assert_eq!(clock_warning(&parse(&["--block-ntp"])), None);
        let mut bridged = parse(&[]);
        bridged.bridge = Some("en0".into());
        assert!(clock_warning(&bridged).unwrap().contains("does not pass the NAT"));
    }

    #[test]
    fn the_name_of_the_interface_is_checked_at_the_start() {
        for bad in ["", "en0;ls", "../en0", "lo0", "en 0", "12"] {
            let mut args = bridged(&[]);
            args.bridge = Some(bad.into());
            let said = check_bridge(&args).unwrap_err();
            assert!(said.starts_with("--bridge: "), "{bad:?}: {said}");
        }
        for good in ["en0", "en1", "bridge0"] {
            let mut args = bridged(&[]);
            args.bridge = Some(good.into());
            assert!(check_bridge(&args).is_ok(), "{good}");
        }
    }

    #[test]
    fn nested_virtualization_is_refused_where_it_cannot_be_had() {
        assert!(check_nested(true, false, false).is_ok());
        assert!(check_nested(false, false, false).unwrap_err().contains("M3 or newer"));
        assert!(check_nested(true, true, false).unwrap_err().contains("--gdb"));
        assert!(check_nested(true, false, true).unwrap_err().contains("--kernel"));
    }
}

#[cfg(test)]
mod hotplug_tests {
    use super::{attach, detach};
    use notvm_devices::xhci::Xhci;
    use std::sync::Arc;

    #[test]
    fn only_a_free_image_of_the_right_kind_is_attached() {
        let dir = std::env::temp_dir().join(format!("notvm-attach-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ram = Arc::new(notvm_core::mem::GuestRam::new(0x4000_0000, 1 << 16));
        let (_xhci, usb) = Xhci::with_irq(ram, Box::new(|_| {}));
        let file = |name: &str, bytes: &[u8]| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let own = [file("disk.img", &[0; 4096])];
        let (stick, qcow, asleep) =
            (file("stick.img", &[0; 4096]), file("foreign.img", b"QFI\xfb\0\0\0\x03"), file("asleep.img", &[0; 4096]));
        file("asleep.img.suspend", b"memory");
        std::os::unix::fs::symlink(&own[0], dir.join("link.img")).unwrap();
        let refused = |path: &std::path::Path| attach(&usb, path, &own).unwrap_err();
        assert!(refused(&own[0]).contains("own disks"));
        assert!(refused(&dir.join("link.img")).contains("own disks"));
        assert!(refused(&qcow).contains("qcow2"));
        assert!(refused(&asleep).contains("suspended"));
        assert!(refused(&dir).contains("not a file"));
        assert!(!refused(&dir.join("not-there.img")).is_empty());
        attach(&usb, &stick, &own).unwrap();
        assert!(refused(&stick).contains("already attached") && usb.writable_drives());
        detach(&usb, &stick).unwrap();
        assert!(detach(&usb, &stick).unwrap_err().contains("not attached"));
        // Let go of at once, and so free to be attached again. A program another test is starting holds a copy of the
        // open file, and its lock with it, for a moment.
        let free = (0..500).any(|_| {
            attach(&usb, &stick, &own).is_ok() || {
                std::thread::sleep(std::time::Duration::from_millis(10));
                false
            }
        });
        assert!(free);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
