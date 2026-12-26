//! What decoding a heavy draw costs: a vertex buffer, a descriptor set with an offset, 64 bytes of
//! push constants and the draw, and a pipeline every tenth draw. Run with `--release`.
//!
//! `read` is the reading of the commands alone; `context` adds the looking up of handles and the
//! hand-over to the driver.

use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

use notvm_venus::driver::Recorder;
use notvm_venus::generated::{CmdBindDescriptorSets, CmdBindPipeline, CmdBindVertexBuffers, CmdDraw, CmdPushConstants};
use notvm_venus::handles::Kind;
use notvm_venus::memory::{Resources, SharedMemory};
use notvm_venus::wire::Reader;
use notvm_venus::Context;

struct Nothing;

impl Resources for Nothing {
    fn get(&self, _: u32) -> Option<Arc<dyn SharedMemory>> {
        None
    }
}

const DRAWS: usize = 10_000;

fn stream() -> Vec<u8> {
    fn u32s(out: &mut Vec<u8>, values: &[u32]) {
        for v in values {
            out.extend(v.to_le_bytes());
        }
    }
    fn u64s(out: &mut Vec<u8>, values: &[u64]) {
        for v in values {
            out.extend(v.to_le_bytes());
        }
    }
    let mut out = Vec::new();
    for i in 0..DRAWS {
        let head = |out: &mut Vec<u8>, number: u32| {
            u32s(out, &[number, 0]);
            u64s(out, &[100]);
        };
        if i % 10 == 0 {
            head(&mut out, 93);
            u32s(&mut out, &[0]);
            u64s(&mut out, &[110]);
        }
        head(&mut out, 105);
        u32s(&mut out, &[0, 1]);
        u64s(&mut out, &[1, 200 + (i % 10) as u64, 1, 48]);
        head(&mut out, 103);
        u32s(&mut out, &[0]);
        u64s(&mut out, &[105]);
        u32s(&mut out, &[0, 1]);
        u64s(&mut out, &[1, 2100 + (i % 10) as u64]);
        u32s(&mut out, &[1]);
        u64s(&mut out, &[1]);
        u32s(&mut out, &[256]);
        head(&mut out, 132);
        u64s(&mut out, &[105]);
        u32s(&mut out, &[1, 0, 64]);
        u64s(&mut out, &[64]);
        out.extend([0; 64]);
        head(&mut out, 106);
        u32s(&mut out, &[3, 1, 0, 0]);
    }
    out
}

fn best(mut run: impl FnMut()) -> f64 {
    (0..100)
        .map(|_| {
            let start = Instant::now();
            run();
            start.elapsed().as_secs_f64() * 1e9 / DRAWS as f64
        })
        .fold(f64::MAX, f64::min)
}

fn main() {
    let bytes = stream();
    let read = best(|| {
        let mut reader = Reader::new(&bytes);
        while !reader.is_empty() {
            reader.next_command();
            let number = reader.u32().expect("a number");
            reader.u32().expect("flags");
            match number {
                93 => drop(black_box(CmdBindPipeline::read(&mut reader).expect("pipeline"))),
                103 => drop(black_box(CmdBindDescriptorSets::read(&mut reader).expect("sets"))),
                105 => drop(black_box(CmdBindVertexBuffers::read(&mut reader).expect("buffers"))),
                132 => drop(black_box(CmdPushConstants::read(&mut reader).expect("push"))),
                _ => drop(black_box(CmdDraw::read(&mut reader).expect("draw"))),
            }
        }
    });
    let mut context = Context::new(Recorder::default(), Nothing);
    context.adopt(1, Kind::Device, 1, 0).expect("device");
    context.adopt(105, Kind::PipelineLayout, 105, 1).expect("layout");
    context.adopt(110, Kind::Pipeline, 110, 1).expect("pipeline");
    for i in 0..10 {
        context.adopt(200 + i, Kind::Buffer, 200 + i, 1).expect("buffer");
        context.adopt(2100 + i, Kind::DescriptorSet, 2100 + i, 1).expect("set");
    }
    let mut before = notvm_venus::encode::Stream::new();
    before.create_command_pool(1, 2).allocate_command_buffers(1, 2, &[100], false).begin(100, false);
    context.submit(&before.bytes).expect("a command buffer");
    // The recorder keeps its first calls only, so later runs measure lookup and hand-over.
    let whole = best(|| context.submit(&bytes).expect("draws"));
    println!("per heavy draw ({} bytes): read {read:.1} ns, context {whole:.1} ns", bytes.len() / DRAWS);
}
