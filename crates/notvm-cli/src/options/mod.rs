//! The command line: what notvm is asked to do, and the text that says what it can be asked.

mod usage;

use crate::{address_of, check_bridge, clock_warning, laptop_defaults, list_usb, mebibytes, parse_forward};
use crate::{gdb, password, setup, stealth};
use notvm_devices::virtiofs;

use usage::refuse;
#[cfg(test)]
pub(crate) use usage::USAGE;
pub(crate) use usage::{help_for, usage};

pub(crate) struct Args {
    pub(crate) kernel: String,
    pub(crate) initrd: Option<String>,
    pub(crate) cmdline: String,
    pub(crate) mem_mb: usize,
    pub(crate) cpus: u32,
    /// Whether `--cpus` and `--mem` were given, which a laptop profile's defaults must not override.
    pub(crate) cpus_given: bool,
    pub(crate) mem_given: bool,
    /// `--midr profile`: the guest's `MIDR_EL1` is the one of the laptop profile's processor, not an Apple core's.
    pub(crate) midr_profile: bool,
    pub(crate) disk: Option<String>,
    /// Run on a copy of the disk that is thrown away.
    pub(crate) disposable: bool,
    /// Throw away a suspended machine's saved state and start it afresh.
    pub(crate) discard_state: bool,
    /// Where the password of an encrypted disk comes from.
    pub(crate) password: password::From,
    pub(crate) firmware: Option<String>,
    pub(crate) nvram: Option<String>,
    pub(crate) tpm: bool,
    pub(crate) secure_boot: bool,
    pub(crate) net: bool,
    /// (host port, guest port) pairs forwarded to the guest.
    pub(crate) forwards: Vec<(u16, u16)>,
    /// Ports of the Mac's own loopback the guest may reach at the gateway.
    pub(crate) host_ports: Vec<u16>,
    /// The network has nothing beyond the Mac.
    pub(crate) host_only: bool,
    /// The directory of a network between machines, which takes the place of the usual network.
    pub(crate) vm_network: Option<String>,
    /// The Mac's interface (en0) whose network the guest is put on, through vmnet, in place of the usual network.
    pub(crate) bridge: Option<String>,
    pub(crate) usb: bool,
    /// The pointer is a tablet, which follows the Mac's, rather than a mouse that has to be captured.
    pub(crate) tablet: bool,
    /// The pointer is a touchpad, which is given the fingers on the Mac's trackpad and moves the guest's own.
    pub(crate) touchpad: bool,
    /// The network adapter is a USB one rather than the Intel card.
    pub(crate) usb_nic: bool,
    pub(crate) audio: bool,
    pub(crate) microphone: bool,
    /// Download and upload speed limits, in megabits a second.
    pub(crate) net_down: Option<u32>,
    pub(crate) net_up: Option<u32>,
    pub(crate) background: bool,
    /// Which of the Mac's cores the machine runs on, and whether it keeps to the efficiency ones on battery power.
    pub(crate) cores: notvm_core::cores::Cores,
    pub(crate) battery_saver: bool,
    pub(crate) camera: bool,
    /// A USB gamepad, fed from the Mac's game controller and `notvm ctl`.
    pub(crate) gamepad: bool,
    /// A folder of the Mac for the guest, and whether it may only be read.
    pub(crate) share: Option<(String, bool)>,
    /// The most the files of `--share` may add up to, in bytes: `--share-quota <MiB>`. No limit without it.
    pub(crate) share_quota: Option<u64>,
    /// The longest one file of `--share` may be made, in bytes: `--share-file-max <MiB>`, 0 for no limit.
    pub(crate) share_file_max: u64,
    /// A folder served to the guest over its network, and whether only to read.
    pub(crate) web_share: Option<(String, bool)>,
    /// The guest may share the Mac's clipboard and exchange files with it, with a script it gets from the gateway.
    pub(crate) helper: bool,
    /// The guest may print on the Mac's printers, offered to it as a network printer.
    pub(crate) printing: bool,
    /// The Mac's printer the guest's default printer prints on, or "default" for the Mac's own default one; without it
    /// the default printer saves PDFs on the Mac and opens them in Preview.
    pub(crate) print_on: Option<String>,
    /// Show each document the guest prints to the PDF printer in Preview. Off unless asked for: it is a guest's file
    /// handed to the Mac's PDF and image code.
    pub(crate) print_open: bool,
    /// The machine has a fingerprint reader (USB), whose finger is the Mac's Touch ID.
    pub(crate) fingerprint: bool,
    /// The reader's fingers come only from `notvm ctl <disk> finger`: Touch ID is never asked for.
    pub(crate) fingerprint_ctl_only: bool,
    /// A hidden machine is given no USB display adapter: its system draws on the firmware's screen.
    pub(crate) no_usb_display: bool,
    /// The firmware's tables name no serial console, as a laptop's do not, so systems put theirs on the screen.
    pub(crate) no_serial_console: bool,
    /// Give the guest the hypervisor's level (EL2), so that it can run machines of its own.
    pub(crate) nested: bool,
    /// The hardware clock shows the Mac's local time rather than UTC.
    pub(crate) local_clock: bool,
    /// The moment the hardware clock starts at, in seconds since 1970 in UTC, and whether it stays there.
    pub(crate) clock: Option<i64>,
    pub(crate) clock_frozen: Option<bool>,
    /// The guest may ask no time server the time.
    pub(crate) block_ntp: bool,
    /// Devices of the Mac to give the guest, by vendor and product ID.
    pub(crate) usb_devices: Vec<(u16, u16)>,
    /// Where to record the guest's network traffic.
    pub(crate) pcap: Option<String>,
    /// Image files to give the guest as USB drives.
    pub(crate) usb_images: Vec<String>,
    pub(crate) gpu: bool,
    /// Give memory the guest frees back to the Mac.
    pub(crate) balloon: bool,
    pub(crate) timings: bool,
    pub(crate) verbose: bool,
    pub(crate) screen: Option<(u32, u32)>,
    /// The dots per inch the screen says it has.
    pub(crate) dpi: Option<u32>,
    /// The frames a second the screen says it takes, rather than as many as the window's screen shows.
    pub(crate) refresh: Option<u32>,
    pub(crate) screenshot: Option<String>,
    pub(crate) window: bool,
    /// What the window is called, and whether it starts filling the screen.
    pub(crate) title: String,
    pub(crate) fullscreen: bool,
    /// Open in immersive mode, on the display of this name, with these host shortcuts.
    pub(crate) immersive: bool,
    pub(crate) immersive_display: Option<String>,
    pub(crate) fill_notch: bool,
    pub(crate) shortcuts: notvm_display::Shortcuts,
    /// Command is the guest's Control key, and Control its Super key.
    pub(crate) swap_command: bool,
    /// A Unix socket that the serial console is also reachable through.
    pub(crate) serial_socket: Option<String>,
    /// A serial device of the Mac's that the console is also on, and its speed.
    pub(crate) serial_device: Option<String>,
    pub(crate) serial_baud: Option<u32>,
    /// A second NVMe drive.
    pub(crate) second_disk: Option<String>,
    /// The keyboard layout set inside the guest, for typing text into it.
    pub(crate) guest_layout: notvm_display::Layout,
    pub(crate) unicode_input: bool,
    pub(crate) keys_by_character: bool,
    pub(crate) profile: notvm_core::smbios::HardwareProfile,
    /// With `--stealth`, what this machine's serial numbers and network are drawn from.
    pub(crate) stealth: Option<u64>,
    /// What a machine is shown that is its own without `--stealth`: made after the hidden hardware became the default
    /// (see `stealth::identity`). Always there with `--stealth`.
    pub(crate) own: Option<stealth::Own>,
    /// A port on 127.0.0.1 for GDB's remote protocol, and whether the processors wait for it before they start.
    pub(crate) gdb: Option<gdb::At>,
    pub(crate) gdb_wait: bool,
    /// Whether to sandbox the process, if `--sandbox` or `--no-sandbox` says; see `confine`.
    pub(crate) sandbox: Option<bool>,
    /// `--setup-screen` and `--no-setup-screen`: whether the setup screen is shown before the guest starts. Without
    /// either, it is when the machine has a window.
    pub(crate) setup_screen: Option<bool>,
    /// What the setup screen kept for this disk (`<disk>.setup`), and the settings before it was put on.
    pub(crate) setup_saved: setup::Saved,
    pub(crate) setup_base: notvm_core::setup::Settings,
}

pub(crate) fn parse_args(arguments: Vec<String>) -> Args {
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
