//! What recording and encoding the bench's heavy draws costs the processor, through [`Device`]: on
//! a GPU whose calls do nothing, which leaves the core's own time, and on the Mac's GPU. Nothing is
//! submitted. Run it in release:
//!
//! `cargo run --release -p notvm-vk --example record_cost`

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use notvm_mtl::api::{
    ColorAttachment, DepthAttachment, DepthDesc, Draw, DrawIndexed, Error, Part, PipelineDesc, Result, SamplerDesc,
    Stages, TextureDesc, ViewDesc,
};
use notvm_mtl::{Frame, Gpu, Info, PAGE};
use notvm_vk::{Attachment, Cmd, CommandBuffer, Cull, Load, Rect, Requirements, Viewport};

#[path = "../tests/common/mod.rs"]
mod common;

use common::Scene;

const DRAWS: u32 = 10_000;
const ROUNDS: usize = 41;

/// A GPU that does nothing. Its heaps are real memory, so that what the core writes costs what it
/// costs.
struct Nothing(Info);

struct Heap {
    bytes: Mutex<Vec<u8>>,
    address: u64,
}

struct Empty;

impl Nothing {
    fn new() -> Self {
        Self(Info { name: "nothing".into(), id: 0, memory: 1 << 30 })
    }

    fn with<R>(heap: &Heap, offset: u64, len: usize, f: impl FnOnce(&mut [u8]) -> R) -> Result<R> {
        let mut bytes = heap.bytes.lock().unwrap_or_else(PoisonError::into_inner);
        let at = offset as usize;
        let range = bytes.get_mut(at..at + len).ok_or(Error::Invalid("range of a heap"))?;
        Ok(f(range))
    }
}

impl Gpu for Nothing {
    type Heap = Heap;
    type Texture = Empty;
    type Library = Empty;
    type Pipeline = Empty;
    type Sampler = Empty;
    type DepthState = Empty;
    type Queue = Empty;
    type Frame = Empty;

    fn info(&self) -> &Info {
        &self.0
    }

    fn new_heap(&self, size: u64) -> Result<Heap> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let number = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(Heap { bytes: Mutex::new(vec![0; size as usize]), address: number << 36 })
    }

    fn heap_size(&self, heap: &Heap) -> u64 {
        heap.bytes.lock().unwrap_or_else(PoisonError::into_inner).len() as u64
    }

    fn heap_address(&self, heap: &Heap) -> u64 {
        heap.address
    }

    fn heap_host_address(&self, _: &Heap) -> usize {
        0
    }

    fn write(&self, heap: &Heap, offset: u64, bytes: &[u8]) -> Result<()> {
        Self::with(heap, offset, bytes.len(), |to| to.copy_from_slice(bytes))
    }

    // As the Mac's GPU does it, without a copy.
    fn write_with(&self, heap: &Heap, offset: u64, len: usize, fill: impl FnOnce(&mut [u8])) -> Result<()> {
        Self::with(heap, offset, len, fill)
    }

    fn read(&self, heap: &Heap, offset: u64, bytes: &mut [u8]) -> Result<()> {
        Self::with(heap, offset, bytes.len(), |from| bytes.copy_from_slice(from))
    }

    fn set_resident(&self, _: &[&Heap], _: &[&Heap]) -> Result<()> {
        Ok(())
    }

    fn texture_requirements(&self, _: &TextureDesc) -> Result<Requirements> {
        Ok(Requirements { size: PAGE, align: PAGE })
    }

    fn new_texture(&self, _: &Heap, _: u64, _: &TextureDesc) -> Result<Empty> {
        Ok(Empty)
    }

    fn texture_id(&self, _: &Empty) -> u64 {
        0
    }

    fn new_view(&self, _: &Empty, _: &ViewDesc) -> Result<Empty> {
        Ok(Empty)
    }

    fn new_sampler(&self, _: &SamplerDesc) -> Result<Empty> {
        Ok(Empty)
    }

    fn sampler_id(&self, _: &Empty) -> u64 {
        0
    }

    fn new_depth_state(&self, _: &DepthDesc) -> Result<Empty> {
        Ok(Empty)
    }

    fn new_library(&self, _: &str) -> Result<Empty> {
        Ok(Empty)
    }

    fn new_pipeline(&self, _: &PipelineDesc<'_, Empty>) -> Result<Empty> {
        Ok(Empty)
    }

    fn new_queue(&self) -> Result<Empty> {
        Ok(Empty)
    }

    fn new_frame(&self) -> Result<Empty> {
        Ok(Empty)
    }

    fn commit(&self, _: &Empty, _: &[&Empty], _: u64) -> Result<()> {
        Ok(())
    }

    fn completed(&self, _: &Empty) -> Result<u64> {
        Ok(u64::MAX)
    }

    fn wait(&self, _: &Empty, _: u64, _: u64) -> Result<bool> {
        Ok(true)
    }
}

