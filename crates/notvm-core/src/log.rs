//! The debug log: extra lines about what a machine was asked to do, for finding faults. Off unless `--verbose`,
//! `NOTVM_LOG=debug` or `notvm ctl <disk> log debug` turns it on.
//!
//! A line reads `[notvm] debug 12:34:56.789 net: DHCP: answered`. It never starts as the lines do that the app looks
//! for in a log (`notvm: ` and the crash notice). A log is meant to go with a bug report, so never put in one: paths,
//! file names, titles, option values, what was copied or typed, keys, addresses, host names, or anything carried for
//! the guest.

use std::fmt;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static DEBUG: AtomicBool = AtomicBool::new(false);

/// Whether the value of `NOTVM_LOG` asks for the debug log.
pub fn wanted(level: Option<&str>) -> bool {
    level == Some("debug")
}

pub fn set_debug(on: bool) {
    DEBUG.store(on, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    DEBUG.load(Ordering::Relaxed)
}

/// The line for a message about `area`. It stays one line whatever the message holds.
pub fn line(area: &str, message: fmt::Arguments) -> String {
    let message = message.to_string().replace(['\n', '\r'], " ");
    format!("[notvm] debug {} {area}: {message}\n", clock())
}

/// Write a line. [`debug!`](crate::debug!) asks first whether it is wanted.
pub fn write(area: &str, message: fmt::Arguments) {
    // In one write, so that the lines of two threads do not mix. A log that cannot be written stops nothing.
    let _ = std::io::stderr().write_all(line(area, message).as_bytes());
}

/// The local time of day, to the millisecond.
fn clock() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = now.as_secs() as libc::time_t;
    // SAFETY: all zeros is a `tm`, and localtime_r writes no more than that.
    let parts = unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        libc::localtime_r(&seconds, &mut parts);
        parts
    };
    format!("{:02}:{:02}:{:02}.{:03}", parts.tm_hour, parts.tm_min, parts.tm_sec, now.subsec_millis())
}

/// Whether a line wanted at most `limit` times from one place is still to be written: `Some(true)` for the line,
/// `Some(false)` once for saying that no more are shown, then `None`.
// Rust 1.100 renamed it to `try_update`, which older toolchains do not have.
#[allow(deprecated)]
fn admit(count: &AtomicU32, limit: u32) -> Option<bool> {
    let counted = count.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| (n <= limit).then(|| n + 1));
    counted.ok().map(|n| n < limit)
}

/// What [`debug_limited!`](crate::debug_limited!) does with a line, counting in `count`.
pub fn write_limited(count: &AtomicU32, limit: u32, area: &str, message: fmt::Arguments) {
    match admit(count, limit) {
        Some(true) => write(area, message),
        Some(false) => write(area, format_args!("(more like this not shown)")),
        None => {}
    }
}

/// A line in the debug log: `debug!("machine", "paused")`. The arguments are not looked at while the log is off.
#[macro_export]
macro_rules! debug {
    ($area:expr, $($message:tt)+) => {
        if $crate::log::enabled() {
            $crate::log::write($area, ::std::format_args!($($message)+));
        }
    };
}

/// [`debug!`] for what a guest can bring about as often as it likes: `limit` lines from one place, then one line
/// saying that no more are shown.
#[macro_export]
macro_rules! debug_limited {
    ($limit:expr, $area:expr, $($message:tt)+) => {
        if $crate::log::enabled() {
            static COUNT: ::std::sync::atomic::AtomicU32 = ::std::sync::atomic::AtomicU32::new(0);
            $crate::log::write_limited(&COUNT, $limit, $area, ::std::format_args!($($message)+));
        }
    };
}

// The switch is one for the whole process: no test here turns it on.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_word_debug_asks_for_it() {
        assert!(wanted(Some("debug")));
        for other in [None, Some(""), Some("DEBUG"), Some("1"), Some("trace")] {
            assert!(!wanted(other), "{other:?}");
        }
    }

    #[test]
    fn a_line_says_when_and_about_what_and_is_taken_for_nothing_else() {
        let line = line("net", format_args!("no TCP connection\nto port {}", 80));
        assert!(line.starts_with("[notvm] debug "), "{line}");
        assert!(line.ends_with(" net: no TCP connection to port 80\n"), "{line}");
        assert_eq!(line.matches('\n').count(), 1);
        assert!(!line.starts_with("notvm: ") && !line.starts_with(crate::crash::NOTICE));
        // HH:MM:SS.mmm
        let time = line.split(' ').nth(2).unwrap();
        let shape: String = time.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect();
        assert_eq!(shape, "00:00:00.000");
    }

    #[test]
    fn nothing_is_worked_out_while_it_is_off() {
        assert!(!enabled());
        let mut looked = 0;
        crate::debug!("test", "{}", {
            looked += 1;
            looked
        });
        crate::debug_limited!(3, "test", "{}", {
            looked += 1;
            looked
        });
        assert_eq!(looked, 0);
    }

    #[test]
    fn a_limited_line_stops_at_its_limit_and_says_so_once() {
        let count = AtomicU32::new(0);
        let admitted: Vec<_> = (0..6).map(|_| admit(&count, 3)).collect();
        assert_eq!(admitted, [Some(true), Some(true), Some(true), Some(false), None, None]);
    }
}
