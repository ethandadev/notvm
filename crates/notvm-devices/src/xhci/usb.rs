//! Virtual USB HID devices (keyboard, mouse, tablet, gamepad) as seen over control and interrupt endpoints.
use crate::gamepad::{xinput_report, XINPUT_CONFIG_DESC, XINPUT_DEVICE_DESC, XINPUT_REPORT};
use notvm_core::media;
use notvm_core::state::{Reader, Writer};
use std::collections::VecDeque;

/// A boot keyboard's report. Its keys go as far as the Japanese ones (0x91), as such a keyboard's do.
pub const KBD_REPORT_DESC: &[u8] = &[
    0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0x05, 0x07, 0x19, 0xe0, 0x29, 0xe7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95,
    0x08, 0x81, 0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01, 0x95, 0x05, 0x75, 0x01, 0x05, 0x08, 0x19, 0x01, 0x29, 0x05,
    0x91, 0x02, 0x95, 0x01, 0x75, 0x03, 0x91, 0x01, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x26, 0x91, 0x00, 0x05, 0x07,
    0x19, 0x00, 0x29, 0x91, 0x81, 0x00, 0xc0,
];

/// The keyboard's second interface (hardware 1.5): a consumer control with one bit for each of [`notvm_core::media`],
/// in their order. The microphone's is the telephone's "Phone Mute", which Linux takes as its microphone mute key.
pub const MEDIA_REPORT_DESC: &[u8] = &[
    0x05, 0x0c, 0x09, 0x01, 0xa1, 0x01, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, // consumer control, bits
    0x95, 0x05, 0x09, 0xe9, 0x09, 0xea, 0x09, 0xe2, 0x09, 0x6f, 0x09, 0x70, 0x81, 0x02, // volume, brightness
    0x05, 0x0b, 0x95, 0x01, 0x09, 0x2f, 0x81, 0x02, // microphone
    0x95, 0x02, 0x81, 0x01, 0xc0, // padding
];

/// The endpoint of the second interface as the controller counts them: endpoint 2, in.
pub const MEDIA_DCI: usize = 5;

pub const MOUSE_REPORT_DESC: &[u8] = &[
    0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x09, 0x01, 0xa1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25,
    0x01, 0x95, 0x03, 0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x01, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31,
    0x09, 0x38, 0x15, 0x81, 0x25, 0x7f, 0x75, 0x08, 0x95, 0x03, 0x81, 0x06, 0xc0, 0xc0,
];

/// A pointer that says where it is rather than how far it moved, as the mouse of a KVM switch or a drawing
/// tablet does: three buttons, X and Y from 0 to [`POINTER_MAX`], a wheel and a sideways wheel.
pub const TABLET_REPORT_DESC: &[u8] = &[
    0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x09, 0x01, 0xa1, 0x00, // mouse, pointer
    0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x95, 0x03, 0x75, 0x01, 0x81, 0x02, // buttons
    0x95, 0x01, 0x75, 0x05, 0x81, 0x01, // padding
    0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x15, 0x00, 0x26, 0xff, 0x7f, 0x75, 0x10, 0x95, 0x02, 0x81, 0x02, // X, Y
    // Each wheel is in a collection with its resolution multiplier, a feature the system may turn on.
    0xa1, 0x02, 0x09, 0x48, 0x15, 0x00, 0x25, 0x01, 0x35, 0x01, 0x45, 0x18, 0x75, 0x02, 0x95, 0x01, 0xb1, 0x02, 0x35,
    0x00, 0x45, 0x00, 0x09, 0x38, 0x15, 0x81, 0x25, 0x7f, 0x75, 0x08, 0x81, 0x06, 0xc0, // wheel
    0xa1, 0x02, 0x09, 0x48, 0x15, 0x00, 0x25, 0x01, 0x35, 0x01, 0x45, 0x18, 0x75, 0x02, 0xb1, 0x02, 0x35, 0x00, 0x45,
    0x00, 0x05, 0x0c, 0x0a, 0x38, 0x02, 0x15, 0x81, 0x25, 0x7f, 0x75, 0x08, 0x81, 0x06, 0xc0, // AC Pan
    0x75, 0x04, 0xb1, 0x01, // the rest of the feature byte
    0xc0, 0xc0,
];

/// How many fingers one report of [`TOUCHPAD_REPORT_DESC`] holds, and so how many a touchpad can follow.
pub const TOUCH_SLOTS: usize = 5;
/// The far edges of the touchpad's surface: 160 by 100 millimetres, 20 steps to the millimetre.
pub const TOUCHPAD_WIDTH: u16 = 3200;
pub const TOUCHPAD_HEIGHT: u16 = 2000;
/// The bytes of a touchpad's input report (report 1): its number, five fingers of five bytes, the scan time, the
/// count of fingers and the button.
const TOUCHPAD_REPORT: usize = 1 + TOUCH_SLOTS * 5 + 2 + 1 + 1;
/// The most of a keyboard's, mouse's or tablet's reports kept for a guest that takes none: far more than a text typed
/// into the machine all at once makes.
const INPUT_QUEUE: usize = 1 << 16;
/// The most reports kept while the guest reads none.
const TOUCHPAD_QUEUE: usize = 512;

/// One finger of the touchpad's report: `\[tip switch, confidence, 3 bits of contact ID, padding\]`, X, Y.
macro_rules! finger {
    () => {
        [
            0x09, 0x22, 0xa1, 0x02, // finger
            0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x01, 0x09, 0x42, 0x81, 0x02, // tip switch
            0x09, 0x47, 0x81, 0x02, // confidence
            0x75, 0x03, 0x25, 0x04, 0x09, 0x51, 0x81, 0x02, // contact ID
            0x75, 0x03, 0x81, 0x03, // padding
            0x05, 0x01, 0x15, 0x00, 0x26, 0x80, 0x0c, 0x75, 0x10, 0x55, 0x0f, 0x65, 0x11, 0x35, 0x00, 0x46, 0xa0, 0x00,
            0x09, 0x30, 0x81, 0x02, // X, in tenths of a centimetre
            0x26, 0xd0, 0x07, 0x46, 0x64, 0x00, 0x09, 0x31, 0x81, 0x02, // Y
            0x05, 0x0d, 0xc0,
        ]
    };
}

/// What Windows calls a Precision Touchpad, which Windows' own driver and Linux's hid-multitouch both take: five
/// fingers, each with a tip switch, a contact ID and a place, then the scan time, how many fingers there are and the
/// button of a clickpad (report 1). The features are the largest number of fingers and the kind of pad (report 2),
/// the mode the system has chosen (report 3) and Windows' "certification" blob (report 0x44), which Linux reads
/// too and takes as the mark of a touchpad that follows Windows' rules.
pub const TOUCHPAD_REPORT_DESC: &[u8] = &{
    const FINGER: [u8; 67] = finger!();
    const HEAD: [u8; 8] = [0x05, 0x0d, 0x09, 0x05, 0xa1, 0x01, 0x85, 0x01]; // digitizer, touch pad, report 1
    const TAIL: [u8; 138] = [
        0x05, 0x0d, 0x55, 0x0c, 0x66, 0x01, 0x10, 0x47, 0xff, 0xff, 0x00, 0x00, 0x27, 0xff, 0xff, 0x00, 0x00, 0x75,
        0x10, 0x95, 0x01, 0x09, 0x56, 0x81, 0x02, // scan time, in 100 microseconds
        0x65, 0x00, 0x55, 0x00, 0x45, 0x00, 0x09, 0x54, 0x25, 0x7f, 0x75, 0x08, 0x81, 0x02, // how many fingers
        0x05, 0x09, 0x09, 0x01, 0x25, 0x01, 0x75, 0x01, 0x95, 0x01, 0x81, 0x02, 0x95, 0x07, 0x81, 0x03, // button
        0x05, 0x0d, 0x85, 0x02, 0x09, 0x55, 0x09, 0x59, 0x75, 0x04, 0x95, 0x02, 0x25, 0x0f, 0xb1,
        0x02, // report 2
        0x85, 0x44, 0x06, 0x00, 0xff, 0x09, 0xc5, 0x15, 0x00, 0x26, 0xff, 0x00, 0x75, 0x08, 0x96, 0x00, 0x01, 0xb1,
        0x02, // the blob
        0xc0, // end of the touch pad
        0x05, 0x0d, 0x09, 0x0e, 0xa1, 0x01, 0x85, 0x03, // device configuration, report 3
        0x09, 0x22, 0xa1, 0x00, 0x09, 0x52, 0x15, 0x00, 0x25, 0x0a, 0x75, 0x08, 0x95, 0x01, 0xb1, 0x02,
        0xc0, // mode
        0x09, 0x22, 0xa1, 0x00, 0x09, 0x57, 0x09, 0x58, 0x75, 0x01, 0x95, 0x02, 0x25, 0x01, 0xb1, 0x02, 0x95, 0x06,
        0xb1, 0x03, 0xc0, // surface switch, button switch
        0xc0,
    ];
    let mut d = [0u8; HEAD.len() + TOUCH_SLOTS * FINGER.len() + TAIL.len()];
    let mut at = put(&mut d, 0, &HEAD);
    let mut finger = 0;
    while finger < TOUCH_SLOTS {
        at = put(&mut d, at, &FINGER);
        finger += 1;
    }
    put(&mut d, at, &TAIL);
    d
};

