//! The hardware revision of a machine: which generation of virtual hardware a guest is shown.
//!
//! A guest ties itself to its hardware (Windows' activation, its drivers), so a machine that exists keeps what it was
//! given. Everything a guest can see that was changed after v0.9.0 depends on the machine's revision, kept beside its
//! disk in `<disk>.identity` (a line `hardware 2`). A machine without the line, and one without a file, has
//! [`V0_9`]: exactly what v0.9.0 showed.

/// What v0.9.0 and every earlier version showed, and what a machine with no revision stored has.
pub const V0_9: u32 = 1;
/// What a machine made by this version is shown: the PCI Express capabilities, the NVMe 1.3 identity and Samsung's
/// NQN, and, for a machine with an identity of its own, the laptop's SMBIOS types, battery, memory and graphics names.
pub const V1_0: u32 = 2;
/// The NVMe drive offers Write Zeroes, and says that what is deallocated reads as zeros. A machine with an identity of
/// its own also has the battery's `_BIX` (cycle count, wear) and the processors' `_CPC`.
pub const V1_1: u32 = 3;
/// A machine of an Arm laptop profile has an OEM drive, a Qualcomm host bridge and USB controller, no Intel display
/// function, and its network on USB. Its sound controller stays Intel's. A machine that shows Intel's quiet display
/// function (`--stealth` without `--gpu`) has the sound controller 8086:9ca0; no other machine is shown anything new.
pub const V1_2: u32 = 4;
/// The machine starts with another firmware file, which has the BGRT and FPDT tables of a laptop's, calls its boot
/// menu `Setup` and puts the profile's OEM ID in the tables it makes itself ([`firmware_for`]). Everything else is as
/// for [`V1_2`].
pub const V1_4: u32 = 5;
/// The newest revision this version knows.
pub const CURRENT: u32 = V1_4;

/// The firmware a machine of `revision` starts with, where `given` is what was asked for. An older machine keeps the
/// firmware it has always had, byte for byte: a TPM's measurements include it. Only notvm's own `notvm-efi.fd` has a
/// successor, `notvm-efi-5.fd` beside it, and only if that file is there; any other file is taken as it is.
pub fn firmware_for(given: &std::path::Path, revision: u32) -> std::path::PathBuf {
    if revision >= V1_4 && given.file_name().is_some_and(|name| name == "notvm-efi.fd") {
        let newer = given.with_file_name("notvm-efi-5.fd");
        if newer.is_file() {
            return newer;
        }
    }
    given.to_path_buf()
}

/// Whether a machine of `revision` made for `notvm-efi-5.fd` starts with the older `notvm-efi.fd`, where `used` is
/// what [`firmware_for`] gave: the newer file is not beside it. Its firmware changes once it is, so this is to be said.
pub fn starts_with_older_firmware(used: &std::path::Path, revision: u32) -> bool {
    revision >= V1_4 && used.file_name().is_some_and(|name| name == "notvm-efi.fd")
}

const _: () = assert!(V0_9 >= 1 && V0_9 < V1_0 && V1_0 < V1_1 && V1_1 < V1_2 && V1_2 < V1_4 && CURRENT == V1_4);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_new_machine_gets_the_new_firmware_and_only_in_place_of_notvms_own() {
        let dir = std::env::temp_dir().join(format!("notvm-firmware-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (old, new, other) = (dir.join("notvm-efi.fd"), dir.join("notvm-efi-5.fd"), dir.join("QEMU_EFI.fd"));
        // Not there: what was asked for.
        assert_eq!(firmware_for(&old, V1_4), old);
        assert!(starts_with_older_firmware(&firmware_for(&old, V1_4), V1_4));
        assert!(!starts_with_older_firmware(&old, V1_2));
        assert!(!starts_with_older_firmware(&other, V1_4));
        std::fs::write(&new, b"new").unwrap();
        for revision in [V0_9, V1_0, V1_1, V1_2] {
            assert_eq!(firmware_for(&old, revision), old, "revision {revision}");
        }
        assert_eq!(firmware_for(&old, V1_4), new);
        assert!(!starts_with_older_firmware(&firmware_for(&old, V1_4), V1_4));
        assert_eq!(firmware_for(&new, V1_4), new);
        assert_eq!(firmware_for(&other, V1_4), other);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
