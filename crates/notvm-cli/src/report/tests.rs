use super::machine::tests::temporary;
use super::*;
use std::fs;
use std::os::unix::fs::MetadataExt;

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

#[test]
fn every_option_is_read_and_unknown_ones_refused() {
    let args = "m --out r.zip --without settings,log --without serial,crashes,system-crashes,system-log \
                --hide-made-up --with-screenshot --title t --description d --log l --issue-url";
    let options = parse(&words(args)).unwrap().unwrap();
    assert_eq!(options.machine.as_deref(), Some("m"));
    assert_eq!(options.out.as_deref(), Some(Path::new("r.zip")));
    assert_eq!(options.without, PARTS.map(|(part, _)| part));
    assert!(options.hide_made_up && options.screenshot && options.issue_url);
    assert_eq!(options.title.as_deref(), Some("t"));
    assert_eq!(options.description, Some(Description::Text("d".into())));
    assert_eq!(options.log.as_deref(), Some(Path::new("l")));
    let file = parse(&words("--description-file -")).unwrap().unwrap().description;
    assert_eq!(file, Some(Description::File("-".into())));

    assert!(parse(&words("--help")).unwrap().is_none());
    for refused in ["--nothing", "--without screen", "--out", "a b"] {
        assert!(parse(&words(refused)).is_err(), "{refused}");
    }
}

const ID: &str = "11111111-2222-3333-4444-555555555555";

/// A made-up Mac, user and machine, with "zebra" in every name and file that must not be told.
fn fixture(name: &str) -> (PathBuf, Env) {
    let folder = temporary(name);
    let (home, library) = (folder.join("home"), folder.join("library"));
    let logs = home.join("Library/Logs/notvm");
    let reports = home.join("Library/Logs/DiagnosticReports");
    let vms = home.join("Zebra VMs");
    for folder in [&library, &logs, &reports, &vms] {
        fs::create_dir_all(folder).unwrap();
    }
    let disk = vms.join("Zebra Disk.img");
    fs::write(&disk, "ZEBRA-DISK-CONTENT").unwrap();
    for beside in ["nvram", "tpm", "suspend"] {
        fs::write(vms.join(format!("Zebra Disk.img.{beside}")), format!("ZEBRA-{beside}")).unwrap();
    }
    fs::write(library.join(format!("{ID}.pcap")), "ZEBRA-PCAP").unwrap();
    fs::write(library.join(format!("{ID}.png")), "a picture").unwrap();

    let (disk, share) = (disk.to_string_lossy(), vms.join("Zebra Share").to_string_lossy().into_owned());
    fs::write(
        library.join("machines.json"),
        format!(
            r#"[{{"id": "{ID}", "name": "Zebra Machine", "system": "Linux", "disk": "{disk}", "cpus": 4,
                "memoryGB": 8, "width": 1920, "height": 1200, "sound": true, "graphics": true, "acceleration": true,
                "share": "{share}", "installer": "{share}/zebra-debian.iso", "notes": "ZEBRA-NOTES",
                "identity": {{"serial": "ZEBRATYPED1", "maker": "Zebra Maker"}},
                "developer": {{"options": "--share-ro {share}", "mac": "02:5e:b2:a0:00:01"}}}}]"#
        ),
    )
    .unwrap();

    let log = format!(
        "[    0.000000] Linux version 6.12\n\
         zebrauser@guest:~$ cat {disk} {share}/plans.txt /Users/zebrauser/x\n\
         SSID=ZebraNet serial ZEBRASERIAL1 host Zebras-Mac by Zed Zebrason <zebrauser@example.com>\n\
         [notvm] debug 10:00:00.000 start: notvm 0.5.0, 4 processors\n\
         zebrauser@guest:~$ echo notvm: api_token=ghp_FAKE_TOKEN\n\
         notvm: the machine sent {share}/zebra-taxes.pdf\n\
         notvm: cannot write the disk out: {disk}: No space left on device\n"
    );
    fs::write(library.join(format!("{ID}.log")), log).unwrap();
    fs::write(library.join(format!("{ID}.previous.log")), "earlier: 93.184.216.34 aa:bb:cc:dd:ee:ff\n").unwrap();

    let crash = format!(
        "notvm crash report\nVersion: notvm 0.5.0\nArguments: {share}/notvm --disk {disk} --title Zebra Machine \
         --share {share} --mac 02:5e:b2:a0:00:01\n\nProblem: index out of bounds in {disk}\n\
         Where: /Users/zebrauser/notvm/crates/notvm-core/src/x.rs:10:2\n"
    );
    fs::write(logs.join("Zebra Disk-2026-01-02-030405.txt"), crash).unwrap();
    let ips = format!(
        "{{\"app_name\":\"notvm\",\"incident_id\":\"ZEBRA-INCIDENT\"}}\n{{\"crashReporterKey\":\"ZEBRA-KEY\",\
         \"procPath\":\"{}/Applications/notvm\",\"userID\":501}}\n",
        home.display()
    );
    fs::write(reports.join("notvm-2026-01-02-030405.ips"), ips).unwrap();

    let facts = Facts {
        macos: "26.0".into(),
        build: "25A1".into(),
        model: "Mac16,1".into(),
        chip: "Apple M4".into(),
        cores: 10,
        performance: Some(4),
        efficiency: Some(6),
        memory: 16 << 30,
        on_battery: false,
        hypervisor: true,
        in_a_vm: false,
        signed: true,
        app: None,
    };
    let private = Private {
        homes: vec![home.to_string_lossy().into_owned()],
        user: Some("zebrauser".into()),
        full_name: Some("Zed Zebrason".into()),
        computer_names: vec!["Zebras-Mac".into()],
        mac_serial: Some("ZEBRASERIAL1".into()),
        hardware_uuid: Some("ZEBRAAAA-0000-1111-2222-333344445555".into()),
        wifi_names: vec!["ZebraNet".into()],
        ..Private::default()
    };
    let system_log = || {
        Some(
            "Timestamp Ty Process\nE notvm[1] zebrauser@example.com /Users/zebrauser/y ZebraNet 93.184.216.34\n".into(),
        )
    };
    (folder, Env { home, library, library_is_set: false, facts, private, system_log })
}