/// Copy `part` into `to` at `at`, and say where it ends.
const fn put<const N: usize>(to: &mut [u8; N], at: usize, part: &[u8]) -> usize {
    let mut i = 0;
    while i < part.len() {
        to[at + i] = part[i];
        i += 1;
    }
    at + part.len()
}

/// Windows' "Device Certification Status" blob, as touchpads' report descriptors in the wild carry it.
const CERTIFICATION: [u8; 256] = [
    0xfc, 0x28, 0xfe, 0x84, 0x40, 0xcb, 0x9a, 0x87, 0x0d, 0xbe, 0x57, 0x3c, 0xb6, 0x70, 0x09, 0x88, 0x07, 0x97, 0x2d,
    0x2b, 0xe3, 0x38, 0x34, 0xb6, 0x6c, 0xed, 0xb0, 0xf7, 0xe5, 0x9c, 0xf6, 0xc2, 0x2e, 0x84, 0x1b, 0xe8, 0xb4, 0x51,
    0x78, 0x43, 0x1f, 0x28, 0x4b, 0x7c, 0x2d, 0x53, 0xaf, 0xfc, 0x47, 0x70, 0x1b, 0x59, 0x6f, 0x74, 0x43, 0xc4, 0xf3,
    0x47, 0x18, 0x53, 0x1a, 0xa2, 0xa1, 0x71, 0xc7, 0x95, 0x0e, 0x31, 0x55, 0x21, 0xd3, 0xb5, 0x1e, 0xe9, 0x0c, 0xba,
    0xec, 0xb8, 0x89, 0x19, 0x3e, 0xb3, 0xaf, 0x75, 0x81, 0x9d, 0x53, 0xb9, 0x41, 0x57, 0xf4, 0x6d, 0x39, 0x25, 0x29,
    0x7c, 0x87, 0xd9, 0xb4, 0x98, 0x45, 0x7d, 0xa7, 0x26, 0x9c, 0x65, 0x3b, 0x85, 0x68, 0x89, 0xd7, 0x3b, 0xbd, 0xff,
    0x14, 0x67, 0xf2, 0x2b, 0xf0, 0x2a, 0x41, 0x54, 0xf0, 0xfd, 0x2c, 0x66, 0x7c, 0xf8, 0xc0, 0x8f, 0x33, 0x13, 0x03,
    0xf1, 0xd3, 0xc1, 0x0b, 0x89, 0xd9, 0x1b, 0x62, 0xcd, 0x51, 0xb7, 0x80, 0xb8, 0xaf, 0x3a, 0x10, 0xc1, 0x8a, 0x5b,
    0xe8, 0x8a, 0x56, 0xf0, 0x8c, 0xaa, 0xfa, 0x35, 0xe9, 0x42, 0xc4, 0xd8, 0x55, 0xc3, 0x38, 0xcc, 0x2b, 0x53, 0x5c,
    0x69, 0x52, 0xd5, 0xc8, 0x73, 0x02, 0x38, 0x7c, 0x73, 0xb6, 0x41, 0xe7, 0xff, 0x05, 0xd8, 0x2b, 0x79, 0x9a, 0xe2,
    0x34, 0x60, 0x8f, 0xa3, 0x32, 0x1f, 0x09, 0x78, 0x62, 0xbc, 0x80, 0xe3, 0x0f, 0xbd, 0x65, 0x20, 0x08, 0x13, 0xc1,
    0xe2, 0xee, 0x53, 0x2d, 0x86, 0x7e, 0xa7, 0x5a, 0xc5, 0xd3, 0x7d, 0x98, 0xbe, 0x31, 0x48, 0x1f, 0xfb, 0xda, 0xaf,
    0xa2, 0xa8, 0x6a, 0x89, 0xd6, 0xbf, 0xf2, 0xd3, 0x32, 0x2a, 0x9a, 0xe4, 0xcf, 0x17, 0xb7, 0xb8, 0xf4, 0xe1, 0x33,
    0x08, 0x24, 0x8b, 0xc4, 0x43, 0xa5, 0xe5, 0x24, 0xc2,
];

/// A finger on a touchpad: which of [`TOUCH_SLOTS`] it is (0 to 4), and where, from 0 to [`TOUCHPAD_WIDTH`] across
/// and [`TOUCHPAD_HEIGHT`] down.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Contact {
    pub id: u8,
    pub x: u16,
    pub y: u16,
}

/// A gamepad as Linux and Windows read one without a driver of its own: fifteen buttons, a hat for the direction
/// pad, two sticks (X and Y, Rx and Ry) and two triggers (Z and Rz). The buttons are in the order Linux gives them
/// their names in: A, B, C, X, Y, Z, the shoulders, the triggers, Select, Start, Mode and the two stick presses.
pub const GAMEPAD_REPORT_DESC: &[u8] = &[
    0x05, 0x01, 0x09, 0x05, 0xa1, 0x01, // gamepad
    0x05, 0x09, 0x19, 0x01, 0x29, 0x0f, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x0f, 0x81, 0x02, // buttons
    0x95, 0x01, 0x81, 0x01, // padding
    0x05, 0x01, 0x09, 0x39, 0x25, 0x07, 0x35, 0x00, 0x46, 0x3b, 0x01, 0x65, 0x14, 0x75, 0x04, 0x81, 0x42, // hat
    0x45, 0x00, 0x65, 0x00, 0x81, 0x01, // padding
    0x09, 0x30, 0x09, 0x31, 0x09, 0x33, 0x09, 0x34, 0x16, 0x01, 0x80, 0x26, 0xff, 0x7f, 0x75, 0x10, 0x95, 0x04, 0x81,
    0x02, // sticks
    0x09, 0x32, 0x09, 0x35, 0x15, 0x00, 0x26, 0xff, 0x00, 0x75, 0x08, 0x95, 0x02, 0x81, 0x02, // triggers
    0xc0,
];

/// The bytes of one report of [`GAMEPAD_REPORT_DESC`].
const PAD_REPORT: usize = 13;
/// The most reports kept while the guest reads none.
const PAD_QUEUE: usize = 64;
const MEDIA_QUEUE: usize = 64;

/// What is held on a gamepad.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct PadState {
    /// The buttons of [`pad`] that are down.
    pub buttons: u16,
    /// The directions of [`pad`] that are down.
    pub dpad: u8,
    /// The left and right sticks, right and *down* positive, as HID has it.
    pub left: (i16, i16),
    pub right: (i16, i16),
    /// How far the left and right triggers are pulled.
    pub triggers: (u8, u8),
}

/// The bits of a [`PadState`]'s buttons and directions.
pub mod pad {
    pub const A: u16 = 1 << 0;
    pub const B: u16 = 1 << 1;
    pub const X: u16 = 1 << 3;
    pub const Y: u16 = 1 << 4;
    pub const LB: u16 = 1 << 6;
    pub const RB: u16 = 1 << 7;
    pub const LT: u16 = 1 << 8;
    pub const RT: u16 = 1 << 9;
    pub const BACK: u16 = 1 << 10;
    pub const START: u16 = 1 << 11;
    pub const GUIDE: u16 = 1 << 12;
    pub const L3: u16 = 1 << 13;
    pub const R3: u16 = 1 << 14;
    pub const UP: u8 = 1 << 0;
    pub const RIGHT: u8 = 1 << 1;
    pub const DOWN: u8 = 1 << 2;
    pub const LEFT: u8 = 1 << 3;
}

impl PadState {
    /// The direction pad as a hat: 0 up, going round in eighths, and 8 for none. Opposite directions cancel.
    fn hat(self) -> u8 {
        let held = |bit| i8::from(self.dpad & bit != 0);
        let x = held(pad::RIGHT) - held(pad::LEFT);
        let y = held(pad::DOWN) - held(pad::UP);
        match (x, y) {
            (0, -1) => 0,
            (1, -1) => 1,
            (1, 0) => 2,
            (1, 1) => 3,
            (0, 1) => 4,
            (-1, 1) => 5,
            (-1, 0) => 6,
            (-1, -1) => 7,
            _ => 8,
        }
    }

    pub fn report(self) -> [u8; PAD_REPORT] {
        let mut r = [0; PAD_REPORT];
        r[..2].copy_from_slice(&(self.buttons & 0x7fff).to_le_bytes());
        r[2] = self.hat();
        let axes = [self.left.0, self.left.1, self.right.0, self.right.1];
        for (at, axis) in axes.into_iter().enumerate() {
            // The descriptor's range has no -32768.
            r[3 + at * 2..5 + at * 2].copy_from_slice(&axis.max(-i16::MAX).to_le_bytes());
        }
        r[11] = self.triggers.0;
        r[12] = self.triggers.1;
        r
    }
}

