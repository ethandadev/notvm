//! The computer itself: what it starts from, its processors and memory, its firmware and clock.

use super::{refuse, Args};
use crate::sysctl_number;
use notvm_core::boot;

/// Take `k` if it is one of this group's options, reading its value with `val`.
pub(super) fn take(a: &mut Args, k: &str, val: &mut dyn FnMut() -> String) -> bool {
    match k {
        "--kernel" => a.kernel = val(),
        "--initrd" => a.initrd = Some(val()),
        "--cmdline" => a.cmdline = val(),
        "--mem" => {
            a.mem_mb = val().parse().unwrap_or_else(|_| refuse(k));
            a.mem_given = true;
        }
        "--firmware" => a.firmware = Some(val()),
        "--nvram" => a.nvram = Some(val()),
        "--no-tpm" => a.tpm = false,
        "--secure-boot" => a.secure_boot = true,
        "--balloon" => a.balloon = true,
        "--background" => a.background = true,
        "--cores" => a.cores = notvm_core::cores::Cores::parse(&val()).unwrap_or_else(|| refuse(k)),
        "--battery-saver" => a.battery_saver = true,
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
            _ => refuse(k),
        },
        "--block-ntp" => a.block_ntp = true,
        // Read by `parse_args`, before the rest.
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
            a.cpus = val().parse().unwrap_or_else(|_| refuse(k));
            a.cpus_given = true;
        }
        "--midr" => match val().as_str() {
            "profile" => a.midr_profile = true,
            "apple" => a.midr_profile = false,
            _ => refuse(k),
        },
        _ => return false,
    }
    true
}

/// What a machine that passes for an Arm laptop (`preset` in `--profile`) gets where nothing was asked for: the
/// laptop's number of processors and its memory, cut to what this Mac has, and SMBIOS's memory size follows the
/// machine's. A machine with no laptop is not touched.
pub(super) fn laptop_defaults(a: &mut Args) {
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

/// What to say when the clock of `--clock` can be put right over the network: a guest's time service would undo it.
pub(super) fn clock_warning(a: &Args) -> Option<String> {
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
