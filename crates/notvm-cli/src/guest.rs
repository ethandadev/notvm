//! `notvm guest …`: setting up software inside a running Linux machine, over ssh, and only when asked. The one verb so
//! far is `x86-setup`, which installs box64 or FEX-Emu so that x86_64 Linux programs run in an arm64 guest. The guest's
//! side is a shell script (`scripts/x86-setup.sh`, built into this program): it is first run to say what it would do,
//! and then, after `--yes` or a yes at the prompt, to do it.
use crate::scorecard::{forward_ssh, split_target};
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const X86_SCRIPT: &str = include_str!("../../../scripts/x86-setup.sh");

pub const USAGE: &str = "usage: notvm guest x86-setup --ssh <user>@<host>[:<port>] [--identity <key>] [options]
       notvm guest x86-setup <disk> --user <name> [--identity <key>] [options]

Sets up a running arm64 Linux machine to run x86_64 Linux programs: installs an emulator and registers it with
binfmt_misc, so that an x86_64 program then starts by its name. It first says what it would do in that guest; nothing
is installed until you answer yes, or with --yes. Needs ssh in the guest, key login and passwordless sudo.

  --ssh <user>@<host>[:<port>]  where the guest's ssh is: a machine started with --forward 2222:22 is 127.0.0.1:2222
  <disk>                        a machine that runs with this disk (its ssh is reached through `ctl forward`); needs --user
  --user <name>                 the guest's user, with <disk>
  --identity <key>              the ssh private key
  --engine box64|fex            box64 (the default) from the distribution's own archive (Debian 13, Ubuntu), or
                                FEX-Emu from its Ubuntu PPA, whose signing key is pinned (Ubuntu guests only)
  --rootfs                      with fex: also fetch FEX's x86_64 root file system (a download of about 500 MB),
                                for programs that need x86_64 libraries
  --plan                        only say what would be done
  --yes                         do it without asking
  --check                       only run the built-in x86_64 test program in the guest
  --remove                      take the emulator off again (asks first, like a setup)

Only signed packages are installed (and, with --rootfs, the image FEX's own fetcher checks). See docs/x86-programs.md.";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Engine {
    #[default]
    Box64,
    Fex,
}

