mod actions;
mod broker;
mod completions;
mod config;
mod confine;
mod control;
mod gdb;
mod guest;
mod img;
mod launch;
mod options;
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
mod weblink;

use actions::{actions, Offers, Suspender};
use options::{help_for, usage};
pub(crate) use options::{parse_args, Args};

use notvm_core::boot;
use notvm_core::fb::Framebuffer;
use notvm_core::machine::Machine;
use notvm_core::mem::GuestRam;
use notvm_devices::encrypted;
use notvm_devices::flash::Flash;
use notvm_devices::pl011::{Clients, Pl011};
use notvm_devices::tpm::libtpms::Libtpms;
use notvm_devices::tpm::Tpm;
use notvm_hv::{ffi::*, Gic, Vm};
use notvm_net::nat::Nat;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

/// Whether the window is the one in front, for the gamepad: what is held on it stays with the Mac otherwise.
static FOCUSED: std::sync::LazyLock<Arc<AtomicBool>> = std::sync::LazyLock::new(|| Arc::new(AtomicBool::new(true)));

/// The machine, for the console's way of quitting, which is set up before there is one.
static RUNNING: std::sync::OnceLock<Arc<Machine>> = std::sync::OnceLock::new();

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
        match (args.net, args.usb_nic, args.virtio_nic) {
            (false, ..) => "none",
            (true, true, _) => "usb",
            (true, false, true) => "virtio",
            (true, false, false) => "intel",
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
    share_console(listener, uart);
    Ok(())
}

/// The most programs attached to the serial console's socket at once.
const CONSOLE_CLIENTS: usize = 16;

/// Attach whoever connects to `listener` to the console, up to [`CONSOLE_CLIENTS`]. Returns the list of them, which one
/// that goes away leaves at once.
fn share_console(listener: std::os::unix::net::UnixListener, uart: Arc<Mutex<Pl011>>) -> Clients {
    let clients = Clients::default();
    uart.lock().unwrap().share(clients.clone());
    let attached = clients.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            // A program that stops reading is let go rather than holding the console up.
            let _ = stream.set_write_timeout(Some(std::time::Duration::from_millis(100)));
            let stream = Arc::new(stream);
            {
                let mut clients = clients.lock().unwrap();
                if clients.len() >= CONSOLE_CLIENTS {
                    notvm_core::debug_limited!(20, "serial", "too many programs on the console: one refused");
                    continue; // the connection is closed
                }
                clients.push(stream.clone());
            }
            let (typing, uart) = (stream.clone(), uart.clone());
            let all = clients.clone();
            let started = std::thread::Builder::new().name("console".into()).spawn(move || {
                let mut buf = [0u8; 256];
                while let Ok(n @ 1..) = (&*typing).read(&mut buf) {
                    let mut uart = uart.lock().unwrap();
                    for &b in &buf[..n] {
                        uart.push_rx(b);
                    }
                }
                // One that has only finished typing may still be reading what the console prints.
                while still_there(&typing) {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
                all.lock().unwrap().retain(|client| !Arc::ptr_eq(client, &typing));
            });
            if started.is_err() {
                clients.lock().unwrap().retain(|client| !Arc::ptr_eq(client, &stream));
            }
        }
    });
    attached
}

/// Whether the other end of `stream` can still be written to.
fn still_there(stream: &std::os::unix::net::UnixStream) -> bool {
    use std::os::fd::AsRawFd;
    // SAFETY: an open descriptor of ours, and no bytes to send: nothing is read from the null address.
    let sent = unsafe { libc::send(stream.as_raw_fd(), std::ptr::null(), 0, 0) };
    // A program that is only behind with its reading has not gone.
    sent == 0 || std::io::Error::last_os_error().kind() == std::io::ErrorKind::WouldBlock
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

/// When a VPN on the Mac goes up or down, or it moves to another network, replug the cable as after a sleep, so that
/// the guest asks for its address and name servers again and drops what was made for the old network.
fn replug_after_route_change(cable: notvm_devices::e1000::Cable) {
    let watched = notvm_net::routes::on_change(move || {
        eprintln!("notvm: the Mac's network routes changed: replugging the guest's cable");
        cable.replug();
    });
    if let Err(e) = watched {
        eprintln!("notvm: cannot watch the Mac's routes: {e}");
    }
}

/// Why a running machine cannot be forked (`notvm ctl … fork`), if it cannot.
fn unforkable(second_disk: bool, nvram: bool, nested: bool) -> Option<&'static str> {
    if second_disk {
        Some("the second disk would be shared by both machines")
    } else if nvram {
        Some("the UEFI variables are not beside the disk (--nvram)")
    } else if nested {
        Some("it was started with --nested")
    } else {
        None
    }
}

