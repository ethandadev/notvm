//! What a guest reads from the firmware tables and the profile, per hardware revision (`notvm_core::hardware`).
//!
//! `fixtures/hardware_v0_9.txt` was made by running the same program (the `revision` line left out, which v0.9.0 has
//! no use for) on a checkout of the v0.9.0 tag; a machine without a revision stored has to read exactly that.
//! `fixtures/hardware_v1_0.txt` is what a machine made now is shown. To make either again, run
//! `NOTVM_DUMP_HARDWARE=1 cargo test -p notvm-core --test hardware_revisions -- --nocapture` and keep the lines that
//! start with `fixture `. `fixtures/hardware_v1_1.txt` is the same for 1.1.

use notvm_core::hardware;
use notvm_core::smbios::{self, HardwareProfile};
use notvm_core::{acpi, laptops};

/// Two 64-bit FNV hashes and the length: no two of the tables here come to the same by chance.
fn digest(bytes: &[u8]) -> String {
    let (mut a, mut b) = (0xcbf2_9ce4_8422_2325u64, 0x8422_2325_cbf2_9ce4u64);
    for &byte in bytes {
        a = (a ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        b = b.wrapping_mul(0x0000_0100_0000_01b3) ^ u64::from(byte);
    }
    format!("{} {a:016x}{b:016x}", bytes.len())
}

/// The machines worth telling apart: with no identity and none of a laptop's, with an identity of its own, and as each
/// laptop with and without one.
fn profiles(revision: u32) -> Vec<(String, HardwareProfile)> {
    let mut all = vec![("default".to_string(), HardwareProfile::default())];
    let mut own = HardwareProfile::default();
    own.personalize(5);
    all.push(("own".into(), own));
    for laptop in &laptops::ALL {
        let mut plain = HardwareProfile::default();
        plain.apply_laptop(laptop);
        all.push((format!("laptop-{}", laptop.id), plain));
        let mut own = HardwareProfile::default();
        own.personalize(7);
        own.apply_laptop(laptop);
        all.push((format!("own-laptop-{}", laptop.id), own));
    }
    for (_, profile) in &mut all {
        profile.set_hardware(revision);
    }
    all
}

fn lines(revision: u32) -> String {
    let mut out = String::new();
    for (name, profile) in profiles(revision) {
        let (entry, table) = smbios::build(&profile, 0x4000_0000);
        out += &format!("smbios {name} entry {}\nsmbios {name} table {}\n", digest(&entry), digest(&table));
        out += &format!("gpu {name} {:?} {:?}\n", profile.gpu_renderer(), profile.gpu_pci_id());
        for cpus in [1, 4, 8] {
            for tpm in [false, true] {
                for (i, table) in acpi::tables_for(cpus, tpm, &profile).iter().enumerate() {
                    let sig = String::from_utf8_lossy(&table[..4]).into_owned();
                    out += &format!("acpi {name} cpus{cpus} tpm{tpm} {i} {sig} {}\n", digest(table));
                }
            }
        }
    }
    out
}

fn check(revision: u32, fixture: &str) {
    let made = lines(revision);
    if std::env::var_os("NOTVM_DUMP_HARDWARE").is_some() {
        for line in made.lines() {
            println!("fixture {line}");
        }
    }
    let (made, kept): (Vec<_>, Vec<_>) = (made.lines().collect(), fixture.lines().collect());
    for (at, (a, b)) in made.iter().zip(&kept).enumerate() {
        assert_eq!(a, b, "line {at} of the fixture for revision {revision}");
    }
    assert_eq!(made.len(), kept.len());
}

#[test]
fn a_machine_without_a_revision_shows_what_v0_9_0_did() {
    check(hardware::V0_9, include_str!("fixtures/hardware_v0_9.txt"));
}

#[test]
fn a_machine_made_now_shows_the_new_hardware() {
    check(hardware::V1_0, include_str!("fixtures/hardware_v1_0.txt"));
}

/// The power tables: `_BIX` here, and the NVMe drive's changes are in `notvm-devices`.
#[test]
fn a_machine_with_the_hardware_of_1_1_has_the_power_tables() {
    check(hardware::V1_1, include_str!("fixtures/hardware_v1_1.txt"));
}

#[test]
fn only_a_machine_with_an_identity_of_its_own_changes_between_the_revisions() {
    let (old, new) = (lines(hardware::V0_9), lines(hardware::V1_0));
    let differs = |name: &str| {
        let of = |text: &str| {
            text.lines().filter(|l| l.contains(&format!(" {name} "))).map(String::from).collect::<Vec<_>>()
        };
        of(&old) != of(&new)
    };
    assert!(!differs("default"), "a machine with no identity file is the same either way");
    assert!(differs("own"));
    for laptop in &laptops::ALL {
        assert!(differs(&format!("own-laptop-{}", laptop.id)));
    }
}

/// 1.4 changes the graphics memory Vulkan tells of, and nothing a guest reads from the tables.
#[test]
fn the_tables_and_the_profile_of_1_4_are_those_of_1_2() {
    assert_eq!(lines(hardware::V1_4), lines(hardware::V1_2));
}

/// 1.5 changes USB devices, and nothing a guest reads from the tables either.
#[test]
fn the_media_keys_change_no_table() {
    assert_eq!(lines(hardware::V1_5), lines(hardware::V1_4));
}

/// 1.6 changes only the firmware file a machine starts with (`hardware::firmware_for`).
#[test]
fn the_tables_and_the_profile_of_1_6_are_those_of_1_5() {
    assert_eq!(lines(hardware::V1_6), lines(hardware::V1_5));
}
