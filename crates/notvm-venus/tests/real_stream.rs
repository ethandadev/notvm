//! `data/ten_draws.bin` is the first ten draws of the stream that the design's experiment encoded
//! and fed to virglrenderer's generated decoder, so it checks our reading of the layout against
//! theirs: per draw, vertex buffers, descriptor sets, push constants and the draw, with a
//! pipeline before the first.

use std::sync::Arc;

use notvm_venus::driver::{Call, Cmd, Recorder};
use notvm_venus::encode::Stream;
use notvm_venus::handles::Kind;
use notvm_venus::memory::{Resources, SharedMemory};
use notvm_venus::Context;

struct Nothing;

impl Resources for Nothing {
    fn get(&self, _: u32) -> Option<Arc<dyn SharedMemory>> {
        None
    }
}

#[test]
fn ten_draws() {
    let mut context = Context::new(Recorder::default(), Nothing);
    context.adopt(1, Kind::Device, 1, 0).unwrap();
    context.adopt(105, Kind::PipelineLayout, 105, 1).unwrap();
    context.adopt(110, Kind::Pipeline, 110, 1).unwrap();
    for i in 0..10 {
        context.adopt(200 + i, Kind::Buffer, 200 + i, 1).unwrap();
        context.adopt(2100 + i, Kind::DescriptorSet, 2100 + i, 1).unwrap();
    }
    // The recorded stream starts inside a command buffer, which it calls 100.
    let mut before = Stream::new();
    before.create_command_pool(1, 2).allocate_command_buffers(1, 2, &[100], false).begin(100, false);
    context.submit(&before.bytes).unwrap();

    context.submit(include_bytes!("data/ten_draws.bin")).unwrap();

    let commands: Vec<&Cmd> = context
        .driver()
        .calls
        .iter()
        .filter_map(|call| match call {
            Call::Record(_, command) => Some(command),
            _ => None,
        })
        .collect();
    assert_eq!(commands.len(), 41);
    assert_eq!(*commands[0], Cmd::BindPipeline { bind_point: 0, pipeline: 110 });
    assert_eq!(*commands[1], Cmd::BindVertexBuffers { first: 0, buffers: vec![200], offsets: vec![48] });
    assert_eq!(
        *commands[2],
        Cmd::BindDescriptorSets { bind_point: 0, layout: 105, first: 0, sets: vec![2100], dynamic_offsets: vec![256] }
    );
    assert_eq!(*commands[3], Cmd::PushConstants { layout: 105, stages: 1, offset: 0, data: vec![0; 64] });
    assert_eq!(*commands[40], Cmd::Draw { vertex_count: 3, instance_count: 1, first_vertex: 0, first_instance: 0 });
}