/// Every file under `folder`, by its path from there.
fn files(folder: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.file_type().unwrap().is_dir() {
            found.extend(files(&entry.path()).into_iter().map(|file| format!("{name}/{file}")));
        } else {
            found.push(name);
        }
    }
    found.sort();
    found
}

const ALL: [&str; 10] = [
    "crashes/crash-1.txt",
    "machine/log-previous.txt",
    "machine/log.txt",
    "machine/notvm-messages.txt",
    "machine/screen.png",
    "machine/settings.txt",
    "summary.txt",
    "system-crashes/notvm-1.ips.txt",
    "system-log.txt",
    "system.txt",
];

fn options(extra: &str, out: &Path) -> Options {
    let mut options = parse(&words(extra)).unwrap().unwrap();
    options.out = Some(out.to_path_buf());
    options
}

/// A URL's value, decoded enough to be looked through.
fn decoded(url: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = url.bytes();
    while let Some(byte) = rest.next() {
        bytes.push(match byte {
            b'%' => {
                let hex = [rest.next().unwrap(), rest.next().unwrap()];
                u8::from_str_radix(std::str::from_utf8(&hex).unwrap(), 16).unwrap()
            }
            byte => byte,
        });
    }
    String::from_utf8(bytes).unwrap()
}

#[test]
fn a_report_tells_nothing_private() {
    let (folder, env) = fixture("private");
    let out = folder.join("out");
    let mut asked = options("Zebra --with-screenshot --issue-url", &out);
    // The machine's name has a space, which `words` would split.
    asked.machine = Some("zebra machine".into());
    asked.title = Some("Zebra Machine stops for zebrauser".into());
    asked.description = Some(Description::Text("On Zebras-Mac, Zebra Machine stops. ZEBRASERIAL1, ZEBRATYPED1".into()));
    let made = make(&asked, &env).unwrap();
    assert_eq!(made.path, out);
    assert_eq!(files(&out), ALL);
    assert_eq!(fs::metadata(&out).unwrap().mode() & 0o777, 0o700);

    let issue = decoded(&made.issue.unwrap());
    let mut everything = issue.clone();
    for file in ALL {
        assert_eq!(fs::metadata(out.join(file)).unwrap().mode() & 0o777, 0o600, "{file}");
        everything.push_str(&fs::read_to_string(out.join(file)).unwrap());
    }
    let lower = everything.to_lowercase();
    for private in ["zebra", "zed ", "93.184.216.34", "aa:bb:cc:dd:ee:ff", "02:5e:b2:a0:00:01", "/private/var"] {
        if let Some(at) = lower.find(private) {
            let near: String = lower[at..].chars().take(100).collect();
            let before: String = lower[..at].chars().rev().take(200).collect::<Vec<_>>().into_iter().rev().collect();
            panic!("{private:?} is in the report:\n{before}{near}");
        }
    }

    let summary = fs::read_to_string(out.join("summary.txt")).unwrap();
    for line in [
        "On <Mac name>, <machine> stops. <serial>, <typed serial>\n",
        "- Linux, notvm, 4 cores, 8 GB, 1920x1200, suspended\n",
        "- On: sound, 3D acceleration, network, shared folder, custom hardware names. Debug log: on\n",
        "notvm: cannot write the disk out: <disk>.img: No space left on device\n",
        "Problem: index out of bounds in <disk>.img\n",
        "Where: /Users/<someone>/<...>/crates/notvm-core/src/x.rs:10:2\n",
        "- email addresses: ",
        "- Wi-Fi names: ",
        "Left out: nothing\n",
    ] {
        assert!(summary.contains(line), "{line} not in\n{summary}");
    }
    assert!(issue.starts_with("https://github.com/ethandadev/notvm/issues/new?template=bug_report.yml&title="));
    for field in ["&title=<machine> stops for <user>&", "&guest=Linux&", "&how=command line&", "system: Linux\n"] {
        assert!(issue.contains(field), "{field} not in {issue}");
    }
    let messages = fs::read_to_string(out.join("machine/notvm-messages.txt")).unwrap();
    assert!(messages.contains("notvm: the machine sent <a file>\n"), "{messages}");
    assert!(!messages.contains("Linux version"), "{messages}");

    // The same report as a zip, under one folder; and nothing is written over.
    let zip = folder.join("r.zip");
    let mut again = options("--with-screenshot", &zip);
    again.machine = Some(ID.into());
    make(&again, &env).unwrap();
    assert_eq!(fs::metadata(&zip).unwrap().mode() & 0o777, 0o600);
    assert!(make(&again, &env).err().unwrap().ends_with("is there already"));
    let unzipped = folder.join("unzipped");
    let args = ["-x", "-k", &zip.to_string_lossy(), &unzipped.to_string_lossy()];
    facts::run("/usr/bin/ditto", &args, Duration::from_secs(60), 1 << 10).unwrap();
    let listed = files(&unzipped);
    let top = listed[0].split('/').next().unwrap().to_string();
    assert!(top.starts_with("notvm-report-20"), "{top}");
    assert_eq!(listed, ALL.map(|file| format!("{top}/{file}")));
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn what_is_left_out_is_not_in_the_report() {
    let (folder, env) = fixture("without");
    for (part, gone) in [
        ("settings", &["machine/settings.txt"][..]),
        ("log", &["machine/log-previous.txt", "machine/log.txt", "machine/notvm-messages.txt"]),
        ("serial", &["machine/log-previous.txt", "machine/log.txt"]),
        ("crashes", &["crashes/crash-1.txt"]),
        ("system-crashes", &["system-crashes/notvm-1.ips.txt"]),
        ("system-log", &["system-log.txt"]),
    ] {
        let out = folder.join(part);
        let mut asked = options(&format!("--without {part}"), &out);
        asked.machine = Some(ID.into());
        make(&asked, &env).unwrap();
        let kept: Vec<&str> =
            ALL.into_iter().filter(|file| *file != "machine/screen.png" && !gone.contains(file)).collect();
        assert_eq!(files(&out), kept, "{part}");
        let summary = fs::read_to_string(out.join("summary.txt")).unwrap();
        assert!(summary.contains(&format!("Left out: {part} (asked)\n")), "{summary}");
    }

    // With no machine, only what is of notvm and this Mac.
    let out = folder.join("none");
    make(&options("", &out), &env).unwrap();
    assert_eq!(
        files(&out),
        ["crashes/crash-1.txt", "summary.txt", "system-crashes/notvm-1.ips.txt", "system-log.txt", "system.txt"]
    );
    let summary = fs::read_to_string(out.join("summary.txt")).unwrap();
    assert!(summary.contains("Left out: settings (no machine), log (no machine)\n"), "{summary}");
    assert!(summary.contains("(not said)") && !summary.contains("## Machine"), "{summary}");
    let system = fs::read_to_string(out.join("system.txt")).unwrap();
    assert!(system.contains("app's machines: 1 (1 Linux)\n"), "{system}");
    assert!(system.contains("Mac: Mac16,1, Apple M4, 10 cores (4 performance, 6 efficiency), 16 GB\n"), "{system}");
    let everything: String = files(&out).iter().map(|file| fs::read_to_string(out.join(file)).unwrap()).collect();
    assert!(!everything.to_lowercase().contains("zebra"), "{everything}");

    let mut asked = options("", &folder.join("unknown"));
    asked.machine = Some("no such machine".into());
    assert!(make(&asked, &env).err().unwrap().starts_with("no machine named no such machine"));
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn without_the_serial_console_nothing_the_guest_typed_is_taken_for_notvms() {
    let (folder, env) = fixture("serial");
    let log = env.library.join(format!("{ID}.log"));
    fs::write(&log, "notvm: the disk is busy\nguest$ echo notvm: api_token=ghp_FAKE\n").unwrap();
    let out = folder.join("out");
    let mut asked = options("--without serial,crashes --issue-url", &out);
    asked.machine = Some(ID.into());
    let issue = decoded(&make(&asked, &env).unwrap().issue.unwrap());
    let summary = fs::read_to_string(out.join("summary.txt")).unwrap();
    let messages = fs::read_to_string(out.join("machine/notvm-messages.txt")).unwrap();
    for text in [&issue, &summary, &messages] {
        assert!(!text.contains("ghp_FAKE"), "{text}");
    }
    assert!(summary.contains("notvm: the disk is busy\n"), "{summary}");
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn nothing_from_the_log_goes_into_the_address() {
    let (folder, env) = fixture("address");
    let log = env.library.join(format!("{ID}.log"));
    // What the guest prints can begin a line just as notvm's own does, or follow its prompt.
    fs::write(&log, "guest$ echo notvm: api_token=ghp_FAKE_ONE\nnotvm: api_token=ghp_FAKE_TWO\n").unwrap();
    for (name, extra) in [("whole", "--issue-url"), ("without", "--without serial --issue-url")] {
        let out = folder.join(name);
        let mut asked = options(extra, &out);
        asked.machine = Some(ID.into());
        asked.without.push(Part::Crashes);
        let issue = decoded(&make(&asked, &env).unwrap().issue.unwrap());
        assert!(!issue.contains("ghp_FAKE") && !issue.contains("api_token"), "{issue}");
        assert!(issue.contains("&title=Bug: &"), "{issue}");
        // The report still says it, for the user to look through.
        let summary = fs::read_to_string(out.join("summary.txt")).unwrap();
        assert!(summary.contains("## Last error\n\nnotvm: api_token="), "{summary}");
    }
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_machine_known_only_by_its_disk_is_not_said_to_have_nothing_on() {
    let (folder, env) = fixture("disk-only");
    let disk = folder.join("plain.img");
    fs::write(&disk, "disk").unwrap();
    let report = |name: &str, argument: &Path, log: Option<&str>| {
        let out = folder.join(name);
        let mut asked = options("--without crashes,system-crashes,system-log", &out);
        asked.machine = Some(argument.to_string_lossy().into_owned());
        asked.log = log.map(|text| {
            let file = folder.join(format!("{name}.log"));
            fs::write(&file, text).unwrap();
            file
        });
        make(&asked, &env).unwrap();
        fs::read_to_string(out.join("summary.txt")).unwrap()
    };
    let summary = report("alone", &disk, None);
    let said = "- not in the app's list, notvm, not running\n\
                - On: not known, as its options were not given. Debug log: not known\n";
    assert!(summary.contains(said), "{summary}");
    let settings = fs::read_to_string(folder.join("alone/machine/settings.txt")).unwrap();
    assert!(settings.contains("options: not known\n"), "{settings}");
    // Its log says whether it was writing a debug log, and no more of its options.
    let summary = report("logged", &disk, Some("[notvm] one line\n"));
    assert!(summary.contains("- On: not known, as its options were not given. Debug log: off\n"), "{summary}");
    let summary = report("debugged", &disk, Some("[notvm] debug 10:00:00.000 start: x\n"));
    assert!(summary.contains("Debug log: on\n"), "{summary}");

    // A settings file gives them: the network is on unless it says otherwise.
    let toml = folder.join("machine.toml");
    fs::write(&toml, format!("disk = \"{}\"\ncpus = 2\ngpu = true\n", disk.display())).unwrap();
    let summary = report("toml", &toml, None);
    let said = "- not in the app's list, notvm, 2 cores, not running\n\
                - On: sound, 3D acceleration, network. Debug log: off\n";
    assert!(summary.contains(said), "{summary}");
    fs::write(&toml, "no-net = true\nno-audio = true\n").unwrap();
    let summary = report("quiet", &toml, None);
    assert!(summary.contains("- On: nothing. Debug log: off\n"), "{summary}");
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn an_old_crash_report_is_kept_but_not_taken_for_the_fault() {
    let (folder, env) = fixture("old-crash");
    let crash = env.home.join("Library/Logs/notvm/Zebra Disk-2026-01-02-030405.txt");
    let text = "notvm crash report\nTime: 2026-01-02 03:04:05 +0000\n\nProblem: long ago\nWhere: x.rs:1\n";
    fs::write(&crash, text).unwrap();
    let report = |name: &str| {
        let out = folder.join(name);
        let mut asked = options("--issue-url", &out);
        asked.machine = Some(ID.into());
        let issue = decoded(&make(&asked, &env).unwrap().issue.unwrap());
        assert!(out.join("crashes/crash-1.txt").exists());
        (issue, fs::read_to_string(out.join("summary.txt")).unwrap())
    };
    let (issue, summary) = report("new");
    assert!(summary.contains("Crash report of: 2026-01-02 03:04:05 +0000\nProblem: long ago\n"), "{summary}");
    assert!(issue.contains("&title=notvm crashed: long ago&"), "{issue}");

    let old = SystemTime::now() - FORTNIGHT - Duration::from_secs(60);
    fs::File::options().write(true).open(&crash).unwrap().set_modified(old).unwrap();
    let (issue, summary) = report("old");
    assert!(!summary.contains("long ago") && !summary.contains("Crash report of"), "{summary}");
    assert!(issue.contains("&title=Bug: &"), "{issue}");
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_description_is_read_whatever_bytes_it_holds() {
    let folder = temporary("described");
    let file = folder.join("said");
    let read = |bytes: &[u8]| {
        fs::write(&file, bytes).unwrap();
        described(&Some(Description::File(file.clone()))).unwrap()
    };
    assert_eq!(read(b"caf\xe9 froze"), "caf\u{fffd} froze");
    // Cut in the middle of the "é" that does not fit.
    let long = format!("{}é and more", "a".repeat((64 << 10) - 1));
    assert_eq!(read(long.as_bytes()), "a".repeat((64 << 10) - 1));
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_summary_from_the_command_line_says_nothing_of_an_app() {
    let (folder, env) = fixture("no-app");
    let out = folder.join("out");
    make(&options("", &out), &env).unwrap();
    let summary = fs::read_to_string(out.join("summary.txt")).unwrap();
    assert!(summary.contains(&format!("\n- notvm {VERSION}\n- macOS 26.0 (25A1)\n")), "{summary}");
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_machine_called_like_an_option_is_named_after_a_double_dash() {
    // Without `--` it is refused as an option, which is what keeps `-x` from being taken for something else.
    assert!(parse(&words("-x")).is_err());
    assert!(parse(&words("--window")).is_err());
    for name in ["-x", "--window", "-"] {
        let options = parse(&["--out".into(), "r.zip".into(), "--".into(), name.into()]).unwrap().unwrap();
        assert_eq!(options.machine.as_deref(), Some(name));
        assert_eq!(options.out.as_deref(), Some(Path::new("r.zip")));
    }
    // After `--` there is still only one machine, and a second `--` is a name.
    assert!(parse(&words("-- a b")).is_err());
    assert_eq!(parse(&words("-- --")).unwrap().unwrap().machine.as_deref(), Some("--"));
}
