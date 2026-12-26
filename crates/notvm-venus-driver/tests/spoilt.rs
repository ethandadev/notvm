//! The bench's stream, spoilt at random, through the decoder, the driver and the core. It may end
//! in an error at any place; it must not end in a panic, and on Metal not in an abort.
//!
//! Seeded: `SPOILT_SEED` chooses the first case and `SPOILT_SECONDS` how long to go on.

mod common;

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use notvm_mtl::fake::Fake;
use notvm_mtl::Gpu;
use notvm_venus::codec::Writer;
use notvm_venus::command::GENERATE_REPLY;
use notvm_venus::memory::Plain;
use notvm_venus::Context;
use notvm_venus_driver::CoreDriver;

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        // xorshift64*.
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit.max(1) as u64) as usize
    }
}

/// Each command's bytes, so that whole commands can be left out, repeated and moved.
fn commands(steps: &[Step]) -> Vec<Vec<u8>> {
    steps
        .iter()
        .map(|step| {
            let mut w = Writer::default();
            w.u32(step.command.number());
            w.u32(if step.reply { GENERATE_REPLY } else { 0 });
            step.command.write(&mut w);
            w.bytes
        })
        .collect()
}

fn word(bytes: &[u8], at: usize) -> u64 {
    bytes.get(at..at + 8).map_or(0, |word| u64::from_le_bytes(word.try_into().expect("8 bytes")))
}

/// Changes one command. Most changes keep the stream readable, so that they reach the driver.
fn spoil(random: &mut Random, command: &mut [u8]) {
    let len = command.len();
    if len <= 8 {
        return;
    }
    match random.below(8) {
        // Another object in the place of one: of another kind, gone, or not yet made.
        0..=2 => {
            let ids: Vec<usize> =
                (8..len - 7).step_by(4).filter(|&at| (0x10..0x2a).contains(&word(command, at))).collect();
            if let Some(&at) = ids.get(random.below(ids.len())) {
                let other = match random.below(8) {
                    0 => 0,
                    1 => random.next(),
                    _ => 0x10 + random.below(0x1a) as u64,
                };
                command[at..at + 8].copy_from_slice(&other.to_le_bytes());
            }
        }
        // A number, an enum or a set of flags.
        3..=5 => {
            let at = 8 + random.below(len - 8) / 4 * 4;
            let small = random.below(20) as u32;
            let values =
                [small, 1 << random.below(32), u32::MAX - small, 0x7fff_ffff, 1280 * small, random.next() as u32];
            if let Some(place) = command.get_mut(at..at + 4) {
                place.copy_from_slice(&values[random.below(values.len())].to_le_bytes());
            }
        }
        6 => {
            let at = random.below(len);
            command[at] ^= 1 << random.below(8);
        }
        _ => {
            let at = 8 + random.below(len - 8);
            command[at] = random.next() as u8;
        }
    }
}

/// Spoils a list of commands a few times.
fn spoil_all(random: &mut Random, list: &mut Vec<Vec<u8>>) {
    for _ in 0..1 + random.below(3) {
        let at = random.below(list.len());
        match random.below(10) {
            0 => {
                list.remove(at);
            }
            1 => {
                let again = list[at].clone();
                let to = random.below(list.len());
                list.insert(to, again);
            }
            2 => {
                let other = random.below(list.len());
                list.swap(at, other);
            }
            _ => spoil(random, &mut list[at]),
        }
        if list.is_empty() {
            return;
        }
    }
}

/// How far the cases got: the streams that were taken whole.
#[derive(Default)]
struct Count {
    cases: u64,
    taken: u64,
}

