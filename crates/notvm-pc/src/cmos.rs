//! The MC146818 clock and its memory, at two ports: an index and the data behind it. The clock is
//! UTC, in BCD and 24-hour, with the century where PCs keep it. There is no alarm interrupt, and
//! setting the clock only changes how far it is from the machine's own time.

/// The bytes the index can name: ten of the clock, four registers and 114 of memory.
const SIZE: usize = 128;

const SECONDS: u8 = 0x00;
const MINUTES: u8 = 0x02;
const HOURS: u8 = 0x04;
const WEEKDAY: u8 = 0x06;
const DAY: u8 = 0x07;
const MONTH: u8 = 0x08;
const YEAR: u8 = 0x09;
const A: u8 = 0x0a;
const B: u8 = 0x0b;
const C: u8 = 0x0c;
const D: u8 = 0x0d;
const CENTURY: u8 = 0x32;

/// Register A: an update is in progress. The rest of it is kept as written.
const UIP: u8 = 0x80;
/// The divider for a 32768 Hz crystal and a rate of 1024 Hz.
const A_AT_START: u8 = 0x26;
/// Register B: the clock holds still to be set.
const SET: u8 = 0x80;
/// Register B: the interrupt enables and the square wave, kept but without effect.
const B_KEPT: u8 = SET | 0x79;
/// Register B: 24-hour. The bit for binary stays clear.
const HOUR_24: u8 = 0x02;
/// Register D: the battery has kept time and memory.
const VALID: u8 = 0x80;

/// How long before each second the data sheet has the update-in-progress bit set, in nanoseconds.
const UPDATE: u64 = 244_000;
const SECOND: u64 = 1_000_000_000;

#[derive(Debug)]
pub struct Cmos {
    started: u64,
    /// What was added by setting the clock, in seconds.
    offset: i64,
    index: u8,
    a: u8,
    b: u8,
    memory: [u8; SIZE],
    /// The clock's registers as they stood when it was held to be set.
    held: Option<Time>,
}

/// The clock's registers as numbers, not yet BCD.
#[derive(Clone, Copy, Debug)]
struct Time {
    second: i64,
    minute: i64,
    hour: i64,
    day: i64,
    month: i64,
    year: i64,
}

impl Cmos {
    /// `started` is the time of day at time 0, in seconds since 1970, UTC.
    pub fn new(started: u64) -> Cmos {
        Cmos { started, offset: 0, index: 0, a: A_AT_START, b: HOUR_24, memory: [0; SIZE], held: None }
    }

    /// Port 0 is the index and 1 the data. `now` is in nanoseconds.
    pub fn read(&mut self, port: u8, now: u64) -> u8 {
        // The index cannot be read back.
        if port & 1 == 0 {
            return 0xff;
        }
        match self.index {
            SECONDS | MINUTES | HOURS | DAY | MONTH | YEAR | CENTURY => {
                let time = self.held.unwrap_or_else(|| Time::from(self.seconds(now)));
                bcd(match self.index {
                    SECONDS => time.second,
                    MINUTES => time.minute,
                    HOURS => time.hour,
                    DAY => time.day,
                    MONTH => time.month,
                    YEAR => time.year.rem_euclid(100),
                    _ => time.year.div_euclid(100).rem_euclid(100),
                })
            }
            // 1 is Sunday, and 1 January 1970 was a Thursday.
            WEEKDAY => {
                let seconds = self.held.map_or_else(|| self.seconds(now), Time::seconds);
                bcd((seconds.div_euclid(86400) + 4).rem_euclid(7) + 1)
            }
            A => {
                let updating = self.held.is_none() && now % SECOND >= SECOND - UPDATE;
                self.a | if updating { UIP } else { 0 }
            }
            B => self.b,
            C => 0,
            D => VALID,
            at => self.memory[usize::from(at)],
        }
    }

    pub fn write(&mut self, port: u8, value: u8, now: u64) {
        // The index's top bit is the PC's switch for NMI, which nothing here raises.
        if port & 1 == 0 {
            self.index = value & 0x7f;
            return;
        }
        match self.index {
            SECONDS | MINUTES | HOURS | DAY | MONTH | YEAR | CENTURY => {
                let mut time = self.held.unwrap_or_else(|| Time::from(self.seconds(now)));
                let value = binary(value);
                match self.index {
                    SECONDS => time.second = value,
                    MINUTES => time.minute = value,
                    HOURS => time.hour = value,
                    DAY => time.day = value,
                    MONTH => time.month = value,
                    YEAR => time.year = time.year.div_euclid(100) * 100 + value,
                    _ => time.year = value * 100 + time.year.rem_euclid(100),
                }
                match &mut self.held {
                    Some(held) => *held = time,
                    None => self.set(time, now),
                }
            }
            // The weekday follows from the date.
            WEEKDAY => {}
            A => self.a = value & !UIP,
            B => {
                if value & SET != 0 && self.held.is_none() {
                    self.held = Some(Time::from(self.seconds(now)));
                } else if value & SET == 0 {
                    if let Some(time) = self.held.take() {
                        self.set(time, now);
                    }
                }
                self.b = value & B_KEPT | HOUR_24;
            }
            C | D => {}
            at => self.memory[usize::from(at)] = value,
        }
    }

    /// The clock at `now`, in seconds since 1970.
    fn seconds(&self, now: u64) -> i64 {
        let since = i64::try_from(self.started.saturating_add(now / SECOND)).unwrap_or(i64::MAX);
        since.saturating_add(self.offset)
    }

    fn set(&mut self, time: Time, now: u64) {
        self.offset = self.offset.saturating_add(time.seconds() - self.seconds(now));
    }
}

impl Time {
    fn from(seconds: i64) -> Time {
        let (days, left) = (seconds.div_euclid(86400), seconds.rem_euclid(86400));
        // Count from 1 March 2000, so that a leap day ends a year and 400 years repeat.
        let days = days - 11017;
        let (era, day) = (days.div_euclid(146_097), days.rem_euclid(146_097));
        let year = (day - day / 1460 + day / 36524 - day / 146_096) / 365;
        let day = day - (365 * year + year / 4 - year / 100);
        // Months from March: 31, 30, 31, 30, 31 days and again.
        let month = (5 * day + 2) / 153;
        let day = day - (153 * month + 2) / 5 + 1;
        let year = 2000 + era * 400 + year + i64::from(month >= 10);
        let month = if month < 10 { month + 3 } else { month - 9 };
        Time { second: left % 60, minute: left / 60 % 60, hour: left / 3600, day, month, year }
    }

    /// The other way round. A day or an hour beyond its end runs on into the next.
    fn seconds(self) -> i64 {
        let month = self.month.clamp(1, 12);
        let (year, month) = if month > 2 { (self.year - 2000, month - 3) } else { (self.year - 2001, month + 9) };
        let (era, year) = (year.div_euclid(400), year.rem_euclid(400));
        let day = (153 * month + 2) / 5 + self.day - 1;
        let days = era * 146_097 + 365 * year + year / 4 - year / 100 + day + 11017;
        days * 86400 + self.hour * 3600 + self.minute * 60 + self.second
    }
}

fn bcd(value: i64) -> u8 {
    (((value / 10) << 4) | (value % 10)) as u8
}

fn binary(value: u8) -> i64 {
    i64::from(value >> 4) * 10 + i64::from(value & 0x0f)
}
