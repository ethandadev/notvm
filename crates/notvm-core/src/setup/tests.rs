use super::draw::{self, BLUE, GREY};
use super::uefivars::{self, Store, GLOBAL};
use super::*;

fn facts() -> Facts {
    Facts {
        model: "ThinkPad X1".into(),
        serial: "PF3K7RQ2".into(),
        firmware: "notvm UEFI".into(),
        version: "notvm 0.8.0".into(),
        disk: Some("lab.img".into()),
        usb_images: 1,
        has_usb: true,
        hidden: false,
        tpm_available: true,
        can_save: true,
        kept_in: "lab.img.setup".into(),
        entries: vec!["debian".into(), "UEFI USB stick".into()],
        audio: false,
    }
}

fn screen(no_boot: bool) -> Screen {
    let settings = Settings { cpus: 4, mem_mb: 4096, ..Settings::default() };
    Screen::new(settings.clone(), settings, facts(), Limits { max_cpus: 8, max_mem_mb: 16384 }, no_boot, false)
}

fn in_setup() -> Screen {
    let mut s = screen(false);
    assert_eq!(s.key(Key::F2), Step::Stay);
    assert_eq!(s.mode(), Mode::Setup);
    s
}

/// Select the row with this label on the current page.
fn select(s: &mut Screen, label: &str) {
    for _ in 0..12 {
        if s.selectable().get(s.selected()).is_some_and(|r| r.label == label) {
            return;
        }
        s.key(Key::Down);
    }
    panic!("no row {label} on {:?}", s.page());
}

#[test]
fn the_prompt_ends_when_its_time_is_up_and_a_key_ends_it_sooner() {
    let mut s = screen(false);
    assert_eq!(s.mode(), Mode::Splash);
    assert_eq!(s.tick(Duration::from_millis(1900)), Step::Stay);
    assert!(s.progress() > 0.9 && s.progress() < 1.0);
    assert_eq!(s.tick(Duration::from_millis(200)), Step::Boot);
    for key in [Key::Esc, Key::Enter, Key::Space] {
        assert_eq!(screen(false).key(key), Step::Boot, "{key:?}");
    }
    // Other keys leave the prompt as it is; F2 and Delete open the pages.
    let mut s = screen(false);
    assert_eq!(s.key(Key::Up), Step::Stay);
    assert_eq!(s.mode(), Mode::Splash);
    assert_eq!(s.key(Key::Delete), Step::Stay);
    assert_eq!(s.mode(), Mode::Setup);
    // Time does not run out once the pages are open.
    assert_eq!(s.tick(Duration::from_secs(60)), Step::Stay);
}

#[test]
fn usb_keys_become_the_screens_keys() {
    assert_eq!(Key::from_usage(0x3b), Some(Key::F2));
    assert_eq!(Key::from_usage(0x4c), Some(Key::Delete));
    assert_eq!(Key::from_usage(0x2e), Some(Key::Plus));
    assert_eq!(Key::from_usage(0x04), None);
}

#[test]
fn the_pages_come_round_and_the_cursor_stays_on_a_row_that_can_be_selected() {
    let mut s = in_setup();
    assert_eq!(s.page(), Page::Main);
    s.key(Key::Left);
    assert_eq!(s.page(), Page::Exit);
    s.key(Key::Right);
    assert_eq!(s.page(), Page::Main);
    // Only the prompt can be selected on Main: the rest is information.
    assert_eq!(s.selectable().len(), 1);
    s.key(Key::Down);
    assert_eq!(s.selected(), 0);
    s.key(Key::Right);
    assert_eq!(s.page(), Page::Boot);
    assert_eq!(s.selectable().len(), 4);
    s.key(Key::Up);
    assert_eq!(s.selectable()[s.selected()].label, "Boot once from");
}

