//! ACPI's fixed registers in one block of ports: the PM1 event and control registers, the PM timer and the
//! reset register. So far nothing is behind them.
//!
//! | Offset | Register |
//! |---|---|
//! | 0x00, 2 bytes | PM1 status |
//! | 0x02, 2 bytes | PM1 enable |
//! | 0x04, 2 bytes | PM1 control: SCI_EN, SLP_TYP and SLP_EN |
//! | 0x08, 4 bytes | the PM timer, 32 bits at 3.579545 MHz |
//! | 0x10, 1 byte | reset: writing [`RESET_VALUE`] starts the machine again |

pub const STATUS: u16 = 0x00;
pub const ENABLE: u16 = 0x02;
pub const CONTROL: u16 = 0x04;
pub const TIMER: u16 = 0x08;
pub const RESET: u16 = 0x10;
pub const RESET_VALUE: u8 = 0x06;
/// SLP_TYP of S5, off, as the DSDT gives it.
pub const S5: u8 = 5;

/// What the guest asked of the whole machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Off,
    Reset,
}

#[derive(Debug, Default)]
pub struct Power {
    request: Option<Request>,
}

impl Power {
    pub fn new() -> Power {
        Power::default()
    }

    /// `size` is 1, 2 or 4 and `now` in nanoseconds.
    pub fn read(&mut self, _offset: u16, _size: u8, _now: u64) -> u32 {
        0
    }

    pub fn write(&mut self, _offset: u16, _size: u8, _value: u32, _now: u64) {}

    /// Whether ACPI's interrupt line is up.
    pub fn line(&self) -> bool {
        false
    }

    /// The power button.
    pub fn press(&mut self) {}

    /// It stays until the machine is made anew.
    pub fn request(&self) -> Option<Request> {
        self.request
    }
}
