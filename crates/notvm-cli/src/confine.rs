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
/// left without it, unless `--sandbox` asks for it.
pub fn decide(args: &Args) -> Result<(), String> {
    match args.sandbox {
        Some(true) => return Ok(()),
        Some(false) => return Err(String::new()),
        None => {}
    }
    let untried = [
        (args.window, "--window"),
        (args.camera, "--camera"),
        // vmnet's connection to the system is made before the sandbox, and what it needs afterwards is not known.
        (args.bridge.is_some(), "--bridge"),
        (args.microphone, "--microphone"),
        (std::env::var_os("NOTVM_VULKAN").is_some(), "NOTVM_VULKAN"),
    ];
    match untried.into_iter().find(|(given, _)| *given) {
        Some((_, option)) => Err(format!("{option} has not been tried in it (--sandbox turns it on all the same)")),
        None => Ok(()),
    }
}

/// Say that the machine runs without the sandbox, unless that is what was asked for.
pub fn say_unconfined(why: &str) {
    if !why.is_empty() {
        eprintln!("notvm: the machine's process is not sandboxed: {why}");
    }
}

fn beside(disk: &Path, ending: &str) -> PathBuf {
    let mut name = disk.as_os_str().to_owned();
    name.push(ending);
    name.into()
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
        if let Some(folder) = environment(name).as_deref().and_then(|path| path.parent()?.parent()) {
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
        p.pasteboard();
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
        for option in ["--window", "--camera", "--microphone"] {
            let why = decide(&args(&[option])).unwrap_err();
            assert!(why.contains(option) && why.contains("--sandbox"), "{why}");
        }
        assert!(decide(&args(&["--helper", "--printing"])).is_ok());
        let why = decide(&args(&["--bridge", "en0"])).unwrap_err();
        assert!(why.contains("--bridge") && why.contains("--sandbox"), "{why}");
        assert!(decide(&args(&["--sandbox", "--bridge", "en0"])).is_ok());
        assert!(decide(&args(&["--no-sandbox", "--camera"])).unwrap_err().is_empty());
        // Asked for, it is on whatever has not been tried.
        assert!(decide(&args(&["--sandbox", "--camera"])).is_ok());
    }

    #[test]
    fn the_state_file_is_the_one_granted() {
        let disk = Path::new("/d/a.img");
        assert_eq!(beside(disk, ".suspend"), suspend::file_of(disk));
    }
}
