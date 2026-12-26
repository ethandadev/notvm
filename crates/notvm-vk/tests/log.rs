//! The bench's frame call by call and byte by byte.

mod common;

use common::spy::Spy;
use common::Scene;
use notvm_mtl::api::{Draw, Rows as MetalRows};
use notvm_mtl::fake::Call;
use notvm_vk::*;

const DRAWS: u32 = 20;

fn submit(scene: &Scene<Spy>, frame: &mut CommandBuffer<Spy>) {
    let submit = Submit { waits: &[], commands: vec![frame], signals: &[] };
    scene.device.submit(vec![submit], None).unwrap();
}

/// The bytes of the root of draw `i`.
fn root(set: u64, i: u32) -> Vec<u8> {
    let mut root = Vec::new();
    root.extend(set.to_le_bytes());
    root.extend(((i & 255) * 16).to_le_bytes());
    root.extend([0; 4]);
    let x = i as f32 * 1e-4;
    let matrix = [0.1, 0.0, 0.0, 0.0, 0.0, 0.1, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, x, 0.0, 0.0, 1.0];
    root.extend(matrix.iter().flat_map(|value: &f32| value.to_le_bytes()));
    root
}

/// The addresses of the roots, and the log with 0 in their places and with copies into buffers
/// naming where they begin.
fn without_roots(log: &[Call]) -> (Vec<u64>, Vec<Call>) {
    let mut roots = Vec::new();
    let calls = log.iter().map(|call| match *call {
        Call::SetAddress(stages, 0, address) => {
            roots.push(address);
            Call::SetAddress(stages, 0, 0)
        }
        Call::CopyTextureToBuffer { from, part, to, rows } => {
            Call::CopyTextureToBuffer { from, part, to: to + rows.offset, rows: MetalRows { offset: 0, ..rows } }
        }
        ref call => call.clone(),
    });
    let calls = calls.collect();
    (roots, calls)
}

#[test]
fn the_benchs_frame_is_right_call_by_call_and_byte_by_byte() {
    let scene = common::scene(Spy::new(), |_, _| {}).unwrap();
    let gpu = scene.device.gpu();
    // From what was asked for: several allocations may share a heap.
    let address = |memory| gpu.address_of(scene.device.map(memory).unwrap().0);
    let vertices = address(scene.vertices_memory);
    let uniforms = address(scene.uniforms_memory);
    let picture = address(scene.picture_memory);
    let pipelines = gpu.pipelines();
    let [full, half] = pipelines[..] else { panic!("{pipelines:?}") };
    let texture = gpu.textures()[0];

    let mut frame = scene.record(DRAWS).unwrap();
    submit(&scene, &mut frame);

    let size = Rect { x: 0, y: 0, width: common::WIDTH, height: common::HEIGHT };
    let mut expected = vec![Call::BeginPass(vec![(texture, Load::Clear([0.0; 4]), true)], None)];
    for i in 0..DRAWS {
        if i % 10 == 0 {
            expected.push(Call::SetPipeline(if i == 0 { full } else { half }));
        }
        if i == 0 {
            let viewport =
                Viewport { width: common::WIDTH as f32, height: common::HEIGHT as f32, far: 1.0, ..Default::default() };
            expected.extend([Call::SetCull(Cull::None, true), Call::SetViewport(viewport), Call::SetScissor(size)]);
        }
        expected.push(Call::SetAddress(notvm_mtl::api::Stages::Vertex, 1, vertices + u64::from(i & 15) * 48));
        expected.push(Call::SetAddress(notvm_mtl::api::Stages::Both, 0, 0));
        let draw = Draw { topology: Topology::Triangles, first: 0, count: 3, first_instance: 0, instances: 1 };
        expected.push(Call::Draw(draw));
    }
    // The call names a heap and the place in it.
    let rows = MetalRows { offset: 0, bytes_per_row: common::WIDTH * 4 };
    let copy = Call::CopyTextureToBuffer { from: texture, part: size.into(), to: picture, rows };
    expected.extend([Call::EndPass, Call::Barrier, copy]);

    let first = gpu.log();
    let (roots, calls) = without_roots(&first);
    assert_eq!(calls, expected);
    assert_eq!(roots.len(), DRAWS as usize);
    // The set is where the first root says, and holds the descriptor of the uniforms.
    let pool = u64::from_le_bytes(gpu.bytes(roots[0], 8).try_into().unwrap());
    let mut descriptor = uniforms.to_le_bytes().to_vec();
    descriptor.extend(16u64.to_le_bytes());
    assert_eq!(gpu.bytes(pool, 16), descriptor);
    for (i, &address) in (0..).zip(&roots) {
        assert_eq!(address % 16, 0);
        assert_eq!(gpu.bytes(address, 80), root(pool, i), "draw {i}");
    }

    // Again: the same list is encoded once more.
    submit(&scene, &mut frame);
    let both = gpu.log();
    let (roots, calls) = without_roots(&both[first.len()..]);
    assert_eq!(calls, expected);
    for (i, &address) in (0..).zip(&roots) {
        assert_eq!(gpu.bytes(address, 80), root(pool, i), "draw {i} again");
    }
}

