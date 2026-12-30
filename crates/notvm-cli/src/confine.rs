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

fn profile(args: &Args) -> std::io::Result<Profile> {
    let mut p = Profile::default();
    let home = environment("HOME");

    // The program itself, and in an app the libraries and firmware it carries.
    let program = std::env::current_exe()?.canonicalize()?;
    if let Some(folder) = program.parent() {
        let app = notvm_devices::dylib::in_app(&program).then(|| folder.parent()).flatten();
        p.tree(app.unwrap_or(folder), false);
    }
    // Libraries the environment names, for trying renderers built in a checkout.
    for name in ["NOTVM_VIRGL_LIBRARY", "RENDER_SERVER_EXEC_PATH", "VK_DRIVER_FILES"] {
        if let Some(folder) = environment(name).as_deref().and_then(library_folder) {
            p.tree(folder, false);
        }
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
    }
    if args.printing {
        p.tree(&Saver::folder_for(&args.title), true);
        if args.print_on.is_some() {
            // `lp` hands the document to the Mac's print service.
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
