//! The CMOS clock and its memory, at two ports. So far it answers zero.

#[derive(Debug)]
pub struct Cmos {
    #[allow(dead_code)] // Until the clock is written.
    started: u64,
}

impl Cmos {
    /// `started` is the time of day at time 0, in seconds since 1970, UTC.
    pub fn new(started: u64) -> Cmos {
        Cmos { started }
    }

    /// Port 0 is the index and 1 the data. `now` is in nanoseconds.
    pub fn read(&mut self, _port: u8, _now: u64) -> u8 {
        0
    }

    pub fn write(&mut self, _port: u8, _value: u8, _now: u64) {}
}
