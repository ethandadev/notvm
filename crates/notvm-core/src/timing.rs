//! Optional boot-phase timestamps (enable with `--timings`).
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

static START: OnceLock<Instant> = OnceLock::new();
static ENABLED: AtomicBool = AtomicBool::new(false);
static FIRST_RUN: AtomicBool = AtomicBool::new(false);
static FIRST_OUT: AtomicBool = AtomicBool::new(false);

pub fn init(enabled: bool) {
    START.get_or_init(Instant::now);
    ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn mark(name: &str) {
    if ENABLED.load(Ordering::Relaxed) {
        if let Some(s) = START.get() {
            eprintln!("[timing] +{:>8.2} ms  {name}", s.elapsed().as_secs_f64() * 1000.0);
        }
    }
}

/// Mark `name` only the first time `which` is called (cheap atomic check on hot paths).
pub fn mark_first_run() {
    if ENABLED.load(Ordering::Relaxed) && !FIRST_RUN.swap(true, Ordering::Relaxed) {
        mark("first vCPU run");
    }
}

pub fn mark_first_output() {
    if ENABLED.load(Ordering::Relaxed) && !FIRST_OUT.swap(true, Ordering::Relaxed) {
        mark("first guest console byte");
    }
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}