impl Engine {
    fn word(self) -> &'static str {
        match self {
            Engine::Box64 => "box64",
            Engine::Fex => "fex",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Action {
    #[default]
    Setup,
    Plan,
    Check,
    Remove,
}

#[derive(Debug, Default, PartialEq)]
struct Options {
    ssh: Option<String>,
    disk: Option<PathBuf>,
    user: Option<String>,
    identity: Option<PathBuf>,
    engine: Engine,
    rootfs: bool,
    yes: bool,
    action: Action,
}

fn parse(args: &[String]) -> Result<Option<Options>, String> {
    let mut options = Options::default();
    let mut words = args.iter();
    let set_action = |options: &mut Options, action: Action, word: &str| {
        if options.action != Action::Setup && options.action != action {
            return Err(format!("{word} cannot go with another of --plan, --check and --remove"));
        }
        options.action = action;
        Ok(())
    };
    while let Some(word) = words.next() {
        let mut value = |what: &str| words.next().cloned().ok_or(format!("{word} needs {what}"));
        match word.as_str() {
            "-h" | "--help" => return Ok(None),
            "--ssh" => options.ssh = Some(value("user@host[:port]")?),
            "--user" => options.user = Some(value("a user name")?),
            "--identity" | "-i" => options.identity = Some(value("a key file")?.into()),
            "--engine" => {
                options.engine = match value("box64 or fex")?.as_str() {
                    "box64" => Engine::Box64,
                    "fex" | "fex-emu" => Engine::Fex,
                    other => return Err(format!("--engine takes box64 or fex, not {other}")),
                }
            }
            "--rootfs" => options.rootfs = true,
            "--yes" | "-y" => options.yes = true,
            "--plan" | "--dry-run" => set_action(&mut options, Action::Plan, word)?,
            "--check" => set_action(&mut options, Action::Check, word)?,
            "--remove" => set_action(&mut options, Action::Remove, word)?,
            other if other.starts_with('-') => return Err(format!("unknown option {other}")),
            disk if options.disk.is_none() => options.disk = Some(disk.into()),
            extra => return Err(format!("unexpected {extra}")),
        }
    }
    if options.ssh.is_none() && options.disk.is_none() {
        return Err(
            "say where the machine is: --ssh <user>@<host>:<port>, or the disk of a running machine with --user".into(),
        );
    }
    if options.ssh.is_some() && options.disk.is_some() {
        return Err("give either --ssh or a disk, not both".into());
    }
    if options.ssh.is_none() && options.user.is_none() {
        return Err("a disk needs --user <the guest's user>".into());
    }
    if options.rootfs && options.engine != Engine::Fex {
        return Err("--rootfs is for --engine fex: box64 uses the guest's own libraries".into());
    }
    Ok(Some(options))
}

/// What the guest runs: the script is written to a file there and run with the words after it.
const REMOTE: &str = "t=$(mktemp) && cat >\"$t\" && sh \"$t\" \"$0\" \"$@\" </dev/null; r=$?; rm -f \"$t\"; exit $r";

/// The words the guest's script is run with, for a mode (plan, apply, check, remove).
fn script_words(mode: &str, options: &Options) -> Vec<String> {
    let mut words = vec![mode.to_string(), options.engine.word().to_string()];
    if options.rootfs && mode != "check" && mode != "remove" {
        words.push("rootfs".into());
    }
    words
}

struct Target {
    user: String,
    host: String,
    port: u16,
}

/// Run the script in the guest, its output going straight to ours, and say whether it succeeded.
fn run_in_guest(target: &Target, identity: Option<&Path>, words: &[String]) -> Result<bool, String> {
    let mut ssh = Command::new("/usr/bin/ssh");
    ssh.args([
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=10",
        "-o",
        "LogLevel=ERROR",
        "-p",
        &target.port.to_string(),
    ]);
    if let Some(key) = identity {
        ssh.arg("-i").arg(key).args(["-o", "IdentitiesOnly=yes"]);
    }
    if target.host == "127.0.0.1" || target.host == "localhost" || target.host == "::1" {
        ssh.args(["-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null"]);
    }
    ssh.arg(format!("{}@{}", target.user, target.host)).arg("sh").arg("-c").arg(format!("'{REMOTE}'")).args(words);
    let mut child = ssh
        .stdin(Stdio::piped())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("cannot run /usr/bin/ssh: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(X86_SCRIPT.as_bytes());
    });
    let status = child.wait().map_err(|e| e.to_string())?;
    let _ = writer.join();
    ssh_ended(status.code(), target, words.first().map_or("", String::as_str))
}

/// What ssh's end says: its own failures (no connection, a refused key, a lost line) are 255, and it has no code when
/// a signal killed it. Then a set-up or removal that had begun goes on in the guest, and the person is told so.
fn ssh_ended(code: Option<i32>, target: &Target, mode: &str) -> Result<bool, String> {
    let at = format!("{}@{}:{}", target.user, target.host, target.port);
    match code {
        Some(255) | None if mode == "apply" || mode == "remove" => Err(format!(
            "the connection to {at} was lost, or never made; work that had begun goes on there by itself: \
             look in a few minutes with --check"
        )),
        Some(255) | None => Err(format!("ssh to {at} failed")),
        Some(code) => Ok(code == 0),
    }
}

fn confirm(question: &str) -> Result<bool, String> {
    if !std::io::stdin().is_terminal() {
        return Err("nothing was changed: add --yes to go ahead without a prompt".into());
    }
    eprint!("{question} [y/N] ");
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer).map_err(|e| e.to_string())?;
    Ok(matches!(answer.trim(), "y" | "Y" | "yes" | "Yes"))
}

fn x86_setup(options: &Options) -> Result<(), String> {
    let target = match (&options.ssh, &options.disk) {
        (Some(target), _) => {
            let (user, host, port) = split_target(target)?;
            Target { user, host, port }
        }
        (None, Some(disk)) => {
            let port = forward_ssh(disk)?;
            eprintln!("notvm: forwarded 127.0.0.1:{port} to the guest's ssh, for as long as the machine runs");
            Target { user: options.user.clone().unwrap_or_default(), host: "127.0.0.1".into(), port }
        }
        _ => unreachable!("parse needs one of them"),
    };
    let identity = options.identity.as_deref();
    let fail = |what: &str| Err(format!("{what} failed in the guest (its messages are above)"));
    match options.action {
        Action::Check => {
            return if run_in_guest(&target, identity, &script_words("check", options))? {
                Ok(())
            } else {
                fail("the check")
            }
        }
        Action::Plan => {
            return if run_in_guest(&target, identity, &script_words("plan", options))? {
                Ok(())
            } else {
                fail("the plan")
            }
        }
        Action::Setup | Action::Remove => {}
    }
    let (mode, question) = match options.action {
        Action::Remove => ("remove", format!("Remove {} from the guest?", options.engine.word())),
        _ => {
            if !run_in_guest(&target, identity, &script_words("plan", options))? {
                return Err("nothing was changed: the guest cannot be set up so (it says why above)".into());
            }
            ("apply", "Go ahead?".to_string())
        }
    };
    if !options.yes && !confirm(&question)? {
        eprintln!("notvm: nothing was changed");
        return Ok(());
    }
    if run_in_guest(&target, identity, &script_words(mode, options))? {
        Ok(())
    } else {
        fail(if mode == "apply" { "the setup" } else { "the removal" })
    }
}

