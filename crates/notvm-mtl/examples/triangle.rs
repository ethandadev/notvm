//! The bench's triangle and its 10,000 heavy draws through [`Gpu`], on the Mac's GPU, with the
//! picture read back and checked. It prints medians:
//!
//! `cargo run --release -p notvm-mtl --example triangle`
//!
//! The shaders are copies of `crates/notvm-msl/src/reference`, so a draw's data is laid out as
//! `notvm_msl::layout` says: a root at buffer 0, the vertex buffer of binding 0 at buffer 1.

use std::time::Instant;

use notvm_mtl::api::*;
use notvm_mtl::metal::{Frames, Heap, Library, Metal, Pipeline, Queue, Texture};

const VERTEX: &str = "
#include <metal_stdlib>
using namespace metal;

struct Descriptor { ulong first; ulong second; };
struct Root {
    constant Descriptor* set0; // byte 0
    uint dynamic0;             // byte 8, then nothing up to byte 16
    uint nothing;
    float4x4 m;                // byte 16: the push constants
};
struct U { float4 c; };
struct In { float4 pos [[attribute(0)]]; };
struct Out { float4 position [[position]]; float4 col [[user(locn0)]]; };

vertex Out vertex_main(In in [[stage_in]], constant Root& root [[buffer(0)]]) {
    constant U& u = *reinterpret_cast<constant U*>(root.set0[0].first + root.dynamic0);
    Out out;
    out.position = root.m * in.pos;
    out.col = u.c;
    out.position.y = -out.position.y;
    return out;
}
";

const FRAGMENT: &str = "
#include <metal_stdlib>
using namespace metal;

struct In { float4 col [[user(locn0)]]; };

fragment float4 fragment_main(In in [[stage_in]]) {
    return in.col * 1.0;
}
";

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;
const DRAWS: u32 = 10_000;
const ROOT: u64 = 80;

// Where things are in the one heap.
const VERTICES: u64 = 0;
const UNIFORMS: u64 = 64 << 10;
const SET: u64 = 192 << 10;
const ROOTS: u64 = 256 << 10;
const PICTURE: u64 = 2 << 20;
const TEXTURE: u64 = 8 << 20;
const HEAP: u64 = 16 << 20;

struct Bench {
    gpu: Metal,
    heap: Heap,
    texture: Texture,
    queue: Queue,
    frame: Frames,
    pipelines: [Pipeline; 2],
    value: u64,
}

fn floats(values: impl IntoIterator<Item = f32>) -> Vec<u8> {
    values.into_iter().flat_map(f32::to_le_bytes).collect()
}

fn pipeline(gpu: &Metal, vertex: &Library, fragment: &Library, write_mask: u8) -> Result<Pipeline> {
    gpu.new_pipeline(&PipelineDesc {
        vertex: Function { library: vertex, name: "vertex_main" },
        fragment: Some(Function { library: fragment, name: "fragment_main" }),
        buffers: &[VertexBuffer { index: 1, stride: 16, per_instance: false }],
        attributes: &[VertexAttribute { location: 0, index: 1, format: VertexFormat::Float4, offset: 0 }],
        topology: Topology::Triangles,
        colors: &[ColorTarget { format: PixelFormat::BGRA8Unorm, write_mask, blend: None }],
    })
}

impl Bench {
    fn new(gpu: Metal) -> Result<Self> {
        let heap = gpu.new_heap(HEAP)?;
        gpu.set_resident(&[&heap], &[])?;
        let desc = TextureDesc { target: true, ..TextureDesc::new(PixelFormat::BGRA8Unorm, WIDTH, HEIGHT) };
        let texture = gpu.new_texture(&heap, TEXTURE, &desc)?;
        let triangle = [-0.1, -0.1, 0.0, 1.0, 0.1, -0.1, 0.0, 1.0, 0.0, 0.1, 0.0, 1.0];
        gpu.write(&heap, VERTICES, &floats([triangle; 64].concat()))?;
        gpu.write(&heap, UNIFORMS, &floats([0.5; 32 << 10]))?;
        // One descriptor: the uniform buffer's address and the bytes that may be reached.
        let buffer = [gpu.heap_address(&heap) + UNIFORMS, 128 << 10];
        gpu.write(&heap, SET, &buffer.map(u64::to_le_bytes).concat())?;
        let vertex = gpu.new_library(VERTEX)?;
        let full = gpu.new_library(FRAGMENT)?;
        // The bench's second shader halves the colour, and its pipeline leaves alpha alone.
        let half = gpu.new_library(&FRAGMENT.replace("* 1.0", "* 0.5"))?;
        let pipelines = [pipeline(&gpu, &vertex, &full, 15)?, pipeline(&gpu, &vertex, &half, 7)?];
        let queue = gpu.new_queue()?;
        let frame = gpu.new_frame()?;
        Ok(Self { gpu, heap, texture, queue, frame, pipelines, value: 0 })
    }

