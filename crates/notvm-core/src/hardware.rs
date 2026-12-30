//! The hardware revision of a machine: which generation of virtual hardware a guest is shown.
//!
//! A guest ties itself to its hardware (Windows' activation, its drivers), so a machine that exists keeps what it was
//! given. Everything a guest can see that was changed after v0.9.0 depends on the machine's revision, kept beside its
//! disk in `<disk>.identity` (a line `hardware 2`). A machine without the line, and one without a file, has
//! [`V0_9`]: exactly what v0.9.0 showed.
//!
//! What the Mac's Vulkan driver can do is not part of this: the app carries one driver for every machine, so with
//! Vulkan on, the features a guest is offered follow the app's version, as they follow the Mac's GPU.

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
/// With Vulkan on, the graphics memory a guest is told of is what notvm can give it, not the Mac's.
pub const V1_4: u32 = 5;
/// The USB keyboard has a second interface with the volume, brightness and microphone keys, as a keyboard with media
/// keys does.
pub const V1_5: u32 = 6;
/// The machine starts with another firmware file, which has the BGRT and FPDT tables of a laptop's, calls its boot
/// menu `Setup` and puts the profile's OEM ID in the tables it makes itself ([`firmware_for`]). Everything else is as
/// for [`V1_5`].
pub const V1_6: u32 = 7;
/// The newest revision this version knows.
pub const CURRENT: u32 = V1_6;

/// The firmware of machines from [`V1_6`] on, by name, and of those before it.
pub const FIRMWARE: &str = "notvm-efi-7.fd";
pub const OLDER_FIRMWARE: &str = "notvm-efi.fd";

/// The firmware a machine of `revision` starts with, where `given` is what was asked for. A machine keeps the firmware it
/// has always had, byte for byte: a system can seal a key to it. Only notvm's own [`OLDER_FIRMWARE`] has a successor,
/// [`FIRMWARE`] beside it; any other file is taken as it is. Nothing if the successor is needed and not there: the machine
/// is not to be started then, as the older one would be a change of its firmware.
pub fn firmware_for(given: &std::path::Path, revision: u32) -> Option<std::path::PathBuf> {
    if revision < V1_6 || given.file_name().is_none_or(|name| name != OLDER_FIRMWARE) {
        return Some(given.to_path_buf());
    }
    Some(given.with_file_name(FIRMWARE)).filter(|newer| newer.is_file())
}

/// The revision of a machine made now, to be started with the firmware `given`: the newest whose firmware is there.
pub fn newest_with(given: &std::path::Path) -> u32 {
    if firmware_for(given, CURRENT).is_some() {
        CURRENT
    } else {
        V1_5
    }
}

const _: () = assert!(
    V0_9 >= 1
        && V0_9 < V1_0
        && V1_0 < V1_1
        && V1_1 < V1_2
        && V1_2 < V1_4
        && V1_4 < V1_5
        && V1_5 < V1_6
        && CURRENT == V1_6
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_new_machine_gets_the_new_firmware_and_only_in_place_of_notvms_own() {
        let dir = std::env::temp_dir().join(format!("notvm-firmware-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (old, new, other) = (dir.join(OLDER_FIRMWARE), dir.join(FIRMWARE), dir.join("QEMU_EFI.fd"));
        // Not there: an older machine does not mind, a new one is made as an older one, and one of 1.6 has none.
        assert_eq!(firmware_for(&old, V1_5), Some(old.clone()));
        assert_eq!(newest_with(&old), V1_5);
        assert_eq!(firmware_for(&old, V1_6), None);
        assert_eq!((firmware_for(&other, V1_6), newest_with(&other)), (Some(other.clone()), V1_6));
        std::fs::write(&new, b"new").unwrap();
        for revision in [V0_9, V1_0, V1_1, V1_2, V1_4, V1_5] {
            assert_eq!(firmware_for(&old, revision), Some(old.clone()), "revision {revision}");
        }
        assert_eq!((firmware_for(&old, V1_6), newest_with(&old)), (Some(new.clone()), V1_6));
        assert_eq!(firmware_for(&new, V1_6), Some(new));
        assert_eq!(firmware_for(&other, V1_6), Some(other));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