impl Frame<Nothing> for Empty {
    fn begin(&mut self) -> Result<()> {
        Ok(())
    }
    fn end(&mut self) -> Result<()> {
        Ok(())
    }
    fn begin_pass(&mut self, _: &[ColorAttachment<'_, Empty>], _: Option<DepthAttachment<'_, Empty>>) {}
    fn set_depth_state(&mut self, _: &Empty) {}
    fn set_blend_color(&mut self, _: [f32; 4]) {}
    fn end_pass(&mut self) {}
    fn set_pipeline(&mut self, _: &Empty) {}
    fn set_viewport(&mut self, _: Viewport) {}
    fn set_scissor(&mut self, _: Rect) {}
    fn set_cull(&mut self, _: Cull, _: bool) {}
    fn set_address(&mut self, _: Stages, _: u32, _: u64) {}
    fn draw(&mut self, _: Draw) {}
    fn draw_indexed(&mut self, _: DrawIndexed) {}
    fn barrier(&mut self) {}
    fn copy_buffer(&mut self, _: &Heap, _: u64, _: &Heap, _: u64, _: u64) {}
    fn copy_texture_to_buffer(&mut self, _: &Empty, _: Part, _: &Heap, _: notvm_mtl::api::Rows) {}
    fn copy_buffer_to_texture(&mut self, _: &Heap, _: notvm_mtl::api::Rows, _: &Empty, _: Part) {}
    fn copy_texture(&mut self, _: &Empty, _: Part, _: &Empty, _: Part) {}
}

/// Which of the commands of a heavy draw are recorded before each draw.
#[derive(Clone, Copy, Default)]
struct Parts {
    vertex: bool,
    sets: bool,
    push: bool,
}

/// The median times of recording the pushes and of ending, which encodes.
fn measure<G: Gpu>(scene: &Scene<G>, parts: Parts) -> (Duration, Duration) {
    let device = &scene.device;
    let area = Rect { x: 0, y: 0, width: common::WIDTH, height: common::HEIGHT };
    let colors = [Attachment { view: scene.view, load: Load::Load, store: true }];
    let matrices: Vec<[u8; 64]> = (0..DRAWS)
        .map(|i| {
            let mut bytes = [0; 64];
            bytes[..4].copy_from_slice(&(i as f32).to_le_bytes());
            bytes
        })
        .collect();
    let (mut record, mut encode) = (Vec::new(), Vec::new());
    // One command buffer, recorded again each round, as a program does.
    let mut buffer = CommandBuffer::default();
    for _ in 0..ROUNDS {
        let start = Instant::now();
        device.begin(&mut buffer, false).expect("begin");
        device.push(&mut buffer, Cmd::BeginRendering { area, colors: &colors, depth: None });
        device.push(&mut buffer, Cmd::BindPipeline(scene.pipelines[0]));
        device.push(&mut buffer, Cmd::BindVertex { first: 0, buffers: &[(Some(scene.vertices), 0)] });
        let sets = [scene.set];
        device.push(&mut buffer, Cmd::BindSets { layout: scene.layout, first: 0, sets: &sets, dynamic_offsets: &[0] });
        for i in 0..DRAWS {
            if i % 10 == 0 {
                device.push(&mut buffer, Cmd::BindPipeline(scene.pipelines[((i / 10) & 1) as usize]));
            }
            if parts.vertex {
                device.push(
                    &mut buffer,
                    Cmd::BindVertex { first: 0, buffers: &[(Some(scene.vertices), u64::from(i & 15) * 48)] },
                );
            }
            if parts.sets {
                let dynamic_offsets = &[(i & 255) * 16];
                device
                    .push(&mut buffer, Cmd::BindSets { layout: scene.layout, first: 0, sets: &sets, dynamic_offsets });
            }
            if parts.push {
                device.push(&mut buffer, Cmd::Push { layout: scene.layout, offset: 0, data: &matrices[i as usize] });
            }
            device.push(&mut buffer, Cmd::Draw { vertices: 3, instances: 1, first_vertex: 0, first_instance: 0 });
        }
        device.push(&mut buffer, Cmd::EndRendering);
        record.push(start.elapsed());
        let start = Instant::now();
        device.end(&mut buffer).expect("end");
        encode.push(start.elapsed());
    }
    record.sort();
    encode.sort();
    (record[ROUNDS / 2], encode[ROUNDS / 2])
}

fn report<G: Gpu>(gpu: G, on: &str) {
    let scene = common::scene(gpu, |_, _| {}).expect("scene");
    println!("on {on}");
    println!("{:<34}{:>8}{:>8}{:>8}", "a draw and before it", "record", "encode", "both");
    let parts = |vertex, sets, push| Parts { vertex, sets, push };
    for (name, parts) in [
        ("nothing", Parts::default()),
        ("vertex buffer", parts(true, false, false)),
        ("vertex buffer, set", parts(true, true, false)),
        ("vertex buffer, set, push (heavy)", parts(true, true, true)),
    ] {
        let (record, encode) = measure(&scene, parts);
        let each = |time: Duration| time.as_secs_f64() * 1e9 / f64::from(DRAWS);
        println!("{name:<34}{:>8.1}{:>8.1}{:>8.1}", each(record), each(encode), each(record + encode));
    }
}

fn main() {
    println!("medians of {ROUNDS} rounds of {DRAWS} draws, ns a draw; every ten draws another pipeline");
    report(Nothing::new(), "a GPU that does nothing");
    match notvm_mtl::metal::Metal::new() {
        Ok(metal) => report(metal, "the Mac's GPU"),
        Err(error) => println!("no GPU with Metal 4 here: {error:?}"),
    }
}
