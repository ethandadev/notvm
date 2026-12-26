//! Making pipelines: once for many who ask, and not without end.

mod common;

use std::sync::atomic::Ordering;
use std::sync::Barrier;
use std::time::Duration;

use common::spy::Spy;
use notvm_vk::objects::PipelineLayout;
use notvm_vk::pipeline::{Pipeline, Shader};
use notvm_vk::*;

struct Stuff {
    device: Device<Spy>,
    layout: Id<PipelineLayout<Spy>>,
    vertex: Id<Shader>,
    fragment: Id<Shader>,
}

fn stuff(gpu: Spy) -> Stuff {
    let device = Device::new(gpu).unwrap();
    device.translate_by_hand(common::by_hand);
    let binding = Binding { number: 0, kind: DescriptorKind::UniformBufferDynamic, count: 1 };
    let set = device.create_set_layout(vec![binding]).unwrap();
    let layout = device.create_pipeline_layout(&[set], 64).unwrap();
    let vertex = device.create_shader(&common::bench_vert()).unwrap();
    let fragment = device.create_shader(&common::bench_frag()).unwrap();
    Stuff { device, layout, vertex, fragment }
}

impl Stuff {
    fn desc(&self, constant: u32) -> PipelineDesc<Spy> {
        let stage = |shader| StageDesc { shader, entry: "main".into(), specialization: vec![(0, constant)] };
        PipelineDesc {
            layout: self.layout,
            vertex: stage(self.vertex),
            fragment: Some(stage(self.fragment)),
            bindings: vec![VertexBinding { binding: 0, stride: 16, per_instance: false }],
            attributes: vec![VertexAttribute {
                location: 0,
                binding: 0,
                format: Format::R32G32B32A32Sfloat,
                offset: 0,
            }],
            topology: Topology::Triangles,
            cull: Cull::None,
            front_counter_clockwise: false,
            colors: vec![ColorTarget { format: Format::B8G8R8A8Unorm, write_mask: 15, blend: None }],
            depth: None,
            blend_color: None,
            viewport: None,
            scissor: None,
        }
    }

    fn make(&self, desc: &PipelineDesc<Spy>) -> Result<Id<Pipeline<Spy>>> {
        self.device.create_pipeline(desc)
    }

    fn compiled(&self) -> usize {
        self.device.gpu().compiled.load(Ordering::Relaxed)
    }
}

#[test]
fn two_threads_that_want_one_pipeline_compile_it_once() {
    let mut gpu = Spy::new();
    gpu.compile_time = Duration::from_millis(20);
    let stuff = stuff(gpu);
    let start = Barrier::new(2);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                start.wait();
                for _ in 0..100 {
                    stuff.make(&stuff.desc(0)).unwrap();
                }
            });
        }
    });
    assert_eq!(stuff.compiled(), 1);
    // What Metal does not see does not make another one.
    let mut desc = stuff.desc(0);
    desc.cull = Cull::Back;
    stuff.make(&desc).unwrap();
    assert_eq!(stuff.compiled(), 1);
    desc.colors[0].write_mask = 7;
    stuff.make(&desc).unwrap();
    assert_eq!(stuff.compiled(), 2);
}

#[test]
fn the_cache_has_an_end_and_keeps_no_failure() {
    let stuff = stuff(Spy::new());
    for constant in 0..1100 {
        stuff.make(&stuff.desc(constant)).unwrap();
    }
    stuff.make(&stuff.desc(1099)).unwrap();
    assert_eq!(stuff.compiled(), 1100);
    stuff.make(&stuff.desc(0)).unwrap();
    assert_eq!(stuff.compiled(), 1101);

    // Words that nobody wrote by hand, as the translator's refusal of them would be.
    let mut desc = stuff.desc(0);
    desc.vertex.shader = stuff.device.create_shader(&[0x0723_0203, 1]).unwrap();
    for _ in 0..2 {
        assert!(matches!(stuff.make(&desc), Err(Error::Shader(_))));
    }
    assert_eq!(stuff.compiled(), 1101);
}

#[test]
fn a_description_is_checked_before_anything_is_compiled() {
    let stuff = stuff(Spy::new());
    type Spoil = fn(&mut PipelineDesc<Spy>);
    let spoils: [Spoil; 18] = [
        |d| d.layout = Id::from_bits(0),
        |d| d.vertex.shader = Id::from_bits(7),
        |d| d.fragment.as_mut().unwrap().shader = Id::from_bits(7),
        |d| d.vertex.entry = "a".repeat(1000),
        |d| d.bindings[0].binding = 30,
        |d| d.bindings.push(d.bindings[0]),
        |d| d.bindings[0].stride = 4096,
        |d| d.bindings[0].stride = 6,
        |d| d.attributes[0].location = 31,
        |d| d.attributes.push(d.attributes[0]),
        |d| d.attributes[0].binding = 1,
        |d| d.attributes[0].format = Format::D32Sfloat,
        |d| d.attributes[0].offset = u32::MAX,
        |d| d.colors[0].format = Format::D32Sfloat,
        |d| d.colors[0].write_mask = 16,
        |d| d.colors = vec![d.colors[0]; 9],
        |d| d.viewport = Some(Viewport { width: f32::NAN, ..Default::default() }),
        |d| d.scissor = Some(Rect { x: u32::MAX, y: 0, width: 1, height: 1 }),
    ];
    for (number, spoil) in spoils.iter().enumerate() {
        let mut desc = stuff.desc(0);
        spoil(&mut desc);
        assert!(stuff.make(&desc).is_err(), "spoil {number}");
    }
    assert_eq!(stuff.compiled(), 0);
}
