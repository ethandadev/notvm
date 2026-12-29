//! A speed limit on one direction of the network, and the limits the Mac itself sets.
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Let the process hold more files open than the 256 a Mac starts it with. The guest decides how many connections the
/// NAT has open, each of them two or three files here, and the disks and the window open theirs under the same limit;
/// and a path being walked in a shared folder holds one for every folder on the way.
pub fn raise_file_limit() {
    let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: `limit` is writable, then readable.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) == 0 {
            limit.rlim_cur = limit.rlim_cur.max(limit.rlim_max.min(10240));
            libc::setrlimit(libc::RLIMIT_NOFILE, &limit);
        }
    }
}

/// How long to wait before a connection is taken again when one could not be.
const TAKE_AGAIN: Duration = Duration::from_millis(100);

/// The connections that `incoming` gives. With no file left to take one, it fails at once each time it is asked, for as
/// long as the connection waits, so the thread rests between.
pub fn accepted<T>(incoming: impl Iterator<Item = std::io::Result<T>>) -> impl Iterator<Item = T> {
    incoming.filter_map(|taken| taken.inspect_err(|_| std::thread::sleep(TAKE_AGAIN)).ok())
}

/// How far ahead of its speed a direction may run, so that short bursts are not held back.
const BURST: Duration = Duration::from_millis(50);

pub struct Limit {
    bytes_per_second: f64,
    /// When the line will have carried everything it has taken.
    free: Mutex<Instant>,
}

impl Limit {
    pub fn new(megabits_per_second: u32) -> Limit {
        Limit { bytes_per_second: megabits_per_second.max(1) as f64 * 125_000.0, free: Mutex::new(Instant::now()) }
    }

    fn time(&self, bytes: usize) -> Duration {
        Duration::from_secs_f64(bytes as f64 / self.bytes_per_second)
    }

    /// Take `bytes` for the line, and say how long to wait before sending them.
    pub fn reserve(&self, bytes: usize, now: Instant) -> Duration {
        let mut free = self.free.lock().unwrap();
        *free = (*free).max(now) + self.time(bytes);
        free.saturating_duration_since(now).saturating_sub(BURST)
    }

    /// Wait for the line to have room for `bytes`: for a sender that can be made to wait.
    pub fn pace(&self, bytes: usize) {
        std::thread::sleep(self.reserve(bytes, Instant::now()));
    }

    /// Take `bytes` if the line has room now; datagrams that do not fit are dropped, as at a real slow line.
    pub fn admit(&self, bytes: usize, now: Instant) -> bool {
        let mut free = self.free.lock().unwrap();
        let start = (*free).max(now);
        if start.saturating_duration_since(now) > BURST {
            return false;
        }
        *free = start + self.time(bytes);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connection_that_cannot_be_taken_is_not_asked_for_without_a_pause() {
        let started = Instant::now();
        let failing = || Err(std::io::Error::from_raw_os_error(libc::EMFILE));
        let taken = accepted([failing(), failing(), Ok(7)].into_iter()).next();
        assert_eq!(taken, Some(7));
        assert!(started.elapsed() >= TAKE_AGAIN * 2);
    }

    #[test]
    fn waits_as_long_as_the_bytes_take() {
        let limit = Limit::new(8);
        let now = Instant::now() + Duration::from_secs(1);
        // Eight megabits a second is a megabyte a second: the first 50 ms of it go at once.
        assert_eq!(limit.reserve(50_000, now), Duration::ZERO);
        assert_eq!(limit.reserve(1_000_000, now), Duration::from_secs(1));
    }

    #[test]
    fn refuses_what_is_over_the_speed() {
        let limit = Limit::new(8);
        let now = Instant::now() + Duration::from_secs(1);
        assert!(limit.admit(60_000, now));
        assert!(!limit.admit(1_000, now));
        assert!(limit.admit(1_000, now + Duration::from_millis(20)));
    }
}
