//! `notvm` from its command line to a running machine: the commands, the devices, the boot and the window.

use crate::{
    actions, at_most, broker, capture, check_cpus, check_disks, check_nested, completions, config, confine, control,
    end_quietly_if_cut_off, forward, gdb, guest, help_for, img, log_start, make_stage, nvram_flash, open_tpm,
    parse_args, password, percent_encode, press_power_button, privileges, put_on_bridge, raw_mode, readable,
    replug_after_route_change, replug_after_sleep, report, restore_terminal, save_screenshot, scorecard, second_serial,
    serial_device, serial_socket, setup, snapshot, ssh, stealth, stick, supervisor, suspend, unforkable, usage,
    usb_mac, usb_type, weblink, yes_no, Offers, Suspender, UsbInput, FOCUSED, MOUSE, RUNNING,
};
use notvm_core::boot;
use notvm_core::bus::Bus;
use notvm_core::fb::Framebuffer;
use notvm_core::laptops;
use notvm_core::machine::{Boot, Machine};
use notvm_core::mem;
use notvm_core::smbios::Draw;
use notvm_devices::balloon;
use notvm_devices::chipset::{self, Quiet};
use notvm_devices::e1000::E1000;
use notvm_devices::encrypted;
use notvm_devices::hda::Hda;
use notvm_devices::image::Image;
use notvm_devices::nvme::Nvme;
use notvm_devices::pci::PciFunction;
use notvm_devices::pci::{
    Ecam, MmioWindow, PciHost, ECAM_BASE, ECAM_SIZE, IO_BASE, IO_SIZE, MMIO64_BASE, MMIO64_SIZE, MMIO_BASE, MMIO_SIZE,
};
use notvm_devices::pl011::Pl011;
use notvm_devices::pl031::Pl031;
use notvm_devices::sealed;
use notvm_devices::usb_camera::UsbCamera;
use notvm_devices::usb_display::UsbDisplay;
use notvm_devices::usb_fingerprint::{Finger, UsbFingerprint};
use notvm_devices::usb_net::UsbNet;
use notvm_devices::virtio_gpu::VirtioGpu;
use notvm_devices::virtio_net;
use notvm_devices::virtiofs;
use notvm_devices::xhci::Xhci;
use notvm_hv::{ffi::*, Gic, Vm};
use notvm_net::dav::Dav;
use notvm_net::helper::{Helper, Pasteboard};
use notvm_net::nat::{HostAccess, Nat};
use notvm_net::printing::{Choice, Printing};
use std::io::Read;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

/// Raise the event that has the guest look at its power again (`GED1` in `power.asl`).
fn tell_power() {
    Gic::set_spi(32 + boot::POWER_CHANGE_SPI, true);
    Gic::set_spi(32 + boot::POWER_CHANGE_SPI, false);
}

