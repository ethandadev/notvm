//! The keys for volume, brightness and the microphone, which USB keyboards send on their own interface and not as
//! keys of the keyboard. Where keys are passed around as HID keyboard usages, these go as usages the keyboard page
//! reserves, and the virtual keyboard turns them into its second interface's report.

pub const VOLUME_UP: u8 = 0xe8;
pub const VOLUME_DOWN: u8 = 0xe9;
pub const MUTE: u8 = 0xea;
pub const BRIGHTNESS_UP: u8 = 0xeb;
pub const BRIGHTNESS_DOWN: u8 = 0xec;
pub const MIC_MUTE: u8 = 0xed;

/// Whether `usage` is one of these.
pub fn is_media(usage: u8) -> bool {
    (VOLUME_UP..=MIC_MUTE).contains(&usage)
}
