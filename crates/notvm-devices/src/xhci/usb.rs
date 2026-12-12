//! Virtual USB HID devices (keyboard, mouse) as seen over control and interrupt endpoints.
use notvm_core::state::{Reader, Writer};
use std::collections::VecDeque;

pub const KBD_REPORT_DESC: &[u8] = &[
    0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0x05, 0x07, 0x19, 0xe0, 0x29, 0xe7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95,
    0x08, 0x81, 0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01, 0x95, 0x05, 0x75, 0x01, 0x05, 0x08, 0x19, 0x01, 0x29, 0x05,
    0x91, 0x02, 0x95, 0x01, 0x75, 0x03, 0x91, 0x01, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x25, 0x65, 0x05, 0x07, 0x19,
    0x00, 0x29, 0x65, 0x81, 0x00, 0xc0,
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
    0x09, 0x38, 0x15, 0x81, 0x25, 0x7f, 0x75, 0x08, 0x95, 0x01, 0x81, 0x06, // wheel
    0x05, 0x0c, 0x0a, 0x38, 0x02, 0x15, 0x81, 0x25, 0x7f, 0x75, 0x08, 0x95, 0x01, 0x81, 0x06, // AC Pan
    0xc0, 0xc0,
];

/// The far edge of the screen, as the pointer counts.
pub const POINTER_MAX: u16 = 0x7fff;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Keyboard,
    Mouse,
    Tablet,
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
        HidDevice { kind, queue: VecDeque::new(), modifiers: 0, keys: Vec::new(), buttons: 0, position: (0, 0) }
    }

    fn report_desc(&self) -> &'static [u8] {
        match self.kind {
            Kind::Keyboard => KBD_REPORT_DESC,
            Kind::Mouse => MOUSE_REPORT_DESC,
            Kind::Tablet => TABLET_REPORT_DESC,
        }
    }

    fn device_desc(&self) -> Vec<u8> {
        let (pid, bcd) = match self.kind {
            Kind::Keyboard => (0xc31cu16, 0x6400u16),
            Kind::Mouse => (0xc077, 0x7200),
            Kind::Tablet => (0xa09f, 0x0100),
        };
        let vendor: u16 = if self.kind == Kind::Tablet { 0x04d9 } else { 0x046d };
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
        let (proto, mps) = match self.kind {
            Kind::Keyboard => (1u8, 8u8),
            Kind::Mouse => (2, 4),
            Kind::Tablet => (0, 8), // not a boot-protocol device
        };
        let hid = self.hid_desc();
        let total = 9 + 9 + hid.len() + 7;
        let mut d = vec![9, 2, total as u8, 0, 1, 1, 0, 0xa0, 50];
        d.extend_from_slice(&[9, 4, 0, 0, 1, 3, u8::from(proto != 0), proto, 0]);
        d.extend_from_slice(&hid);
        d.extend_from_slice(&[7, 5, 0x81, 0x03, mps, 0, 10]);
        d
    }

    /// Handle a control request; `Err` means STALL.
    #[allow(clippy::result_unit_err)]
    pub fn control(&mut self, setup: &[u8; 8], _data: &[u8]) -> Result<Vec<u8>, ()> {
        let (rt, req) = (setup[0], setup[1]);
        let (value, length) =
            (u16::from_le_bytes([setup[2], setup[3]]), u16::from_le_bytes([setup[6], setup[7]]) as usize);
        let mut out = match (rt, req) {
            (0x80, 0x06) => match value >> 8 {
                1 => self.device_desc(),
                2 => self.config_desc(),
                3 => match value as u8 {
                    0 => vec![4, 3, 0x09, 0x04],
                    1 => string_desc(if self.kind == Kind::Tablet { "Holtek" } else { "Logitech" }),
                    _ => string_desc(match self.kind {
                        Kind::Keyboard => "USB Keyboard",
                        Kind::Mouse => "USB Optical Mouse",
                        Kind::Tablet => "USB Pointing Device",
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
            (0x00, _) | (0x01, _) | (0x02, _) => vec![], // SET_ADDRESS/CONFIGURATION/FEATURE...
            (0xa1, 0x01) => vec![
                0;
                match self.kind {
                    Kind::Keyboard => 8,
                    Kind::Mouse => 4,
                    Kind::Tablet => 7,
                }
            ], // GET_REPORT
            (0xa1, 0x03) => vec![1],                     // GET_PROTOCOL
            (0x21, 0x09..=0x0b) => vec![],               // SET_REPORT/IDLE/PROTOCOL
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
        w.u8(self.buttons);
        w.u16(self.position.0);
        w.u16(self.position.1);
    }

    pub fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        self.queue = (0..r.u32()?).map(|_| Ok(r.bytes()?.to_vec())).collect::<Result<_, String>>()?;
        self.modifiers = r.u8()?;
        self.keys = r.bytes()?.to_vec();
        self.buttons = r.u8()?;
        self.position = (r.u16()?, r.u16()?);
        self.release_all();
        Ok(())
    }

    /// Let go of whatever is held down: the Mac's keys and buttons are no longer where they were when the machine
    /// was suspended, and one left down would repeat for ever.
    fn release_all(&mut self) {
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
                Kind::Keyboard => {}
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

    /// Tablet: where the pointer is (0 to [`POINTER_MAX`] across and down), the buttons held and wheel steps.
    pub fn pointer(&mut self, x: u16, y: u16, buttons: u8, wheel: i8, pan: i8) {
        let (x, y) = (x.min(POINTER_MAX), y.min(POINTER_MAX));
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
        self.queue.push_back(vec![self.buttons, x[0], x[1], y[0], y[1], wheel as u8, pan as u8]);
    }

    /// Where the pointer was last put.
    pub fn position(&self) -> (u16, u16) {
        self.position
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

    /// Mouse: relative motion, button mask (bit0 left, bit1 right, bit2 middle), wheel.
    pub fn mouse(&mut self, dx: i8, dy: i8, buttons: u8, wheel: i8) {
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
}