/// The far edge of the screen, as the pointer counts.
pub const POINTER_MAX: u16 = 0x7fff;

/// Scrolling is given in this many parts of a wheel's notch (Windows' `WHEEL_DELTA`).
pub const NOTCH: i16 = 120;
/// How many steps a notch is once the system has turned the tablet's resolution multiplier on: the multiplier's
/// largest value in [`TABLET_REPORT_DESC`].
const MULTIPLIER: i16 = 24;
/// The bits of the tablet's feature report that multiply the wheel and the sideways wheel.
const FINE_WHEEL: u8 = 0b0001;
const FINE_PAN: u8 = 0b0100;
const XINPUT_SAVED: (u16, u16) = (0x028e, 0);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Keyboard,
    Mouse,
    Tablet,
    Gamepad,
    /// A Precision Touchpad (see [`TOUCHPAD_REPORT_DESC`]).
    Touchpad,
    /// A gamepad as an Xbox 360's wired one (see [`crate::gamepad`]): XInput, and with rumble.
    XInput,
}

impl Kind {
    /// Whether it is a gamepad, of either kind.
    pub fn is_pad(self) -> bool {
        matches!(self, Kind::Gamepad | Kind::XInput)
    }
}

pub struct HidDevice {
    pub kind: Kind,
    queue: VecDeque<Vec<u8>>,
    // keyboard state
    modifiers: u8,
    keys: Vec<u8>,
    /// Whether the keyboard has the second interface, which of its keys are down, and the reports not yet read.
    media: bool,
    consumer: u8,
    consumed: VecDeque<u8>,
    // mouse and tablet state
    buttons: u8,
    position: (u16, u16),
    /// The tablet's feature report as the system last set it.
    multipliers: u8,
    /// Scrolling not yet worth a step, up and sideways, in parts of a notch.
    left: (i16, i16),
    /// The control request being made is one that sends the feature report.
    awaiting_feature: bool,
    /// What a gamepad was last told it holds.
    pad: PadState,
    /// The fingers on a touchpad, and whether its button is down.
    touching: Vec<Contact>,
    pressed: bool,
    /// What the report last queued was, if it can be replaced by the next: fingers only moving.
    moving: bool,
    /// The mode a touchpad's system chose (report 3).
    mode: [u8; 2],
    /// When scan times count from, and when the last report was made.
    epoch: std::time::Instant,
    sent_at: std::time::Instant,
}

/// The whole steps in what has been scrolled; what is left over waits for more.
fn steps(left: &mut i16, turned: i16, fine: bool) -> i16 {
    let step = if fine { NOTCH / MULTIPLIER } else { NOTCH };
    let all = left.saturating_add(turned);
    *left = all % step;
    all / step
}

/// The HID descriptor of an interface whose report descriptor is `report`.
fn hid_desc(report: &[u8]) -> Vec<u8> {
    let mut d = vec![9, 0x21, 0x11, 0x01, 0, 1, 0x22];
    d.extend_from_slice(&(report.len() as u16).to_le_bytes());
    d
}

fn string_desc(s: &str) -> Vec<u8> {
    let mut d = vec![0, 3];
    for u in s.encode_utf16() {
        d.extend_from_slice(&u.to_le_bytes());
    }
    d[0] = d.len() as u8;
    d
}

impl HidDevice {
    pub fn new(kind: Kind) -> HidDevice {
        HidDevice {
            kind,
            queue: VecDeque::new(),
            modifiers: 0,
            keys: Vec::new(),
            media: false,
            consumer: 0,
            consumed: VecDeque::new(),
            buttons: 0,
            position: (0, 0),
            multipliers: 0,
            left: (0, 0),
            awaiting_feature: false,
            pad: PadState::default(),
            touching: Vec::new(),
            pressed: false,
            moving: false,
            mode: [0; 2],
            epoch: std::time::Instant::now(),
            sent_at: std::time::Instant::now(),
        }
    }

    /// Give a keyboard the interface with the media keys, before the guest looks at it.
    pub fn add_media_keys(&mut self) {
        self.media = self.kind == Kind::Keyboard;
    }

    pub fn has_media_keys(&self) -> bool {
        self.media
    }

    /// The bus was reset, or the device configured anew: what the system had set is forgotten.
    pub fn reset(&mut self) {
        // A guest that starts over is not asking for rumble any more.
        if self.kind == Kind::XInput {
            crate::gamepad::rumble(0, 0);
        }
        self.multipliers = 0;
        self.left = (0, 0);
        self.awaiting_feature = false;
        self.mode = [0; 2];
        // What was pressed before a system that takes these keys was there would all be played to it at once. How they
        // are now is told even if none is down: a system that resets the port may have read that one was.
        self.consumed.clear();
        if self.media {
            self.consumed.push_back(self.consumer);
        }
    }

    /// Whether the control request being made has data for [`HidDevice::data_out`].
    pub fn awaits_data(&self) -> bool {
        self.awaiting_feature
    }

    /// The data of a control request that sends some.
    pub fn data_out(&mut self, data: &[u8]) {
        let setting = std::mem::take(&mut self.awaiting_feature);
        if self.kind == Kind::Touchpad {
            // Report 3, which starts with its number: the mode, and whether the surface and button are on.
            if let (true, [3, mode, rest @ ..]) = (setting, data) {
                self.mode = [*mode, rest.first().copied().unwrap_or(0)];
            }
        } else if let (true, Some(&report)) = (setting, data.first()) {
            self.multipliers = report & 0x0f;
        }
    }