#[test]
fn processors_and_memory_stay_within_what_the_mac_gives() {
    let mut s = in_setup();
    for _ in 0..3 {
        s.key(Key::Right);
    }
    assert_eq!(s.page(), Page::Hardware);
    select(&mut s, "Processors");
    for _ in 0..20 {
        s.key(Key::Plus);
    }
    assert_eq!(s.settings().cpus, 8);
    for _ in 0..20 {
        s.key(Key::Minus);
    }
    assert_eq!(s.settings().cpus, 1);
    select(&mut s, "Memory");
    s.key(Key::Minus);
    assert_eq!(s.settings().mem_mb, 3840);
    s.key(Key::Plus);
    s.key(Key::Plus);
    assert_eq!(s.settings().mem_mb, 5120);
    s.key(Key::Minus);
    assert_eq!(s.settings().mem_mb, 4096);
    for _ in 0..40 {
        s.key(Key::PageDown);
    }
    assert_eq!(s.settings().mem_mb, MIN_MEM_MB);
    for _ in 0..40 {
        s.key(Key::PageUp);
    }
    assert_eq!(s.settings().mem_mb, 16384);
}

#[test]
fn the_network_adapter_skips_usb_on_a_machine_without_it() {
    let mut s = in_setup();
    for _ in 0..3 {
        s.key(Key::Right);
    }
    select(&mut s, "Network adapter");
    s.key(Key::Plus);
    assert_eq!(s.settings().nic, Nic::Usb);
    s.key(Key::Plus);
    assert_eq!(s.settings().nic, Nic::Virtio);
    s.key(Key::Plus);
    assert_eq!(s.settings().nic, Nic::None);
    s.key(Key::Plus);
    assert_eq!(s.settings().nic, Nic::Intel);
    let mut no_usb = Screen::new(
        Settings::default(),
        Settings::default(),
        Facts { has_usb: false, ..facts() },
        Limits { max_cpus: 8, max_mem_mb: 16384 },
        false,
        true,
    );
    for _ in 0..3 {
        no_usb.key(Key::Right);
    }
    select(&mut no_usb, "Network adapter");
    no_usb.key(Key::Plus);
    assert_eq!(no_usb.settings().nic, Nic::Virtio);
}

#[test]
fn the_boot_order_stays_a_permutation_and_marks_itself_as_the_persons() {
    let mut s = in_setup();
    s.key(Key::Right);
    assert!(!s.settings().boot_set);
    select(&mut s, "1st boot device");
    s.key(Key::Plus);
    // The USB images took the first place and the disk the second.
    assert_eq!(s.settings().boot_order, [BootDevice::Usb, BootDevice::Disk, BootDevice::Network]);
    assert!(s.settings().boot_set);
    s.key(Key::Plus);
    assert_eq!(s.settings().boot_order, [BootDevice::Network, BootDevice::Disk, BootDevice::Usb]);
    s.key(Key::Minus);
    s.key(Key::Minus);
    assert_eq!(s.settings().boot_order, BootDevice::ALL);
    select(&mut s, "Boot once from");
    s.key(Key::Plus);
    assert_eq!(s.settings().boot_once, Some(BootDevice::Disk));
    s.key(Key::Minus);
    s.key(Key::Minus);
    assert_eq!(s.settings().boot_once, Some(BootDevice::Network));
}

#[test]
fn escape_leaves_at_once_unless_something_changed() {
    let mut s = in_setup();
    assert_eq!(s.key(Key::Esc), Step::Boot);
    let mut s = in_setup();
    s.key(Key::Right);
    s.key(Key::Right);
    select(&mut s, "Secure Boot");
    s.key(Key::Enter);
    assert!(s.settings().secure_boot && s.changed());
    assert_eq!(s.key(Key::Esc), Step::Stay);
    assert_eq!(s.page(), Page::Exit);
    // Discard starts the machine as it was; saving hands over what was set.
    select(&mut s, "Discard changes and boot");
    assert_eq!(s.key(Key::Enter), Step::Boot);
    select(&mut s, "Save changes and restart");
    match s.key(Key::Enter) {
        Step::Restart(kept) => assert!(kept.secure_boot),
        other => panic!("{other:?}"),
    }
    assert!(matches!(s.key(Key::F10), Step::Restart(_)));
}