/// One guest: the whole of a frame, with some of its parts spoilt.
fn case<G: Gpu + 'static>(seed: u64, open: fn() -> notvm_mtl::Result<G>, frames: bool, count: &mut Count) {
    let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let submit = || {
        let wait = notvm_venus::generated::Command::QueueWaitIdle(Box::new(notvm_venus::generated::QueueWaitIdle {
            queue: QUEUE,
        }));
        vec![common::submit(), Step { command: wait, reply: true }]
    };
    let mut parts = vec![commands(&setup()), commands(&frame(Row::Draws(12))), commands(&submit()), commands(&copy())];
    parts.push(commands(&submit()));
    // Objects destroyed while others still use them.
    parts.push(commands(&destroys(&mut random)));
    parts.push(commands(&frame(Row::Draws(3))));
    parts.push(commands(&submit()));
    let spoilt = 1 + random.below(3);
    for _ in 0..spoilt {
        // On a real GPU the draws stay as they are: a spoilt count could keep it busy for long.
        let which = if frames { random.below(parts.len()) } else { [0, 3, 5][random.below(3)] };
        if !parts[which].is_empty() {
            spoil_all(&mut random, &mut parts[which]);
        }
    }

    let replies = Arc::new(Plain::new(REPLIES));
    let mut context = Context::new(CoreDriver::new(Box::new(open)), One(replies));
    count.cases += 1;
    for part in parts {
        context.submit(&rewind()).expect("a reply stream");
        if context.submit(&part.concat()).is_err() {
            return;
        }
    }
    count.taken += 1;
}

/// A few `vkDestroy*` of what the scene made.
#[allow(clippy::needless_update)] // One macro for structures that have other fields and none.
fn destroys(random: &mut Random) -> Vec<Step> {
    use notvm_venus::generated::*;
    macro_rules! destroy {
        ($name:ident, $field:ident, $id:expr) => {
            Command::$name(Box::new($name { device: DEVICE, $field: $id, ..Default::default() }))
        };
    }
    let all = [
        destroy!(DestroyBuffer, buffer, VERTEX_BUFFER),
        destroy!(DestroyBuffer, buffer, UNIFORM_BUFFER),
        destroy!(FreeMemory, memory, UNIFORM_MEMORY),
        destroy!(FreeMemory, memory, IMAGE_MEMORY),
        destroy!(DestroyImage, image, IMAGE),
        destroy!(DestroyImageView, image_view, VIEW),
        destroy!(DestroyPipeline, pipeline, PIPELINE[0]),
        destroy!(DestroyPipelineLayout, pipeline_layout, PIPELINE_LAYOUT),
        destroy!(DestroyDescriptorPool, descriptor_pool, DESCRIPTOR_POOL),
        destroy!(DestroyDescriptorSetLayout, descriptor_set_layout, SET_LAYOUT),
        destroy!(DestroyCommandPool, command_pool, COMMAND_POOL),
        destroy!(DestroyFence, fence, FENCE),
    ];
    let mut steps = Vec::new();
    for command in all {
        if random.below(12) == 0 {
            steps.push(Step { command, reply: false });
        }
    }
    steps
}

fn run<G: Gpu + 'static>(open: fn() -> notvm_mtl::Result<G>, frames: bool, seconds: u64) {
    let from: u64 = std::env::var("SPOILT_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    let seconds = std::env::var("SPOILT_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(seconds);
    let end = Instant::now() + Duration::from_secs(seconds);
    let mut count = Count::default();
    let mut seed = from;
    while Instant::now() < end {
        let result = catch_unwind(AssertUnwindSafe(|| case(seed, open, frames, &mut count)));
        assert!(result.is_ok(), "seed {seed} panics");
        seed += 1;
    }
    println!("seeds {from} to {}: {} cases, {} taken whole", seed - 1, count.cases, count.taken);
}

#[test]
fn a_spoilt_stream_ends_in_an_error() {
    run(|| Ok(Fake::new()), true, 5);
}

/// The same on Metal, whose validation aborts on what the core should have refused. Run it with
/// `MTL_DEBUG_LAYER=1`.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "uses the GPU: ask for it"]
fn a_spoilt_stream_does_not_abort_metal() {
    use notvm_mtl::metal::Metal;
    if Metal::new().is_err() {
        eprintln!("no GPU here: not tried");
        return;
    }
    run(Metal::new, false, 30);
}
