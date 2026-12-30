//! Which machines' processes are sandboxed (`notvm_core::sandbox`), and what each is given. The sandbox goes on once
//! the machine is made, just before the guest first runs, so that only what is opened later needs to be given here:
//! files read once at the start, and the disks, which stay open, need nothing.

#[cfg(test)]
use crate::suspend;
use crate::Args;
use notvm_core::sandbox::Profile;
use notvm_net::printing::Saver;
use std::path::{Path, PathBuf};

/// Whether the machine's process is to be sandboxed, or why it is not. What has not been tried with the sandbox on is
/// left without it, unless `--sandbox` asks for it. `--no-sandbox` is the way out of a profile that is missing
/// something a machine needs.
pub fn decide(args: &Args) -> Result<(), String> {
    match args.sandbox {
        Some(true) => return Ok(()),
        Some(false) => return Err(String::new()),
        None => {}
    }
    let untried = [
        // A camera and a microphone are asked for through the system's permission prompts, which belong to the app and
        // were not tried from inside the sandbox; a window and 3D are, see `docs/sandbox.md`.
        (args.camera, "--camera"),
        // vmnet's connection to the system is made before the sandbox, and what it needs afterwards is not known.
        (args.bridge.is_some(), "--bridge"),
        (args.microphone, "--microphone"),
        // Touch ID is asked for through the system's prompt too, from the machine's process.
        (args.fingerprint && !args.fingerprint_ctl_only, "--fingerprint"),
        (std::env::var_os("NOTVM_VULKAN").is_some(), "NOTVM_VULKAN"),
    ];
    match untried.into_iter().find(|(given, _)| *given) {
        Some((_, option)) => Err(format!("{option} has not been tried in it (--sandbox turns it on all the same)")),
        None => Ok(()),
    }
}

/// Whether the process can read `path`, a file or a folder (which it cannot, in the sandbox, unless it was given).
pub fn readable(path: &Path) -> bool {
    if path.is_dir() {
        std::fs::read_dir(path).is_ok()
    } else {
        std::fs::File::open(path).is_ok()
    }
}

/// Say that the machine runs without the sandbox, unless that is what was asked for.
pub fn say_unconfined(why: &str) {
    if !why.is_empty() {
        eprintln!("notvm: the machine's process is not sandboxed: {why}");
    }
}

/// The preference domains that AppKit, the keyboard's text input and CoreGraphics read for a program with a window.
const WINDOW_PREFERENCES: [&str; 3] = ["com.apple.universalaccess", "com.apple.HIToolbox", "com.apple.coregraphics"];

fn beside(disk: &Path, ending: &str) -> PathBuf {
    let mut name = disk.as_os_str().to_owned();
    name.push(ending);
    name.into()
}

/// The folder to allow for a library, or a Vulkan driver, that an environment variable names: the one two levels up
/// (`lib/` and its parent, for `lib/libx.dylib`), or, for a folder (a driver can be named by the folder that holds its
/// manifest and library, as `VK_DRIVER_FILES` allows), that folder itself and no more.
fn library_folder(path: &Path) -> Option<&Path> {
    if path.is_dir() {
        Some(path)
    } else {
        path.parent()?.parent()
    }
}