#[test]
fn saving_nothing_just_boots_and_saving_without_a_disk_says_why() {
    let mut s = in_setup();
    assert_eq!(s.key(Key::F10), Step::Boot);
    let mut s = Screen::new(
        Settings::default(),
        Settings::default(),
        Facts { can_save: false, disk: None, ..facts() },
        Limits { max_cpus: 4, max_mem_mb: 8192 },
        false,
        true,
    );
    s.key(Key::Right);
    s.key(Key::Right);
    s.key(Key::Enter);
    assert!(s.changed());
    assert_eq!(s.key(Key::F10), Step::Stay);
    assert!(s.status().contains("cannot be saved"), "{}", s.status());
}

#[test]
fn loading_the_defaults_goes_back_to_what_the_command_line_says() {
    let defaults = Settings { cpus: 4, ..Settings::default() };
    let mut s = Screen::new(
        Settings { cpus: 2, tpm: false, boot_once: Some(BootDevice::Usb), ..defaults.clone() },
        defaults.clone(),
        facts(),
        Limits { max_cpus: 8, max_mem_mb: 8192 },
        false,
        true,
    );
    assert!(!s.changed());
    assert_eq!(s.key(Key::F9), Step::Stay);
    assert_eq!(s.settings(), &defaults);
    assert!(s.changed(), "the defaults differ from what the screen began with");
}

#[test]
fn no_bootable_device_beeps_once_and_enter_goes_on_anyway() {
    let mut s = screen(true);
    assert_eq!(s.mode(), Mode::NoBoot);
    assert!(s.take_beep());
    assert!(!s.take_beep());
    // Time does not end this screen.
    assert_eq!(s.tick(Duration::from_secs(600)), Step::Stay);
    assert_eq!(s.key(Key::F2), Step::Stay);
    assert_eq!(s.mode(), Mode::Setup);
    assert_eq!(screen(true).key(Key::Enter), Step::Boot);
}

#[test]
fn each_page_says_what_it_has() {
    let mut s = in_setup();
    let text = |s: &Screen| s.grid().lines().join("\n");
    let main = text(&s);
    for want in ["notvm Setup Utility", "System model", "ThinkPad X1", "PF3K7RQ2", "lab.img", "4 GiB", "Item help"] {
        assert!(main.contains(want), "Main lacks {want}:\n{main}");
    }
    s.key(Key::Right);
    let boot = text(&s);
    for want in ["1st boot device", "Hard disk", "USB and CD images", "Boot once from", "Not set", "1. debian"] {
        assert!(boot.contains(want), "Boot lacks {want}:\n{boot}");
    }
    s.key(Key::Right);
    assert!(text(&s).contains("Secure Boot") && text(&s).contains("TPM 2.0"));
    s.key(Key::Right);
    let hardware = text(&s);
    for want in ["Processors", "1 to 8", "USB display adapter", "hidden mode", "Intel PCI card"] {
        assert!(hardware.contains(want), "Hardware lacks {want}:\n{hardware}");
    }
    s.key(Key::Right);
    assert!(text(&s).contains("Save changes and restart"));
    // The screen with nothing to start from, and the prompt.
    let none = screen(true).grid().lines().join("\n");
    assert!(none.contains("No bootable device") && none.contains("lab.img"), "{none}");
    let prompt = screen(false).grid().lines().join("\n");
    assert!(prompt.contains("Press F2 or Delete to enter setup"), "{prompt}");
}

#[test]
fn a_change_is_said_on_the_bottom_line_with_where_it_is_kept() {
    let mut s = in_setup();
    s.key(Key::Right);
    select(&mut s, "1st boot device");
    s.key(Key::Plus);
    let last = s.grid().lines()[29].clone();
    assert!(last.contains("F10 keeps them in lab.img.setup"), "{last}");
}

fn hash(pixels: &[u32]) -> u64 {
    pixels.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, p| (h ^ *p as u64).wrapping_mul(0x100_0000_01b3))
}

