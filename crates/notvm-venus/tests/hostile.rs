//! Streams that are cut short, altered or made of noise: an error at most, never a panic.
//!
//! The last test does the same with the whole bench's stream, seeded. `NOTVM_VENUS_HOSTILE_SECS=600
//! cargo test --release -p notvm-venus --test hostile -- --nocapture` runs it for ten minutes.

mod common;

use std::sync::Arc;

use notvm_venus::codec::Writer;
use notvm_venus::command::Range;
use notvm_venus::driver::{BufferInfo, Recorder};
use notvm_venus::encode::Stream;
use notvm_venus::generated::Command;
use notvm_venus::handles::Kind;
use notvm_venus::memory::{Plain, Resources, SharedMemory};
use notvm_venus::wire::Reader;
use notvm_venus::{Context, Error};

struct One(Arc<Plain>);

impl Resources for One {
    fn get(&self, resource: u32) -> Option<Arc<dyn SharedMemory>> {
        (resource == 1).then(|| self.0.clone() as Arc<dyn SharedMemory>)
    }
}

fn run(bytes: &[u8]) -> Result<(), Error> {
    let memory = Arc::new(Plain::new(4096));
    let mut context = Context::new(Recorder::default(), One(memory));
    context.adopt(1, Kind::Device, 1, 0).unwrap();
    context.submit(bytes)
}

fn sample() -> Vec<u8> {
    let info = BufferInfo { flags: 0, size: 64, usage: 1, sharing_mode: 0 };
    let reply = Range { resource: 1, offset: 0, size: 2048 };
    let mut s = Stream::new();
    s.set_reply_stream(reply)
        .create_buffer(1, info, 10, true)
        .create_command_pool(1, 11)
        .allocate_command_buffers(1, 11, &[12, 13], true)
        .begin(12, true)
        .draw(12, 3)
        .end(12, true)
        .free_command_buffers(1, 11, &[13])
        .execute_streams(&[reply])
        .destroy_command_pool(1, 11);
    s.bytes
}

#[test]
fn every_prefix() {
    let bytes = sample();
    for len in 0..bytes.len() {
        let _ = run(&bytes[..len]);
    }
}

#[test]
fn every_word_altered() {
    let bytes = sample();
    for at in (0..bytes.len() - 3).step_by(4) {
        for value in [0u32, 1, 2, 3, 64, 0x7fff_ffff, 0xffff_fffc, u32::MAX] {
            let mut altered = bytes.clone();
            altered[at..at + 4].copy_from_slice(&value.to_le_bytes());
            let _ = run(&altered);
        }
    }
}

#[test]
fn noise_after_every_command_number() {
    // A small generator of our own, so that a failure can be repeated.
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for command in 0..200u32 {
        for _ in 0..100 {
            let mut bytes = command.to_le_bytes().to_vec();
            bytes.extend((next() as u32 & 1).to_le_bytes());
            for _ in 0..next() % 64 {
                // Mostly small values, which get further than pure noise.
                let word = match next() % 4 {
                    0 => next() as u32,
                    n => (next() % (n * 8)) as u32,
                };
                bytes.extend(word.to_le_bytes());
            }
            let _ = run(&bytes);
        }
    }
}

/// A small generator of our own, so that a failure can be repeated.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

/// Cuts, spoils and joins: what is left of some streams after one to eight changes.
fn mangle(random: &mut Random, streams: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = streams[random.below(streams.len())].clone();
    for _ in 0..=random.below(8) {
        let at = random.below(bytes.len() / 4) * 4;
        match random.below(7) {
            0 => bytes.truncate(at),
            1 => {
                let from = &streams[random.below(streams.len())];
                bytes.truncate(at);
                bytes.extend(&from[random.below(from.len() / 4) * 4..]);
            }
            2 => {
                let end = (at + 4 * (1 + random.below(64))).min(bytes.len());
                bytes.drain(at..end);
            }
            3 => {
                let end = (at + 4 * (1 + random.below(64))).min(bytes.len());
                let piece = bytes[at..end].to_vec();
                let to = random.below(bytes.len() / 4) * 4;
                bytes.splice(to..to, piece);
            }
            4 => {
                if let Some(byte) = bytes.get_mut(at + random.below(4)) {
                    *byte ^= 1 << random.below(8);
                }
            }
            _ => {
                let value = match random.below(4) {
                    0 => [0, 1, 0x7fff_ffff, u32::MAX][random.below(4)],
                    1 => random.below(1 << 30) as u32,
                    // Small ones are mostly ids and counts, which get further.
                    _ => random.below(64) as u32,
                };
                if let Some(word) = bytes.get_mut(at..at + 4) {
                    word.copy_from_slice(&value.to_le_bytes());
                }
            }
        }
    }
    bytes
}

#[test]
fn the_bench_cut_spoilt_and_joined() {
    let mut steps = common::bench(&common::guest_names(), 2);
    let whole = common::encode(&steps);
    steps.extend(common::chained());
    let with_chains = common::encode(&steps);
    let streams = [whole, with_chains, sample()];
    let reply = {
        let mut s = Stream::new();
        s.set_reply_stream(Range { resource: 1, offset: 0, size: 64 << 10 });
        s.bytes
    };

    let seconds = std::env::var("NOTVM_VENUS_HOSTILE_SECS").ok().and_then(|s| s.parse().ok());
    let time = seconds.map(std::time::Duration::from_secs);
    let start = std::time::Instant::now();
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let mut runs = 0u64;
    while time.map_or(runs < 2_000, |time| start.elapsed() < time) {
        let mut driver = Recorder::default();
        // Every command succeeds, so that a stream gets as far as it can.
        driver.answer = Some(|_, _| 0);
        let mut context = Context::new(driver, One(Arc::new(Plain::new(64 << 10))));
        let mut bytes = reply.clone();
        bytes.extend(mangle(&mut random, &streams));
        let _ = context.submit(&bytes);
        runs += 1;
    }
    println!("{runs} streams in {:?}", start.elapsed());
}

#[test]
fn a_sample_count_of_minus_one_is_no_panic() {
    // The sample mask's length is computed from this field of the guest's.
    let mut spoilt = 0;
    for step in &mut common::bench(&common::guest_names(), 1) {
        if let Command::CreateGraphicsPipelines(c) = &mut step.command {
            for info in &mut c.create_infos {
                if let Some(state) = &mut info.multisample_state {
                    state.rasterization_samples = -1;
                    spoilt += 1;
                }
            }
            let mut w = Writer::default();
            step.command.write(&mut w);
            // Read or refused, not a panic.
            let _ = Command::read(step.command.number(), &mut Reader::new(&w.bytes));
        }
    }
    assert!(spoilt > 0);
}
