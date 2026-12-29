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
/// The newest revision this version knows.
pub const CURRENT: u32 = V1_5;

const _: () =
    assert!(V0_9 >= 1 && V0_9 < V1_0 && V1_0 < V1_1 && V1_1 < V1_2 && V1_2 < V1_4 && V1_4 < V1_5 && CURRENT == V1_5);
