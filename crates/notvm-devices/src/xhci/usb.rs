//! Virtual USB HID devices (keyboard, mouse, tablet, gamepad) as seen over control and interrupt endpoints.
use notvm_core::state::{Reader, Writer};
use std::collections::VecDeque;

/// A boot keyboard's report. Its keys go as far as the Japanese ones (0x91), as such a keyboard's do.
pub const KBD_REPORT_DESC: &[u8] = &[
    0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0x05, 0x07, 0x19, 0xe0, 0x29, 0xe7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95,
    0x08, 0x81, 0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01, 0x95, 0x05, 0x75, 0x01, 0x05, 0x08, 0x19, 0x01, 0x29, 0x05,
    0x91, 0x02, 0x95, 0x01, 0x75, 0x03, 0x91, 0x01, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x26, 0x91, 0x00, 0x05, 0x07,
    0x19, 0x00, 0x29, 0x91, 0x81, 0x00, 0xc0,
];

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

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Keyboard,
    Mouse,
    Tablet,
    Gamepad,
}

pub struct HidDevice {
    pub kind: Kind,
    queue: VecDeque<Vec<u8>>,
    // keyboard state
    modifiers: u8,
    keys: Vec<u8>,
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
}

/// The whole steps in what has been scrolled; what is left over waits for more.
fn steps(left: &mut i16, turned: i16, fine: bool) -> i16 {
    let step = if fine { NOTCH / MULTIPLIER } else { NOTCH };
    let all = left.saturating_add(turned);
    *left = all % step;
    all / step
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
            buttons: 0,
            position: (0, 0),
            multipliers: 0,
            left: (0, 0),
            awaiting_feature: false,
            pad: PadState::default(),
        }
    }

    /// The bus was reset, or the device configured anew: what the system had set is forgotten.
    pub fn reset(&mut self) {
        self.multipliers = 0;
        self.left = (0, 0);
        self.awaiting_feature = false;
    }

    /// Whether the control request being made has data for [`HidDevice::data_out`].
    pub fn awaits_data(&self) -> bool {
        self.awaiting_feature
    }

    /// The data of a control request that sends some.
    pub fn data_out(&mut self, data: &[u8]) {
        if let (true, Some(&report)) = (std::mem::take(&mut self.awaiting_feature), data.first()) {
            self.multipliers = report & 0x0f;
        }
    }

    fn report_desc(&self) -> &'static [u8] {
        match self.kind {
            Kind::Keyboard => KBD_REPORT_DESC,
            Kind::Mouse => MOUSE_REPORT_DESC,
            Kind::Tablet => TABLET_REPORT_DESC,
            Kind::Gamepad => GAMEPAD_REPORT_DESC,
        }
    }

    fn device_desc(&self) -> Vec<u8> {
        let (pid, bcd) = match self.kind {
            Kind::Keyboard => (0xc31cu16, 0x6400u16),
            Kind::Mouse => (0xc077, 0x7200),
            Kind::Tablet => (0xa09f, 0x0100),
            // pid.codes' number for testing: a real pad's would have systems expect that pad's layout.
            Kind::Gamepad => (0x0001, 0x0100),
        };
        let vendor: u16 = match self.kind {
            Kind::Keyboard | Kind::Mouse => 0x046d,
            Kind::Tablet => 0x04d9,
            Kind::Gamepad => 0x1209,
        };
        let mut d = vec![18, 1, 0x00, 0x02, 0, 0, 0, 64];
        d.extend_from_slice(&vendor.to_le_bytes());
        d.extend_from_slice(&pid.to_le_bytes());
        d.extend_from_slice(&bcd.to_le_bytes());
        d.extend_from_slice(&[1, 2, 0, 1]);
        d
    }

    fn hid_desc(&self) -> Vec<u8> {
        let len = self.report_desc().len() as u16;
        let mut d = vec![9, 0x21, 0x11, 0x01, 0, 1, 0x22];
        d.extend_from_slice(&len.to_le_bytes());
        d
    }

    fn config_desc(&self) -> Vec<u8> {
        let (proto, mps, interval) = match self.kind {
            Kind::Keyboard => (1u8, 8u8, 10),
            Kind::Mouse => (2, 4, 10),
            Kind::Tablet => (0, 8, 10), // not a boot-protocol device
            Kind::Gamepad => (0, 16, 4),
        };
        let hid = self.hid_desc();
        let total = 9 + 9 + hid.len() + 7;
        let mut d = vec![9, 2, total as u8, 0, 1, 1, 0, 0xa0, 50];
        d.extend_from_slice(&[9, 4, 0, 0, 1, 3, u8::from(proto != 0), proto, 0]);
        d.extend_from_slice(&hid);
        d.extend_from_slice(&[7, 5, 0x81, 0x03, mps, 0, interval]);
        d
    }

    /// Handle a control request; `Err` means STALL.
    #[allow(clippy::result_unit_err)]
    pub fn control(&mut self, setup: &[u8; 8], _data: &[u8]) -> Result<Vec<u8>, ()> {
        let (rt, req) = (setup[0], setup[1]);
        let (value, length) =
            (u16::from_le_bytes([setup[2], setup[3]]), u16::from_le_bytes([setup[6], setup[7]]) as usize);
        // Report type 3, a feature, which only the tablet has.
        let feature = self.kind == Kind::Tablet && value >> 8 == 3;
        self.awaiting_feature = feature && (rt, req) == (0x21, 0x09);
        if (rt, req) == (0x00, 0x09) {
            self.reset();
        }
        let mut out = match (rt, req) {
            (0x80, 0x06) => match value >> 8 {
                1 => self.device_desc(),
                2 => self.config_desc(),
                3 => match value as u8 {
                    0 => vec![4, 3, 0x09, 0x04],
                    1 => string_desc(match self.kind {
                        Kind::Keyboard | Kind::Mouse => "Logitech",
                        Kind::Tablet => "Holtek",
                        Kind::Gamepad => "notvm",
                    }),
                    _ => string_desc(match self.kind {
                        Kind::Keyboard => "USB Keyboard",
                        Kind::Mouse => "USB Optical Mouse",
                        Kind::Tablet => "USB Pointing Device",
                        Kind::Gamepad => "USB Gamepad",
                    }),
                },
                _ => return Err(()),
            },
            (0x81, 0x06) => match value >> 8 {
                0x22 => self.report_desc().to_vec(),
                0x21 => self.hid_desc(),
                _ => return Err(()),
            },
            (0x80, 0x08) => vec![1],
            (0xa1, 0x01) if feature => vec![self.multipliers],
            (0x00, _) | (0x01, _) | (0x02, _) => vec![], // SET_ADDRESS/CONFIGURATION/FEATURE...
            (0xa1, 0x01) if self.kind == Kind::Gamepad => self.pad.report().to_vec(),
            (0xa1, 0x01) => vec![
                0;
                match self.kind {
                    Kind::Keyboard => 8,
                    Kind::Mouse => 4,
                    Kind::Tablet => 7,
                    Kind::Gamepad => PAD_REPORT,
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
        w.u16(self.position.0);
        w.u16(self.position.1);
    }

    pub fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        self.queue = (0..r.u32()?).map(|_| Ok(r.bytes()?.to_vec())).collect::<Result<_, String>>()?;
        self.modifiers = r.u8()?;
        self.keys = r.bytes()?.to_vec();
        let byte = r.u8()?;
        (self.buttons, self.multipliers) = (byte & 7, byte >> 3 & 0x0f);
        self.position = (r.u16()?, r.u16()?);
        self.release_all();
        Ok(())
    }

    /// Let go of whatever is held down: the Mac's keys and buttons are no longer where they were when the machine
    /// was suspended, and one left down would repeat for ever.
    fn release_all(&mut self) {
        if self.kind == Kind::Gamepad {
            self.pad = PadState::default();
            self.queue.push_back(self.pad.report().to_vec());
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
                Kind::Keyboard | Kind::Gamepad => {}
                Kind::Mouse => self.mouse(0, 0, 0, 0),
                Kind::Tablet => self.pointer(self.position.0, self.position.1, 0, 0, 0),
            }
        }
    }

    pub fn poll_in(&mut self) -> Option<Vec<u8>> {
        self.queue.pop_front()
    }

    pub fn has_report(&self) -> bool {
        !self.queue.is_empty()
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
        self.queue.push_back(report.to_vec());
    }

    /// Where the pointer was last put.
    pub fn position(&self) -> (u16, u16) {
        self.position
    }

    /// Gamepad: what is held now. Nothing is sent if that is what was held already.
    pub fn gamepad(&mut self, state: PadState) {
        if state == self.pad {
            return;
        }
        self.pad = state;
        let report = state.report();
        // Sticks the guest has not read yet matter only where they are now; a press or release keeps its report.
        if self.queue.len() > 1 && self.queue.back().is_some_and(|last| last[..3] == report[..3]) {
            self.queue.pop_back();
        }
        if self.queue.len() >= PAD_QUEUE {
            self.queue.pop_front();
        }
        self.queue.push_back(report.to_vec());
    }

    /// Keyboard: USB HID usage ID pressed/released.
    pub fn key(&mut self, usage: u8, down: bool) {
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
        self.queue.push_back(r);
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
        self.queue.push_back(vec![self.buttons, dx as u8, dy as u8, wheel as u8]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn descriptors_are_consistent() {
        let k = HidDevice::new(Kind::Keyboard);
        let c = k.config_desc();
        assert_eq!(c[2] as usize, c.len());
        assert_eq!(k.device_desc().len(), 18);
        let hid = k.hid_desc();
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
}