    fn report_desc(&self) -> &'static [u8] {
        match self.kind {
            Kind::Keyboard => KBD_REPORT_DESC,
            Kind::Mouse => MOUSE_REPORT_DESC,
            Kind::Tablet => TABLET_REPORT_DESC,
            Kind::Gamepad => GAMEPAD_REPORT_DESC,
            Kind::Touchpad => TOUCHPAD_REPORT_DESC,
            // A vendor's device, not a HID: it has none.
            Kind::XInput => &[],
        }
    }

    fn device_desc(&self) -> Vec<u8> {
        if self.kind == Kind::XInput {
            return XINPUT_DEVICE_DESC.to_vec();
        }
        let (pid, bcd) = match self.kind {
            Kind::Keyboard => (0xc31cu16, 0x6400u16),
            Kind::Mouse => (0xc077, 0x7200),
            Kind::Tablet => (0xa09f, 0x0100),
            // pid.codes' number for testing: a real pad's would have systems expect that pad's layout.
            Kind::Gamepad => (0x0001, 0x0100),
            Kind::Touchpad => (0x0002, 0x0100),
            Kind::XInput => unreachable!("returned above"),
        };
        let vendor: u16 = match self.kind {
            Kind::Keyboard | Kind::Mouse => 0x046d,
            Kind::Tablet => 0x04d9,
            Kind::Gamepad | Kind::Touchpad => 0x1209,
            Kind::XInput => unreachable!("returned above"),
        };
        let mut d = vec![18, 1, 0x00, 0x02, 0, 0, 0, 64];
        d.extend_from_slice(&vendor.to_le_bytes());
        d.extend_from_slice(&pid.to_le_bytes());
        d.extend_from_slice(&bcd.to_le_bytes());
        d.extend_from_slice(&[1, 2, 0, 1]);
        d
    }

    fn config_desc(&self) -> Vec<u8> {
        if self.kind == Kind::XInput {
            return XINPUT_CONFIG_DESC.to_vec();
        }
        let (proto, mps, interval) = match self.kind {
            Kind::Keyboard => (1u8, 8u8, 10),
            Kind::Mouse => (2, 4, 10),
            Kind::Tablet => (0, 8, 10), // not a boot-protocol device
            Kind::Gamepad => (0, 16, 4),
            Kind::Touchpad => (0, 64, 4),
            Kind::XInput => unreachable!("returned above"),
        };
        let hid = hid_desc(self.report_desc());
        let interfaces = 1 + u8::from(self.media);
        let total = 9 + usize::from(interfaces) * (9 + hid.len() + 7);
        let mut d = vec![9, 2, total as u8, 0, interfaces, 1, 0, 0xa0, 50];
        d.extend_from_slice(&[9, 4, 0, 0, 1, 3, u8::from(proto != 0), proto, 0]);
        d.extend_from_slice(&hid);
        d.extend_from_slice(&[7, 5, 0x81, 0x03, mps, 0, interval]);
        if self.media {
            d.extend_from_slice(&[9, 4, 1, 0, 1, 3, 0, 0, 0]);
            d.extend_from_slice(&hid_desc(MEDIA_REPORT_DESC));
            d.extend_from_slice(&[7, 5, 0x82, 0x03, 8, 0, 10]);
        }
        d
    }

    /// Handle a control request; `Err` means STALL.
    #[allow(clippy::result_unit_err)]
    pub fn control(&mut self, setup: &[u8; 8], _data: &[u8]) -> Result<Vec<u8>, ()> {
        let (rt, req) = (setup[0], setup[1]);
        let (value, length) =
            (u16::from_le_bytes([setup[2], setup[3]]), u16::from_le_bytes([setup[6], setup[7]]) as usize);
        // Report type 3, a feature, which only the tablet and the touchpad have.
        let feature = matches!(self.kind, Kind::Tablet | Kind::Touchpad) && value >> 8 == 3;
        self.awaiting_feature = feature && (rt, req) == (0x21, 0x09);
        if feature && self.kind == Kind::Touchpad && (rt, req) == (0xa1, 0x01) {
            let mut report = match value as u8 {
                // The most fingers, and a clickpad: one that is pressed as a whole.
                2 => vec![2, TOUCH_SLOTS as u8],
                3 => vec![3, self.mode[0], self.mode[1]],
                0x44 => [&[0x44][..], &CERTIFICATION].concat(),
                _ => return Err(()),
            };
            report.truncate(length);
            return Ok(report);
        }
        if (rt, req) == (0x00, 0x09) {
            self.reset();
        }
        // What is asked of the second interface (wIndex 1), where its answer differs from the first's.
        let second = self.media && u16::from_le_bytes([setup[4], setup[5]]) == 1;
        let mut out = match (rt, req) {
            (0x81, 0x06) if second && value >> 8 == 0x22 => MEDIA_REPORT_DESC.to_vec(),
            (0x81, 0x06) if second && value >> 8 == 0x21 => hid_desc(MEDIA_REPORT_DESC),
            (0xa1, 0x01) if second => vec![self.consumer],
            // An XInput pad is not a HID and takes none of its requests.
            (0xa1 | 0x21 | 0x81, _) if self.kind == Kind::XInput => return Err(()),
            (0x80, 0x06) => match value >> 8 {
                1 => self.device_desc(),
                2 => self.config_desc(),
                3 => match value as u8 {
                    0 => vec![4, 3, 0x09, 0x04],
                    1 => string_desc(match self.kind {
                        Kind::Keyboard | Kind::Mouse => "Logitech",
                        Kind::Tablet => "Holtek",
                        Kind::Gamepad | Kind::Touchpad | Kind::XInput => "notvm",
                    }),
                    _ => string_desc(match self.kind {
                        Kind::Keyboard => "USB Keyboard",
                        Kind::Mouse => "USB Optical Mouse",
                        Kind::Tablet => "USB Pointing Device",
                        Kind::Gamepad => "USB Gamepad",
                        Kind::Touchpad => "USB Precision Touchpad",
                        Kind::XInput => "XInput Gamepad",
                    }),
                },
                _ => return Err(()),
            },
            (0x81, 0x06) => match value >> 8 {
                0x22 => self.report_desc().to_vec(),
                0x21 => hid_desc(self.report_desc()),
                _ => return Err(()),
            },
            (0x80, 0x08) => vec![1],
            (0xa1, 0x01) if feature => vec![self.multipliers],
            (0x00, _) | (0x01, _) | (0x02, _) => vec![], // SET_ADDRESS/CONFIGURATION/FEATURE...
            (0xa1, 0x01) if self.kind == Kind::Gamepad => self.pad_report(),
            (0xa1, 0x01) => vec![
                0;
                match self.kind {
                    Kind::Keyboard => 8,
                    Kind::Mouse => 4,
                    Kind::Tablet => 7,
                    Kind::Gamepad => PAD_REPORT,
                    Kind::Touchpad => TOUCHPAD_REPORT,
                    Kind::XInput => XINPUT_REPORT,
                }
            ], // GET_REPORT
            (0xa1, 0x03) => vec![1],       // GET_PROTOCOL
            (0x21, 0x09..=0x0b) => vec![], // SET_REPORT/IDLE/PROTOCOL
            _ => return Err(()),
        };
        out.truncate(length);
        Ok(out)
    }

    pub fn save(&self, w: &mut Writer) {
        w.u32(self.queue.len() as u32);
        self.queue.iter().for_each(|report| w.bytes(report));
        w.u8(self.modifiers);
        w.bytes(&self.keys);
        // The multipliers share the buttons' byte, whose high bits files written before them leave clear.
        w.u8(self.buttons & 7 | self.multipliers << 3);
        // A pad has no place: its field says which kind of pad the guest had been shown.
        let position = if self.kind == Kind::XInput { XINPUT_SAVED } else { self.position };
        w.u16(position.0);
        w.u16(position.1);
    }

    pub fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        self.queue.clear();
        for _ in 0..r.u32()? {
            // What is made of the next report looks at the last, and trusts its length.
            let report = r.bytes()?;
            if report.len() == self.report_length() {
                self.hold(report.to_vec());
            }
        }
        self.modifiers = r.u8()?;
        self.keys = r.bytes()?.to_vec();
        let byte = r.u8()?;
        (self.buttons, self.multipliers) = (byte & 7, byte >> 3 & 0x0f);
        self.position = (r.u16()?, r.u16()?);
        if self.kind.is_pad() && (self.position == XINPUT_SAVED) != (self.kind == Kind::XInput) {
            return Err("the machine was suspended with the other kind of gamepad".into());
        }
        if self.kind == Kind::Touchpad {
            // Which fingers the guest thinks are down is not kept, so every one is lifted, and the button.
            self.touching = (0..TOUCH_SLOTS as u8).map(|id| Contact { id, x: 0, y: 0 }).collect();
            self.pressed = true;
        }
        self.release_all();
        Ok(())
    }

    /// Let go of whatever is held down: the Mac's keys and buttons are no longer where they were when the machine
    /// was suspended, and one left down would repeat for ever.
    fn release_all(&mut self) {
        if self.kind.is_pad() {
            self.pad = PadState::default();
            self.queue.push_back(self.pad_report());
        }
        if self.kind == Kind::Touchpad {
            self.touchpad(&[], false);
        }
        // Which media keys were down is not kept: the guest is told that none is.
        if self.media {
            self.consumer = 0;
            self.consumed = VecDeque::from([0]);
        }
        for usage in self.keys.clone() {
            self.key(usage, false);
        }
        for bit in 0..8 {
            if self.modifiers & (1 << bit) != 0 {
                self.key(0xe0 + bit, false);
            }
        }
        if self.buttons != 0 {
            match self.kind {
                Kind::Keyboard | Kind::Gamepad | Kind::Touchpad | Kind::XInput => {}
                Kind::Mouse => self.mouse(0, 0, 0, 0),
                Kind::Tablet => self.pointer(self.position.0, self.position.1, 0, 0, 0),
            }
        }
    }

    /// How long a report of this kind is.
    fn report_length(&self) -> usize {
        match self.kind {
            Kind::Keyboard => 8,
            Kind::Mouse => 4,
            Kind::Tablet => 7,
            Kind::Touchpad => TOUCHPAD_REPORT,
            Kind::Gamepad => PAD_REPORT,
            Kind::XInput => crate::gamepad::XINPUT_REPORT,
        }
    }

    /// Queue a report. Each says all that is held, so what a guest that takes none misses are the oldest.
    fn hold(&mut self, report: Vec<u8>) {
        if self.queue.len() >= INPUT_QUEUE {
            self.queue.pop_front();
        }
        self.queue.push_back(report);
    }

    pub fn poll_in(&mut self) -> Option<Vec<u8>> {
        self.queue.pop_front()
    }

    pub fn has_report(&self) -> bool {
        !self.queue.is_empty()
    }

    /// The next report of the media keys' interface.
    pub fn poll_media(&mut self) -> Option<Vec<u8>> {
        self.consumed.pop_front().map(|held| vec![held])
    }

    pub fn has_media_report(&self) -> bool {
        !self.consumed.is_empty()
    }

    /// A media key pressed or released. A keyboard without the interface has no such key.
    fn media_key(&mut self, usage: u8, down: bool) {
        let bit = 1 << (usage - media::VOLUME_UP);
        let held = if down { self.consumer | bit } else { self.consumer & !bit };
        if !self.media || held == self.consumer {
            return;
        }
        self.consumer = held;
        if self.consumed.len() >= MEDIA_QUEUE {
            self.consumed.pop_front();
        }
        self.consumed.push_back(held);
    }

    /// Tablet: where the pointer is (0 to [`POINTER_MAX`] across and down), the buttons held, and how far the wheel
    /// and the sideways wheel have turned, in parts of a [`NOTCH`].
    pub fn pointer(&mut self, x: u16, y: u16, buttons: u8, wheel: i16, pan: i16) {
        let (x, y) = (x.min(POINTER_MAX), y.min(POINTER_MAX));
        let turned = wheel != 0 || pan != 0;
        let mut wheel = steps(&mut self.left.0, wheel, self.multipliers & FINE_WHEEL != 0);
        let mut pan = steps(&mut self.left.1, pan, self.multipliers & FINE_PAN != 0);
        if turned && (wheel, pan) == (0, 0) && (buttons & 7, (x, y)) == (self.buttons, self.position) {
            return;
        }
        // While the guest is not taking reports, only the latest position matters: moves replace one another, so
        // that the pointer does not trail behind.
        let moved_only = buttons == self.buttons && wheel == 0 && pan == 0;
        let replaces = moved_only && self.queue.len() > 1 && self.queue.back().is_some_and(|r| r[5] == 0 && r[6] == 0);
        if replaces && self.queue.back().is_some_and(|r| r[0] == buttons) {
            self.queue.pop_back();
        }
        self.buttons = buttons & 7;
        self.position = (x, y);
        let (x, y) = (x.to_le_bytes(), y.to_le_bytes());
        loop {
            let (up, across) = (wheel.clamp(-127, 127), pan.clamp(-127, 127));
            (wheel, pan) = (wheel - up, pan - across);
            self.push_tablet([self.buttons, x[0], x[1], y[0], y[1], up as u8, across as u8]);
            if (wheel, pan) == (0, 0) {
                break;
            }
        }
    }

    /// Queue a tablet's report. Scrolling the guest has not read yet is added up, where the pointer has not moved.
    fn push_tablet(&mut self, report: [u8; 7]) {
        let scrolls = |r: &[u8]| r[5] != 0 || r[6] != 0;
        if let Some(last) = self.queue.back_mut().filter(|r| r[..5] == report[..5] && scrolls(r) && scrolls(&report)) {
            let sum = |i: usize| (last[i] as i8).checked_add(report[i] as i8).filter(|&v| v != i8::MIN);
            if let (Some(up), Some(across)) = (sum(5), sum(6)) {
                (last[5], last[6]) = (up as u8, across as u8);
                return;
            }
        }
        self.hold(report.to_vec());
    }

    /// Where the pointer was last put.
    pub fn position(&self) -> (u16, u16) {
        self.position
    }

    /// Touchpad: the fingers on it now, and whether its button is down. A finger that is not among them any more is
    /// reported lifted, once; nothing is sent if nothing changed. Fingers beyond [`TOUCH_SLOTS`], and ones whose ID is
    /// beyond them, are left out.
    pub fn touchpad(&mut self, contacts: &[Contact], button: bool) {
        let mut now: Vec<Contact> = contacts.iter().filter(|c| usize::from(c.id) < TOUCH_SLOTS).copied().collect();
        now.sort_by_key(|c| c.id);
        now.dedup_by_key(|c| c.id);
        for c in &mut now {
            (c.x, c.y) = (c.x.min(TOUCHPAD_WIDTH), c.y.min(TOUCHPAD_HEIGHT));
        }
        let lifted: Vec<Contact> =
            self.touching.iter().filter(|old| !now.iter().any(|c| c.id == old.id)).copied().collect();
        let arrived = now.iter().any(|c| !self.touching.iter().any(|old| old.id == c.id));
        if now == self.touching && button == self.pressed {
            return;
        }
        let only_moved = lifted.is_empty() && !arrived && button == self.pressed;
        // While the guest is not taking reports, only where the fingers are now matters.
        if only_moved && self.moving && self.queue.len() > 1 {
            self.queue.pop_back();
        }
        if lifted.len() + now.len() > TOUCH_SLOTS {
            // No room for both in one report: the fingers lifted go first.
            self.push_touchpad(&[], &lifted, button);
            self.push_touchpad(&now, &[], button);
        } else {
            self.push_touchpad(&now, &lifted, button);
        }
        self.moving = only_moved;
        self.touching = now;
        self.pressed = button;
    }

    /// Queue a touchpad's report of fingers on it and fingers just lifted.
    fn push_touchpad(&mut self, down: &[Contact], lifted: &[Contact], button: bool) {
        let mut report = [0u8; TOUCHPAD_REPORT];
        report[0] = 1;
        let all = down.iter().map(|c| (c, true)).chain(lifted.iter().map(|c| (c, false)));
        let mut count = 0;
        for (slot, (c, tip)) in all.take(TOUCH_SLOTS).enumerate() {
            let at = 1 + slot * 5;
            report[at] = u8::from(tip) | 2 | c.id << 2;
            report[at + 1..at + 3].copy_from_slice(&c.x.to_le_bytes());
            report[at + 3..at + 5].copy_from_slice(&c.y.to_le_bytes());
            count += 1;
        }
        let at = 1 + TOUCH_SLOTS * 5;
        // Tenths of a millisecond, which wrap round as the report says they may.
        let time = (self.epoch.elapsed().as_micros() / 100) as u16;
        report[at..at + 2].copy_from_slice(&time.to_le_bytes());
        report[at + 2] = count;
        report[at + 3] = u8::from(button);
        if self.queue.len() >= TOUCHPAD_QUEUE {
            self.queue.pop_front();
        }
        self.queue.push_back(report.to_vec());
        self.sent_at = std::time::Instant::now();
    }

    /// How often a touchpad with fingers on it says so, as the real ones do while a finger rests: Linux lets go of
    /// fingers that a touchpad has not mentioned for a tenth of a second.
    pub const KEEP_ALIVE: std::time::Duration = std::time::Duration::from_millis(15);

    /// Say again where the fingers on a touchpad are, if some are (or its button is down) and nothing has been
    /// said for [`HidDevice::KEEP_ALIVE`]. Whether a report was made.
    pub fn keep_alive(&mut self) -> bool {
        if self.kind != Kind::Touchpad
            || (self.touching.is_empty() && !self.pressed)
            || !self.queue.is_empty()
            || self.sent_at.elapsed() < Self::KEEP_ALIVE
        {
            return false;
        }
        let (now, button) = (self.touching.clone(), self.pressed);
        self.push_touchpad(&now, &[], button);
        // Like motion, no use to a guest that is behind.
        self.moving = true;
        true
    }

    /// Gamepad: what is held now. Nothing is sent if that is what was held already.
    pub fn gamepad(&mut self, state: PadState) {
        if state == self.pad {
            return;
        }
        self.pad = state;
        let report = self.pad_report();
        // Where the buttons end: what follows are the sticks and, on an XInput pad, the triggers.
        let buttons = if self.kind == Kind::XInput { 4 } else { 3 };
        // Sticks the guest has not read yet matter only where they are now; a press or release keeps its report.
        if self.queue.len() > 1 && self.queue.back().is_some_and(|last| last[..buttons] == report[..buttons]) {
            self.queue.pop_back();
        }
        if self.queue.len() >= PAD_QUEUE {
            self.queue.pop_front();
        }
        self.queue.push_back(report);
    }

    /// What is held, as this kind of pad reports it.
    fn pad_report(&self) -> Vec<u8> {
        match self.kind {
            Kind::XInput => xinput_report(&self.pad).to_vec(),
            _ => self.pad.report().to_vec(),
        }
    }

    /// Keyboard: USB HID usage ID pressed/released. The media keys ([`notvm_core::media`]) go to their interface.
    pub fn key(&mut self, usage: u8, down: bool) {
        if media::is_media(usage) {
            return self.media_key(usage, down);
        }
        if (0xe0..=0xe7).contains(&usage) {
            let bit = 1 << (usage - 0xe0);
            if down {
                self.modifiers |= bit
            } else {
                self.modifiers &= !bit
            }
        } else if down {
            if !self.keys.contains(&usage) && self.keys.len() < 6 {
                self.keys.push(usage);
            }
        } else {
            self.keys.retain(|&k| k != usage);
        }
        let mut r = vec![self.modifiers, 0];
        r.extend_from_slice(&self.keys);
        r.resize(8, 0);
        self.hold(r);
    }

    /// Mouse: relative motion, button mask (bit0 left, bit1 right, bit2 middle), and how far the wheel has turned,
    /// in parts of a [`NOTCH`]. The mouse has a plain wheel, so it reports whole notches.
    pub fn mouse(&mut self, dx: i8, dy: i8, buttons: u8, wheel: i16) {
        let turned = wheel != 0;
        let wheel = steps(&mut self.left.0, wheel, false).clamp(-127, 127) as i8;
        if turned && wheel == 0 && (dx, dy, buttons) == (0, 0, self.buttons) {
            return;
        }
        self.buttons = buttons;
        // Motion the guest has not read yet is added up, so a slow guest does not lag behind the pointer.
        if let Some(r) = self.queue.back_mut().filter(|r| r.len() == 4 && r[0] == buttons && r[3] == 0 && wheel == 0) {
            if let (Some(x), Some(y)) = ((r[1] as i8).checked_add(dx), (r[2] as i8).checked_add(dy)) {
                (r[1], r[2]) = (x as u8, y as u8);
                return;
            }
        }
        self.hold(vec![self.buttons, dx as u8, dy as u8, wheel as u8]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_is_pinned() {
        let mut w = Writer::default();
        for kind in [Kind::Keyboard, Kind::Mouse, Kind::XInput] {
            let mut hid = HidDevice::new(kind);
            hid.queue = [vec![1, 2], vec![3]].into();
            (hid.modifiers, hid.keys, hid.buttons) = (4, vec![5, 6], 7);
            (hid.multipliers, hid.position) = (8, (9, 10));
            hid.save(&mut w);
        }
        crate::pci::saved::pinned("a USB input device", &w.0, (117, 0xcf97_103a_fe2d_7f06));
    }

    /// GET_DESCRIPTOR of `kind` (2 the configuration, 0x22 the report) for `interface`.
    fn descriptor(device: &mut HidDevice, kind: u8, interface: u8) -> Vec<u8> {
        let to = if kind == 2 { 0x80 } else { 0x81 };
        device.control(&[to, 6, 0, kind, interface, 0, 0xff, 0], &[]).unwrap()
    }

    #[test]
    fn a_keyboard_with_media_keys_has_a_second_interface_and_one_without_is_as_it_was() {
        let mut old = HidDevice::new(Kind::Keyboard);
        let one = descriptor(&mut old, 2, 0);
        assert_eq!((one.len(), one[2], one[4]), (34, 34, 1));
        assert_eq!(descriptor(&mut old, 0x22, 1), KBD_REPORT_DESC, "no interface 1 to answer for");
        old.key(media::VOLUME_UP, true);
        assert!(!old.has_report() && !old.has_media_report(), "and no such key");

        let mut new = HidDevice::new(Kind::Keyboard);
        new.add_media_keys();
        let two = descriptor(&mut new, 2, 0);
        assert_eq!((two.len(), usize::from(two[2]), two[4]), (59, 59, 2));
        assert_eq!(two[9..34], one[9..], "the keyboard's own interface has not changed");
        assert_eq!(two[50], MEDIA_REPORT_DESC.len() as u8);
        assert_eq!(descriptor(&mut new, 0x22, 0), KBD_REPORT_DESC);
        assert_eq!(descriptor(&mut new, 0x22, 1), MEDIA_REPORT_DESC);
        // Only a keyboard gets them.
        let mut mouse = HidDevice::new(Kind::Mouse);
        mouse.add_media_keys();
        assert!(!mouse.has_media_keys());
    }

    #[test]
    fn media_keys_are_reported_as_bits_on_their_own_interface() {
        let mut keyboard = HidDevice::new(Kind::Keyboard);
        keyboard.add_media_keys();
        for (usage, down) in [
            (media::VOLUME_UP, true),
            (media::VOLUME_UP, true),
            (media::MIC_MUTE, true),
            (media::VOLUME_UP, false),
            (media::MIC_MUTE, false),
        ] {
            keyboard.key(usage, down);
        }
        let reports: Vec<_> = std::iter::from_fn(|| keyboard.poll_media()).collect();
        assert_eq!(reports, [[1], [0x21], [0x20], [0]], "a key already down is not reported again");
        assert!(!keyboard.has_report(), "nothing on the keyboard's own interface");
        for (usage, bit) in [(media::VOLUME_DOWN, 2), (media::MUTE, 4), (media::BRIGHTNESS_DOWN, 16)] {
            keyboard.key(usage, true);
            keyboard.key(usage, false);
            assert_eq!((keyboard.poll_media(), keyboard.poll_media()), (Some(vec![bit]), Some(vec![0])));
        }
    }

    #[test]
    fn media_keys_pressed_before_the_system_started_are_not_played_to_it() {
        let mut keyboard = HidDevice::new(Kind::Keyboard);
        keyboard.add_media_keys();
        for down in [true, false, true, false] {
            keyboard.key(media::VOLUME_UP, down);
        }
        // SET_CONFIGURATION.
        keyboard.control(&[0, 9, 1, 0, 0, 0, 0, 0], &[]).unwrap();
        assert_eq!((keyboard.poll_media(), keyboard.poll_media()), (Some(vec![0]), None));
        keyboard.key(media::MUTE, true);
        keyboard.control(&[0, 9, 1, 0, 0, 0, 0, 0], &[]).unwrap();
        assert_eq!((keyboard.poll_media(), keyboard.poll_media()), (Some(vec![4]), None), "one still held is");
    }

    #[test]
    fn a_media_key_let_go_before_a_reset_is_not_held_after_it() {
        let mut keyboard = HidDevice::new(Kind::Keyboard);
        keyboard.add_media_keys();
        keyboard.key(media::VOLUME_UP, true);
        assert_eq!(keyboard.poll_media(), Some(vec![1]));
        keyboard.key(media::VOLUME_UP, false);
        keyboard.reset();
        assert_eq!((keyboard.poll_media(), keyboard.poll_media()), (Some(vec![0]), None));
        let mut without = HidDevice::new(Kind::Keyboard);
        without.reset();
        assert!(!without.has_media_report(), "a keyboard without these keys has nothing to say of them");
    }

    #[test]
    fn a_media_key_held_at_suspend_is_let_go_after_resume() {
        let mut keyboard = HidDevice::new(Kind::Keyboard);
        keyboard.add_media_keys();
        keyboard.key(media::VOLUME_UP, true);
        let mut w = Writer::default();
        keyboard.save(&mut w);
        let mut back = HidDevice::new(Kind::Keyboard);
        back.add_media_keys();
        back.restore(&mut Reader::new(&w.0)).unwrap();
        assert_eq!((back.poll_media(), back.poll_media()), (Some(vec![0]), None));
    }

    #[test]
    fn media_keys_a_guest_never_takes_are_not_kept_without_end() {
        let mut keyboard = HidDevice::new(Kind::Keyboard);
        keyboard.add_media_keys();
        for n in 0..MEDIA_QUEUE * 3 {
            keyboard.key(media::VOLUME_UP, n % 2 == 0);
        }
        assert_eq!(keyboard.consumed.len(), MEDIA_QUEUE);
    }

    #[test]
    fn input_a_guest_never_takes_is_not_kept_without_end() {
        for kind in [Kind::Keyboard, Kind::Mouse, Kind::Tablet] {
            let mut device = HidDevice::new(kind);
            for n in 0..INPUT_QUEUE + 100 {
                match kind {
                    Kind::Keyboard => device.key(4, n % 2 == 0),
                    Kind::Mouse => device.mouse(0, 0, n as u8 & 1, 0),
                    _ => device.pointer(5, 5, n as u8 & 1, 0, 0),
                }
            }
            assert_eq!(device.queue.len(), INPUT_QUEUE, "{kind:?}");
        }
    }

    /// A file from elsewhere may say anything. What the report of another device would be is not kept.
    #[test]
    fn a_suspended_report_of_another_length_is_left_out() {
        for kind in [Kind::Keyboard, Kind::Mouse, Kind::Tablet, Kind::Touchpad, Kind::Gamepad] {
            let mut w = Writer::default();
            w.u32(3);
            (0..3).for_each(|n| w.bytes(&vec![1; n]));
            w.u8(1);
            w.bytes(&[4]);
            w.u8(1);
            w.u16(0);
            w.u16(0);
            let mut device = HidDevice::new(kind);
            device.restore(&mut Reader::new(&w.0)).unwrap();
            match kind {
                Kind::Tablet => device.pointer(5, 5, 0, 0, 0),
                Kind::Gamepad => device.gamepad(PadState { buttons: 1, ..Default::default() }),
                _ => {}
            }
            assert!(device.queue.iter().all(|report| report.len() > 2), "{kind:?}");
        }
    }

    #[test]
    fn a_key_held_at_suspend_is_let_go_after_resume() {
        let mut keyboard = HidDevice::new(Kind::Keyboard);
        keyboard.key(0xe1, true);
        keyboard.key(4, true);
        let mut w = Writer::default();
        keyboard.save(&mut w);
        let mut back = HidDevice::new(Kind::Keyboard);
        back.restore(&mut Reader::new(&w.0)).unwrap();
        let reports: Vec<_> = std::iter::from_fn(|| back.poll_in()).collect();
        assert_eq!(reports.last(), Some(&vec![0; 8]));
    }

    #[test]
    fn unread_mouse_motion_adds_up() {
        let mut m = HidDevice::new(Kind::Mouse);
        m.mouse(5, -5, 0, 0);
        m.mouse(10, 1, 0, 0);
        m.mouse(0, 0, 1, 0); // a button change keeps its own report
        m.mouse(127, 0, 1, 0);
        m.mouse(127, 0, 1, 0); // would overflow
        assert_eq!(m.poll_in().unwrap(), vec![0, 15, 252, 0]);
        assert_eq!(m.poll_in().unwrap(), vec![1, 127, 0, 0]);
        assert_eq!(m.poll_in().unwrap(), vec![1, 127, 0, 0]);
        assert!(m.poll_in().is_none());
    }

    /// The bytes of each input report in a report descriptor, by report number (0 if there are none), and whether
    /// its collections close and its items are whole.
    fn input_bytes(desc: &[u8]) -> (std::collections::BTreeMap<u8, usize>, bool) {
        let (mut size, mut count, mut id, mut depth) = (0usize, 0usize, 0u8, 0i32);
        let mut bits: std::collections::BTreeMap<u8, usize> = Default::default();
        let mut at = 0;
        while at < desc.len() {
            let prefix = desc[at];
            let len = match prefix & 3 {
                3 => 4,
                n => n as usize,
            };
            if at + 1 + len > desc.len() {
                return (bits, false);
            }
            let value = desc[at + 1..at + 1 + len].iter().rev().fold(0usize, |v, &b| v << 8 | b as usize);
            match prefix & !3 {
                0x74 => size = value,
                0x94 => count = value,
                0x84 => id = value as u8,
                0x80 => *bits.entry(id).or_default() += size * count,
                0xa0 => depth += 1,
                0xc0 => depth -= 1,
                _ => {}
            }
            at += 1 + len;
        }
        (bits.into_iter().map(|(id, bits)| (id, bits.div_ceil(8))).collect(), depth == 0)
    }

    #[test]
    fn the_touchpads_descriptor_is_whole_and_says_how_long_its_reports_are() {
        let (reports, whole) = input_bytes(TOUCHPAD_REPORT_DESC);
        assert!(whole);
        // Report 1 is the one made of fingers; the numbers are not counted in the sizes of their reports.
        assert_eq!(reports[&1] + 1, TOUCHPAD_REPORT);
        assert!(TOUCHPAD_REPORT_DESC.len() < 512);
    }

    fn contact(id: u8, x: u16, y: u16) -> Contact {
        Contact { id, x, y }
    }

    #[test]
    fn a_touchpad_reports_fingers_and_their_lifting() {
        let mut t = HidDevice::new(Kind::Touchpad);
        t.touchpad(&[contact(0, 100, 200), contact(1, 3000, 2000)], false);
        let r = t.poll_in().unwrap();
        assert_eq!(r.len(), TOUCHPAD_REPORT);
        assert_eq!(r[0], 1, "report 1");
        // Tip switch, confidence and the contact's number.
        assert_eq!(&r[1..6], &[3, 100, 0, 200, 0]);
        assert_eq!(&r[6..11], &[3 | 1 << 2, 0xb8, 0x0b, 0xd0, 0x07]);
        assert_eq!(&r[11..26], &[0; 15], "the other slots are empty");
        assert_eq!((r[28], r[29]), (2, 0), "two fingers, the button up");
        // The same again says nothing.
        t.touchpad(&[contact(1, 3000, 2000), contact(0, 100, 200)], false);
        assert!(!t.has_report());
        // One finger lifts: it is reported once with its tip up, after the one still down.
        t.touchpad(&[contact(1, 3000, 2000)], true);
        let r = t.poll_in().unwrap();
        assert_eq!(&r[1..3], &[3 | 1 << 2, 0xb8]);
        assert_eq!(r[6], 2, "tip up, still confident");
        assert_eq!((r[28], r[29]), (2, 1), "the finger lifted counts, and the button is down");
        t.touchpad(&[], false);
        let r = t.poll_in().unwrap();
        assert_eq!((r[1] & 1, r[28]), (0, 1));
        assert!(!t.has_report());
        // Nothing is left to lift.
        t.touchpad(&[], false);
        assert!(!t.has_report());
    }

    #[test]
    fn unread_finger_motion_is_replaced_but_arrivals_and_lifts_are_not() {
        let mut t = HidDevice::new(Kind::Touchpad);
        t.touchpad(&[contact(0, 1, 1)], false);
        for x in 2..10 {
            t.touchpad(&[contact(0, x, 1)], false);
        }
        t.touchpad(&[contact(0, 10, 1), contact(1, 5, 5)], false);
        t.touchpad(&[], false);
        let reports: Vec<_> = std::iter::from_fn(|| t.poll_in()).collect();
        // Where it began (the guest may be reading that one), the last place the first finger was only moving to, the
        // second finger's arrival, and the lift.
        assert_eq!(reports.len(), 4);
        assert_eq!(reports[0][2], 1);
        assert_eq!(reports[1][2], 9);
        assert_eq!(reports[2][1..6], [3, 10, 0, 1, 0]);
    }

    #[test]
    fn a_touchpad_with_fingers_on_it_keeps_saying_so() {
        let mut t = HidDevice::new(Kind::Touchpad);
        assert!(!t.keep_alive(), "nothing to say about nothing");
        t.touchpad(&[contact(0, 7, 9)], false);
        t.poll_in().unwrap();
        assert!(!t.keep_alive(), "just said");
        std::thread::sleep(HidDevice::KEEP_ALIVE);
        assert!(t.keep_alive());
        assert!(!t.keep_alive(), "not twice for one guest that has not read it");
        let again = t.poll_in().unwrap();
        assert_eq!((&again[1..6], again[28]), (&[3u8, 7, 0, 9, 0][..], 1));
        t.touchpad(&[], false);
        t.poll_in().unwrap();
        std::thread::sleep(HidDevice::KEEP_ALIVE);
        assert!(!t.keep_alive(), "nothing is touching now");
    }

    #[test]
    fn five_fingers_and_a_sixth_ignored() {
        let mut t = HidDevice::new(Kind::Touchpad);
        let fingers: Vec<_> = (0..7).map(|id| contact(id, 10 * u16::from(id), 0)).collect();
        t.touchpad(&fingers, false);
        let r = t.poll_in().unwrap();
        assert_eq!(r[28], 5);
        // Five down and one lifted need two reports, the lift first.
        t.touchpad(&[contact(0, 0, 0), contact(1, 10, 0), contact(2, 20, 0), contact(3, 30, 0)], false);
        t.touchpad(
            &[contact(0, 0, 0), contact(1, 10, 0), contact(2, 20, 0), contact(3, 30, 0), contact(4, 40, 0)],
            false,
        );
        assert_eq!(std::iter::from_fn(|| t.poll_in()).count(), 2);
    }

    #[test]
    fn a_touchpad_answers_for_its_features_and_keeps_the_mode() {
        let mut t = HidDevice::new(Kind::Touchpad);
        let get = |t: &mut HidDevice, id: u8| t.control(&[0xa1, 1, id, 3, 0, 0, 0xff, 1], &[]);
        assert_eq!(get(&mut t, 2).unwrap(), vec![2, 5], "five fingers");
        let blob = get(&mut t, 0x44).unwrap();
        assert_eq!((blob.len(), blob[0], blob[1]), (257, 0x44, 0xfc));
        assert!(get(&mut t, 9).is_err());
        // The system sets the mode of report 3 (a precision touchpad's) and reads it back.
        t.control(&[0x21, 9, 3, 3, 0, 0, 3, 0], &[]).unwrap();
        assert!(t.awaits_data());
        t.data_out(&[3, 3, 3]);
        assert_eq!(get(&mut t, 3).unwrap(), vec![3, 3, 3]);
        // The descriptors the system asks for in the meantime are still given.
        let descriptor = t.control(&[0x80, 6, 0, 3, 9, 4, 0xff, 0], &[]).unwrap();
        assert_eq!(descriptor[1], 3);
        let report = t.control(&[0x81, 6, 0, 0x22, 0, 0, 0xff, 0xff], &[]).unwrap();
        assert_eq!(report, TOUCHPAD_REPORT_DESC);
    }

    #[test]
    fn a_touchpads_fingers_are_lifted_when_the_machine_is_restored() {
        let mut t = HidDevice::new(Kind::Touchpad);
        t.touchpad(&[contact(0, 1, 1)], true);
        let mut w = Writer::default();
        t.save(&mut w);
        let mut back = HidDevice::new(Kind::Touchpad);
        back.restore(&mut Reader::new(&w.0)).unwrap();
        let last = std::iter::from_fn(|| back.poll_in()).last().unwrap();
        assert_eq!((last[1] & 1, last[28], last[29]), (0, 5, 0), "nothing held after a restore");
    }

    #[test]
    fn descriptors_are_consistent() {
        let k = HidDevice::new(Kind::Keyboard);
        let c = k.config_desc();
        assert_eq!(c[2] as usize, c.len());
        assert_eq!(k.device_desc().len(), 18);
        let hid = hid_desc(k.report_desc());
        assert_eq!(u16::from_le_bytes([hid[7], hid[8]]) as usize, KBD_REPORT_DESC.len());
    }

    #[test]
    fn get_device_descriptor_and_report() {
        let mut k = HidDevice::new(Kind::Keyboard);
        let r = k.control(&[0x80, 6, 0, 1, 0, 0, 18, 0], &[]).unwrap();
        assert_eq!(r.len(), 18);
        assert_eq!(&r[8..12], &[0x6d, 0x04, 0x1c, 0xc3]);
        k.key(0x04, true); // 'a'
        assert_eq!(k.poll_in().unwrap(), vec![0, 0, 4, 0, 0, 0, 0, 0]);
        k.key(0x04, false);
        assert_eq!(k.poll_in().unwrap(), vec![0; 8]);
    }

    /// The wheel and sideways wheel of every report waiting.
    fn turns(d: &mut HidDevice) -> Vec<(i8, i8)> {
        std::iter::from_fn(|| d.poll_in()).map(|r| (r[5] as i8, r[6] as i8)).collect()
    }

    fn set_multipliers(d: &mut HidDevice, report: u8) {
        d.control(&[0x21, 9, 0, 3, 0, 0, 1, 0], &[]).unwrap();
        assert!(d.awaits_data());
        d.data_out(&[report]);
    }

    #[test]
    fn a_tablet_scrolls_in_notches_until_asked_for_finer_steps() {
        let mut t = HidDevice::new(Kind::Tablet);
        for _ in 0..3 {
            t.pointer(0, 0, 0, 40, 0);
        }
        assert_eq!(turns(&mut t), [(1, 0)]);

        set_multipliers(&mut t, FINE_WHEEL | FINE_PAN);
        assert_eq!(t.control(&[0xa1, 1, 0, 3, 0, 0, 1, 0], &[]).unwrap(), [5]);
        for (wheel, pan) in [(3, 0), (3, -12)] {
            t.pointer(0, 0, 0, wheel, pan);
            assert_eq!(turns(&mut t).len(), usize::from(pan != 0));
        }
        // More than one report holds.
        t.pointer(0, 0, 0, 200 * 5, 0);
        assert_eq!(turns(&mut t), [(127, 0), (73, 0)]);

        // Configured anew, as after a restart of the system: notches again.
        t.control(&[0, 9, 1, 0, 0, 0, 0, 0], &[]).unwrap();
        t.pointer(0, 0, 0, NOTCH, 0);
        assert_eq!(turns(&mut t), [(1, 0)]);
    }

    #[test]
    fn unread_scrolling_adds_up_and_the_multiplier_survives_a_suspend() {
        let mut t = HidDevice::new(Kind::Tablet);
        set_multipliers(&mut t, FINE_WHEEL);
        t.pointer(0, 0, 0, 5, 0);
        t.pointer(0, 0, 0, 10, 0);
        t.pointer(0, 0, 1, 0, 0); // a press keeps its own report
        t.pointer(0, 0, 1, 5, 0);
        assert_eq!(turns(&mut t), [(3, 0), (0, 0), (1, 0)]);

        let mut w = Writer::default();
        t.save(&mut w);
        let mut back = HidDevice::new(Kind::Tablet);
        back.restore(&mut Reader::new(&w.0)).unwrap();
        turns(&mut back); // the button let go
        back.pointer(0, 0, 0, 5, 0);
        assert_eq!(turns(&mut back), [(1, 0)]);
    }

    #[test]
    fn the_gamepads_descriptors_and_reports_agree() {
        let mut g = HidDevice::new(Kind::Gamepad);
        let device = g.control(&[0x80, 6, 0, 1, 0, 0, 18, 0], &[]).unwrap();
        assert_eq!((device.len(), &device[8..12]), (18, &[0x09, 0x12, 0x01, 0x00][..]));
        let config = g.control(&[0x80, 6, 0, 2, 0, 0, 255, 0], &[]).unwrap();
        assert_eq!(config[2] as usize, config.len());
        // Its endpoint holds a whole report.
        assert!(usize::from(config[config.len() - 3]) >= PAD_REPORT);
        let report = g.control(&[0x81, 6, 0, 0x22, 0, 0, 255, 0], &[]).unwrap();
        assert_eq!(report, GAMEPAD_REPORT_DESC);
        let hid = g.control(&[0x81, 6, 0, 0x21, 0, 0, 9, 0], &[]).unwrap();
        assert_eq!(usize::from(u16::from_le_bytes([hid[7], hid[8]])), report.len());
        assert_eq!(input_bits(GAMEPAD_REPORT_DESC), (PAD_REPORT as u32 * 8, 0));
        assert_eq!(g.control(&[0xa1, 1, 0, 1, 0, 0, 64, 0], &[]).unwrap(), PadState::default().report());
        // At rest: nothing held, the hat nowhere, the sticks in the middle.
        assert_eq!(PadState::default().report(), [0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let held = PadState {
            buttons: pad::A | pad::START | pad::R3,
            dpad: pad::UP | pad::RIGHT,
            left: (i16::MAX, i16::MIN),
            right: (-2, 256),
            triggers: (255, 7),
        };
        assert_eq!(held.report(), [0x01, 0x48, 1, 0xff, 0x7f, 0x01, 0x80, 0xfe, 0xff, 0x00, 0x01, 255, 7]);
    }

    #[test]
    fn the_direction_pad_is_a_hat() {
        let hat = |dpad| PadState { dpad, ..PadState::default() }.report()[2];
        assert_eq!(hat(pad::UP), 0);
        assert_eq!(hat(pad::RIGHT), 2);
        assert_eq!(hat(pad::DOWN | pad::LEFT), 5);
        assert_eq!(hat(pad::LEFT), 6);
        assert_eq!(hat(pad::LEFT | pad::RIGHT), 8);
        assert_eq!(hat(pad::LEFT | pad::RIGHT | pad::UP), 0);
    }

    #[test]
    fn unread_sticks_replace_each_other_but_no_press_is_lost() {
        let mut g = HidDevice::new(Kind::Gamepad);
        let state = |buttons, x| PadState { buttons, left: (x, 0), ..PadState::default() };
        for s in [state(0, 1), state(0, 2), state(0, 3), state(pad::A, 3), state(0, 3), state(0, 4), state(0, 4)] {
            g.gamepad(s);
        }
        let sent: Vec<_> = std::iter::from_fn(|| g.poll_in()).map(|r| (r[0], r[3])).collect();
        assert_eq!(sent, [(0, 1), (0, 3), (1, 3), (0, 4)]);
        for i in 0..1000 {
            g.gamepad(state(i % 2, 0));
        }
        assert_eq!(std::iter::from_fn(|| g.poll_in()).count(), PAD_QUEUE);
    }

    #[test]
    fn what_a_gamepad_held_at_suspend_is_let_go_after_resume() {
        let mut g = HidDevice::new(Kind::Gamepad);
        g.gamepad(PadState { buttons: pad::B, left: (100, 100), ..PadState::default() });
        let mut w = Writer::default();
        g.save(&mut w);
        let mut back = HidDevice::new(Kind::Gamepad);
        back.restore(&mut Reader::new(&w.0)).unwrap();
        assert_eq!(std::iter::from_fn(|| back.poll_in()).last(), Some(PadState::default().report().to_vec()));
    }

    /// A report descriptor's items as (bits of input, bits of feature).
    fn input_bits(descriptor: &[u8]) -> (u32, u32) {
        let (mut size, mut count, mut input, mut feature) = (0, 0, 0, 0);
        let mut at = 0;
        while at < descriptor.len() {
            let item = descriptor[at];
            let length = [0, 1, 2, 4][usize::from(item & 3)];
            let value = descriptor.get(at + 1).map_or(0, |&v| u32::from(v));
            match item & !3 {
                0x74 => size = value,
                0x94 => count = value,
                0x80 => input += size * count,
                0xb0 => feature += size * count,
                _ => {}
            }
            at += 1 + length;
        }
        (input, feature)
    }

    #[test]
    fn the_tablets_reports_are_as_long_as_its_descriptor_says() {
        assert_eq!(input_bits(TABLET_REPORT_DESC), (7 * 8, 8));
    }

    #[test]
    fn an_xinput_pad_answers_as_one_and_not_as_a_hid() {
        let mut g = HidDevice::new(Kind::XInput);
        let get =
            |g: &mut HidDevice, rt, value: u16| g.control(&[rt, 6, value as u8, (value >> 8) as u8, 0, 0, 255, 0], &[]);
        assert_eq!(get(&mut g, 0x80, 0x0100).unwrap(), XINPUT_DEVICE_DESC);
        assert_eq!(get(&mut g, 0x80, 0x0200).unwrap(), XINPUT_CONFIG_DESC);
        assert!(get(&mut g, 0x81, 0x2200).is_err(), "no report descriptor");
        let held = PadState { buttons: pad::B, ..PadState::default() };
        g.gamepad(held);
        assert_eq!(g.poll_in().unwrap(), xinput_report(&held));
    }

    #[test]
    fn a_saved_pad_is_not_restored_as_the_other_kind() {
        for (saved, restored, fits) in [
            (Kind::XInput, Kind::XInput, true),
            (Kind::Gamepad, Kind::Gamepad, true),
            (Kind::XInput, Kind::Gamepad, false),
            (Kind::Gamepad, Kind::XInput, false),
        ] {
            let mut w = Writer::default();
            HidDevice::new(saved).save(&mut w);
            let bytes = w.0;
            let read = HidDevice::new(restored).restore(&mut Reader::new(&bytes));
            assert_eq!(read.is_ok(), fits, "{saved:?} as {restored:?}");
        }
    }
}
