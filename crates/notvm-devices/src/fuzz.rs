//! Help for tests that throw random input at the devices. A device must put up with anything its guest does: in a
//! release build a panic ends the VM.
use notvm_core::mem::GuestRam;
use std::sync::{Arc, Mutex, Once};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

pub const BASE: u64 = 0x4000_0000;
pub const SIZE: usize = 1 << 18;

/// A small repeatable random number generator (xorshift).
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    /// A value of the kind that breaks things, or one that leads somewhere.
    pub fn value(&mut self) -> u64 {
        match self.below(10) {
            0 => 0,
            1 => self.below(4),
            2 => self.below(256),
            3 => u64::MAX - self.below(64),
            4 => u32::MAX as u64 - self.below(64),
            5 => BASE + SIZE as u64 - self.below(80),
            6..=8 => BASE + (self.below(SIZE as u64) & !15),
            _ => self.next(),
        }
    }

    pub fn bytes(&mut self, n: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(n + 8);
        while out.len() < n {
            out.extend_from_slice(&self.value().to_le_bytes());
        }
        out.truncate(n);
        out
    }

    /// Guest memory full of such values, so that rings and lists point somewhere.
    pub fn ram(&mut self) -> Arc<GuestRam> {
        let ram = Arc::new(GuestRam::new(BASE, SIZE));
        ram.write(BASE, &self.bytes(SIZE));
        ram
    }
}

/// A round that takes longer than this is a hang, and ends the run.
const HANG: Duration = Duration::from_secs(60);

/// The seed each thread is working on, and since when, for the watchdog and the panic hook to name.
static CURRENT: Mutex<Vec<(ThreadId, &'static str, u64, Instant)>> = Mutex::new(Vec::new());

fn mark(name: &'static str, seed: Option<u64>) {
    let me = std::thread::current().id();
    let mut current = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    current.retain(|e| e.0 != me);
    if let Some(seed) = seed {
        current.push((me, name, seed, Instant::now()));
    }
}

fn watch() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let me = std::thread::current().id();
            let current = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(e) = current.iter().find(|e| e.0 == me) {
                eprintln!("fuzz: {} panicked on seed {} (NOTVM_FUZZ_SEED={} runs only that one)", e.1, e.2, e.2);
            }
            drop(current);
            previous(info);
        }));
        std::thread::spawn(|| loop {
            std::thread::sleep(Duration::from_secs(2));
            let current = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(e) = current.iter().find(|e| e.3.elapsed() > HANG) {
                // Straight to the terminal: the test harness keeps what a test prints, and this ends it.
                let said = format!(
                    "fuzz: {} HUNG on seed {} for over {HANG:?} (NOTVM_FUZZ_SEED={} runs only that one)\n",
                    e.1, e.2, e.2
                );
                // SAFETY: the pointer and length are those of `said`.
                unsafe { libc::write(2, said.as_ptr().cast(), said.len()) };
                std::process::abort();
            }
        });
    });
}

/// The seeds a randomized test tries: `always` of them, which is what `cargo test` runs, and then, if
/// `NOTVM_FUZZ_SECONDS` says so, more of them until that many seconds have gone by (for a longer run:
/// `NOTVM_FUZZ_SECONDS=30 cargo test --release -p notvm-devices <test>`). `NOTVM_FUZZ_SEED=n` runs just seed `n`, to
/// go over a failure again. While a seed is being tried a panic names it, and one that takes over a minute is a hang,
/// which names it and aborts.
pub fn seeds(name: &'static str, always: u64) -> Seeds {
    watch();
    let var = |key: &str| std::env::var(key).ok().and_then(|v| v.parse::<u64>().ok());
    let only = var("NOTVM_FUZZ_SEED");
    let more = var("NOTVM_FUZZ_SECONDS").filter(|_| only.is_none()).map(|s| Instant::now() + Duration::from_secs(s));
    Seeds {
        name,
        first: only.unwrap_or(0),
        next: only.unwrap_or(0),
        end: only.map_or(always, |n| n + 1),
        deadline: more,
    }
}

pub struct Seeds {
    name: &'static str,
    first: u64,
    next: u64,
    end: u64,
    deadline: Option<Instant>,
}

impl Iterator for Seeds {
    type Item = u64;

    fn next(&mut self) -> Option<u64> {
        if self.next >= self.end && self.deadline.is_none_or(|d| Instant::now() >= d) {
            mark(self.name, None);
            return None;
        }
        let seed = self.next;
        self.next += 1;
        mark(self.name, Some(seed));
        Some(seed)
    }
}

impl Drop for Seeds {
    fn drop(&mut self) {
        mark(self.name, None);
        // Said for a longer run, to know how much was tried.
        if self.deadline.is_some() {
            eprintln!("fuzz: {}: {} seeds tried", self.name, self.next - self.first);
        }
    }
}

impl Rng {
    /// Between 1 and `most` bytes of such values.
    pub fn blob(&mut self, most: u64) -> Vec<u8> {
        let n = 1 + self.below(most) as usize;
        self.bytes(n)
    }

    /// Change a few bytes of `bytes`: values that break things, mostly at the front, where headers and tables are.
    pub fn damage(&mut self, bytes: &mut Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        for _ in 0..1 + self.below(6) {
            let len = bytes.len() as u64;
            let at = match self.below(5) {
                0 => self.below(len),
                1 => len.saturating_sub(1 + self.below(2048)),
                2 => self.below(128.min(len)),
                3 => self.below(1024.min(len)),
                _ => self.below(16384.min(len)),
            } as usize;
            let value = self.value().to_le_bytes();
            let n = (1 << self.below(4)).min(bytes.len() - at);
            bytes[at..at + n].copy_from_slice(&value[..n]);
        }
        match self.below(12) {
            0 => bytes.truncate(self.below(bytes.len() as u64) as usize),
            1 => {
                let n = self.below(600) as usize;
                bytes.extend(self.bytes(n));
            }
            _ => {}
        }
    }
}
