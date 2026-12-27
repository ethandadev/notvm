//! The scripts the guest runs, tried here as far as a Mac can: the shell script through `sh` with a made-up home
//! folder, and the PowerShell script through `pwsh` where that is installed. Neither is started for real: that would
//! need a guest.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

pub(super) const LINUX: &str = include_str!("linux.sh");
const WINDOWS: &str = include_str!("windows.ps1");

/// A folder of this test's own, with the script in it as the helper serves it.
pub(super) fn scratch(name: &str, script: &str, file: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("notvm-scripts-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("home")).unwrap();
    let path = dir.join(file);
    fs::write(&path, script.replace("@ADDRESS@", "10.0.2.2:81")).unwrap();
    (dir, path)
}

fn sh(dir: &Path, script: &Path, words: &[&str]) -> Output {
    Command::new("/bin/sh")
        .arg(script)
        .args(words)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("XDG_RUNTIME_DIR")
        .env("HOME", dir.join("home"))
        .env("TMPDIR", dir)
        .output()
        .unwrap()
}

pub(super) fn said(out: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

fn files(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path.clone());
            }
            found.push(path.strip_prefix(dir).unwrap().to_string_lossy().into_owned());
        }
    }
    found.sort();
    found
}

#[test]
fn the_shell_script_is_well_formed() {
    let (dir, path) = scratch("syntax", LINUX, "helper.sh");
    let out = Command::new("/bin/sh").arg("-n").arg(&path).output().unwrap();
    assert!(out.status.success(), "{}", said(&out));
    // Where shellcheck is installed it has its say too.
    if let Ok(out) = Command::new("shellcheck").args(["-s", "sh", "-S", "error"]).arg(&path).output() {
        assert!(out.status.success(), "{}", said(&out));
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_dry_run_says_what_install_would_do_and_does_none_of_it() {
    let (dir, path) = scratch("dry", LINUX, "helper.sh");
    let out = sh(&dir, &path, &["install", "--dry-run"]);
    assert!(out.status.success(), "{}", said(&out));
    let text = said(&out);
    assert!(text.contains("would write") && text.contains("notvm-helper.desktop"), "{text}");
    assert!(text.contains("notvm-helper.service") && text.contains("would start it now"), "{text}");
    assert!(text.contains("ConditionEnvironment=|WAYLAND_DISPLAY"), "{text}");
    assert!(text.contains("would add the printer Mac at ipp://10.0.2.2:631/ipp/print"), "{text}");
    assert_eq!(files(&dir.join("home")), Vec::<String>::new());
    let out = sh(&dir, &path, &["uninstall", "--dry-run"]);
    assert!(out.status.success(), "{}", said(&out));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn install_adds_three_files_and_uninstall_removes_them_and_nothing_else() {
    let (dir, path) = scratch("install", LINUX, "helper.sh");
    let home = dir.join("home");
    // Things of the user's own, which are never touched.
    fs::create_dir_all(home.join(".config/autostart")).unwrap();
    fs::write(home.join(".config/autostart/mine.desktop"), "mine").unwrap();
    fs::create_dir_all(home.join("Desktop/To Mac")).unwrap();
    fs::write(home.join("Desktop/To Mac/report.txt"), "mine too").unwrap();
    let before = files(&home);

    for _ in 0..2 {
        let out = sh(&dir, &path, &["install", "--no-start", "--no-printer"]);
        assert!(out.status.success(), "{}", said(&out));
        assert!(said(&out).contains("sh -s uninstall"), "says how to undo it");
    }
    let added: Vec<_> = files(&home).into_iter().filter(|f| !before.contains(f)).collect();
    let wanted = [
        ".config/autostart/notvm-helper.desktop",
        ".config/systemd",
        ".config/systemd/user",
        ".config/systemd/user/notvm-helper.service",
        ".local",
        ".local/share",
        ".local/share/notvm",
        ".local/share/notvm/helper.sh",
    ];
    assert_eq!(added, wanted);

    let copy = home.join(".local/share/notvm/helper.sh");
    assert_eq!(fs::read(&copy).unwrap(), fs::read(&path).unwrap(), "the copy is the script");
    let desktop = fs::read_to_string(home.join(".config/autostart/notvm-helper.desktop")).unwrap();
    assert!(desktop.starts_with("[Desktop Entry]\nType=Application\n"), "{desktop}");
    assert!(desktop.contains(&format!("Exec=/bin/sh \"{}\"\n", copy.display())), "{desktop}");
    assert!(desktop.contains("Terminal=false\n"), "{desktop}");
    let unit = fs::read_to_string(home.join(".config/systemd/user/notvm-helper.service")).unwrap();
    assert!(unit.contains(&format!("ExecStart=/bin/sh \"{}\"\n", copy.display())), "{unit}");
    for line in ["[Unit]", "[Service]", "[Install]", "Restart=on-failure", "WantedBy=graphical-session.target"] {
        assert!(unit.lines().any(|l| l == line), "{line} in {unit}");
    }

    let out = sh(&dir, &path, &["uninstall", "--no-start", "--no-printer"]);
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(files(&home), before, "everything it added is gone and what was there is not");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn uninstall_removes_the_folder_it_made_when_nothing_is_in_it() {
    let (dir, path) = scratch("folders", LINUX, "helper.sh");
    let home = dir.join("home");
    fs::create_dir_all(home.join("Desktop/To Mac/Sent")).unwrap();
    let out = sh(&dir, &path, &["uninstall", "--no-start", "--no-printer"]);
    assert!(out.status.success(), "{}", said(&out));
    assert!(!home.join("Desktop/To Mac").exists());
    assert!(home.join("Desktop").exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_unknown_word_is_refused_before_anything_is_done() {
    let (dir, path) = scratch("unknown", LINUX, "helper.sh");
    let out = sh(&dir, &path, &["instal"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(files(&dir.join("home")), Vec::<String>::new());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_second_helper_does_not_run_beside_the_first() {
    let (dir, path) = scratch("lock", LINUX, "helper.sh");
    // The lock is held by this very test process, which is alive.
    let lock = dir.join(format!(
        "notvm-helper-{}",
        Command::new("id")
            .arg("-u")
            .output()
            .map_or_else(|_| String::new(), |o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    ));
    fs::create_dir_all(&lock).unwrap();
    fs::write(lock.join("pid"), std::process::id().to_string()).unwrap();
    let out = sh(&dir, &path, &[]);
    assert!(out.status.success() && said(&out).contains("already running"), "{}", said(&out));
    fs::remove_dir_all(dir).unwrap();
}

/// `curl`, `lpstat`, `lpadmin` that say what the Mac offers and keep what they are told, in a folder of their own.
fn fake_tools(dir: &Path, offered: bool) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let kind = if offered { "application/ipp" } else { "text/html" };
    let tools = [
        ("curl", format!("#!/bin/sh\nprintf %s '{kind}'\n")),
        ("lpstat", "#!/bin/sh\nexit 1\n".to_string()),
        ("lpadmin", format!("#!/bin/sh\necho \"$*\" >>\"{}\"\n", dir.join("lpadmin.log").display())),
    ];
    for (name, text) in tools {
        fs::write(bin.join(name), text).unwrap();
        fs::set_permissions(bin.join(name), fs::Permissions::from_mode(0o755)).unwrap();
    }
    bin
}

fn sh_with(dir: &Path, script: &Path, bin: &Path, words: &[&str]) -> Output {
    Command::new("/bin/sh")
        .arg(script)
        .args(words)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("XDG_RUNTIME_DIR")
        .env("HOME", dir.join("home"))
        .env("TMPDIR", dir)
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .output()
        .unwrap()
}

#[test]
fn install_adds_the_printer_when_the_mac_offers_one_and_uninstall_removes_it() {
    let (dir, path) = scratch("printer", LINUX, "helper.sh");
    let bin = fake_tools(&dir, true);
    let log = dir.join("lpadmin.log");
    let out = sh_with(&dir, &path, &bin, &["install", "--no-start"]);
    assert!(out.status.success() && said(&out).contains("added the printer Mac"), "{}", said(&out));
    let told = fs::read_to_string(&log).unwrap();
    assert_eq!(told.trim(), "-p Mac -E -v ipp://10.0.2.2:631/ipp/print -m everywhere -D Mac (notvm)");
    assert!(dir.join("home/.local/share/notvm/printer").exists());
    // Taking it away takes away that printer, and the folder it was noted in.
    let out = sh_with(&dir, &path, &bin, &["uninstall", "--no-start"]);
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(fs::read_to_string(&log).unwrap().lines().last(), Some("-x Mac"));
    // Only the user's own folder for settings, which was not there before, is left, empty.
    assert_eq!(files(&dir.join("home")), [".config"]);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn no_printer_is_added_where_the_mac_offers_none_and_none_of_the_users_is_removed() {
    let (dir, path) = scratch("noprinter", LINUX, "helper.sh");
    let bin = fake_tools(&dir, false);
    let out = sh_with(&dir, &path, &bin, &["install", "--no-start"]);
    assert!(said(&out).contains("the Mac is not offering one"), "{}", said(&out));
    assert!(!dir.join("lpadmin.log").exists());
    // A printer the user has of that name is not ours: `install` leaves it and `uninstall` does not remove it.
    let bin = fake_tools(&dir, true);
    fs::write(bin.join("lpstat"), "#!/bin/sh\nexit 0\n").unwrap();
    let out = sh_with(&dir, &path, &bin, &["install", "--no-start"]);
    assert!(said(&out).contains("already here"), "{}", said(&out));
    sh_with(&dir, &path, &bin, &["uninstall", "--no-start"]);
    assert!(!dir.join("lpadmin.log").exists());
    fs::remove_dir_all(dir).unwrap();
}

/// Debian keeps lpadmin in /usr/sbin, which the desktop's PATH leaves out. A Mac keeps it there too: with a printer
/// of that name said to be here, the script gets as far as leaving it alone only if it found lpadmin, and calls none.
#[test]
fn lpadmin_is_found_outside_the_users_path() {
    if !Path::new("/usr/sbin/lpadmin").exists() {
        return;
    }
    let (dir, path) = scratch("sbin", LINUX, "helper.sh");
    let bin = fake_tools(&dir, true);
    fs::remove_file(bin.join("lpadmin")).unwrap();
    fs::write(bin.join("lpstat"), "#!/bin/sh\nexit 0\n").unwrap();
    let out = sh_with(&dir, &path, &bin, &["install", "--no-start"]);
    assert!(said(&out).contains("already here"), "{}", said(&out));
    fs::remove_dir_all(dir).unwrap();
}

/// A second that only the chip saw go by, set at once and then again at the chip's next second.
#[test]
fn the_clock_is_set_again_at_the_chips_next_second() {
    let set = watch_the_clock("tick", "", &[(1000, 50, 1000), (1003, 50, 1000), (1003, 50, 1003)]);
    assert_eq!(set, ["@1003"], "a chip that does not move is set by once");
    let looks = [(1000, 50, 1000), (1003, 50, 1000)];
    let set = watch_the_clock_ticking("ticks", "", &looks, Some((1004, 1000)));
    assert_eq!(set, ["@1003", "@1004"]);
    // A clock that has got to the chip's next second, or past it, by itself is not taken back to it.
    for wall in [1004, 1005] {
        let set = watch_the_clock_ticking("reached", "", &looks, Some((1004, wall)));
        assert_eq!(set, ["@1003"], "{wall}");
    }
}

/// Run the clock watcher against a made-up clock chip, uptime and `date`, through the `looks` it gets: each is the
/// chip's time, the seconds the system has been up and what `date` says. The times it set, in order.
fn watch_the_clock(name: &str, adjtime: &str, looks: &[(i64, i64, i64)]) -> Vec<String> {
    watch_the_clock_ticking(name, adjtime, looks, None)
}

/// As [`watch_the_clock`], with a chip that moves on while the watcher waits for its next second: `tick` is what the
/// chip and `date` say then.
fn watch_the_clock_ticking(
    name: &str,
    adjtime: &str,
    looks: &[(i64, i64, i64)],
    tick: Option<(i64, i64)>,
) -> Vec<String> {
    let (dir, path) = scratch(name, LINUX, "helper.sh");
    fs::write(dir.join("adjtime"), adjtime).unwrap();
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let d = dir.display();
    for (n, (chip, up, wall)) in looks.iter().enumerate() {
        fs::write(
            dir.join(format!("look{n}")),
            format!("echo {chip} >{d}/chip; echo {up}.00 1 >{d}/up; echo {wall} >{d}/wall"),
        )
        .unwrap();
    }
    // Each `sleep` puts up the next look, and after the last stops the watcher.
    let tick = tick.map_or(String::new(), |(chip, wall)| format!("echo {chip} >{d}/chip; echo {wall} >{d}/wall; "));
    let sleep = format!(
        "#!/bin/sh\n[ \"$1\" = 0.05 ] && {{ {tick}exit 0; }}\nn=$(cat {d}/n); n=$((n+1)); echo $n >{d}/n\n[ -f {d}/look$n ] && . {d}/look$n || kill $PPID\n"
    );
    let date = format!("#!/bin/sh\nif [ \"$1\" = -s ]; then echo \"$2\" >>{d}/set; else cat {d}/wall; fi\n");
    for (tool, text) in [("sleep", sleep), ("date", date)] {
        fs::write(bin.join(tool), text).unwrap();
        fs::set_permissions(bin.join(tool), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    fs::write(dir.join("n"), "0").unwrap();
    assert!(Command::new("/bin/sh").arg(dir.join("look0")).status().unwrap().success());
    Command::new("/bin/sh")
        .arg(&path)
        .arg("clock-run")
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("NOTVM_RTC", dir.join("chip"))
        .env("NOTVM_UPTIME", dir.join("up"))
        .env("NOTVM_ADJTIME", dir.join("adjtime"))
        .env("HOME", dir.join("home"))
        .output()
        .unwrap();
    let set = fs::read_to_string(dir.join("set")).unwrap_or_default().lines().map(String::from).collect();
    fs::remove_dir_all(dir).unwrap();
    set
}

#[test]
fn time_the_machine_did_not_see_is_added_to_its_clock() {
    // Ordinary looks, then 600 seconds that only the chip saw, then ordinary ones again.
    let set = watch_the_clock(
        "slept",
        "",
        &[(1000, 50, 1000), (1005, 55, 1005), (1610, 60, 1010), (1615, 65, 1615), (1620, 70, 1620)],
    );
    assert_eq!(set, ["@1610"]);
}

#[test]
fn a_clock_already_behind_when_the_watch_begins_is_set_to_the_chip() {
    let set = watch_the_clock("behind", "0.0 0 0\n0\nUTC\n", &[(1090, 50, 1000), (1095, 55, 1095)]);
    assert_eq!(set, ["@1090"]);
}

#[test]
fn a_clock_somebody_else_set_is_left_alone() {
    // A time server takes it back a minute; by hand it is set on an hour, chip and all; after a sleep something else
    // has set it before the watcher looks. A chip that keeps local time, two hours ahead, changes nothing.
    let chip = |t: i64| t + 7200;
    let set = watch_the_clock(
        "set-by-others",
        "0.0 0 0\n0\nLOCAL\n",
        &[
            (chip(1000), 50, 1000),
            (chip(1005), 55, 945),
            (chip(4610), 60, 4550),
            (chip(5215), 65, 5155),
            (chip(5220), 70, 5160),
        ],
    );
    assert!(set.is_empty(), "{set:?}");
}

#[test]
fn the_clock_service_is_two_files_and_clock_remove_takes_both() {
    let (dir, path) = scratch("clock", LINUX, "helper.sh");
    // Somewhere to stand in for the system's folders, and a systemctl so that systemd seems to be there.
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("systemctl"), "#!/bin/sh\n").unwrap();
    fs::set_permissions(bin.join("systemctl"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let run = |words: &[&str]| {
        Command::new("/bin/sh")
            .arg(&path)
            .args(words)
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("NOTVM_ROOT", dir.join("root"))
            .env("HOME", dir.join("home"))
            .output()
            .unwrap()
    };
    let out = run(&["clock", "--no-start"]);
    assert!(out.status.success(), "{}", said(&out));
    let unit = fs::read_to_string(dir.join("root/etc/systemd/system/notvm-clock.service")).unwrap();
    assert!(unit.contains("clock.sh clock-run") && unit.contains("multi-user.target"), "{unit}");
    assert!(dir.join("root/usr/local/lib/notvm/clock.sh").is_file());
    let out = run(&["clock-remove", "--no-start"]);
    assert!(out.status.success(), "{}", said(&out));
    assert!(!dir.join("root/etc/systemd/system/notvm-clock.service").exists());
    assert!(!dir.join("root/usr/local/lib/notvm").exists());
    assert_eq!(files(&dir.join("home")), Vec::<String>::new());
    fs::remove_dir_all(dir).unwrap();
}

/// NixOS's folder of services is a link into its read-only store.
#[test]
fn where_the_folder_of_services_is_a_link_the_clock_service_goes_beside_it() {
    let (dir, path) = scratch("clock-nixos", LINUX, "helper.sh");
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let told = dir.join("told");
    fs::write(bin.join("systemctl"), format!("#!/bin/sh\necho \"$*\" >>'{}'\n", told.display())).unwrap();
    fs::set_permissions(bin.join("systemctl"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let (systemd, store) = (dir.join("root/etc/systemd"), dir.join("store"));
    fs::create_dir_all(&systemd).unwrap();
    fs::create_dir_all(&store).unwrap();
    std::os::unix::fs::symlink(&store, systemd.join("system")).unwrap();
    let run = |mode: &str| {
        let out = Command::new("/bin/sh")
            .arg(&path)
            .arg(mode)
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("NOTVM_ROOT", dir.join("root"))
            .env("HOME", dir.join("home"))
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", said(&out));
        let asked = fs::read_to_string(&told).unwrap_or_default();
        let _ = fs::remove_file(&told);
        asked
    };
    let asked = run("clock");
    assert_eq!(asked, "daemon-reload\nrestart notvm-clock.service\n");
    let control = systemd.join("system.control");
    // The link that starts it at boot leads to the service.
    let linked = fs::read_to_string(control.join("multi-user.target.wants/notvm-clock.service")).unwrap();
    assert!(linked.contains("clock.sh clock-run"), "{linked}");
    assert_eq!(files(&store), Vec::<String>::new());
    let asked = run("clock-remove");
    assert_eq!(asked, "stop notvm-clock.service\ndaemon-reload\n");
    assert!(!control.exists() && !dir.join("root/usr/local/lib/notvm").exists());
    // A linked folder that could be written to, with the service an earlier install put and enabled there.
    fs::write(store.join("notvm-clock.service"), "").unwrap();
    let asked = run("clock-remove");
    assert_eq!(asked, "disable --now notvm-clock.service\ndaemon-reload\n");
    assert_eq!(files(&store), Vec::<String>::new());
    fs::remove_dir_all(dir).unwrap();
}

/// The script's power functions, run against a `powerprofilesctl` that keeps the profile in a file.
struct Power {
    dir: PathBuf,
    functions: String,
}

impl Power {
    fn new(name: &str, profile: &str) -> Power {
        let start = LINUX.find("# The machine's power profile").unwrap();
        let end = LINUX.find("# Stop a helper that is running").unwrap();
        let (dir, _) = scratch(name, LINUX, "helper.sh");
        let bin = dir.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let d = dir.display();
        let tool = format!(
            "#!/bin/sh\ncase $1 in\nget) [ -e '{d}/gone' ] && exit 1; cat '{d}/profile' ;;\nset) echo \"$2\" >'{d}/profile'; [ -e '{d}/stop' ] && rm '{d}/stop' && kill -TERM $PPID ;;\nesac\nexit 0\n"
        );
        fs::write(bin.join("powerprofilesctl"), tool).unwrap();
        fs::set_permissions(bin.join("powerprofilesctl"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let power = Power { dir, functions: LINUX[start..end].to_string() };
        power.pick(profile);
        power
    }

    /// A helper, started anew, that does `commands`.
    fn run(&self, commands: &str) {
        let script = format!(
            "data='{0}/data'\npower_note=$data/power-before\n{1}{commands}\n",
            self.dir.display(),
            self.functions
        );
        let out = Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .env("PATH", format!("{}:/usr/bin:/bin", self.dir.join("bin").display()))
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", said(&out));
    }

    fn pick(&self, profile: &str) {
        fs::write(self.dir.join("profile"), format!("{profile}\n")).unwrap();
    }

    fn profile(&self) -> String {
        fs::read_to_string(self.dir.join("profile")).unwrap().trim().to_string()
    }
}

impl Drop for Power {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_profile_picked_while_the_mac_saves_power_stays() {
    for before in ["balanced", "power-saver"] {
        let power = Power::new("picked", before);
        power.run("power saver");
        assert_eq!(power.profile(), "power-saver");
        power.pick("performance");
        power.run("power saver; power saver");
        assert_eq!(power.profile(), "performance", "{before}");
        power.run("power normal");
        assert_eq!(power.profile(), "performance", "{before}");
    }
}

#[test]
fn a_restart_of_the_helper_keeps_a_profile_picked_while_the_mac_saves_power() {
    let power = Power::new("restart", "balanced");
    power.run("power saver");
    power.run("power_stop");
    assert_eq!(power.profile(), "balanced", "stopping puts the profile back");
    power.run("power saver");
    power.pick("performance");
    power.run("power_stop");
    power.run("power saver");
    assert_eq!(power.profile(), "performance");
}

#[test]
fn the_profile_to_go_back_to_outlasts_a_profile_service_that_does_not_answer() {
    let power = Power::new("gone", "balanced");
    power.run("power saver");
    fs::write(power.dir.join("gone"), "").unwrap();
    power.run("power normal");
    fs::remove_file(power.dir.join("gone")).unwrap();
    power.run("power normal");
    assert_eq!(power.profile(), "balanced");
}

#[test]
fn a_helper_stopped_while_it_switches_the_profile_puts_it_back() {
    let power = Power::new("stopped", "balanced");
    fs::write(power.dir.join("stop"), "").unwrap();
    power.run("trap power_stop EXIT; trap 'exit 0' TERM; power saver");
    assert_eq!(power.profile(), "balanced");
}

#[test]
fn the_windows_script_says_what_it_adds_and_where() {
    let text = WINDOWS;
    for wanted in [
        "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run",
        "notvm-helper",
        "Remove-ItemProperty",
        "-ExecutionPolicy Bypass",
    ] {
        assert!(text.to_lowercase().contains(&wanted.to_lowercase()), "{wanted}");
    }
    assert!(text.contains("env:LOCALAPPDATA"));
    // Nothing that needs an administrator.
    assert!(!text.contains("HKLM") && !text.contains("schtasks") && !text.contains("RunAs"));
}

/// PowerShell, where this Mac has it: the script parses, and a dry run says what it would do without a registry.
#[test]
fn the_windows_script_parses_and_its_dry_run_changes_nothing() {
    if Command::new("pwsh").arg("-NoProfile").arg("-Command").arg("1").output().is_err() {
        eprintln!("pwsh is not installed here: skipped");
        return;
    }
    let (dir, path) = scratch("windows", WINDOWS, "windows.ps1");
    let parse = format!(
        "$e = $null; $t = $null; [void][System.Management.Automation.Language.Parser]::ParseFile('{}', [ref]$t, [ref]$e); $e.Count",
        path.display()
    );
    let out = Command::new("pwsh").args(["-NoProfile", "-Command", &parse]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "0", "{}", said(&out));
    for (word, wanted) in [("install", "would set HKCU:"), ("uninstall", "uninstalled")] {
        let out = Command::new("pwsh")
            .args(["-NoProfile", "-File"])
            .arg(&path)
            .args([word, "-DryRun"])
            .env("HOME", dir.join("pwsh"))
            .env_remove("LOCALAPPDATA")
            .output()
            .unwrap();
        assert!(said(&out).contains(wanted), "{word}: {}", said(&out));
    }
    assert!(!dir.join("pwsh/AppData").exists(), "nothing was written where Windows would have it");
    fs::remove_dir_all(dir).unwrap();
}