/// Whether `--nested` can be done: the Mac has to offer the hypervisor's level (`supported`); the debugger reads only
/// the registers of the guest's own level, so it cannot go with it.
fn check_nested(supported: bool, gdb: bool) -> Result<(), String> {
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
    let main = args.disk.as_deref().map(std::path::Path::new);
    let nvram = args.nvram.as_deref().map(std::path::Path::new);
    let first = args.disk.iter().map(|disk| (true, disk));
    for (first, disk) in first.chain(args.second_disk.iter().map(|disk| (false, disk))) {
        let disk = std::path::Path::new(disk);
        if notvm_devices::image::is_cow(disk) || encrypted::is_encrypted(disk) {
            continue;
        }
        // Without firmware there are no variables, and a disk that is thrown away leaves nothing: neither shows a run.
        let keeps_nothing = args.firmware.is_none() || first && args.disposable;
        let line = notvm_devices::import::refuse_at_start(disk, main, nvram, keeps_nothing)?;
        // Both the supervisor and the machine's own process come by here.
        if let Some(line) = line.filter(|_| !supervisor::is_vmm()) {
            eprintln!("{line}");
        }
    }
    // A USB drive is written to where it lies, and is looked at here, before this run puts variables beside the first
    // disk, which would let any through. Opening it looks again, and says the line for one that is let through.
    for image in args.usb_images.iter().filter(|_| args.usb) {
        let image = std::path::Path::new(image);
        if !notvm_devices::image::is_cow(image) && !encrypted::is_encrypted(image) {
            notvm_devices::import::refuse_at_start(image, main, nvram, args.firmware.is_none())?;
        }
    }
    Ok(())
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
    if let Err(e) = launch::run() {
        // As every other complaint is written, which is how the app finds it among the console's lines.
        eprintln!("notvm: {e}");
        std::process::exit(1);
    }
}

/// Whether a panic's message is `println!` or `eprintln!` finding that its reader has gone.
fn cut_off(message: &str) -> bool {
    message.starts_with("failed printing to ") && message.ends_with(&format!("(os error {})", libc::EPIPE))
}

/// A command whose reader goes away, as `head` does, ends as other Unix tools do: by the signal for it, saying nothing,
/// where `println!` would panic and leave a crash report. The signal itself stays ignored, so that a write to a child
/// or a socket that has gone is still an error. A machine does not keep this: `std::panic::take_hook` takes it off.
fn end_quietly_if_cut_off() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if info.payload().downcast_ref::<String>().is_some_and(|message| cut_off(message)) {
            // SAFETY: gives the signal back its usual effect, which ends the process.
            unsafe {
                libc::signal(libc::SIGPIPE, libc::SIG_DFL);
                libc::raise(libc::SIGPIPE);
            }
        }
        default(info);
    }));
}