/// `notvm guest …`
pub fn command(args: &[String]) -> ! {
    match args.first().map(String::as_str) {
        Some("x86-setup") => {}
        None | Some("-h" | "--help") => {
            println!("{USAGE}");
            std::process::exit(0);
        }
        Some(other) => {
            eprintln!("notvm: guest has no verb {other}\n{USAGE}");
            std::process::exit(2);
        }
    }
    let options = match parse(&args[1..]) {
        Ok(Some(options)) => options,
        Ok(None) => {
            println!("{USAGE}");
            std::process::exit(0);
        }
        Err(e) => {
            eprintln!("notvm: {e}\n{USAGE}");
            std::process::exit(2);
        }
    };
    match x86_setup(&options) {
        Ok(()) => std::process::exit(0),
        Err(e) => {
            eprintln!("notvm: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn options_are_read_and_checked() {
        assert!(parse(&words("")).unwrap_err().contains("--ssh"));
        assert!(parse(&words("disk.img")).unwrap_err().contains("--user"));
        assert!(parse(&words("disk.img --ssh a@b")).unwrap_err().contains("not both"));
        assert!(parse(&words("--ssh a@b --engine qemu")).unwrap_err().contains("box64 or fex"));
        assert!(parse(&words("--ssh a@b --rootfs")).unwrap_err().contains("fex"));
        assert!(parse(&words("--ssh a@b --plan --remove")).unwrap_err().contains("cannot go with"));
        assert_eq!(parse(&words("--help")), Ok(None));
        let o = parse(&words("--ssh lab@127.0.0.1:2250 -i key --engine fex --rootfs --yes")).unwrap().unwrap();
        assert_eq!(o.engine, Engine::Fex);
        assert!(o.rootfs && o.yes);
        assert_eq!(o.action, Action::Setup);
        let o = parse(&words("disk.img --user lab --check")).unwrap().unwrap();
        assert_eq!(o.action, Action::Check);
        assert_eq!(o.engine, Engine::Box64);
    }

    #[test]
    fn the_script_gets_its_mode_engine_and_rootfs() {
        let o = parse(&words("--ssh a@b --engine fex --rootfs")).unwrap().unwrap();
        assert_eq!(script_words("plan", &o), ["plan", "fex", "rootfs"]);
        assert_eq!(script_words("check", &o), ["check", "fex"]);
        let o = parse(&words("--ssh a@b")).unwrap().unwrap();
        assert_eq!(script_words("apply", &o), ["apply", "box64"]);
    }

    #[test]
    fn a_lost_connection_is_not_a_failed_set_up() {
        let target = Target { user: "lab".into(), host: "h".into(), port: 22 };
        for code in [Some(255), None] {
            for mode in ["apply", "remove"] {
                assert!(ssh_ended(code, &target, mode).unwrap_err().contains("goes on there by itself"));
            }
            assert_eq!(ssh_ended(code, &target, "plan"), Err("ssh to lab@h:22 failed".into()));
        }
        assert_eq!(ssh_ended(Some(0), &target, "apply"), Ok(true));
        assert_eq!(ssh_ended(Some(1), &target, "apply"), Ok(false));
    }

    #[test]
    fn fex_is_installed_with_the_package_that_registers_it() {
        assert!(X86_SCRIPT.contains(r#"$APT install --no-remove "$(fex_package)" fex-emu-binfmt64"#));
    }

    #[test]
    fn a_fex_set_up_that_fails_takes_its_ppa_off_again() {
        assert!(X86_SCRIPT.contains(r#"$APT update || fex_failed "#));
        assert!(X86_SCRIPT.contains(r#"fex-emu-binfmt64 || fex_failed "#));
        assert!(X86_SCRIPT.contains(
            r#"$SUDO rm -f "$FEX_SOURCES" "$FEX_KEYRING"
  die "#
        ));
    }

    #[test]
    fn the_root_file_system_is_fetched_without_a_window_and_looked_for() {
        assert!(X86_SCRIPT.contains("FEXRootFSFetcher -y -x --force-ui=tty\n    have_rootfs || die"));
    }

    /// The script's own `handler`, run over entries as the kernel shows them.
    #[test]
    fn a_handler_is_found_by_what_it_runs_and_not_by_its_name() {
        let start = X86_SCRIPT.find("\nhandler() {").unwrap();
        let function = &X86_SCRIPT[start..start + X86_SCRIPT[start..].find("\n}\n").unwrap() + 3];
        let dir = std::env::temp_dir().join(format!("notvm-binfmt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("python3.12"), "enabled\ninterpreter /usr/bin/python3.12\n").unwrap();
        std::fs::write(dir.join("x86_64"), "enabled\ninterpreter /usr/bin/box64\n").unwrap();
        let ask = |programs: &str| {
            let out = Command::new("/bin/sh")
                .args(["-c", &format!("set -eu\n{function}\nhandler {programs}")])
                .env("BINFMT_DIR", &dir)
                .output()
                .unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8(out.stdout).unwrap()
        };
        let found = (ask("box64"), ask("FEX FEXInterpreter"));
        std::fs::remove_file(dir.join("python3.12")).unwrap();
        std::fs::remove_file(dir.join("x86_64")).unwrap();
        std::fs::remove_dir(&dir).unwrap();
        assert_eq!(found, ("x86_64\n".to_string(), String::new()));
    }

    /// The script's own way of following its worker, with a `tail` that fails as one does when nobody listens.
    #[test]
    fn the_workers_log_goes_when_the_connection_is_lost() {
        let start = X86_SCRIPT.find("\ncase ${1:-} in\n  apply | remove)").unwrap();
        let block = &X86_SCRIPT[start..start + X86_SCRIPT[start..].find("\nesac\n").unwrap() + 6];
        let dir = std::env::temp_dir().join(format!("notvm-x86-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("log");
        let script = format!(
            "set -eu\nmktemp() {{ : >'{log}'; echo '{log}'; }}\ntail() {{ return 141; }}\n{block}",
            log = log.display()
        );
        let out = Command::new("/bin/bash").args(["-c", &script, "/dev/null", "apply"]).output().unwrap();
        let left = log.exists();
        let _ = std::fs::remove_file(&log);
        std::fs::remove_dir(&dir).unwrap();
        assert!(!out.status.success() && !left, "{}", String::from_utf8_lossy(&out.stderr));
    }

    /// The script's own `remove` for FEX, with stand-ins for dpkg-query and apt-get: what was run, and whether it
    /// ended well.
    fn remove_fex(packages: &str, apt: &str, simulated: &str) -> (bool, String) {
        let start = X86_SCRIPT.find("\nautoremove() {").unwrap();
        let body = start + X86_SCRIPT[start..].find("\nremove() {").unwrap();
        let function = &X86_SCRIPT[start..body + X86_SCRIPT[body..].find("\n}\n").unwrap() + 3];
        let script = format!(
            "set -eu\ndpkg-query() {{ printf '{packages}'; }}\napt() {{ echo \"apt $*\"; {apt}\n}}\n\
             apt-get() {{ echo '{simulated}'; }}\nreload_binfmt() {{ :; }}\nsay() {{ echo \"$*\"; }}\nsudo_() {{ echo \"$*\"; }}\n\
             APT=apt SUDO=sudo_ ENGINE=fex FEX_SOURCES=list FEX_KEYRING=key\n{function}\nremove"
        );
        // bash, not sh: a function may have a hyphen in its name there.
        let out = Command::new("/bin/bash").args(["-c", &script]).output().unwrap();
        (out.status.success(), String::from_utf8(out.stdout).unwrap())
    }

    #[test]
    fn removing_fex_takes_off_what_is_installed_and_says_when_it_could_not() {
        let installed = "ii  fex-emu-armv8.4\\nrc  fex-emu-armv8.2\\nun  fex-emu-wine\\n";
        let (good, ran) = remove_fex(installed, ":", "");
        assert!(good && ran.contains("apt remove fex-emu-armv8.4\n") && ran.contains("rm -f list key"), "{ran}");
        let (good, ran) = remove_fex(installed, "return 100", "");
        assert!(!good && !ran.contains("rm -f"), "{ran}");
    }

    #[test]
    fn what_nothing_needed_before_a_removal_is_left_installed() {
        let (good, ran) = remove_fex("", ":", "");
        assert!(good && ran.contains("apt autoremove") && !ran.contains("apt remove"), "{ran}");
        let (good, ran) = remove_fex("", ":", "Remv libfoo [1.0]");
        assert!(good && !ran.contains("apt autoremove") && ran.contains("sudo apt-get autoremove"), "{ran}");
    }

    #[test]
    fn the_built_in_script_knows_the_modes_and_engines() {
        for word in ["plan)", "apply)", "check)", "remove)", "box64", "fex", "FEX_PPA_FINGERPRINT="] {
            assert!(X86_SCRIPT.contains(word), "{word}");
        }
        // Nothing is downloaded outside apt, except FEX's own key (checked against the pinned fingerprint).
        assert_eq!(X86_SCRIPT.matches("curl -fsSL").count(), 1);
        assert!(!X86_SCRIPT.contains("| sh") && !X86_SCRIPT.contains("| bash"));
    }
}
