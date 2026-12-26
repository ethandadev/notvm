//! Metal 4 itself, through [`Gpu`]. Without it (GitHub's Macs) every test says so and ends.

use notvm_mtl::api::*;
use notvm_mtl::metal::Metal;
use notvm_mtl::*;

const SIDE: u32 = 64;
const COLOR: &str = "
#include <metal_stdlib>
using namespace metal;
struct Out { float4 position [[position]]; };
vertex Out vertex_main(uint i [[vertex_id]], constant float2* at [[buffer(1)]]) {
    Out out;
    out.position = float4(at[i], 0, 1);
    return out;
}
fragment float4 fragment_main(constant float4& colour [[buffer(0)]]) { return colour; }
";

fn metal() -> Option<Metal> {
    match Metal::new() {
        Ok(gpu) => Some(gpu),
        Err(error) => {
            assert_eq!(error, Error::NoDevice);
            eprintln!("no GPU with Metal 4 here: nothing tested");
            None
        }
    }
}

struct Scene {
    gpu: Metal,
    heap: metal::Heap,
    texture: metal::Texture,
    queue: metal::Queue,
    frame: metal::Frames,
}

/// Where the parts are in the one heap.
const VERTICES: u64 = 0;
const COLOUR: u64 = 256;
const INDICES: u64 = 512;
const PICTURE: u64 = PAGE;
const TEXTURE: u64 = 4 * PAGE;

