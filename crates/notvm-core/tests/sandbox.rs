//! A confined process is refused what it was not given. A sandbox cannot be taken off again, so each case runs this
//! test program once more, as a process of its own that confines itself.

use notvm_core::sandbox::{issue, Extension, Profile};
use std::fs;
use std::io;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;

const ROOT: &str = "NOTVM_SANDBOX_TEST_ROOT";
const TOKEN: &str = "NOTVM_SANDBOX_TEST_TOKEN";

fn refused<T: std::fmt::Debug>(result: io::Result<T>) {
    let error = result.expect_err("was allowed");
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
}

/// What the confined process tries.
fn confined(root: &Path) {
    let at = |name: &str| root.join(name);
    let mut profile = Profile::default();
    profile.file(&at("given"), false);
    profile.file(&at("given-to-write"), true);
    profile.file(&at("made"), true);
    profile.tree(&at("share"), true);
    profile.tree(&at("share-ro"), false);
    profile.socket(&at("network"));
    for program in ["/bin/cat", "/usr/bin/open", "/usr/bin/pbpaste"] {
        profile.program(program);
    }
    // A socket is bound before, as the machine's are.
    let held = fs::File::options().write(true).open(at("open-before")).unwrap();
    profile.apply().unwrap();

    // A machine's disk is open before and not given: it can still be made longer, which the first write to it needs.
    refused(fs::write(at("open-before"), "changed"));
    held.set_len(1 << 20).unwrap();
    assert_eq!(held.metadata().unwrap().len(), 1 << 20);

    refused(fs::read(at("secret")));
    refused(fs::write(at("secret"), "changed"));
    refused(fs::write(at("new"), "made"));
    refused(fs::remove_file(at("secret")));
    refused(fs::rename(at("secret"), at("share/taken")));
    refused(fs::hard_link(at("secret"), at("share/linked")));
    refused(fs::read_dir(root));
    // A link inside what was given does not lead out of it.
    refused(fs::read(at("share/link")));
    assert_eq!(fs::read(at("given")).unwrap(), b"given");
    refused(fs::write(at("given"), "changed"));
    fs::write(at("given-to-write"), "changed").unwrap();
    fs::write(at("made"), "made").unwrap();
    // A screenshot of a screen that has not changed is only dated anew.
    let dated = |name: &str| fs::File::options().write(true).open(at(name))?.set_modified(std::time::UNIX_EPOCH);
    dated("made").unwrap();
    refused(dated("given"));
    fs::write(at("share/new"), "made").unwrap();
    assert_eq!(fs::read(at("share-ro/file")).unwrap(), b"read only");
    refused(fs::write(at("share-ro/file"), "changed"));
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    refused(fs::read_dir(&home));
    refused(fs::read_dir("/System/Volumes/Data/Users"));

    // Programs it starts are confined as it is.
    let cat = Command::new("/bin/cat").arg(at("secret")).output().unwrap();
    assert!(!cat.status.success() && cat.stdout.is_empty());
    let cat = Command::new("/bin/cat").arg(at("given")).output().unwrap();
    assert_eq!(cat.stdout, b"given");
    // Another program's socket, which could be a control socket of another machine, is not to be reached.
    refused(UnixStream::connect(at("other.sock")));
    UnixStream::connect(at("network/peer.sock")).unwrap();
    // Nor is anything to be run unconfined for it, or the clipboard read.
    assert!(!Command::new("/usr/bin/open").arg(at("given")).status().unwrap().success());
    let paste = Command::new("/usr/bin/pbpaste").stdout(std::process::Stdio::null()).status().unwrap();
    assert!(!paste.success(), "the clipboard was read");
    // SAFETY: signal 0 only asks.
    assert_eq!(unsafe { libc::kill(std::os::unix::process::parent_id() as i32, 0) }, -1);

    // What is asked for later, from outside, is granted by a token.
    let token = std::env::var(TOKEN).unwrap();
    let grant = Extension::consume(&token).unwrap();
    assert_eq!(fs::read(at("later")).unwrap(), b"later");
    fs::write(at("later"), "changed later").unwrap();
    dated("later").unwrap();
    refused(fs::read(at("secret")));
    drop(grant);
    refused(fs::read(at("later")));
    // And no token can be made from inside.
    assert!(issue(&at("secret"), false).is_err());
}

#[test]
fn a_confined_process_is_refused_what_it_was_not_given() {
    if let Some(root) = std::env::var_os(ROOT) {
        confined(Path::new(&root));
        return;
    }
    let root = std::env::temp_dir().join(format!("notvm-sandbox-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    for directory in ["share", "share-ro", "network"] {
        fs::create_dir_all(root.join(directory)).unwrap();
    }
    for (name, text) in [
        ("secret", "secret"),
        ("given", "given"),
        ("given-to-write", ""),
        ("open-before", ""),
        ("share-ro/file", "read only"),
        ("later", "later"),
    ] {
        fs::write(root.join(name), text).unwrap();
    }
    std::os::unix::fs::symlink(root.join("secret"), root.join("share/link")).unwrap();
    let _other = UnixListener::bind(root.join("other.sock")).unwrap();
    let _peer = UnixListener::bind(root.join("network/peer.sock")).unwrap();

    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "a_confined_process_is_refused_what_it_was_not_given", "--nocapture"])
        .env(ROOT, &root)
        .env(TOKEN, issue(&root.join("later"), true).unwrap())
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(fs::read(root.join("secret")).unwrap(), b"secret");
    assert_eq!(fs::read(root.join("later")).unwrap(), b"changed later");
    fs::remove_dir_all(root).unwrap();
}