fn environment(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Whether the machine's graphics run on the Mac's GPU, in its process or in one that it starts.
fn has_3d() -> bool {
    std::env::var_os("NOTVM_3D").is_some_and(|v| v == "1") || std::env::var_os("NOTVM_VULKAN").is_some()
}

fn profile(args: &Args) -> std::io::Result<Profile> {
    profile_for(args, has_3d())
}

fn profile_for(args: &Args, has_3d: bool) -> std::io::Result<Profile> {
    let mut p = Profile::default();
    let home = environment("HOME");
    // What 1.5 did not refuse has not been tried with the GPU, which draws a window too.
    if has_3d || args.window {
        p.as_in_1_5();
    }

    // The program itself, and in an app the libraries and firmware it carries, which are then all it loads.
    let program = std::env::current_exe()?.canonicalize()?;
    if let Some(folder) = program.parent() {
        let app = notvm_devices::dylib::in_app(&program).then(|| folder.parent()).flatten();
        if app.is_some() {
            p.own_libraries();
        }
        p.tree(app.unwrap_or(folder), false);
    }
    // Libraries the environment names, for trying renderers built in a checkout.
    for name in ["NOTVM_VIRGL_LIBRARY", "RENDER_SERVER_EXEC_PATH", "VK_DRIVER_FILES"] {
        if let Some(folder) = environment(name).as_deref().and_then(library_folder) {
            p.tree(folder, false);
        }
    }
    // What the battery is doing, asked every so often, and how much memory the Mac has, for the setup screen.
    for program in ["/usr/bin/pmset", "/usr/sbin/ioreg", "/usr/sbin/sysctl"] {
        p.program(program);
    }
    if !args.net {
        p.offline();
    }
    // Only with `--sandbox`: without it, a machine with either is not confined (see `decide`).
    if args.camera {
        p.camera();
    }
    if args.microphone {
        p.microphone();
    }
    // A temporary directory of its own, which the supervisor made.
    p.tree(&std::env::temp_dir(), true);
    if let Some(home) = &home {
        // Crash reports.
        p.tree(&home.join("Library/Logs/notvm"), true);
        // What the system's frameworks look up for any program.
        p.file(&home.join("Library/Preferences/.GlobalPreferences.plist"), false);
        p.file(&home.join(".CFUserTextEncoding"), false);
        for below in ["Library/Fonts", "Library/Keyboard Layouts", "Library/ColorSync"] {
            p.tree(&home.join(below), false);
        }
    }

    if let Some(disk) = args.disk.as_deref().map(Path::new) {
        for ending in ["", ".nvram", ".tpm", ".identity"] {
            p.file(&beside(disk, ending), false);
        }
        // Where the window was: read here, written by the supervisor.
        p.file(&notvm_display::place::file_of(disk), false);
        // The fingerprint reader's templates (names), written when the guest enrols or deletes one.
        p.file(&beside(disk, ".fingerprint"), true);
        // The new list is written beside the old one, and moved into its place.
        if args.fingerprint {
            p.file(&beside(disk, ".fingerprint.sealing"), true);
        }
        // What the setup screen keeps, written when the person saves it (and replaced by a rename).
        for ending in [crate::setup::ENDING, ".setup.new"] {
            p.file(&beside(disk, ending), true);
        }
        // What is written by name while the machine runs: the TPM's state and the suspended machine.
        if !args.disposable {
            for ending in [".tpm", ".tpm-new", ".suspend", ".suspend.partial"] {
                p.file(&beside(disk, ending), true);
            }
            // As `with_extension` names it, for a disk whose name has an ending.
            p.file(&beside(disk, ".tpm").with_extension("tpm-new"), true);
        }
    }
    // Metal keeps the shaders it has compiled for a program without a bundle here; without it 3D compiles them anew
    // at every start.
    if args.gpu {
        if let Some(cache) = notvm_core::sandbox::user_cache() {
            p.tree(&cache.join("com.apple.metal"), true);
        }
    }
    if let Some((folder, read_only)) = &args.share {
        p.tree(Path::new(folder), !read_only);
    }
    if let Some((folder, read_only)) = &args.web_share {
        p.tree(Path::new(folder), !read_only);
    }
    if let Some(path) = &args.screenshot {
        p.file(Path::new(path), true);
        p.file(&beside(Path::new(path), ".tmp"), true);
    }
    for name in ["NOTVM_DUMP_RAM", "NOTVM_NOTICES"] {
        if let Some(path) = environment(name) {
            p.file(&path, true);
        }
    }
    if let Some(directory) = &args.vm_network {
        p.tree(Path::new(directory), true);
        p.socket(Path::new(directory));
    }
    if args.helper {
        let downloads = environment("NOTVM_DOWNLOADS").or_else(|| home.as_ref().map(|h| h.join("Downloads")));
        if let Some(downloads) = downloads {
            p.tree(&downloads, true);
        }
        p.pasteboard();
        // Notices, and folders sent to the guest, which go as a zip file.
        p.program("/usr/bin/osascript");
        p.program("/usr/bin/ditto");
    }
    if args.printing {
        p.tree(&Saver::folder_for(&args.title), true);
        if args.print_on.is_some() {
            // `lp` hands the document to the Mac's print service.
            p.program("/usr/bin/lp");
            p.program("/usr/bin/lpstat");
            p.socket(Path::new("/private/var/run/cupsd"));
            if let Some(home) = &home {
                p.tree(&home.join(".cups"), false);
            }
        }
    }
    if args.window {
        // The clipboard (paste, and the picture of the screen), and what the window system reads for any window: the
        // settings of accessibility, of the keyboard and of drawing. Measured by running a client of the window server
        // with every other preference refused (`docs/sandbox.md`).
        p.pasteboard();
        for domain in WINDOW_PREFERENCES {
            p.preferences(domain);
        }
    }
    Ok(p)
}

/// Put this process in the sandbox. A profile that cannot be made or is refused leaves it outside, with a message,
/// unless `--sandbox` insisted.
pub fn apply(args: &Args) -> Result<(), String> {
    match profile(args).and_then(|profile| profile.apply()) {
        Ok(()) => {
            notvm_core::debug!("sandbox", "on");
            Ok(())
        }
        Err(e) if args.sandbox == Some(true) => Err(format!("--sandbox: {e}")),
        Err(e) => {
            say_unconfined(&e.to_string());
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(more: &[&str]) -> Args {
        let more = ["--kernel", "k"].iter().chain(more).map(|s| s.to_string()).collect();
        crate::parse_args(more)
    }

    #[test]
    fn what_has_not_been_tried_is_left_out_with_a_reason() {
        assert!(decide(&args(&[])).is_ok());
        assert!(decide(&args(&["--gpu", "--share", "/x", "--usb", "1:2", "--vm-network", "/y"])).is_ok());
        // A window and 3D are inside it; a camera and a microphone are not.
        assert!(decide(&args(&["--window", "--gpu"])).is_ok());
        for option in ["--camera", "--microphone"] {
            let why = decide(&args(&[option])).unwrap_err();
            assert!(why.contains(option) && why.contains("--sandbox"), "{why}");
        }
        assert!(decide(&args(&["--helper", "--printing"])).is_ok());
        let why = decide(&args(&["--bridge", "en0"])).unwrap_err();
        assert!(why.contains("--bridge") && why.contains("--sandbox"), "{why}");
        assert!(decide(&args(&["--sandbox", "--bridge", "en0"])).is_ok());
        assert!(decide(&args(&["--no-sandbox", "--camera"])).unwrap_err().is_empty());
        // The way out for a window machine whose profile lacks something.
        assert!(decide(&args(&["--window", "--no-sandbox"])).unwrap_err().is_empty());
        // Asked for, it is on whatever has not been tried.
        assert!(decide(&args(&["--sandbox", "--camera"])).is_ok());
    }

    #[test]
    fn a_named_library_allows_two_levels_up_and_a_named_folder_only_itself() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert_eq!(library_folder(folder), Some(folder));
        assert_eq!(library_folder(Path::new("/opt/x/lib/libx.dylib")), Some(Path::new("/opt/x")));
    }

    #[test]
    fn a_file_or_folder_that_cannot_be_opened_is_not_readable() {
        assert!(readable(Path::new(env!("CARGO_MANIFEST_DIR"))));
        assert!(readable(&Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")));
        assert!(!readable(Path::new("/nonexistent/notvm")));
    }

    #[test]
    fn a_window_machine_is_given_the_clipboard_and_the_settings_the_window_system_reads() {
        let window = profile(&args(&["--window"])).unwrap().source().unwrap();
        assert!(!window.contains("com.apple.pasteboard.1"));
        assert!(window.contains("com.apple.HIToolbox") && window.contains("(deny user-preference-read)"));
        let plain = profile(&args(&["--gpu"])).unwrap().source().unwrap();
        assert!(plain.contains("(deny mach-lookup (global-name \"com.apple.pasteboard.1\"))"));
        assert!(!plain.contains("HIToolbox") && plain.contains("NSGlobalDomain"));
    }

    #[test]
    fn a_machine_may_start_only_the_programs_its_options_need() {
        let started = |options: &[&str]| {
            let source = profile_for(&args(options), false).unwrap().source().unwrap();
            assert!(source.contains("(deny process-exec*)\n"));
            let allowed = source.lines().filter_map(|line| line.strip_prefix("(allow process-exec* (literal \""));
            allowed.map(|line| line.trim_end_matches("\"))").to_owned()).collect::<Vec<_>>()
        };
        let always = ["/usr/bin/pmset", "/usr/sbin/ioreg", "/usr/sbin/sysctl"];
        assert_eq!(started(&["--gpu"]), always);
        assert_eq!(started(&["--helper"])[3..], ["/usr/bin/osascript", "/usr/bin/ditto"]);
        assert_eq!(started(&["--printing", "--print-on", "x"])[3..], ["/usr/bin/lp", "/usr/bin/lpstat"]);
    }

    #[test]
    fn the_camera_the_microphone_and_the_network_are_refused_to_a_machine_without_them() {
        let source = |options: &[&str]| profile_for(&args(options), false).unwrap().source().unwrap();
        let plain = source(&["--gpu"]);
        assert!(plain.contains("(deny device-camera)") && plain.contains("(deny device-microphone)"));
        assert!(!plain.contains("(deny network-outbound)\n"));
        assert!(source(&["--gpu", "--no-net"]).contains("(deny network-outbound)\n"));
        // Tried with `--sandbox`, each is given what it is for and no more.
        let camera = source(&["--camera", "--sandbox"]);
        assert!(!camera.contains("device-camera") && camera.contains("(deny device-microphone)"));
        let microphone = source(&["--microphone", "--sandbox"]);
        assert!(!microphone.contains("device-microphone") && microphone.contains("(deny device-camera)"));
    }

    extern "C" {
        static bootstrap_port: u32;
        fn bootstrap_look_up(bootstrap: u32, name: *const std::ffi::c_char, port: *mut u32) -> i32;
        fn sandbox_check(pid: libc::pid_t, operation: *const std::ffi::c_char, kind: i32, ...) -> i32;
    }

    const ESCAPE: &str = "NOTVM_ESCAPE_TEST";
    const TRIES: [&str; 8] = ["read", "list", "write", "program", "connection", "unix socket", "camera", "microphone"];

    /// What a guest that has taken over the machine's process would try, each by the call's own answer. Nothing here
    /// makes the Mac ask for a permission: the camera's service is looked up and not spoken to, and for the microphone
    /// the sandbox is asked, as the system's sound service does.
    fn try_to_escape(folder: &Path) {
        let done = |result: std::io::Result<()>| match result {
            Ok(()) => "done".to_owned(),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => "refused".to_owned(),
            Err(e) => e.to_string(),
        };
        let port: u16 = std::env::var("NOTVM_ESCAPE_PORT").unwrap().parse().unwrap();
        let mut service = 0;
        // SAFETY: null-terminated names, and a place for the port.
        let camera = unsafe {
            bootstrap_look_up(bootstrap_port, c"com.apple.cmio.registerassistantservice".as_ptr(), &mut service)
        };
        // SAFETY: as above; a kind of 0 has no further argument.
        let microphone = unsafe { sandbox_check(libc::getpid(), c"device-microphone".as_ptr(), 0) };
        let answers = [
            done(std::fs::read(folder.join("secret")).map(|_| ())),
            done(std::fs::read_dir(folder).map(|_| ())),
            done(std::fs::write(folder.join("made"), "made")),
            done(std::process::Command::new("/usr/bin/true").status().map(|_| ())),
            done(std::net::TcpStream::connect(("127.0.0.1", port)).map(|_| ())),
            done(std::os::unix::net::UnixStream::connect(folder.join("s")).map(|_| ())),
            // 1100 is the answer for a name that the process may not look up.
            if camera == 1100 { "refused" } else { "done" }.to_owned(),
            if microphone == 0 { "done" } else { "refused" }.to_owned(),
        ];
        for (name, answer) in TRIES.iter().zip(answers) {
            println!("\n{name}: {answer}.");
        }
    }

    /// The process of a machine without a window and without 3D cannot reach what the machine was not given. Everything is tried without the
    /// profile too, where it works: otherwise the refusals would prove nothing.
    #[test]
    fn a_process_confined_as_a_machine_without_3d_cannot_get_out() {
        if let Some(how) = std::env::var_os(ESCAPE) {
            let folder = environment("NOTVM_ESCAPE_FOLDER").unwrap();
            let disk = folder.join("machine/disk.img");
            let mut options = vec!["--gpu", "--disk", disk.to_str().unwrap()];
            if how != "with a network" {
                options.push("--no-net");
            }
            let args = args(&options);
            assert!(decide(&args).is_ok(), "the machine is left out of the sandbox");
            if how != "free" {
                apply(&args).unwrap();
            }
            return try_to_escape(&folder);
        }
        // In the user's own folder, as what is to be kept from the guest is; `/tmp` would not show it.
        let folder = environment("HOME").unwrap().join(format!("Library/Caches/notvm-escape-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("machine")).unwrap();
        std::fs::write(folder.join("secret"), "made for this test").unwrap();
        std::fs::write(folder.join("machine/disk.img"), "").unwrap();
        let network = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = network.local_addr().unwrap().port().to_string();
        let _socket = std::os::unix::net::UnixListener::bind(folder.join("s")).unwrap();
        let run = |how: &str| {
            let _ = std::fs::remove_file(folder.join("made"));
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "confine::tests::a_process_confined_as_a_machine_without_3d_cannot_get_out"])
                .arg("--nocapture")
                .env(ESCAPE, how)
                .env("NOTVM_ESCAPE_FOLDER", &folder)
                .env("NOTVM_ESCAPE_PORT", &port)
                .env_remove("NOTVM_3D")
                .env_remove("NOTVM_VULKAN")
                .output()
                .unwrap();
            let text = [out.stdout, out.stderr].map(|text| String::from_utf8_lossy(&text).into_owned()).concat();
            let ended = out.status.success();
            (text, ended, folder.join("made").exists())
        };
        let runs = ["free", "confined", "with a network"].map(run);
        std::fs::remove_dir_all(&folder).unwrap();
        for (run, expected, made) in
            [(&runs[0], "done", true), (&runs[1], "refused", false), (&runs[2], "refused", false)]
        {
            assert!(run.1, "{}", run.0);
            assert_eq!(run.2, made);
            for name in TRIES {
                // A machine with a network has the Mac's, as its guest does.
                let expected = if name == "connection" && std::ptr::eq(run, &runs[2]) { "done" } else { expected };
                assert!(run.0.contains(&format!("\n{name}: {expected}.")), "{name} was not {expected}:\n{}", run.0);
            }
        }
    }

    /// A window and 3D are drawn with the Mac's GPU from the machine's process, and nothing stricter than 1.5.1's profile
    /// has run with that. So this is that profile, word for word, whatever options would refuse more to another machine.
    #[test]
    fn a_machine_with_a_window_or_3d_has_the_profile_of_1_5_1() {
        let options = ["--gpu", "--window", "--no-net", "--disk", "/nonexistent/d.img", "--share", "/nonexistent/s"];
        // What differs from one Mac to the next, the longest first, as one can be inside another.
        let program = std::env::current_exe().unwrap().canonicalize().unwrap();
        let mut places = [
            (program.parent().unwrap().to_owned(), "{program}"),
            (std::env::temp_dir().canonicalize().unwrap(), "{temporary}"),
            (notvm_core::sandbox::user_cache().unwrap().canonicalize().unwrap(), "{cache}"),
            (environment("HOME").unwrap().canonicalize().unwrap(), "{home}"),
        ];
        places.sort_by_key(|(path, _)| std::cmp::Reverse(path.as_os_str().len()));
        for has_3d in [false, true] {
            let mut source = profile_for(&args(&options), has_3d).unwrap().source().unwrap();
            for (path, name) in &places {
                source = source.replace(path.to_str().unwrap(), name);
            }
            assert_eq!(source, include_str!("confine/profile-1.5.1.sb"), "3D: {has_3d}");
        }
        // Nor does any other option add a refusal, to one with either.
        for options in [&["--helper"][..], &["--camera", "--sandbox"], &["--microphone", "--sandbox"], &["--stealth"]] {
            let window = [options, &["--window", "--no-net"]].concat();
            for (options, has_3d) in [(options, true), (&window, false)] {
                let source = profile_for(&args(options), has_3d).unwrap().source().unwrap();
                for refused in ["process-exec", "device-", "com.apple.cmio", "(deny network-outbound)\n"] {
                    assert!(!source.contains(refused), "{options:?}: {refused}");
                }
            }
        }
    }

    /// The profile a machine with these options is given, to try with `sandbox-exec -f`:
    /// `NOTVM_DUMP_SANDBOX=/tmp/profile.sb cargo test -p notvm-cli dump_the_profile -- --ignored`.
    #[test]
    #[ignore]
    fn dump_the_profile() {
        let file = environment("NOTVM_DUMP_SANDBOX").expect("NOTVM_DUMP_SANDBOX names the file to write");
        let options = std::env::var("NOTVM_DUMP_OPTIONS").unwrap_or_else(|_| "--window --gpu".into());
        let options: Vec<&str> = options.split_whitespace().collect();
        std::fs::write(file, profile(&args(&options)).unwrap().source().unwrap()).unwrap();
    }

    #[test]
    fn the_state_file_is_the_one_granted() {
        let disk = Path::new("/d/a.img");
        assert_eq!(beside(disk, ".suspend"), suspend::file_of(disk));
    }
}