fn scene(gpu: Metal) -> Scene {
    let heap = gpu.new_heap(16 * PAGE).unwrap();
    gpu.set_resident(&[&heap], &[]).unwrap();
    let desc = TextureDesc { target: true, ..TextureDesc::new(PixelFormat::RGBA8Unorm, SIDE, SIDE) };
    let texture = gpu.new_texture(&heap, TEXTURE, &desc).unwrap();
    let vertices: Vec<u8> = [-1.0f32, -1.0, 3.0, -1.0, -1.0, 3.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    gpu.write(&heap, VERTICES, &vertices).unwrap();
    let colour: Vec<u8> = [1.0f32; 4].iter().flat_map(|v| v.to_le_bytes()).collect();
    gpu.write(&heap, COLOUR, &colour).unwrap();
    let indices: Vec<u8> = [0u16, 1, 2].iter().flat_map(|v| v.to_le_bytes()).collect();
    gpu.write(&heap, INDICES, &indices).unwrap();
    let queue = gpu.new_queue().unwrap();
    let frame = gpu.new_frame().unwrap();
    Scene { gpu, heap, texture, queue, frame }
}

fn pipeline(gpu: &Metal, write_mask: u8) -> metal::Pipeline {
    let library = gpu.new_library(COLOR).unwrap();
    gpu.new_pipeline(&PipelineDesc {
        vertex: Function { library: &library, name: "vertex_main" },
        fragment: Some(Function { library: &library, name: "fragment_main" }),
        buffers: &[],
        attributes: &[],
        topology: Topology::Triangles,
        colors: &[ColorTarget { format: PixelFormat::RGBA8Unorm, write_mask, blend: None }],
    })
    .unwrap()
}

impl Scene {
    /// Clears to blue, draws over everything with `write_mask`, and copies the picture out.
    fn draw(&mut self, write_mask: u8, indexed: bool, value: u64) -> Vec<u8> {
        let pipeline = pipeline(&self.gpu, write_mask);
        self.draw_with(&pipeline, indexed, value)
    }

    /// The same with a pipeline of the caller's.
    fn draw_with(&mut self, pipeline: &metal::Pipeline, indexed: bool, value: u64) -> Vec<u8> {
        let address = self.gpu.heap_address(&self.heap);
        let area = Rect { x: 0, y: 0, width: SIDE, height: SIDE };
        self.frame.begin().unwrap();
        let load = Load::Clear([0.0, 0.0, 1.0, 1.0]);
        self.frame.begin_pass(&[ColorAttachment { texture: &self.texture, load, store: true }], None);
        self.frame.set_pipeline(pipeline);
        self.frame.set_address(Stages::Both, 0, address + COLOUR);
        self.frame.set_address(Stages::Both, 1, address + VERTICES);
        let topology = Topology::Triangles;
        if indexed {
            self.frame.draw_indexed(DrawIndexed {
                topology,
                address: address + INDICES,
                length: 6,
                wide: false,
                count: 3,
                vertex_offset: 0,
                first_instance: 0,
                instances: 1,
            });
        } else {
            self.frame.draw(Draw { topology, first: 0, count: 3, first_instance: 0, instances: 1 });
        }
        self.frame.end_pass();
        self.frame.barrier();
        let rows = Rows { offset: PICTURE, bytes_per_row: SIDE * 4 };
        self.frame.copy_texture_to_buffer(&self.texture, area.into(), &self.heap, rows);
        self.frame.end().unwrap();
        self.gpu.commit(&self.queue, &[&self.frame], value).unwrap();
        assert!(self.gpu.wait(&self.queue, value, 5_000_000_000).unwrap());
        let mut picture = vec![0; (SIDE * SIDE * 4) as usize];
        self.gpu.read(&self.heap, PICTURE, &mut picture).unwrap();
        picture
    }
}

#[test]
fn a_triangle_is_drawn_and_vulkans_mask_bits_are_turned_round() {
    let Some(gpu) = metal() else { return };
    let mut scene = scene(gpu);
    // Red 1, green 2, blue 4, alpha 8 of Vulkan. White over blue, with each alone.
    let cases = [(15, [255; 4]), (1, [255, 0, 255, 255]), (2, [0, 255, 255, 255]), (0, [0, 0, 255, 255])];
    for (value, (mask, want)) in (1..).zip(cases) {
        let picture = scene.draw(mask, value % 2 == 0, value);
        assert!(picture.as_chunks::<4>().0.iter().all(|pixel| *pixel == want), "mask {mask}: {:?}", &picture[..4]);
    }
    assert_eq!(scene.gpu.completed(&scene.queue), Ok(4));
}

#[test]
fn a_pipeline_without_a_fragment_function_draws_nothing() {
    let Some(gpu) = metal() else { return };
    let mut scene = scene(gpu);
    let library = scene.gpu.new_library(COLOR).unwrap();
    let pipeline = scene
        .gpu
        .new_pipeline(&PipelineDesc {
            vertex: Function { library: &library, name: "vertex_main" },
            fragment: None,
            buffers: &[],
            attributes: &[],
            topology: Topology::Triangles,
            colors: &[ColorTarget { format: PixelFormat::RGBA8Unorm, write_mask: 15, blend: None }],
        })
        .unwrap();
    let picture = scene.draw_with(&pipeline, false, 1);
    assert!(picture.as_chunks::<4>().0.iter().all(|pixel| *pixel == [0, 0, 255, 255]), "{:?}", &picture[..4]);
}

#[test]
fn buffers_and_textures_are_copied_in_order_across_barriers() {
    let Some(gpu) = metal() else { return };
    let mut scene = scene(gpu);
    let area = Rect { x: 3, y: 5, width: 7, height: 2 };
    let rows = |offset| Rows { offset, bytes_per_row: 40 };
    let bytes: Vec<u8> = (0..68).collect();
    scene.gpu.write(&scene.heap, 1024, &bytes).unwrap();
    scene.frame.begin().unwrap();
    scene.frame.copy_buffer(&scene.heap, 1024, &scene.heap, 2048, 68);
    scene.frame.barrier();
    scene.frame.copy_buffer_to_texture(&scene.heap, rows(2048), &scene.texture, area.into());
    scene.frame.barrier();
    scene.frame.copy_texture_to_buffer(&scene.texture, area.into(), &scene.heap, rows(4096));
    // A barrier that ends a frame still holds for the next one.
    scene.frame.barrier();
    scene.frame.end().unwrap();
    let mut second = scene.gpu.new_frame().unwrap();
    second.begin().unwrap();
    second.copy_buffer(&scene.heap, 4096, &scene.heap, 8192, 68);
    second.end().unwrap();
    scene.gpu.commit(&scene.queue, &[&scene.frame, &second], 7).unwrap();
    assert!(scene.gpu.wait(&scene.queue, 7, 5_000_000_000).unwrap());
    let mut back = [0; 68];
    scene.gpu.read(&scene.heap, 8192, &mut back).unwrap();
    assert_eq!(back[..28], bytes[..28]);
    assert_eq!(back[40..], bytes[40..]);
}

#[test]
fn what_cannot_be_done_is_refused_and_nothing_dies() {
    let Some(gpu) = metal() else { return };
    let mut scene = scene(gpu);
    let gpu = &scene.gpu;
    assert_eq!(gpu.new_heap(PAGE + 1).err(), Some(Error::Invalid("heap size")));
    assert_eq!(gpu.new_heap(PAGE << 40).err(), Some(Error::OutOfMemory));
    assert!(gpu.write(&scene.heap, 16 * PAGE - 1, &[0; 2]).is_err());
    assert!(gpu.read(&scene.heap, u64::MAX, &mut [0; 2]).is_err());
    let desc = TextureDesc { target: true, ..TextureDesc::new(PixelFormat::RGBA8Unorm, 0, 1) };
    assert!(gpu.texture_requirements(&desc).is_err());
    let depth = TextureDesc { format: PixelFormat::Depth32Float, width: 4, ..desc };
    assert!(gpu.texture_requirements(&TextureDesc { bytes_per_row: Some(256), ..depth }).is_err());
    let many = TextureDesc { width: 4, height: 4, levels: 4, ..desc };
    assert!(gpu.texture_requirements(&many).is_err());
    assert!(gpu.texture_requirements(&TextureDesc { levels: 3, layers: 2049, ..many }).is_err());
    let huge = TextureDesc { width: 16384, height: 16384, layers: 2048, levels: 1, ..many };
    assert_eq!(gpu.texture_requirements(&huge).err(), Some(Error::OutOfMemory));
    assert!(matches!(gpu.new_library("not Metal"), Err(Error::Compile(_))));
    let library = gpu.new_library(COLOR).unwrap();
    let missing = gpu.new_pipeline(&PipelineDesc {
        vertex: Function { library: &library, name: "nothing_of_that_name" },
        fragment: None,
        buffers: &[],
        attributes: &[],
        topology: Topology::Triangles,
        colors: &[],
    });
    assert!(matches!(missing, Err(Error::Compile(_))));
    // Commits: a frame that has not ended, one named twice, one that ran, a value that stands still.
    let queue = &scene.queue;
    let frame = &mut scene.frame;
    frame.begin().unwrap();
    assert!(gpu.commit(queue, &[frame], 1).is_err());
    frame.end().unwrap();
    assert!(gpu.commit(queue, &[frame, frame], 1).is_err());
    gpu.commit(queue, &[frame], 1).unwrap();
    assert!(gpu.commit(queue, &[frame], 2).is_err());
    assert!(gpu.commit(queue, &[], 1).is_err());
    gpu.commit(queue, &[], 2).unwrap();
    assert!(gpu.wait(queue, 2, 5_000_000_000).unwrap());
    assert!(!gpu.wait(queue, 3, 1_000_000).unwrap());
    // Calls in the wrong order.
    frame.begin().unwrap();
    frame.draw(Draw { topology: Topology::Triangles, first: 0, count: 3, first_instance: 0, instances: 1 });
    assert!(frame.end().is_err());
    frame.begin().unwrap();
    frame.copy_buffer(&scene.heap, 0, &scene.heap, 1, 16 * PAGE);
    assert!(frame.end().is_err());
    // A frame left open is dropped, and one is begun twice.
    frame.begin().unwrap();
    frame.begin().unwrap();
    let mut open = gpu.new_frame().unwrap();
    open.begin().unwrap();
    open.begin_pass(&[ColorAttachment { texture: &scene.texture, load: Load::DontCare, store: false }], None);
    drop(open);
}

#[test]
fn a_new_heap_is_zeroed_after_another_was_written_and_dropped() {
    let Some(gpu) = metal() else { return };
    for _ in 0..8 {
        let heap = gpu.new_heap(64 * PAGE).unwrap();
        let mut bytes = vec![1; 64 * PAGE as usize];
        gpu.read(&heap, 0, &mut bytes).unwrap();
        assert!(bytes.iter().all(|&byte| byte == 0));
        gpu.write(&heap, 0, &vec![0xaa; bytes.len()]).unwrap();
    }
}

/// Metal ends the process over a bad view or sampler, so each is refused before it is asked.
#[test]
fn views_and_samplers_that_metal_would_die_of_are_refused() {
    let Some(gpu) = metal() else { return };
    let heap = gpu.new_heap(16 * PAGE).unwrap();
    gpu.set_resident(&[&heap], &[]).unwrap();
    let desc = TextureDesc { sampled: true, levels: 3, layers: 6, ..TextureDesc::new(PixelFormat::RGBA8Unorm, 16, 16) };
    let texture = gpu.new_texture(&heap, 0, &desc).unwrap();
    let whole = ViewDesc {
        format: PixelFormat::RGBA8Unorm,
        shape: Shape::FlatArray,
        first_level: 0,
        levels: 3,
        first_layer: 0,
        layers: 6,
        swizzle: Swizzle::IDENTITY,
    };
    let good = [
        whole,
        ViewDesc { shape: Shape::Cube, ..whole },
        ViewDesc { shape: Shape::CubeArray, ..whole },
        ViewDesc { shape: Shape::Flat, first_level: 2, levels: 1, first_layer: 5, layers: 1, ..whole },
        ViewDesc { format: PixelFormat::RGBA8UnormSrgb, swizzle: [Swizzle::One; 4], ..whole },
    ];
    for view in good {
        let shown = gpu.new_view(&texture, &view).unwrap();
        assert_ne!(gpu.texture_id(&shown), gpu.texture_id(&texture), "{view:?}");
    }
    for view in [
        ViewDesc { levels: 4, ..whole },
        ViewDesc { levels: 0, ..whole },
        ViewDesc { first_level: 3, levels: 1, ..whole },
        ViewDesc { first_layer: u32::MAX, ..whole },
        ViewDesc { shape: Shape::Flat, ..whole },
        ViewDesc { shape: Shape::Cube, layers: 5, ..whole },
        ViewDesc { format: PixelFormat::R32Float, ..whole },
        ViewDesc { format: PixelFormat::RG8Unorm, ..whole },
        ViewDesc { format: PixelFormat::Depth32Float, ..whole },
    ] {
        assert!(gpu.new_view(&texture, &view).is_err(), "{view:?}");
    }
    let mutable = gpu.new_texture(&heap, 8 * PAGE, &TextureDesc { views: true, ..desc }).unwrap();
    for format in [PixelFormat::R32Float, PixelFormat::BGRA8Unorm, PixelFormat::RGB10A2Unorm] {
        gpu.new_view(&mutable, &ViewDesc { format, ..whole }).unwrap();
    }
    let sampler = SamplerDesc {
        min: Filter::Linear,
        mag: Filter::Linear,
        mip: Some(Filter::Linear),
        address: [Address::Repeat, Address::MirrorClampToEdge, Address::ClampToBorder],
        border: Border::OpaqueWhite,
        min_lod: -1.0,
        max_lod: 1000.0,
        anisotropy: 16,
        compare: Some(Compare::LessEqual),
        normalized: true,
    };
    let id = gpu.sampler_id(&gpu.new_sampler(&sampler).unwrap());
    assert_ne!(id, 0);
    for bad in [
        SamplerDesc { anisotropy: 0, ..sampler },
        SamplerDesc { anisotropy: 17, ..sampler },
        SamplerDesc { min_lod: f32::NAN, ..sampler },
        SamplerDesc { min_lod: 2.0, max_lod: 1.0, ..sampler },
        SamplerDesc { normalized: false, ..sampler },
    ] {
        assert!(gpu.new_sampler(&bad).is_err(), "{bad:?}");
    }
}
