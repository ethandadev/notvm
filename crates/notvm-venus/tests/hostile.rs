//! Streams that are cut short, altered or made of noise: an error at most, never a panic.

use std::sync::Arc;

use notvm_venus::command::Range;
use notvm_venus::driver::{BufferInfo, Recorder};
use notvm_venus::encode::Stream;
use notvm_venus::handles::Kind;
use notvm_venus::memory::{Plain, Resources, SharedMemory};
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