const GRANTED: &str = "NOTVM_SANDBOX_TEST_GRANTED";

/// What a machine with the clipboard and a printer is given still leaves the rest closed.
fn granted(root: &Path) {
    let mut profile = Profile::default();
    profile.pasteboard();
    for program in ["/usr/bin/pbpaste", "/usr/bin/lpstat"] {
        profile.program(program);
    }
    profile.socket(Path::new("/private/var/run/cupsd"));
    profile.tree(&root.join("prints"), true);
    profile.apply().unwrap();
    let quiet = |program: &str, args: &[&str]| {
        Command::new(program)
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
    };
    assert!(quiet("/usr/bin/pbpaste", &[]).unwrap().success(), "the clipboard was refused");
    assert!(quiet("/usr/bin/lpstat", &["-e"]).unwrap().success(), "the print service was refused");
    fs::write(root.join("prints/a.pdf"), "x").unwrap();
    refused(fs::write(root.join("a.pdf"), "x"));
    refused(fs::read(root.join("secret")));
}

#[test]
fn what_a_machine_is_given_for_the_clipboard_and_printing_works() {
    if let Some(root) = std::env::var_os(GRANTED) {
        granted(Path::new(&root));
        return;
    }
    let root = std::env::temp_dir().join(format!("notvm-sandbox-granted-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("prints")).unwrap();
    fs::write(root.join("secret"), "secret").unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "what_a_machine_is_given_for_the_clipboard_and_printing_works", "--nocapture"])
        .env(GRANTED, &root)
        .status()
        .unwrap();
    assert!(status.success());
    fs::remove_dir_all(root).unwrap();
}

const SETTINGS: &str = "NOTVM_SANDBOX_TEST_SETTINGS";
// The two names are the same in every run. The Mac's preference daemon keeps a folder open for every name it is told
// of, until it has no file descriptor left and no program can save a setting, so a test is not to make up new ones.
/// A domain nothing else uses, of a program that is not this one.
const OTHER_DOMAIN: &str = "com.notvm.sandbox-test.other";
/// One that the profile names.
const NAMED_DOMAIN: &str = "com.notvm.sandbox-test.named";

/// What a program has set for itself, which the system's preference daemon hands to anyone who asks, is not given to a
/// confined one, unless the domain is one that every program reads or that the profile names.
fn settings(allowed: &str) {
    let mut profile = Profile::default();
    profile.preferences(allowed);
    profile.program("/usr/bin/defaults");
    profile.apply().unwrap();
    let read = |domain: &str, key: &str| {
        let out = Command::new("/usr/bin/defaults").args(["read", domain, key]).output().unwrap();
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    assert_eq!(read(OTHER_DOMAIN, "key"), None, "another program's settings were read");
    assert_eq!(read(allowed, "key").as_deref(), Some("named"), "a domain the profile names was refused");
    assert!(read("NSGlobalDomain", "AppleLocale").is_some(), "the system-wide settings were refused");
}

#[test]
fn another_programs_settings_are_not_read_but_the_ones_a_profile_names_are() {
    if std::env::var_os(SETTINGS).is_some() {
        settings(NAMED_DOMAIN);
        return;
    }
    // Another run of this test on the same Mac would take the two domains away in the middle of this one. The lock is
    // in the user's own folder: each run may have a temporary folder of its own.
    let library = PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library");
    let lock = fs::File::create(library.join("Caches/notvm-sandbox-test-settings.lock")).unwrap();
    lock.lock().unwrap();
    let defaults = |args: &[&str]| Command::new("/usr/bin/defaults").args(args).status().unwrap().success();
    let written = defaults(&["write", OTHER_DOMAIN, "key", "-string", "other"])
        && defaults(&["write", NAMED_DOMAIN, "key", "-string", "named"]);
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "another_programs_settings_are_not_read_but_the_ones_a_profile_names_are", "--nocapture"])
        .env(SETTINGS, "1")
        .status()
        .unwrap();
    // The two domains made for this, and their files, are taken away again whatever happened.
    for domain in [OTHER_DOMAIN, NAMED_DOMAIN] {
        defaults(&["delete", domain]);
        // `delete` leaves an emptied file behind.
        match fs::remove_file(library.join(format!("Preferences/{domain}.plist"))) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => panic!("{domain}: {e}"),
            _ => {}
        }
    }
    assert!(written, "the settings could not be written");
    assert!(status.success());
}
