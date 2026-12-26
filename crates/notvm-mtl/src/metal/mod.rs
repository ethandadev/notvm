//! Metal 4. **A stub:** the bindings are a task of milestone V0. Until then there is no device,
//! and every method below is out of reach.

use crate::api::*;

/// The Mac's GPU.
pub struct Metal {
    never: Never,
}

/// A value that cannot be made.
enum Never {}

impl Metal {
    /// The default device, or [`Error::NoDevice`] where Metal 4 is missing (before macOS 26, and on
    /// GitHub's Macs): tests that draw end there without failing.
    pub fn new() -> Result<Self> {
        Err(Error::NoDevice)
    }
}

pub struct Heap(Never);
pub struct Texture(Never);
pub struct Library(Never);
pub struct Pipeline(Never);
pub struct Queue(Never);
pub struct Frames(Never);

macro_rules! never {
    ($(fn $name:ident($($arg:ident: $kind:ty),*) $(-> $out:ty)?;)*) => {
        $(fn $name(&self, $($arg: $kind),*) $(-> $out)? {
            let _ = ($($arg,)*);
            match self.never {}
        })*
    };
}

impl Gpu for Metal {
    type Heap = Heap;
    type Texture = Texture;
    type Library = Library;
    type Pipeline = Pipeline;
    type Queue = Queue;
    type Frame = Frames;

    never! {
        fn info() -> &Info;
        fn new_heap(size: u64) -> Result<Heap>;
        fn heap_size(heap: &Heap) -> u64;
        fn heap_address(heap: &Heap) -> u64;
        fn heap_host_address(heap: &Heap) -> usize;
        fn write(heap: &Heap, offset: u64, bytes: &[u8]) -> Result<()>;
        fn read(heap: &Heap, offset: u64, bytes: &mut [u8]) -> Result<()>;
        fn set_resident(add: &[&Heap], remove: &[&Heap]) -> Result<()>;
        fn texture_requirements(desc: &TextureDesc) -> Result<Requirements>;
        fn new_texture(heap: &Heap, offset: u64, desc: &TextureDesc) -> Result<Texture>;
        fn texture_id(texture: &Texture) -> u64;
        fn new_library(source: &str) -> Result<Library>;
        fn new_pipeline(desc: &PipelineDesc<'_, Library>) -> Result<Pipeline>;
        fn new_queue() -> Result<Queue>;
        fn new_frame() -> Result<Frames>;
        fn commit(queue: &Queue, frames: &[&Frames], value: u64) -> Result<()>;
        fn completed(queue: &Queue) -> Result<u64>;
        fn wait(queue: &Queue, value: u64, nanoseconds: u64) -> Result<bool>;
    }
}

macro_rules! never_frame {
    ($(fn $name:ident($($arg:ident: $kind:ty),*) $(-> $out:ty)?;)*) => {
        $(fn $name(&mut self, $($arg: $kind),*) $(-> $out)? {
            let _ = ($($arg,)*);
            match self.0 {}
        })*
    };
}

impl Frame<Metal> for Frames {
    never_frame! {
        fn begin() -> Result<()>;
        fn end() -> Result<()>;
        fn begin_pass(colors: &[ColorAttachment<'_, Texture>]);
        fn end_pass();
        fn set_pipeline(pipeline: &Pipeline);
        fn set_viewport(viewport: Viewport);
        fn set_scissor(rect: Rect);
        fn set_cull(cull: Cull, front_counter_clockwise: bool);
        fn set_address(index: u32, address: u64);
        fn draw(draw: Draw);
        fn draw_indexed(draw: DrawIndexed);
        fn barrier();
        fn copy_buffer(from: &Heap, from_offset: u64, to: &Heap, to_offset: u64, size: u64);
        fn copy_texture_to_buffer(from: &Texture, area: Rect, to: &Heap, rows: Rows);
        fn copy_buffer_to_texture(from: &Heap, rows: Rows, to: &Texture, area: Rect);
    }
}