    /// Records a frame of `draws`: at every draw another vertex buffer offset, dynamic offset and
    /// matrix, and every ten draws another pipeline.
    fn record(&mut self, draws: u32) -> Result<()> {
        let address = self.gpu.heap_address(&self.heap);
        let mut root = [0; ROOT as usize];
        root[..8].copy_from_slice(&(address + SET).to_le_bytes());
        // A tenth of the triangle's size, moved right by the number of the draw.
        for (at, value) in [(0, 0.1f32), (5, 0.1), (10, 1.0), (15, 1.0)] {
            root[16 + at * 4..][..4].copy_from_slice(&value.to_le_bytes());
        }
        let frame = &mut self.frame;
        frame.begin()?;
        let load = Load::Clear([0.0, 0.0, 1.0, 1.0]);
        frame.begin_pass(&[ColorAttachment { texture: &self.texture, load, store: true }], None);
        frame.set_pipeline(&self.pipelines[0]);
        for i in 0..draws {
            if i % 10 == 0 {
                frame.set_pipeline(&self.pipelines[((i / 10) & 1) as usize]);
            }
            frame.set_address(Stages::Both, 1, address + VERTICES + u64::from(i & 15) * 48);
            root[8..12].copy_from_slice(&((i & 255) * 16).to_le_bytes());
            root[16 + 12 * 4..][..4].copy_from_slice(&(i as f32 * 1e-4).to_le_bytes());
            let at = ROOTS + u64::from(i) * ROOT;
            self.gpu.write(&self.heap, at, &root)?;
            frame.set_address(Stages::Both, 0, address + at);
            let draw = Draw { topology: Topology::Triangles, first: 0, count: 3, first_instance: 0, instances: 1 };
            frame.draw(draw);
        }
        frame.end_pass();
        frame.end()
    }

    /// Commits the frame, if asked with it, and waits.
    fn submit(&mut self, frame: bool) -> Result<()> {
        self.value += 1;
        let frames: &[&Frames] = if frame { &[&self.frame] } else { &[] };
        self.gpu.commit(&self.queue, frames, self.value)?;
        while !self.gpu.wait(&self.queue, self.value, 1_000_000_000)? {}
        Ok(())
    }

    /// The bytes of the pixel at `x`, `y`: blue, green, red, alpha.
    fn pixel(&self, x: u32, y: u32) -> Result<[u8; 4]> {
        let mut pixel = [0; 4];
        self.gpu.read(&self.heap, PICTURE + u64::from((y * WIDTH + x) * 4), &mut pixel)?;
        Ok(pixel)
    }

    fn copy_picture(&mut self) -> Result<()> {
        self.frame.begin()?;
        self.frame.barrier();
        let area = Rect { x: 0, y: 0, width: WIDTH, height: HEIGHT };
        let rows = Rows { offset: PICTURE, bytes_per_row: WIDTH * 4 };
        self.frame.copy_texture_to_buffer(&self.texture, area.into(), &self.heap, rows);
        self.frame.end()?;
        self.submit(true)
    }

    /// Draws once and checks the middle of the picture and a corner.
    fn check(&mut self, draws: u32, middle: [u8; 4]) -> Result<()> {
        self.record(draws)?;
        self.submit(true)?;
        self.copy_picture()?;
        let (got, corner) = (self.pixel(WIDTH / 2, HEIGHT / 2)?, self.pixel(2, 2)?);
        // Half of 255 may round either way.
        let near = got.iter().zip(middle).all(|(&got, want)| got.abs_diff(want) <= 1);
        assert!(near, "{draws} draws: the middle is {got:?}, not {middle:?}");
        assert_eq!(corner, [255, 0, 0, 255], "{draws} draws: the corner is not the clear colour");
        println!("{draws} draws: the middle is {got:?}, the corner {corner:?}");
        Ok(())
    }
}

fn report(name: &str, mut times: Vec<f64>) {
    times.sort_by(f64::total_cmp);
    let at = |tenths: usize| times[times.len() * tenths / 10];
    println!("{name:<44} median {:.4}  p10 {:.4}  p90 {:.4} ms", at(5), at(1), at(9));
}

fn milliseconds(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1e3
}

fn main() -> Result<()> {
    let gpu = match Metal::new() {
        Ok(gpu) => gpu,
        Err(Error::NoDevice) => {
            println!("no GPU with Metal 4 here: nothing drawn");
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    println!("{}", gpu.info().name);
    let mut bench = Bench::new(gpu)?;
    bench.check(1, [128, 128, 128, 128])?;
    // The last draws to reach the middle are of the half pipeline, which keeps the alpha.
    bench.check(DRAWS, [64, 64, 64, 128])?;

    let warm = 20;
    for (name, draws, rounds) in [("clear + 1 triangle", 1, 1500), ("10k draws, heavy state", DRAWS, 60)] {
        let (mut record, mut whole) = (Vec::new(), Vec::new());
        for round in 0..rounds + warm {
            let start = Instant::now();
            bench.record(draws)?;
            let recorded = milliseconds(start);
            bench.submit(true)?;
            if round >= warm {
                record.push(recorded);
                whole.push(milliseconds(start));
            }
        }
        report(&format!("{name}: record"), record);
        report(&format!("{name}: whole"), whole);
    }
    let mut empty = Vec::new();
    for round in 0..1500 + warm {
        let start = Instant::now();
        bench.submit(false)?;
        if round >= warm {
            empty.push(milliseconds(start));
        }
    }
    report("submit nothing and wait", empty);
    let mut empty = Vec::new();
    for round in 0..1500 + warm {
        let start = Instant::now();
        bench.frame.begin()?;
        bench.frame.end()?;
        bench.submit(true)?;
        if round >= warm {
            empty.push(milliseconds(start));
        }
    }
    report("an empty frame and wait", empty);
    Ok(())
}
