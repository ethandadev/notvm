//! Dates and times of day, as seconds since 1970 in UTC, for a machine started at a date of the user's choosing.
//!
//! Only the proleptic Gregorian calendar, and no leap seconds, as RFC 3339 and every clock a guest reads have it.

/// Days from 1970-01-01 to `year-month-day` (Howard Hinnant's `days_from_civil`).
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (month as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The date `days` after 1970-01-01, as (year, month, day).
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { yoe + era * 400 + 1 } else { yoe + era * 400 }, month, day)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The earliest and latest moments a machine can be started at: the hardware clock counts seconds since 1970 in 32
/// bits, so it ends early in 2106.
pub const EARLIEST: i64 = 0;
pub const LATEST: i64 = u32::MAX as i64;

/// An RFC 3339 date and time (`2019-03-01T09:30:00Z`, `2019-03-01T09:30:00+01:00`, fractions of a second ignored), or
/// a date alone (`2019-03-01`, midnight UTC), as seconds since 1970 in UTC. A space may stand for the `T`.
pub fn parse_rfc3339(text: &str) -> Result<i64, String> {
    let bad = || format!("{text:?} is not a date such as 2019-03-01 or 2019-03-01T09:30:00Z");
    let text = text.trim();
    let (date, time) = match text.find(['T', 't', ' ']) {
        Some(at) => (&text[..at], Some(&text[at + 1..])),
        None => (text, None),
    };
    let number = |s: &str, digits: usize| -> Result<i64, String> {
        if s.len() == digits && s.bytes().all(|b| b.is_ascii_digit()) {
            Ok(s.parse().unwrap())
        } else {
            Err(bad())
        }
    };
    let parts: Vec<&str> = date.split('-').collect();
    let [y, m, d] = parts[..] else { return Err(bad()) };
    let (year, month, day) = (number(y, 4)?, number(m, 2)? as u32, number(d, 2)? as u32);
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return Err(format!("{text:?}: there is no such day"));
    }
    let mut secs = days_from_civil(year, month, day) * 86_400;
    if let Some(time) = time {
        // What is east of UTC is subtracted to give UTC.
        let (clock, zone) = if let Some(rest) = time.strip_suffix(['Z', 'z']) {
            (rest, 0)
        } else if let Some(at) = time.rfind(['+', '-']) {
            let (sign, off) = (&time[at..at + 1], &time[at + 1..]);
            let [h, m] = off.split(':').collect::<Vec<_>>()[..] else { return Err(bad()) };
            let (h, m) = (number(h, 2)?, number(m, 2)?);
            if h > 23 || m > 59 {
                return Err(bad());
            }
            (&time[..at], if sign == "+" { 1 } else { -1 } * (h * 3600 + m * 60))
        } else {
            return Err(format!("{text:?}: say which time zone, with Z for UTC or an offset such as +01:00"));
        };
        let clock = clock.split_once('.').map_or(clock, |(whole, fraction)| {
            if fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) {
                ""
            } else {
                whole
            }
        });
        let [h, m, s] = clock.split(':').collect::<Vec<_>>()[..] else { return Err(bad()) };
        let (h, m, s) = (number(h, 2)?, number(m, 2)?, number(s, 2)?);
        // 60 is a leap second, which no clock here can show: it is the first second of the next minute.
        if h > 23 || m > 59 || s > 60 {
            return Err(bad());
        }
        secs += h * 3600 + m * 60 + s - zone;
    }
    if !(EARLIEST..=LATEST).contains(&secs) {
        return Err(format!("{text:?}: the machine's clock goes from 1970 to February 2106"));
    }
    Ok(secs)
}

/// `secs` as RFC 3339 in UTC, to the second.
pub fn format_rfc3339(secs: i64) -> String {
    let (year, month, day) = civil_from_days(secs.div_euclid(86_400));
    let t = secs.rem_euclid(86_400);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", t / 3600, t / 60 % 60, t % 60)
}

/// A firmware release date as SMBIOS writes it, `MM/DD/YYYY`, as days since 1970.
pub fn parse_smbios(text: &str) -> Option<i64> {
    let parts: Vec<&str> = text.split('/').collect();
    let [m, d, y] = parts[..] else { return None };
    let (month, day, year) = (m.parse::<u32>().ok()?, d.parse::<u32>().ok()?, y.parse::<i64>().ok()?);
    ((1..=12).contains(&month) && (1..=days_in_month(year, month)).contains(&day) && y.len() == 4)
        .then(|| days_from_civil(year, month, day))
}

/// `days` since 1970 as SMBIOS writes a date, `MM/DD/YYYY`.
pub fn format_smbios(days: i64) -> String {
    let (year, month, day) = civil_from_days(days);
    format!("{month:02}/{day:02}/{year:04}")
}

