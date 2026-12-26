//! What a heavy draw of the bench costs from the guest's bytes to Metal: decoding, checking and
//! encoding, without the submit. Beside it the same frame into the fake GPU.
//!
//! `cargo run --release -p notvm-venus-driver --example heavy`

#![cfg(target_os = "macos")]

#[path = "../tests/common/mod.rs"]
mod common;

use std::time::Instant;

use common::*;
use notvm_mtl::fake::Fake;
use notvm_mtl::metal::Metal;
use notvm_mtl::Gpu;
use notvm_venus_driver::CoreDriver;

const DRAWS: u32 = 10_000;
/// Frames before the timed ones, and timed ones.
const WARM: usize = 20;
const LOOPS: usize = 200;

/// The median of the recording of a frame, in nanoseconds a draw.
fn measure<G: Gpu + 'static>(open: fn() -> notvm_mtl::Result<G>) -> Option<(f64, f64, usize)> {
    open().ok()?;
    let mut guest = Guest::new(CoreDriver::new(Box::new(open)));
    guest.must(&setup());
    let steps = frame(Row::Draws(DRAWS));
    let bytes = encode(&steps);
    let replies = rewind();
    let mut times = Vec::with_capacity(LOOPS);
    for i in 0..WARM + LOOPS {
        guest.context.submit(&replies).expect("a reply stream");
        let start = Instant::now();
        guest.context.submit(&bytes).expect("the frame");
        if i >= WARM {
            times.push(start.elapsed().as_secs_f64());
        }
        // The frame has to end well, and a buffer for one submit is used once.
        guest.finish();
    }
    times.sort_by(f64::total_cmp);
    let each = |seconds: f64| seconds * 1e9 / f64::from(DRAWS);
    Some((each(times[LOOPS / 2]), each(times[0]), bytes.len() / DRAWS as usize))
}

fn main() {
    let fake = || Ok::<_, notvm_mtl::Error>(Fake::new());
    for (name, measured) in [("Metal", measure(Metal::new)), ("the fake GPU", measure(fake))] {
        match measured {
            Some((median, least, bytes)) => {
                println!("{name}: {median:.0} ns a heavy draw (least {least:.0}), {bytes} bytes of stream a draw");
            }
            None => println!("{name}: no GPU here"),
        }
    }
}