#[test]
fn what_does_not_change_is_not_set_again() {
    let scene = common::scene(Spy::new(), |_, _| {}).unwrap();
    let device = &scene.device;
    let mut buffer = CommandBuffer::default();
    device.begin(&mut buffer, false).unwrap();
    let area = Rect { x: 0, y: 0, width: common::WIDTH, height: common::HEIGHT };
    let colors = [Attachment { view: scene.view, load: Load::Load, store: true }];
    let draw = || Cmd::Draw { vertices: 3, instances: 1, first_vertex: 0, first_instance: 0 };
    for pass in 0..2 {
        device.push(&mut buffer, Cmd::BeginRendering { area, colors: &colors, depth: None });
        if pass == 0 {
            device.push(&mut buffer, Cmd::BindPipeline(scene.pipelines[0]));
            device.push(&mut buffer, Cmd::BindVertex { first: 0, buffers: &[(Some(scene.vertices), 0)] });
            let sets = [scene.set];
            let bind = Cmd::BindSets { layout: scene.layout, first: 0, sets: &sets, dynamic_offsets: &[0] };
            device.push(&mut buffer, bind);
        }
        device.push(&mut buffer, draw());
        // The same values again.
        device.push(&mut buffer, Cmd::Push { layout: scene.layout, offset: 0, data: &[0; 64] });
        device.push(&mut buffer, draw());
        device.push(&mut buffer, Cmd::EndRendering);
    }
    device.end(&mut buffer).unwrap();
    submit(&scene, &mut buffer);
    let log = device.gpu().log();
    let count = |wanted: fn(&Call) -> bool| log.iter().filter(|call| wanted(call)).count();
    // Pipelines start anew in the second pass; the table of addresses does not.
    assert_eq!(count(|call| matches!(call, Call::SetPipeline(_))), 2);
    assert_eq!(count(|call| matches!(call, Call::SetScissor(_))), 2);
    assert_eq!(count(|call| matches!(call, Call::SetAddress(_, 1, _))), 1);
    assert_eq!(count(|call| matches!(call, Call::SetAddress(_, 0, _))), 1);
    assert_eq!(count(|call| matches!(call, Call::Draw(_))), 4);
}

#[test]
fn a_root_is_written_only_when_a_value_of_it_changes() {
    let scene = common::scene(Spy::new(), |_, _| {}).unwrap();
    let device = &scene.device;
    let mut buffer = CommandBuffer::default();
    device.begin(&mut buffer, false).unwrap();
    let area = Rect { x: 0, y: 0, width: common::WIDTH, height: common::HEIGHT };
    let colors = [Attachment { view: scene.view, load: Load::Load, store: true }];
    let sets = [scene.set];
    device.push(&mut buffer, Cmd::BeginRendering { area, colors: &colors, depth: None });
    device.push(&mut buffer, Cmd::BindPipeline(scene.pipelines[0]));
    device.push(&mut buffer, Cmd::BindVertex { first: 0, buffers: &[(Some(scene.vertices), 0)] });
    // Before each draw: a pipeline, a dynamic offset and a byte of the push constants.
    let draws = [(0, 0, 0), (1, 0, 0), (1, 16, 0), (0, 16, 0), (0, 16, 7), (0, 16, 7), (1, 0, 0)];
    for (pipeline, offset, byte) in draws {
        device.push(&mut buffer, Cmd::BindPipeline(scene.pipelines[pipeline]));
        let dynamic_offsets = &[offset];
        device.push(&mut buffer, Cmd::BindSets { layout: scene.layout, first: 0, sets: &sets, dynamic_offsets });
        device.push(&mut buffer, Cmd::Push { layout: scene.layout, offset: 60, data: &[byte, 0, 0, 0] });
        device.push(&mut buffer, Cmd::Draw { vertices: 3, instances: 1, first_vertex: 0, first_instance: 0 });
    }
    device.push(&mut buffer, Cmd::EndRendering);
    device.end(&mut buffer).unwrap();
    submit(&scene, &mut buffer);
    let (roots, _) = without_roots(&device.gpu().log());
    // One for the first draw, and one for each of the draws 3, 5 and 7.
    let got: Vec<_> = roots.iter().map(|&at| device.gpu().bytes(at, 80)).collect();
    let pool = u64::from_le_bytes(got[0][..8].try_into().unwrap());
    let expected = [(0u32, 0u8), (16, 0), (16, 7), (0, 0)].map(|(offset, byte)| {
        let mut root = pool.to_le_bytes().to_vec();
        root.extend(offset.to_le_bytes());
        root.resize(80, 0);
        root[16 + 60] = byte;
        root
    });
    assert_eq!(got, expected);
}