/// The firmware release date a machine whose clock starts at `secs` can have: `bios_date` itself if that is a while
/// before, else one some months before, as no firmware is released after the day the machine is started on. None if
/// `bios_date` is already early enough (or is not a date at all, which is left as it is).
pub fn firmware_date_before(bios_date: &str, secs: i64) -> Option<String> {
    /// How long before the clock's date a firmware made to look older is released.
    const BEFORE_DAYS: i64 = 133;
    let released = parse_smbios(bios_date)?;
    let today = secs.div_euclid(86_400);
    (released > today - 30).then(|| format_smbios((today - BEFORE_DAYS).max(0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_and_dates_go_both_ways() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(days_from_civil(1969, 12, 31), -1);
        for days in (-800_000..800_000).step_by(97) {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days, "{y}-{m}-{d}");
            assert!((1..=12).contains(&m) && d >= 1 && d <= days_in_month(y, m));
        }
    }

    #[test]
    fn leap_years_are_those_of_the_gregorian_calendar() {
        assert_eq!(days_in_month(2000, 2), 29);
        assert_eq!(days_in_month(1900, 2), 28);
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2023, 2), 28);
        assert!(parse_rfc3339("2023-02-29").is_err());
        assert_eq!(parse_rfc3339("2024-02-29").unwrap() + 86_400, parse_rfc3339("2024-03-01").unwrap());
    }

    #[test]
    fn rfc3339_is_read_in_its_usual_forms() {
        assert_eq!(parse_rfc3339("1970-01-01T00:00:00Z"), Ok(0));
        assert_eq!(parse_rfc3339("2019-03-01"), Ok(1_551_398_400));
        assert_eq!(parse_rfc3339("2019-03-01T09:30:00Z"), Ok(1_551_432_600));
        assert_eq!(parse_rfc3339("2019-03-01t09:30:00z"), Ok(1_551_432_600));
        assert_eq!(parse_rfc3339("2019-03-01 09:30:00Z"), Ok(1_551_432_600));
        assert_eq!(parse_rfc3339("2019-03-01T09:30:00.250Z"), Ok(1_551_432_600));
        // East of UTC is earlier in UTC; west is later.
        assert_eq!(parse_rfc3339("2019-03-01T10:30:00+01:00"), Ok(1_551_432_600));
        assert_eq!(parse_rfc3339("2019-03-01T04:00:00-05:30"), Ok(1_551_432_600));
        assert_eq!(parse_rfc3339("2106-02-07T06:28:15Z"), Ok(u32::MAX as i64));
    }

    #[test]
    fn what_is_no_date_is_refused_and_says_so() {
        for bad in [
            "",
            "yesterday",
            "2019-3-1",
            "19-03-01",
            "2019-13-01",
            "2019-04-31",
            "2019-03-01T09:30Z",
            "2019-03-01T09:30:00",
            "2019-03-01T24:00:00Z",
            "2019-03-01T09:30:00+1:00",
            "2019-03-01T09:30:00.Z",
            "1969-12-31T23:59:59Z",
            "2106-02-07T06:28:16Z",
            "2019-03-01T09:30:00+01:00:00",
        ] {
            let said = parse_rfc3339(bad).expect_err(bad);
            assert!(said.contains(&format!("{:?}", bad.trim())), "{bad}: {said}");
        }
    }

    #[test]
    fn what_is_written_is_read_back() {
        for secs in [0, 1_551_432_600, 951_782_400, u32::MAX as i64] {
            assert_eq!(parse_rfc3339(&format_rfc3339(secs)), Ok(secs));
        }
        assert_eq!(format_rfc3339(1_551_432_600), "2019-03-01T09:30:00Z");
    }

    #[test]
    fn smbios_dates_are_month_day_year() {
        assert_eq!(parse_smbios("09/12/2025"), Some(days_from_civil(2025, 9, 12)));
        assert_eq!(format_smbios(days_from_civil(2025, 9, 12)), "09/12/2025");
        assert_eq!(parse_smbios("02/30/2025"), None);
        assert_eq!(parse_smbios("2025-09-12"), None);
        assert_eq!(parse_smbios("9/12/25"), None);
    }

    #[test]
    fn no_firmware_is_released_after_the_machine_starts() {
        let early = parse_rfc3339("2019-03-01T09:30:00Z").unwrap();
        let moved = firmware_date_before("09/12/2025", early).unwrap();
        let released = parse_smbios(&moved).unwrap();
        let today = early / 86_400;
        assert!(released < today - 30 && released > today - 365, "{moved}");
        // A firmware well before the date stays as it was, and so does what is not a date.
        assert_eq!(firmware_date_before("09/12/2025", parse_rfc3339("2027-01-01").unwrap()), None);
        assert_eq!(firmware_date_before("N/A", early), None);
        // Nor before 1970.
        assert_eq!(firmware_date_before("09/12/2025", 0).as_deref(), Some("01/01/1970"));
    }
}
