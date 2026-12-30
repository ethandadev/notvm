//! ARM PrimeCell PL031 real-time clock, backed by the host wall clock.
//!
//! A bare-metal board always has a battery-backed RTC; its absence is a cheap tell. The guest may set the
//! clock (`LR`); we keep that as an offset from host time, like a real RTC that drifts independently.
//!
//! A machine may also be started at a date of the user's choosing ([`Pl031::starting_at`]): the clock then counts on
//! from that date, or stays at it, frozen. UEFI's `GetTime` reads this same clock, so the firmware agrees.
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
    /// The clock shows the time of day where the Mac is, not UTC: Windows takes a PC's clock that way.
    local: bool,
    /// The clock is stopped at this, as it shows it: it reads the same however long the machine runs.
    frozen: Option<u32>,
}

impl Default for Pl031 {
    fn default() -> Self {
        Self::new()
    }
}

impl Pl031 {
    pub fn new() -> Pl031 {
        Pl031 { offset: 0, match_reg: 0, imsc: 0, local: false, frozen: None }
    }

    /// The clock starts at `utc`, in seconds since 1970, and counts on from there, or stays there if `frozen`. A clock
    /// that shows local time shows that moment in the Mac's time zone.
    pub fn starting_at(mut self, utc: u32, frozen: bool) -> Pl031 {
        let shown = if self.local { utc.wrapping_add(Self::zone(utc)) } else { utc };
        if frozen {
            self.frozen = Some(shown);
        } else {
            self.offset = shown.wrapping_sub(self.base());
        }
        self
    }

    fn host_secs() -> u32 {
        SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(0)
    }

    /// A clock that shows local time, following the Mac's time zone and daylight saving.
    pub fn showing_local_time() -> Pl031 {
        Pl031 { local: true, ..Pl031::new() }
    }