/// Whether the files a machine is made from can be read, so that a mistyped name is said at once, by name, before
/// anything is made beside it.
fn readable(what: &str, path: &str) -> Result<(), String> {
    std::fs::File::open(path).map(drop).map_err(|e| format!("cannot open the {what} {path}: {e}"))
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
            std::process::exit(notvm_core::machine::reset_exit_code());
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

/// Put the pointer on a pixel of one of the guest's monitors, counted from the first, whose screen is `first`, and
/// click there `count` times.
fn point(
    first: &Framebuffer,
    monitor: usize,
    usb: &notvm_devices::xhci::XhciInput,
    (x, y): (u32, u32),
    button: u8,
    count: u8,
) -> Result<(), String> {
    if !usb.absolute() {
        return Err("this machine has a mouse, which cannot be told where to go (--pointer tablet)".into());
    }
    let other = monitor.checked_sub(1).and_then(|at| first.other_monitors().get(at).cloned());
    let (width, height) = other.as_deref().unwrap_or(first).picture_size();
    if x >= width || y >= height {
        return Err(format!("the screen is {width}x{height}"));
    }
    let desktop = notvm_display::desktop::Desktop::read(first);
    let (x, y) = desktop.pixel(monitor, (x, y)).ok_or("the system shows nothing on that monitor yet")?;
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
    // The name, which a sandboxed process has to be given beforehand, is the same each time: one at a time for a
    // path, which `shot::keep` sees to.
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

    fn media_keys(&self) -> bool {
        self.0.as_ref().is_some_and(|usb| usb.has_media_keys())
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

    fn has_beside(&self) -> bool {
        self.0.as_ref().is_some_and(|usb| usb.has_beside())
    }

    fn beside(&self, dx: i8, dy: i8, buttons: u8, wheel: i16) {
        if let Some(usb) = &self.0 {
            usb.beside(dx, dy, buttons, wheel);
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
    let tmp = format!("{path}.tmp");
    // The periodic writer and the exit handler share the temporary file, so it is only touched in here.
    let write = |png: &[u8]| {
        // Made anew: a link left under that name, in a folder others can write to, is not followed.
        let _ = std::fs::remove_file(&tmp);
        let mut file = create_private(std::path::Path::new(&tmp), std::path::Path::new(path))?;
        std::io::Write::write_all(&mut file, png)?;
        std::fs::rename(&tmp, path)
    };
    if let Err(e) = shot::keep(std::path::Path::new(path), &fb.picture_within(u32::MAX), write) {
        eprintln!("notvm: cannot write {path}: {e}");
    }
}

/// Do `job`, but come back after `limit` whether it is done or not. For what is written as the machine ends, which a
/// drive that has stopped answering must not prevent.
fn at_most(limit: std::time::Duration, job: impl FnOnce() + Send + 'static) {
    let (done, finished) = channel();
    std::thread::spawn(move || {
        job();
        let _ = done.send(());
    });
    let _ = finished.recv_timeout(limit);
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

    /// The console prints nothing here: a program that has gone is not found out by writing to it.
    #[test]
    fn a_program_that_leaves_the_console_leaves_the_list_and_there_is_a_most_of_them() {
        use std::io::Read;
        use std::os::unix::net::UnixStream;
        let path = std::env::temp_dir().join(format!("notvm-console-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = super::bind_private(path.to_str().unwrap()).unwrap();
        let uart = std::sync::Arc::new(std::sync::Mutex::new(notvm_devices::pl011::Pl011::new(33)));
        let clients = super::share_console(listener, uart);
        let come_to = |n: usize| {
            (0..500).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(10));
                clients.lock().unwrap().len() == n
            })
        };
        let connect = || UnixStream::connect(&path).unwrap();
        let mut programs: Vec<_> = (0..super::CONSOLE_CLIENTS).map(|_| connect()).collect();
        assert!(come_to(super::CONSOLE_CLIENTS));
        let mut refused = connect();
        refused.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
        assert_eq!(refused.read(&mut [0]).unwrap(), 0, "one too many was taken");
        programs.pop();
        assert!(come_to(super::CONSOLE_CLIENTS - 1));
        // One that only reads, as `nc -U` with nothing to type, stays.
        programs[0].shutdown(std::net::Shutdown::Write).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert_eq!(clients.lock().unwrap().len(), super::CONSOLE_CLIENTS - 1);
        programs.clear();
        assert!(come_to(0));
        std::fs::remove_file(&path).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn what_hangs_as_the_machine_ends_is_not_waited_for() {
        let (release, held) = std::sync::mpsc::channel::<()>();
        at_most(std::time::Duration::from_millis(20), move || {
            let _ = held.recv();
        });
        drop(release);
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

    /// A folder with an empty raw disk and a fixed VHD for a USB drive, and the line that starts a machine with both.
    fn usb_vhd(name: &str) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf, Vec<u8>, Vec<String>) {
        let dir = std::env::temp_dir().join(format!("notvm-cli-usb-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (disk, usb) = (dir.join("d.img"), dir.join("u.img"));
        let mut footer = [0u8; 512];
        footer[..8].copy_from_slice(b"conectix");
        footer[48..56].copy_from_slice(&4096u64.to_be_bytes());
        footer[60..64].copy_from_slice(&2u32.to_be_bytes());
        let sum = !footer.iter().map(|&b| u32::from(b)).sum::<u32>();
        footer[64..68].copy_from_slice(&sum.to_be_bytes());
        let vhd = [&[1u8; 4096][..], &footer].concat();
        std::fs::write(&disk, [0u8; 4096]).unwrap();
        std::fs::write(&usb, &vhd).unwrap();
        let line = ["--firmware", "f", "--disk", disk.to_str().unwrap(), "--usb-image", usb.to_str().unwrap()];
        let line = line.map(String::from).to_vec();
        (dir, disk, usb, vhd, line)
    }

    #[test]
    fn a_fixed_vhd_on_a_usb_drive_of_a_new_machine_is_refused_and_left_alone() {
        let (dir, _, usb, vhd, line) = usb_vhd("new");
        let said = check_disks(&parse_args(line.clone())).unwrap_err().to_string();
        assert!(said.contains("a VHD image") && said.contains("u.img"), "{said}");
        assert_eq!(std::fs::read(&usb).unwrap(), vhd);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "nothing is made beside the disk");
        // One that is not attached is not looked at.
        assert!(check_disks(&parse_args([line, vec!["--no-usb".into()]].concat())).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_machine_that_has_run_goes_on_with_a_fixed_vhd_on_a_usb_drive() {
        let (dir, disk, usb, _, line) = usb_vhd("ran");
        std::fs::write(dir.join("d.img.nvram"), b"x").unwrap();
        assert!(check_disks(&parse_args(line)).is_ok());
        // What the drive prints as it is opened.
        let said = notvm_devices::import::refuse_at_start(&usb, Some(&disk), None, false).unwrap();
        assert!(said.unwrap().contains("u.img"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Its variables lie elsewhere (`--nvram`), and nothing is beside the disk.
    #[test]
    fn a_fixed_vhd_in_use_goes_on_with_its_variables_elsewhere() {
        let (dir, disk, usb, vhd, line) = usb_vhd("elsewhere");
        std::fs::write(&disk, &vhd).unwrap();
        let nvram = dir.join("variables.fd");
        let line = [line, vec!["--nvram".into(), nvram.to_str().unwrap().into()]].concat();
        // Not made yet: neither disk has run.
        let said = check_disks(&parse_args(line.clone())).unwrap_err().to_string();
        assert!(said.contains("d.img") && said.contains("start from that copy"), "{said}");
        std::fs::write(&nvram, b"x").unwrap();
        assert!(check_disks(&parse_args(line)).is_ok());
        for path in [&disk, &usb] {
            assert_eq!(std::fs::read(path).unwrap(), vhd);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_copy_of_a_disk_that_has_run_is_tried_out_by_what_is_beside_the_copy() {
        let (dir, _, _, _, line) = usb_vhd("try");
        let line = [line, vec!["--disposable".into()]].concat();
        assert!(check_disks(&parse_args(line.clone())).is_err());
        std::fs::write(dir.join("u.img.nvram"), b"").unwrap();
        assert!(check_disks(&parse_args(line)).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_nested_machine_is_not_forked() {
        assert_eq!(unforkable(false, false, false), None);
        assert!(unforkable(false, false, true).unwrap().contains("--nested"));
        assert!(unforkable(false, true, false).unwrap().contains("--nvram"));
        assert!(unforkable(true, false, false).unwrap().contains("second disk"));
    }

    #[test]
    fn nested_virtualization_is_refused_where_it_cannot_be_had() {
        assert!(check_nested(true, false).is_ok());
        assert!(check_nested(false, false).unwrap_err().contains("M3 or newer"));
        assert!(check_nested(true, true).unwrap_err().contains("--gdb"));
    }
}
