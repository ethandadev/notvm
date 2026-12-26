//! ACPI's fixed registers in one block of ports: the PM1 event and control registers, the PM timer and the
//! reset register.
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

pub const TIMER_HZ: u64 = 3_579_545;

/// PM1 status and enable: the power button.
const PWRBTN: u16 = 1 << 8;
/// The enable bits there are: timer, global lock, both buttons, clock and PCI Express wake.
const ENABLE_BITS: u16 = 0x4721;
/// PM1 control: ACPI is on, as there is no other mode to be in.
const SCI_EN: u16 = 1 << 0;
/// SCI_EN, BM_RLD and SLP_TYP are what reads back; GBL_RLS and SLP_EN are orders.
const CONTROL_KEPT: u16 = 1 << 1 | 7 << 10;
const SLP_EN: u16 = 1 << 13;

/// What the guest asked of the whole machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Off,
    Reset,
}

#[derive(Debug, Default)]
pub struct Power {
    status: u16,
    enable: u16,
    control: u16,
    request: Option<Request>,
}

impl Power {
    pub fn new() -> Power {
        Power::default()
    }

    /// `size` is 1, 2 or 4 and `now` in nanoseconds.
    pub fn read(&mut self, offset: u16, size: u8, now: u64) -> u32 {
        // 32 bits of the count; the product does not fit in 64.
        let timer = (u128::from(now) * u128::from(TIMER_HZ) / 1_000_000_000) as u32;
        (0..u16::from(size.min(4))).fold(0, |value, i| {
            let at = offset.wrapping_add(i);
            let register = match at & !1 {
                STATUS => u32::from(self.status),
                ENABLE => u32::from(self.enable),
                CONTROL => u32::from(self.control | SCI_EN),
                _ => 0,
            };
            let byte =
                if (TIMER..TIMER + 4).contains(&at) { timer >> (8 * (at - TIMER)) } else { register >> (8 * (at & 1)) };
            value | (byte & 0xff) << (8 * i)
        })
    }

    pub fn write(&mut self, offset: u16, size: u8, value: u32, _now: u64) {
        for i in 0..u16::from(size.min(4)) {
            let at = offset.wrapping_add(i);
            let shift = 8 * (at & 1);
            let byte = u16::from((value >> (8 * i)) as u8) << shift;
            let mask = 0xff << shift;
            match at & !1 {
                // Writing one clears.
                STATUS => self.status &= !byte,
                ENABLE => self.enable = (self.enable & !mask | byte) & ENABLE_BITS,
                CONTROL => {
                    self.control = self.control & !(mask & CONTROL_KEPT) | byte & CONTROL_KEPT;
                    if byte & SLP_EN != 0 && self.control >> 10 & 7 == u16::from(S5) {
                        self.ask(Request::Off);
                    }
                }
                RESET if at == RESET && byte == u16::from(RESET_VALUE) => self.ask(Request::Reset),
                _ => {}
            }
        }
    }

    /// Whether ACPI's interrupt line is up.
    pub fn line(&self) -> bool {
        self.status & self.enable != 0
    }

    /// The power button.
    pub fn press(&mut self) {
        self.status |= PWRBTN;
    }

    /// It stays until the machine is made anew.
    pub fn request(&self) -> Option<Request> {
        self.request
    }

    /// The first thing asked for is what happens.
    fn ask(&mut self, request: Request) {
        self.request.get_or_insert(request);
    }
}