#[test]
fn the_screen_is_drawn_into_pixels_that_do_not_change_by_accident() {
    let (w, h) = (960u32, 600u32);
    let mut pixels = vec![0u32; (w * h) as usize];
    let s = in_setup();
    s.draw(&mut pixels, w, h);
    // Scale 2: the grid is 960 by 480 and sits in the middle, 60 pixels down.
    assert_eq!(draw::scale_for(w, h), (2, 0, 60));
    let at = |x: u32, y: u32| pixels[(y * w + x) as usize];
    assert_eq!(at(0, 0), BLUE, "the space round the grid is blue");
    assert_eq!(at(0, 59), BLUE);
    // The title bar is the first row of cells: grey, with black letters.
    assert_eq!(at(2, 62), GREY);
    let title: Vec<u32> = (0..w).map(|x| at(x, 60 + 8)).collect();
    assert!(title.contains(&draw::BLACK) && title.contains(&GREY));
    // The selected row is on cyan.
    assert!(pixels.contains(&draw::CYAN));
    assert_eq!(
        hash(&pixels),
        11590775598816313897,
        "update with the number in the message when the look changes on purpose"
    );
}

#[test]
fn what_is_drawn_does_not_depend_on_the_size_but_its_scale() {
    for (w, h, scale) in [(480u32, 240u32, 1u32), (960, 480, 2), (1920, 1200, 4), (400, 300, 1)] {
        assert_eq!(draw::scale_for(w, h).0, scale, "{w}x{h}");
        let mut pixels = vec![0u32; (w * h) as usize];
        screen(false).draw(&mut pixels, w, h);
        assert!(pixels.contains(&draw::WHITE), "{w}x{h}");
    }
}

#[test]
fn text_is_wrapped_at_the_spaces() {
    assert_eq!(draw::wrap("one two three four", 9), ["one two", "three", "four"]);
    assert!(draw::wrap("", 5).is_empty());
}

// The variables of the firmware.

fn store_with_entries() -> Vec<u8> {
    let mut image = uefivars::blank_image(0x40000, true);
    let mut store = Store::open(&mut image).unwrap();
    // A disk (NVMe), a USB stick and a network boot, in this order of number: 1 is the disk, 2 the stick, 3 the network.
    let disk = uefivars::load_option("debian", &[(1, 1, &[0, 1]), (3, 0x17, &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])]);
    let usb = uefivars::load_option("UEFI Misc Device", &[(1, 1, &[0, 3]), (3, 0x05, &[0, 0]), (4, 2, &[1, 0, 0, 0])]);
    let net = uefivars::load_option("UEFI PXEv4", &[(3, 0x0b, &[0; 33]), (3, 0x0c, &[0; 23])]);
    let other = uefivars::load_option("UiApp", &[(4, 6, &[0; 16])]);
    for (n, option) in [(1u16, disk), (2, usb), (3, net), (4, other)] {
        store.set(&format!("Boot{n:04X}"), &GLOBAL, 7, &option).unwrap();
    }
    let order: Vec<u8> = [1u16, 4, 2, 3].iter().flat_map(|n| n.to_le_bytes()).collect();
    store.set("BootOrder", &GLOBAL, 7, &order).unwrap();
    image
}

fn order_of(image: &mut [u8]) -> Vec<u16> {
    let store = Store::open(image).unwrap();
    store
        .get("BootOrder", &GLOBAL)
        .unwrap()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect()
}

#[test]
fn entries_are_read_and_sorted_by_what_they_start_from() {
    let mut image = store_with_entries();
    let store = Store::open(&mut image).unwrap();
    let entries = uefivars::boot_entries(&store);
    let devices: Vec<_> = entries.iter().map(|e| (e.number, e.device)).collect();
    assert_eq!(
        devices,
        [(1, Some(BootDevice::Disk)), (4, None), (2, Some(BootDevice::Usb)), (3, Some(BootDevice::Network))]
    );
    assert_eq!(entries[0].description, "debian");
    assert_eq!(uefivars::current_order(&entries), [BootDevice::Disk, BootDevice::Usb, BootDevice::Network]);
    assert_eq!(uefivars::current_order(&[]), BootDevice::ALL);
}

