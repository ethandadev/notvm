//! ARM PrimeCell PL031 real-time clock, backed by the host wall clock.
//!
//! A bare-metal board always has a battery-backed RTC; its absence is a cheap tell. The guest may set the
//! clock (`LR`); we keep that as an offset from host time, like a real RTC that drifts independently.
use notvm_core::bus::Device;
use notvm_core::state::{Reader, Writer};
use std::time::{SystemTime, UNIX_EPOCH};

const DR: u64 = 0x00;
const MR: u64 = 0x04;
const LR: u64 = 0x08;
const CR: u64 = 0x0c;
const IMSC: u64 = 0x10;
const RIS: u64 = 0x14;
const MIS: u64 = 0x18;

pub struct Pl031 {
    /// Seconds added to the host clock (wrapping), set by guest writes to `LR`.
    offset: u32,
    match_reg: u32,
    imsc: u32,
}

impl Default for Pl031 {
    fn default() -> Self {
        Self::new()
    }
}

impl Pl031 {
    pub fn new() -> Pl031 {
        Pl031 { offset: 0, match_reg: 0, imsc: 0 }
    }

    fn host_secs() -> u32 {
        SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(0)
    }

    fn now(&self) -> u32 {
        Self::host_secs().wrapping_add(self.offset)
    }
}

impl Device for Pl031 {
    fn read(&mut self, off: u64, _size: usize) -> u64 {
        match off {
            DR => self.now() as u64,
            MR => self.match_reg as u64,
            LR => self.now() as u64,
            CR => 1,
            IMSC => self.imsc as u64,
            RIS | MIS => 0,
            // PrimeCell peripheral and cell IDs (a PL031 r1p0).
            0xfe0 => 0x31,
            0xfe4 => 0x10,
            0xfe8 => 0x04,
            0xfec => 0x00,
            0xff0 => 0x0d,
            0xff4 => 0xf0,
            0xff8 => 0x05,
            0xffc => 0xb1,
            _ => 0,
        }
    }

    fn save(&mut self, w: &mut Writer) -> Result<(), String> {
        // The offset from the Mac's clock, not the time: after a resume the guest's clock shows the time it is now.
        w.u32(self.offset);
        w.u32(self.match_reg);
        w.u32(self.imsc);
        Ok(())
    }

    fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        (self.offset, self.match_reg, self.imsc) = (r.u32()?, r.u32()?, r.u32()?);
        Ok(())
    }

    fn write(&mut self, off: u64, _size: usize, value: u64) {
        match off {
            MR => self.match_reg = value as u32,
            LR => self.offset = (value as u32).wrapping_sub(Self::host_secs()),
            IMSC => self.imsc = value as u32 & 1,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_host_time_and_accepts_writes() {
        let mut r = Pl031::new();
        let host = Pl031::host_secs();
        let t = r.read(DR, 4) as u32;
        assert!(t >= host && t <= host + 1);
        r.write(LR, 4, 1_000_000);
        let t = r.read(DR, 4) as u32;
        assert!((1_000_000..=1_000_001).contains(&t));
    }

    #[test]
    fn identifies_as_pl031() {
        let mut r = Pl031::new();
        assert_eq!(r.read(0xfe0, 4), 0x31);
        assert_eq!(r.read(0xffc, 4), 0xb1);
    }
}
