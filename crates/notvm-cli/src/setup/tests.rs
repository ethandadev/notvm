use super::*;
use notvm_core::setup::uefivars::{self, GLOBAL};
use std::sync::mpsc::channel;
use std::sync::Mutex;

fn directory(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("notvm-setup-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A disk file that has been written to, so that no identity file is made beside it.
fn disk_in(dir: &Path, name: &str) -> String {
    let path = dir.join(name);
    let mut sector = vec![0u8; 512];
    sector[510] = 0x55;
    sector[511] = 0xaa;
    std::fs::write(&path, sector).unwrap();
    path.to_string_lossy().into_owned()
}

fn args(more: &[&str]) -> Args {
    crate::parse_args(["--firmware", "fw.fd"].iter().chain(more).map(|s| s.to_string()).collect())
}

#[test]
fn what_is_kept_reads_back_as_it_was_written() {
    let saved = Saved {
        cpus: Some(2),
        mem: Some(3072),
        secure_boot: Some(false),
        tpm: Some(true),
        nic: Some(Nic::Usb),
        usb_display: Some(false),
        boot_order: Some([BootDevice::Usb, BootDevice::Disk, BootDevice::Network]),
        boot_once: Some(BootDevice::Network),
        delay: Some(5),
    };
    let text = saved.render();
    assert!(text.contains("boot-order = [\"usb\", \"disk\", \"net\"]") && text.contains("nic = \"usb\""), "{text}");
    assert_eq!(Saved::parse(&text).unwrap(), saved);
    assert!(Saved::default().is_empty());
    assert_eq!(Saved::parse("# only a comment\n\n").unwrap(), Saved::default());
    // A boot order that names fewer is finished in the usual order.
    let short = Saved::parse("boot-order = [\"net\"]").unwrap();
    assert_eq!(short.boot_order, Some([BootDevice::Network, BootDevice::Disk, BootDevice::Usb]));
}

#[test]
fn a_file_that_makes_no_sense_is_said_so_with_its_line() {
    for (text, why) in [
        ("cpus = many", "line 1"),
        ("\ncpus = 2\nspeed = 9", "line 3"),
        ("secure-boot = maybe", "true or false"),
        ("nic = \"wifi\"", "intel, usb, virtio or none"),
        ("boot-order = [\"disk\", \"disk\"]", "twice"),
        ("boot-order = disk", "a list"),
        ("boot-once = \"floppy\"", "disk, usb or net"),
        ("cpus", "name = value"),
    ] {
        let e = Saved::parse(text).unwrap_err();
        assert!(e.contains(why), "{text:?}: {e}");
    }
}

#[test]
fn what_is_kept_goes_over_the_command_line_and_nothing_else_changes() {
    let dir = directory("apply");
    let disk = disk_in(&dir, "d.img");
    let plain = args(&["--disk", &disk, "--cpus", "4", "--mem", "4096", "--no-tpm"]);
    assert_eq!((plain.cpus, plain.mem_mb, plain.tpm, plain.secure_boot), (4, 4096, false, false));
    assert!(plain.setup_saved.is_empty());
    std::fs::write(
        path_of(&disk),
        "cpus = 2\nmem = 3072\ntpm = true\nsecure-boot = true\nnic = \"none\"\nusb-display = false\n",
    )
    .unwrap();
    let kept = args(&["--disk", &disk, "--cpus", "4", "--mem", "4096", "--no-tpm"]);
    assert_eq!((kept.cpus, kept.mem_mb, kept.tpm, kept.secure_boot), (2, 3072, true, true));
    assert!(!kept.net && kept.no_usb_display);
    // The command line it went over is remembered, to say what is a change.
    assert_eq!((kept.setup_base.cpus, kept.setup_base.mem_mb, kept.setup_base.tpm), (4, 4096, false));
    assert!(!kept.setup_base.secure_boot && kept.setup_base.nic == Nic::Intel);
    // A disk with no file is as it was; so is a machine under --stealth as to its network adapter.
    let other = args(&["--disk", &disk_in(&dir, "o.img"), "--cpus", "4"]);
    assert_eq!(other.cpus, 4);
    let hidden = args(&["--disk", &disk, "--stealth"]);
    assert!(hidden.net && hidden.usb_nic, "the hidden machine keeps its USB adapter");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn only_what_differs_from_the_command_line_is_kept() {
    let base = Settings { cpus: 4, mem_mb: 4096, ..Settings::default() };
    assert!(merge(&base, &base).is_empty());
    let new = Settings { cpus: 2, secure_boot: true, boot_once: Some(BootDevice::Usb), ..base.clone() };
    let kept = merge(&base, &new);
    assert_eq!(
        (kept.cpus, kept.mem, kept.secure_boot, kept.boot_once),
        (Some(2), None, Some(true), Some(BootDevice::Usb))
    );
    assert_eq!(kept.boot_order, None, "a boot order nobody chose is left to the firmware");
    let ordered = Settings {
        boot_order: [BootDevice::Network, BootDevice::Disk, BootDevice::Usb],
        boot_set: true,
        ..base.clone()
    };
    assert_eq!(merge(&base, &ordered).boot_order, Some(ordered.boot_order));
    assert_eq!(merge(&base, &Settings { prompt_seconds: 0, ..base.clone() }).delay, Some(0));
}

#[test]
fn the_file_is_replaced_in_one_step_kept_private_and_removed_when_empty() {
    use std::os::unix::fs::PermissionsExt;
    let dir = directory("store");
    let disk = disk_in(&dir, "d.img");
    store(&disk, &Saved { cpus: Some(2), ..Saved::default() }).unwrap();
    store(&disk, &Saved { cpus: Some(3), ..Saved::default() }).unwrap();
    assert_eq!(load(&disk).cpus, Some(3));
    let mode = std::fs::metadata(path_of(&disk)).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    assert!(!dir.join("d.img.setup.new").exists());
    store(&disk, &Saved::default()).unwrap();
    assert!(!path_of(&disk).exists());
    // Nothing to remove is not a failure; a file that cannot be read is no settings.
    store(&disk, &Saved::default()).unwrap();
    std::fs::write(path_of(&disk), "cpus = ?").unwrap();
    assert!(load(&disk).is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_boot_once_device_is_used_for_one_start() {
    let dir = directory("once");
    let disk = disk_in(&dir, "d.img");
    store(&disk, &Saved { cpus: Some(2), boot_once: Some(BootDevice::Usb), ..Saved::default() }).unwrap();
    forget_boot_once(&disk);
    let after = load(&disk);
    assert_eq!((after.cpus, after.boot_once), (Some(2), None));
    std::fs::remove_dir_all(dir).unwrap();
}

fn flash_with_entries(path: &Path) {
    let mut image = uefivars::blank_image(0x40000, true);
    let mut store = uefivars::Store::open(&mut image).unwrap();
    let disk = uefivars::load_option("debian", &[(3, 0x17, &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])]);
    let usb = uefivars::load_option("UEFI Misc Device", &[(3, 0x05, &[0, 0])]);
    store.set("Boot0001", &GLOBAL, 7, &disk).unwrap();
    store.set("Boot0002", &GLOBAL, 7, &usb).unwrap();
    store.set("BootOrder", &GLOBAL, 7, &[1, 0, 2, 0]).unwrap();
    store.set("PK", &GLOBAL, 0x27, &[7; 30]).unwrap();
    std::fs::write(path, image).unwrap();
}

fn order_in(path: &Path) -> Vec<u8> {
    let mut image = std::fs::read(path).unwrap();
    let store = uefivars::Store::open(&mut image).unwrap();
    store.get("BootOrder", &GLOBAL).unwrap()
}

#[test]
fn the_firmwares_variables_follow_the_boot_order_boot_once_and_secure_boot_off() {
    let dir = directory("nvram");
    let path = dir.join("d.img.nvram");
    flash_with_entries(&path);
    let open = || File::options().read(true).write(true).open(&path).unwrap();

    // Nothing asked for, nothing touched.
    let before = std::fs::read(&path).unwrap();
    assert_eq!(patch_nvram(&open(), &Saved::default()).unwrap(), Patched::default());
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let saved = Saved {
        boot_order: Some([BootDevice::Usb, BootDevice::Disk, BootDevice::Network]),
        boot_once: Some(BootDevice::Disk),
        secure_boot: Some(false),
        ..Saved::default()
    };
    let done = patch_nvram(&open(), &saved).unwrap();
    assert_eq!(done, Patched { order: true, once: true, platform_key_removed: true });
    assert_eq!(order_in(&path), [2, 0, 1, 0]);
    let mut image = std::fs::read(&path).unwrap();
    let store = uefivars::Store::open(&mut image).unwrap();
    assert_eq!(store.get("BootNext", &GLOBAL), Some(vec![1, 0]));
    assert!(!uefivars::has_platform_key(&store));
    assert_eq!(view_of_path(&path).entries.len(), 2);

    // Done again, there is nothing more to do.
    let again = patch_nvram(&open(), &Saved { boot_once: None, ..saved }).unwrap();
    assert_eq!(again, Patched::default());
    // A file with no store in it is left as it is.
    std::fs::write(&path, vec![0xffu8; 0x1000]).unwrap();
    assert_eq!(
        patch_nvram(&open(), &Saved { boot_order: Some(BootDevice::ALL), ..Saved::default() }).unwrap(),
        Patched::default()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_disk_or_an_image_counts_as_bootable_by_its_start() {
    let dir = directory("bootable");
    let blank = dir.join("blank.img");
    std::fs::write(&blank, vec![0u8; 1 << 20]).unwrap();
    assert!(!looks_bootable(&blank));
    assert!(looks_bootable(Path::new(&disk_in(&dir, "mbr.img"))));
    let iso = dir.join("a.iso");
    let mut image = vec![0u8; 0x9000];
    image[0x8001..0x8006].copy_from_slice(b"CD001");
    std::fs::write(&iso, image).unwrap();
    assert!(looks_bootable(&iso));
    // What cannot be told is taken to be fine: a file that is not there, and the images only their device reads.
    assert!(looks_bootable(&dir.join("missing.img")));
    let ndisk = dir.join("d.ndisk");
    std::fs::write(&ndisk, vec![0u8; 512]).unwrap();
    assert!(looks_bootable(&ndisk));

    let none = args(&["--disk", &blank.to_string_lossy(), "--usb-image", &blank.to_string_lossy()]);
    assert!(nothing_to_boot(&none));
    let with_iso = args(&["--disk", &blank.to_string_lossy(), "--usb-image", &iso.to_string_lossy()]);
    assert!(!nothing_to_boot(&with_iso));
    assert!(nothing_to_boot(&args(&[])), "no disk at all");
    std::fs::remove_dir_all(dir).unwrap();
}

fn stage_of(prompt: u32, no_boot: bool, keep: KeepFn) -> (Stage, std::sync::mpsc::Sender<Key>) {
    let settings = Settings { prompt_seconds: prompt, cpus: 4, ..Settings::default() };
    let facts = Facts { can_save: true, has_usb: true, ..Facts::default() };
    let screen =
        Screen::new(settings.clone(), settings, facts, Limits { max_cpus: 8, max_mem_mb: 8192 }, no_boot, false);
    let (sender, keys) = channel();
    let fb = Arc::new(Framebuffer::new(960, 600));
    (Stage { screen, fb, keys, beep: None, keep }, sender)
}

fn pixel(fb: &Framebuffer, x: usize, y: usize) -> u32 {
    let mut pixels = Vec::new();
    let (width, _) = fb.read_pixels(&mut pixels);
    pixels[y * width as usize + x]
}

#[test]
fn the_screen_is_drawn_in_the_framebuffer_typed_on_and_kept() {
    let (kept, was_kept) = channel();
    let (mut stage, keys) = stage_of(
        2,
        false,
        Box::new(move |s| {
            kept.send(s.clone()).unwrap();
            Ok(())
        }),
    );
    let fb = stage.fb.clone();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (looked, at) = (seen.clone(), fb.clone());
    // Look at the picture when the settings are kept: the screen is up, and in the colours of the setup screen.
    let inner = std::mem::replace(&mut stage.keep, Box::new(|_| Ok(())));
    stage.keep = Box::new(move |s| {
        looked.lock().unwrap().push((pixel(&at, 0, 0), pixel(&at, 5, 62)));
        inner(s)
    });
    for key in [Key::F2, Key::Right, Key::Right, Key::Right, Key::Plus, Key::F10] {
        keys.send(key).unwrap();
    }
    assert_eq!(stage.run(), End::Restart);
    let settings = was_kept.try_recv().unwrap();
    assert_eq!(settings.cpus, 5);
    assert_eq!(seen.lock().unwrap()[0], (notvm_core::setup::draw::BLUE, notvm_core::setup::draw::GREY));
    // And the screen is cleared when it is over, so that nothing of it is left for the firmware to draw over.
    assert_eq!(pixel(&fb, 5, 62), 0);
}

#[test]
fn the_prompt_goes_away_by_itself_and_enter_starts_a_machine_with_nothing_to_boot_from() {
    let started = Instant::now();
    let (stage, _keys) = stage_of(1, false, Box::new(|_| Ok(())));
    assert_eq!(stage.run(), End::Boot);
    assert!(started.elapsed() >= Duration::from_secs(1) && started.elapsed() < Duration::from_secs(5));

    let heard = Arc::new(Mutex::new(Vec::new()));
    let (mut stage, keys) = stage_of(2, true, Box::new(|_| Ok(())));
    let record = heard.clone();
    stage.beep = Some(Box::new(move |pattern| record.lock().unwrap().push(pattern.to_vec())));
    keys.send(Key::Enter).unwrap();
    assert_eq!(stage.run(), End::Boot);
    assert_eq!(heard.lock().unwrap().as_slice(), [NO_BOOT_BEEP.to_vec()]);
}

#[test]
fn settings_that_cannot_be_kept_leave_the_screen_up_with_the_reason() {
    let (stage, keys) = stage_of(2, false, Box::new(|_| Err("the folder cannot be written to".into())));
    // F10 fails; the defaults are loaded and Esc then leaves, there being nothing changed.
    for key in [Key::F2, Key::Right, Key::Right, Key::Right, Key::Plus, Key::F10, Key::F9, Key::Esc] {
        keys.send(key).unwrap();
    }
    let fb = stage.fb.clone();
    let end = stage.run();
    assert_eq!(end, End::Boot);
    assert_eq!(pixel(&fb, 5, 62), 0);
}

#[test]
fn the_tap_keeps_keys_from_the_guest_only_while_the_screen_is_up() {
    let (sender, keys) = channel();
    let active = Arc::new(AtomicBool::new(true));
    let tap = key_tap(sender, active.clone());
    // F2 down is for the screen; its release, and keys the screen does not use, are kept from the guest too.
    assert!(tap(0x3b, true) && tap(0x3b, false) && tap(0x04, true));
    assert_eq!(keys.try_iter().collect::<Vec<_>>(), [Key::F2]);
    active.store(false, Ordering::SeqCst);
    assert!(!tap(0x3b, true));
    assert!(keys.try_recv().is_err());
}

#[test]
fn the_screen_of_a_machine_says_what_it_is() {
    let dir = directory("screen");
    let disk = disk_in(&dir, "lab.img");
    std::fs::write(path_of(&disk), "cpus = 2\n").unwrap();
    let a = args(&["--disk", &disk, "--cpus", "4"]);
    let screen = screen_for(&a, &View::default(), false, true);
    let text = screen.grid().lines().join("\n");
    assert!(text.contains("lab.img") && text.contains("PF3K7RQ2") && text.contains("ThinkPad"), "{text}");
    assert_eq!(screen.settings().cpus, 2);
    // Changing it back to the command line's four leaves the file with nothing in it.
    let base = base_for(&a, &View::default());
    assert_eq!(merge(&base, &Settings { cpus: 4, ..screen.settings().clone() }).cpus, None);
    // A platform key in the firmware's variables is Secure Boot on, whatever the command line says.
    let enrolled = View { platform_key: true, ..View::default() };
    assert!(screen_for(&a, &enrolled, false, true).settings().secure_boot);
    std::fs::remove_dir_all(dir).unwrap();
}