#[test]
fn the_firmwares_boot_order_follows_the_one_set_and_others_stay_last() {
    let mut image = store_with_entries();
    {
        let mut store = Store::open(&mut image).unwrap();
        let usb_first = [BootDevice::Usb, BootDevice::Disk, BootDevice::Network];
        assert!(uefivars::set_boot_order(&mut store, &usb_first).unwrap());
        // Already in that order: nothing to change, nothing written.
        assert!(!uefivars::set_boot_order(&mut store, &usb_first).unwrap());
    }
    // The UiApp entry, which is neither, goes last.
    assert_eq!(order_of(&mut image), [2, 1, 3, 4]);
    let mut store = Store::open(&mut image).unwrap();
    assert!(uefivars::set_boot_order(&mut store, &[BootDevice::Network, BootDevice::Usb, BootDevice::Disk]).unwrap());
    assert_eq!(order_of(&mut image), [3, 2, 1, 4]);
}

#[test]
fn boot_once_names_the_first_entry_of_that_device() {
    let mut image = store_with_entries();
    let mut store = Store::open(&mut image).unwrap();
    assert!(uefivars::set_boot_next(&mut store, BootDevice::Usb).unwrap());
    assert_eq!(store.get("BootNext", &GLOBAL), Some(vec![2, 0]));
    // Asked again for another, the new value replaces the old, which is no longer there.
    assert!(uefivars::set_boot_next(&mut store, BootDevice::Network).unwrap());
    assert_eq!(store.get("BootNext", &GLOBAL), Some(vec![3, 0]));
    let live = store.variables().iter().filter(|v| v.live() && v.name == "BootNext").count();
    assert_eq!(live, 1);
    // A machine with no entry for it leaves things as they are.
    let mut bare = uefivars::blank_image(0x40000, false);
    let mut store = Store::open(&mut bare).unwrap();
    assert!(!uefivars::set_boot_next(&mut store, BootDevice::Disk).unwrap());
    assert!(!uefivars::set_boot_order(&mut store, &BootDevice::ALL).unwrap());
}

#[test]
fn the_platform_key_goes_and_secure_boot_with_it() {
    let mut image = uefivars::blank_image(0x40000, true);
    let mut store = Store::open(&mut image).unwrap();
    assert!(!uefivars::has_platform_key(&store));
    assert!(!uefivars::remove_platform_key(&mut store));
    store.set("PK", &GLOBAL, 0x27, &[1; 40]).unwrap();
    assert!(uefivars::has_platform_key(&store));
    assert!(uefivars::remove_platform_key(&mut store));
    assert!(!uefivars::has_platform_key(&store));
    // The variable is still in the store, as the firmware keeps what it has deleted until it makes room.
    assert!(store.variables().iter().any(|v| v.name == "PK" && !v.live()));
}

#[test]
fn a_store_that_is_full_or_not_there_is_refused_and_not_damaged() {
    let mut image = uefivars::blank_image(0x200, true);
    let mut store = Store::open(&mut image).unwrap();
    store.set("A", &GLOBAL, 7, &[1; 100]).unwrap();
    let before = store.variables().len();
    let err = store.set("B", &GLOBAL, 7, &[2; 400]).unwrap_err();
    assert!(err.contains("full"), "{err}");
    assert_eq!(store.variables().len(), before);
    // Erased flash and a file of anything else hold no store.
    assert!(Store::open(&mut vec![0xffu8; 0x1000]).is_none());
    assert!(Store::open(&mut vec![0u8; 0x1000]).is_none());
    assert!(Store::open(&mut [0u8; 4]).is_none());
}

#[test]
fn a_variable_written_in_place_keeps_its_place_and_a_longer_one_moves() {
    let mut image = uefivars::blank_image(0x4000, false);
    let mut store = Store::open(&mut image).unwrap();
    store.set("X", &GLOBAL, 7, &[1, 2]).unwrap();
    let first = store.find_for_test("X");
    store.set("X", &GLOBAL, 7, &[3, 4]).unwrap();
    assert_eq!(store.find_for_test("X"), first);
    store.set("X", &GLOBAL, 7, &[3, 4, 5, 6]).unwrap();
    assert_ne!(store.find_for_test("X"), first);
    assert_eq!(store.get("X", &GLOBAL), Some(vec![3, 4, 5, 6]));
}