/// A buffer or set in the place of one like it does not have the draw checked again; an unbound
/// buffer does.
#[test]
fn a_draw_after_an_unbound_vertex_buffer_is_refused() {
    let scene = common::scene(Spy::new(), |_, _| {}).unwrap();
    let device = &scene.device;
    let mut buffer = CommandBuffer::default();
    device.begin(&mut buffer, false).unwrap();
    let area = Rect { x: 0, y: 0, width: common::WIDTH, height: common::HEIGHT };
    let colors = [Attachment { view: scene.view, load: Load::Load, store: true }];
    let sets = [scene.set];
    let draw = || Cmd::Draw { vertices: 3, instances: 1, first_vertex: 0, first_instance: 0 };
    device.push(&mut buffer, Cmd::BeginRendering { area, colors: &colors, depth: None });
    device.push(&mut buffer, Cmd::BindPipeline(scene.pipelines[0]));
    device.push(&mut buffer, Cmd::BindVertex { first: 0, buffers: &[(Some(scene.vertices), 0)] });
    let bind = Cmd::BindSets { layout: scene.layout, first: 0, sets: &sets, dynamic_offsets: &[0] };
    device.push(&mut buffer, bind);
    device.push(&mut buffer, draw());
    device.push(&mut buffer, Cmd::BindVertex { first: 0, buffers: &[(None, 0)] });
    device.push(&mut buffer, draw());
    device.push(&mut buffer, Cmd::EndRendering);
    assert_eq!(device.end(&mut buffer), Err(Error::Invalid("draw without a vertex buffer")));
}

/// Push constants and dynamic offsets are read where the pipeline's layout says, so a pipeline of
/// another layout needs another root though nothing else was bound.
#[test]
fn a_pipeline_of_another_layout_gets_a_root_of_its_own() {
    let scene = common::scene(Spy::new(), |_, _| {}).unwrap();
    let device = &scene.device;
    // Two sets where the scene's layout has one: the push constants move from 16 to 32.
    let binding = Binding { number: 0, kind: DescriptorKind::UniformBufferDynamic, count: 1 };
    let set_layout = device.create_set_layout(vec![binding]).unwrap();
    let two = device.create_pipeline_layout(&[set_layout, set_layout], 64).unwrap();
    let stage = |words: Vec<u32>| StageDesc {
        shader: device.create_shader(&words).unwrap(),
        entry: "main".into(),
        specialization: Vec::new(),
    };
    let other = device
        .create_pipeline(&PipelineDesc {
            layout: two,
            vertex: stage(common::bench_vert()),
            fragment: Some(stage(common::bench_frag())),
            bindings: vec![VertexBinding { binding: 0, stride: 16, per_instance: false }],
            attributes: vec![VertexAttribute {
                location: 0,
                binding: 0,
                format: Format::R32G32B32A32Sfloat,
                offset: 0,
            }],
            topology: Topology::Triangles,
            cull: Cull::None,
            front_counter_clockwise: true,
            colors: vec![ColorTarget { format: Format::B8G8R8A8Unorm, write_mask: 15, blend: None }],
            depth: None,
            blend_color: None,
            viewport: Some(Viewport { width: 1.0, height: 1.0, far: 1.0, ..Viewport::default() }),
            scissor: Some(Rect { x: 0, y: 0, width: 1, height: 1 }),
        })
        .unwrap();

    let mut buffer = CommandBuffer::default();
    device.begin(&mut buffer, false).unwrap();
    let area = Rect { x: 0, y: 0, width: common::WIDTH, height: common::HEIGHT };
    let colors = [Attachment { view: scene.view, load: Load::Load, store: true }];
    let draw = || Cmd::Draw { vertices: 3, instances: 1, first_vertex: 0, first_instance: 0 };
    device.push(&mut buffer, Cmd::BeginRendering { area, colors: &colors, depth: None });
    device.push(&mut buffer, Cmd::BindVertex { first: 0, buffers: &[(Some(scene.vertices), 0)] });
    let sets = [scene.set, scene.set];
    let bind = Cmd::BindSets { layout: two, first: 0, sets: &sets, dynamic_offsets: &[16, 32] };
    device.push(&mut buffer, bind);
    device.push(&mut buffer, Cmd::Push { layout: two, offset: 0, data: &[7; 64] });
    for pipeline in [scene.pipelines[0], other, scene.pipelines[0]] {
        device.push(&mut buffer, Cmd::BindPipeline(pipeline));
        device.push(&mut buffer, draw());
    }
    device.push(&mut buffer, Cmd::EndRendering);
    device.end(&mut buffer).unwrap();
    submit(&scene, &mut buffer);

    let (roots, _) = without_roots(&device.gpu().log());
    let [a, b, again] = roots[..] else { panic!("{roots:?}") };
    let pool = device.gpu().bytes(a, 8);
    let one = [&pool[..], &16u32.to_le_bytes(), &[0; 4], &[7; 64]].concat();
    let offsets = [16u32.to_le_bytes(), 32u32.to_le_bytes()].concat();
    let both = [&pool[..], &pool[..], &offsets, &[0; 8], &[7; 64]].concat();
    assert_eq!(device.gpu().bytes(a, one.len()), one);
    assert_eq!(device.gpu().bytes(b, both.len()), both);
    assert_eq!(device.gpu().bytes(again, one.len()), one);
}