    /// How far the Mac's time of day is ahead of UTC at `secs`, in seconds, wrapping when behind.
    fn zone(secs: u32) -> u32 {
        let time = secs as libc::time_t;
        // SAFETY: both point to memory of the right type, and the call fills the second.
        unsafe {
            let mut parts: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&time, &mut parts).is_null() {
                return 0;
            }
            parts.tm_gmtoff as u32
        }
    }

    /// What the clock counts from: the Mac's time, in the zone it shows.
    fn base(&self) -> u32 {
        let secs = Self::host_secs();
        if self.local {
            secs.wrapping_add(Self::zone(secs))
        } else {
            secs
        }
    }

    fn now(&self) -> u32 {
        self.frozen.unwrap_or_else(|| self.base().wrapping_add(self.offset))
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
        // A stopped clock stays stopped where it was. Last, so that a state saved before clocks could stop still reads.
        w.bool(self.frozen.is_some());
        w.u32(self.frozen.unwrap_or(0));
        Ok(())
    }

    fn restore(&mut self, r: &mut Reader) -> Result<(), String> {
        (self.offset, self.match_reg, self.imsc) = (r.u32()?, r.u32()?, r.u32()?);
        self.frozen = None;
        if !r.at_end() {
            let (stopped, at) = (r.bool()?, r.u32()?);
            self.frozen = stopped.then_some(at);
        }
        Ok(())
    }

    fn write(&mut self, off: u64, _size: usize, value: u64) {
        match off {
            MR => self.match_reg = value as u32,
            // A stopped clock that is set stays stopped, at the time it was set to.
            LR if self.frozen.is_some() => self.frozen = Some(value as u32),
            LR => self.offset = (value as u32).wrapping_sub(self.base()),
            IMSC => self.imsc = value as u32 & 1,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_is_pinned() {
        let mut clock = Pl031 { offset: 1, match_reg: 2, imsc: 3, local: false, frozen: Some(4) };
        let mut w = Writer::default();
        clock.save(&mut w).unwrap();
        crate::pci::saved::pinned("the clock", &w.0, (17, 0xff01_d552_9332_b7f8));
    }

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
    fn a_local_clock_is_as_far_from_utc_as_the_mac_is() {
        let (mut utc, mut local) = (Pl031::new(), Pl031::showing_local_time());
        let apart = (local.read(DR, 4) as u32).wrapping_sub(utc.read(DR, 4) as u32);
        let zone = Pl031::zone(Pl031::host_secs());
        assert!(apart.wrapping_sub(zone) <= 1);
        local.write(LR, 4, 1_000_000);
        assert!((1_000_000..=1_000_001).contains(&(local.read(DR, 4) as u32)));
    }

    const MARCH_2019: u32 = 1_551_432_600; // 2019-03-01T09:30:00Z

    #[test]
    fn a_clock_started_at_a_date_counts_on_from_it() {
        let mut r = Pl031::new().starting_at(MARCH_2019, false);
        let t = r.read(DR, 4) as u32;
        assert!((MARCH_2019..=MARCH_2019 + 1).contains(&t), "{t}");
        assert_eq!(r.read(LR, 4), r.read(DR, 4));
        std::thread::sleep(std::time::Duration::from_millis(1100));
        assert!(r.read(DR, 4) as u32 > MARCH_2019);
        // The guest may still set it.
        r.write(LR, 4, 2_000_000_000);
        assert!((2_000_000_000..=2_000_000_001).contains(&(r.read(DR, 4) as u32)));
    }

    #[test]
    fn a_frozen_clock_stays_at_its_date_and_where_it_is_set() {
        let mut r = Pl031::new().starting_at(MARCH_2019, true);
        assert_eq!(r.read(DR, 4) as u32, MARCH_2019);
        std::thread::sleep(std::time::Duration::from_millis(1100));
        assert_eq!(r.read(DR, 4) as u32, MARCH_2019);
        r.write(LR, 4, 1_000);
        assert_eq!(r.read(DR, 4), 1_000);
    }

    #[test]
    fn a_local_clock_started_at_a_date_shows_it_in_the_macs_zone() {
        let mut r = Pl031::showing_local_time().starting_at(MARCH_2019, true);
        assert_eq!(r.read(DR, 4) as u32, MARCH_2019.wrapping_add(Pl031::zone(MARCH_2019)));
        let mut running = Pl031::showing_local_time().starting_at(MARCH_2019, false);
        let shown = MARCH_2019.wrapping_add(Pl031::zone(MARCH_2019));
        assert!((running.read(DR, 4) as u32).wrapping_sub(shown) <= 1);
    }

    #[test]
    fn the_date_and_whether_it_is_frozen_last_through_a_suspend() {
        for frozen in [false, true] {
            let mut r = Pl031::new().starting_at(MARCH_2019, frozen);
            let mut w = Writer::default();
            r.save(&mut w).unwrap();
            // Resumed by a machine started without a date: the saved clock wins.
            let mut back = Pl031::new();
            let mut reader = Reader::new(&w.0);
            back.restore(&mut reader).unwrap();
            reader.finish().unwrap();
            let t = back.read(DR, 4) as u32;
            assert!((MARCH_2019..=MARCH_2019 + 1).contains(&t), "frozen {frozen}: {t}");
            assert_eq!(back.frozen.is_some(), frozen);
        }
    }

    /// The guest's own clock stands still while suspended; this one is what it can be set right by afterwards.
    #[test]
    fn a_resumed_clock_shows_the_time_it_is_now() {
        let mut w = Writer::default();
        let mut r = Pl031::new();
        let before = r.read(DR, 4) as u32;
        r.save(&mut w).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2100));
        let mut back = Pl031::new();
        back.restore(&mut Reader::new(&w.0)).unwrap();
        assert!(back.read(DR, 4) as u32 >= before + 2);
    }

    #[test]
    fn a_state_saved_before_clocks_could_stop_still_resumes() {
        let mut w = Writer::default();
        w.u32(1_000);
        w.u32(5);
        w.u32(1);
        let mut r = Pl031::new().starting_at(MARCH_2019, true);
        r.restore(&mut Reader::new(&w.0)).unwrap();
        assert_eq!((r.frozen, r.offset, r.match_reg, r.imsc), (None, 1_000, 5, 1));
    }

    #[test]
    fn identifies_as_pl031() {
        let mut r = Pl031::new();
        assert_eq!(r.read(0xfe0, 4), 0x31);
        assert_eq!(r.read(0xffc, 4), 0xb1);
    }

    #[test]
    fn survives_any_register() {
        let mut rng = crate::fuzz::Rng::new(31);
        for mut clock in [Pl031::new(), Pl031::showing_local_time(), Pl031::new().starting_at(MARCH_2019, true)] {
            for _ in 0..10_000 {
                let (offset, size) = (rng.below(0x1100), 1 << rng.below(4));
                if rng.below(2) == 0 {
                    clock.write(offset, size, rng.value());
                } else {
                    clock.read(offset, size);
                }
            }
        }
    }
}
