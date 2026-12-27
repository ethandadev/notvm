//! Tests of the command line.

use super::sharing::mebibytes;
use super::usage::USAGE;
use super::*;
use crate::percent_encode;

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
fn the_usage_names_every_request_to_a_running_machine() {
    let line = USAGE.lines().find(|line| line.contains("notvm ctl <disk>")).unwrap();
    let named: Vec<&str> = line.split_whitespace().nth(3).unwrap().split('|').collect();
    assert_eq!(named, crate::control::VERBS);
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
    use notvm_core::hardware::{V0_9, V1_0};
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
    assert_eq!((now.profile.hardware, now.profile.has_own_hardware()), (V1_0, true));
    assert!(now.profile.gpu_renderer().is_some());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_new_machine_of_an_arm_laptop_has_its_network_on_usb_unless_a_card_is_named() {
    let dir = std::env::temp_dir().join(format!("notvm-arm-nic-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let preset = dir.join("laptop.profile");
    std::fs::write(&preset, "preset = \"dell-xps-13-9345\"\n").unwrap();
    let machine = |name: &str, hardware: u32, more: &[&str]| {
        let disk = dir.join(name);
        std::fs::write(&disk, "data").unwrap();
        let identity = format!("00000000000000ab\ndefault\nhardware {hardware}\n");
        std::fs::write(dir.join(format!("{name}.identity")), identity).unwrap();
        let mut line = vec!["--kernel", "k", "--disk", disk.to_str().unwrap()];
        line.extend_from_slice(more);
        parse_args(line.into_iter().map(String::from).collect())
    };
    let laptop = ["--profile", preset.to_str().unwrap()];
    assert!(machine("new.img", 4, &laptop).usb_nic);
    assert!(!machine("old.img", 3, &laptop).usb_nic, "a machine that exists keeps its card");
    assert!(!machine("usual.img", 4, &[]).usb_nic);
    let named = [&laptop[..], &["--nic", "intel"]].concat();
    assert!(!machine("named.img", 4, &named).usb_nic);
    let bare = [&laptop[..], &["--no-usb"]].concat();
    assert!(!machine("bare.img", 4, &bare).usb_nic, "without USB the card is the only network");
    std::fs::remove_dir_all(dir).unwrap();
}

fn bridged(more: &[&str]) -> Args {
    let line: Vec<String> = ["--kernel", "k", "--bridge", "en0"].iter().chain(more).map(|s| s.to_string()).collect();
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
fn the_gamepad_is_the_plain_one_unless_xinput_is_asked_for() {
    let pad = |more: &[&str]| {
        let line = ["--kernel", "k"].iter().chain(more).map(|s| s.to_string()).collect();
        let args = parse_args(line);
        (args.gamepad, args.xinput)
    };
    assert_eq!(pad(&[]), (false, false));
    assert_eq!(pad(&["--gamepad"]), (true, false));
    assert_eq!(pad(&["--gamepad-kind", "xinput"]), (true, true), "naming a kind is asking for the pad");
    assert_eq!(pad(&["--gamepad", "--gamepad-kind", "hid"]), (true, false));
}

#[test]
fn a_machine_starts_with_any_screen_that_the_app_offers() {
    // A 16-inch MacBook Pro's own, which is taller than 4K; the largest the app takes; the smallest of an import.
    for (width, height) in [(3456, 2234), notvm_core::fb::MAX_SIZE, (640, 480)] {
        let args = ["--kernel", "k", "--screen", &format!("{width}x{height}")].map(str::to_string);
        assert_eq!(parse_args(args.to_vec()).screen, Some((width, height)));
    }
}