pub(crate) fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1).collect::<Vec<_>>();
    // Not for the process that relays a running machine's network.
    if arguments.first().map(String::as_str) != Some(privileges::RELAY_COMMAND) {
        end_quietly_if_cut_off();
    }
    if let Some(text) = help_for(&arguments) {
        // Help that has been cut off is still a success.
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
    // From here on it is a machine, which is left as it is when its log's reader goes away.
    drop(std::panic::take_hook());
    // Before the supervisor, whose own lines it covers too.
    notvm_core::log::set_debug(args.verbose || notvm_core::log::wanted(std::env::var("NOTVM_LOG").ok().as_deref()));
    check_cpus(args.cpus, notvm_hv::max_vcpu_count()?)?;
    if args.nested {
        check_nested(notvm_hv::el2_supported()?, args.gdb.is_some())?;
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
    let second_sealed = args.second_disk.as_ref().is_some_and(|disk| encrypted::is_encrypted(disk.as_ref()));
    if !sealed && !second_sealed && args.password != password::From::Terminal {
        return Err("--password-stdin and --password-keychain are for an encrypted (.nenc) disk".into());
    }
    // With --bridge under sudo: vmnet goes to a small process that keeps root, and this one stops being root.
    privileges::bridge(&args)?;
    let confined = confine::decide(&args);
    // Returns only in the process that runs the VM.
    let beside = |ending| format!("{}.{ending}", args.disk.as_deref().unwrap_or_default());
    let (nvram, tpm_state) = (args.nvram.clone().unwrap_or_else(|| beside("nvram")), beside("tpm"));
    supervisor::enter(
        args.disk.as_deref().map(std::path::Path::new),
        args.disposable,
        (sealed || second_sealed).then(|| supervisor::Sealing {
            password: &args.password,
            disk: sealed,
            second: args.second_disk.as_ref().filter(|_| second_sealed).map(std::path::Path::new),
            nvram: nvram.as_ref(),
            flash_size: boot::NVRAM_SIZE as usize,
            tpm: tpm_state.as_ref(),
        }),
        confined.is_ok().then_some(args.title.as_str()),
    );
    if let Err(why) = &confined {
        confine::say_unconfined(why);
    }
    // Which firmware it is cannot be told without unpacking it, and an older one says nothing when it stops.
    if args.nested && args.firmware.is_some() {
        eprintln!(
            "notvm: --nested needs a UEFI firmware built since it was added; an older one stops at \"Press \
             ESCAPE for boot options\" (scripts/build-firmware.sh builds a new one)"
        );
    }
    let [key, second_key] = supervisor::inherited_keys([sealed, second_sealed])?;
    // From here on the variables, the TPM's state and a suspended machine are sealed with it.
    if let Some(key) = &key {
        sealed::use_key(key)?;
    }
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
        .filter(|_| !args.disposable && !args.discard_state)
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
        (1..args.monitors).for_each(|_| _ = fb.add_monitor());
    }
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
    if let Some(dav) = &web_share {
        dav.limit(args.share_quota, args.share_file_max);
    }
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
    // A suspended machine's state is beside its disk. One run on a throwaway copy of the disk leaves it alone. The
    // memory holds what an encrypted second disk does, so it is written down only if it can be sealed.
    let clear = second_sealed && !sealed;
    let disk = args.disk.as_deref().filter(|_| !args.disposable).map(std::path::Path::new);
    let shape = suspend::Shape {
        cpus: args.cpus,
        memory_mb: args.mem_mb as u64,
        screen: args.screen.unwrap_or_default(),
        monitors: args.monitors,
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
    let battery = notvm_devices::battery::Battery::of_host(args.cpus as u32);
    if args.fan_noise {
        let fan = battery.fan();
        // For `ctl mute`, which has this to silence even with --no-audio.
        notvm_core::sound::fan_present();
        // At rest as far as the ear goes, while the machine is muted or its volume is nothing.
        notvm_display::fan_noise::play(move || {
            if notvm_core::sound::muted() || notvm_core::sound::volume() == 0 {
                0
            } else {
                fan()
            }
        });
    }
    bus.add(boot::BATTERY_BASE, 0x1000, Arc::new(Mutex::new(battery.shown_as(&args.profile).telling(tell_power))));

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
            Image::open_with(file, path.as_ref(), second_key.as_ref()).map_err(|e| format!("{path}: {e}"))?,
            32 + boot::PCIE_NVME2_SPI,
            Gic::send_msi,
            &args.profile.disk_model,
            &second_serial(&args.profile.disk_serial),
            0,
        )?;
        nvme.set_hardware(args.profile.hardware);
        host.add(boot::PCIE_NVME2_DEV as u8, Box::new(nvme));
    }
    // An Arm laptop: its host bridge and USB say Qualcomm, and it has no Intel display function or network card.
    let arm = args.profile.laptop.filter(|_| args.profile.is_arm_hardware()).map(|l| l.pci_vendor);
    // Intel's display function, which does nothing: where Intel has it, and where the card this leaves out would be.
    // Only with `--stealth`, which moves the network to USB. Without, the Intel network card is in that place, and the
    // guest would lose its network. With `--gpu` the guest has an adapter that works, and a second one that does
    // nothing would be one more thing to explain.
    let intel_display = args.own.is_some_and(|own| own.chipset)
        && args.stealth.is_some()
        && arm.is_none()
        && !args.gpu
        && (!args.net || args.usb_nic);
    if args.own.is_some_and(|own| own.chipset) {
        host.add(0, Box::new(arm.map_or_else(Quiet::host_bridge, Quiet::arm_host_bridge)));
        if intel_display {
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
        // The two PCI cards go in the same slot.
        let (card, nat, plug): (Box<dyn PciFunction>, Nat, _) = if args.virtio_nic {
            let line = Box::new(|level| Gic::set_spi(32 + boot::PCIE_NIC_SPI, level));
            let (card, nat, plug) = virtio_net::new(ram.clone(), line, Gic::send_msi, args.profile.nic_mac);
            (Box::new(card), nat, plug)
        } else {
            let card = E1000::new(ram.clone(), 32 + boot::PCIE_NIC_SPI, args.profile.nic_mac);
            let (nat, plug) = (card.nat().clone(), card.cable());
            (Box::new(card), nat, plug)
        };
        network = Some(nat.clone());
        cable = Some(plug.clone());
        replug_after_sleep(plug.clone());
        // A closed `--vm-network` has no way out, which the Mac's routes could change.
        if bridge.is_none() && !args.host_only && args.vm_network.is_none() {
            replug_after_route_change(plug);
        }
        if let Some(link) = &bridge {
            put_on_bridge(&nat, link, &args, args.profile.nic_mac)?;
        } else {
            forward(&nat, &args.forwards);
            nat.host_access(HostAccess::Ports(args.host_ports.clone()));
            if args.host_only {
                nat.host_only();
            }
            if args.block_ntp {
                nat.block_time_sync();
            }
            nat.limit(args.net_down, args.net_up);
            if let Some(dav) = &web_share {
                nat.share(dav.clone());
            }
            if let Some(helper) = &helper {
                nat.helper(helper.clone());
            }
            if let Some(printing) = &printing {
                nat.printing(printing.clone());
            }
            if let Some(path) = &args.pcap {
                capture(&nat, path)?;
            }
            if let Some(directory) = &args.vm_network {
                nat.join(directory.as_ref()).map_err(|e| format!("--vm-network {directory}: {e}"))?;
            }
        }
        host.add(boot::PCIE_NIC_DEV as u8, card);
    }
    if let Some(fb) = screen.as_ref().filter(|_| args.gpu) {
        if let (Some(name), Some(id)) = (args.profile.gpu_renderer(), args.profile.gpu_pci_id()) {
            notvm_devices::virgl::set_renderer_name(name, id);
        }
        let gpu = VirtioGpu::new(ram.clone(), fb.clone(), 32 + boot::PCIE_GPU_SPI, args.profile.hardware);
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
        if args.gamepad && !(if args.xinput { xhci.add_xinput_gamepad() } else { xhci.add_gamepad() }) {
            eprintln!("notvm: no USB port is free for the gamepad");
        }
        if args.light_sensor && !may_have_light_sensor(args.profile.hardware, saved.is_some()) {
            eprintln!(
                "notvm: the light sensor comes with hardware revision 6 (machines made with notvm 1.5 or later), which \
                 this one does not have, so the guest gets none"
            );
        } else if args.light_sensor {
            match notvm_devices::light::LightSensor::of_host() {
                Some(sensor) => {
                    if !xhci.attach(Arc::new(sensor)) {
                        eprintln!("notvm: no USB port is free for the light sensor");
                    }
                }
                None => eprintln!("notvm: this Mac's light sensor cannot be read, so the guest gets none"),
            }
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
            match arm {
                Some(maker) => xhci.config().set_ids(laptops::QUALCOMM, laptops::PCI_XHCI, maker, 0x0001),
                None => xhci.config().set_ids(0x8086, 0x51ed, 0x17aa, 0x2315),
            }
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
            // Intel's on an Arm laptop too (see `laptops::QUALCOMM`), with that laptop's maker.
            let (maker, board) = arm.map_or((0x17aa, 0x2315), |maker| (maker, 0x0001));
            let device = chipset::audio_id(args.profile.hardware, intel_display);
            audio.config().set_ids(0x8086, device, maker, board);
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
            if let Some((fb, path)) = shot.clone() {
                at_most(std::time::Duration::from_secs(10), move || save_screenshot(&fb, &path));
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
        nat.report(saved.is_some());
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
    let resumed = saved.is_some();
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
            let shows_power = notvm_core::acpi::shows_power(&args.profile);
            Boot::Saved(
                processors,
                Box::new(move || {
                    std::fs::remove_file(path).map_err(|e| e.to_string())?;
                    devices.bus.thaw();
                    // The adapter may have gone or come, and the battery aged, while it was suspended.
                    if shows_power {
                        std::thread::spawn(|| {
                            std::thread::sleep(std::time::Duration::from_secs(1));
                            tell_power();
                        });
                    }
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
    let remote = Arc::<notvm_display::Remote>::default();
    let suspender = disk.filter(|_| !clear).map(|disk| Suspender {
        disk: disk.to_path_buf(),
        shape: shape.clone(),
        hardware: args.profile.hardware,
        ram: ram.clone(),
        screen: screen.clone(),
        busy: AtomicBool::new(false),
        unforkable: unforkable(args.second_disk.is_some(), args.nvram.is_some(), args.nested),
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
                drives: args.usb_images.iter().map(Into::into).collect(),
                finger: finger.clone(),
                clear,
            },
        );
        // Before the first request, which may be whether there is Live Screen.
        if args.window {
            notvm_display::live::load_with(|| {
                let name = notvm_display::live::LIBRARY;
                // In a checkout, beside the program (`scripts/build-app.sh` puts it there).
                let beside = std::env::current_exe().ok().and_then(|program| Some(program.parent()?.join(name)));
                notvm_devices::dylib::open(name, &beside.unwrap_or_default().to_string_lossy())
            });
        }
        // A sandboxed machine's requests come through the supervisor, which can give it the files they name.
        let listening = match broker::inherited() {
            Some(channel) => broker::serve(channel, disk.as_ref(), actions),
            None => {
                broker::keep_window(disk.as_ref());
                control::listen(disk.as_ref(), actions, !args.disposable)
            }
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
        // With the sandbox on, the supervisor opens them, and this does nothing.
        let named = args.title.clone();
        notvm_display::live::open_links_with(move |link| weblink::ask(link, &named));
        let looks = notvm_display::Looks {
            title: args.title.clone(),
            fullscreen: args.fullscreen,
            immersive: args.immersive,
            display: args.immersive_display.clone(),
            fill_notch: args.fill_notch,
            shortcuts: args.shortcuts,
            command_key: supervisor::kept_command_key().unwrap_or(args.command_key),
            by_character: args.keys_by_character,
            remote,
            resumed,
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

/// Whether `--light-sensor` is obeyed for a machine of `hardware`. 1.1 and 1.2 obeyed it whatever the revision, so a
/// state being resumed may hold the sensor: it has to find it on the same port, or the drives after it move.
fn may_have_light_sensor(hardware: u32, resuming: bool) -> bool {
    resuming || hardware >= notvm_core::hardware::V1_5
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_older_machine_gets_the_light_sensor_only_when_resumed() {
        use notvm_core::hardware::{V1_2, V1_5};
        assert!(!super::may_have_light_sensor(V1_2, false));
        assert!(super::may_have_light_sensor(V1_2, true));
        assert!(super::may_have_light_sensor(V1_5, false));
    }
}
