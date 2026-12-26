//! What the driver's core asks of the GPU. [`crate::metal`] answers with Metal 4,
//! [`crate::fake`] by writing down what was asked.
//!
//! The rules every implementation keeps:
//!
//! - Ranges are checked where a value names a place in a [`Gpu::Heap`] or a texture; GPU addresses
//!   given to [`Frame::set_address`] are not, so the core checks what they come from.
//! - Nothing the GPU uses is kept alive by a frame. The caller keeps heaps, textures and pipelines
//!   until the frame's work is done.
//! - A failure is an [`Error`], never a panic. After [`Error::Lost`] every call may fail.

use std::fmt;

/// Heaps are whole numbers of these.
pub const PAGE: u64 = 16 << 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// No GPU with Metal 4.
    NoDevice,
    OutOfMemory,
    /// Metal's compiler refused the source, and why.
    Compile(String),
    /// The GPU gave up on work it was given, and why.
    Lost(String),
    /// A range outside its heap or texture, or calls in an order that makes no sense.
    Invalid(&'static str),
    Unsupported(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoDevice => f.write_str("no GPU with Metal 4"),
            Self::OutOfMemory => f.write_str("out of GPU memory"),
            Self::Compile(why) => write!(f, "Metal refused a shader: {why}"),
            Self::Lost(why) => write!(f, "the GPU stopped: {why}"),
            Self::Invalid(what) => write!(f, "invalid {what}"),
            Self::Unsupported(what) => write!(f, "unsupported {what}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub name: String,
    /// Metal's `registryID`.
    pub id: u64,
    /// The most memory that should be in use at once.
    pub memory: u64,
}

/// Metal's pixel formats, by Metal's names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PixelFormat {
    R8Unorm,
    RG8Unorm,
    RGBA8Unorm,
    RGBA8UnormSrgb,
    BGRA8Unorm,
    BGRA8UnormSrgb,
    RGB10A2Unorm,
    R16Float,
    RGBA16Float,
    R32Float,
    RGBA32Float,
    Depth32Float,
}

impl PixelFormat {
    /// The bytes of one pixel.
    pub fn size(self) -> u32 {
        match self {
            Self::R8Unorm => 1,
            Self::RG8Unorm | Self::R16Float => 2,
            Self::RGBA16Float => 8,
            Self::RGBA32Float => 16,
            _ => 4,
        }
    }
}

/// The formats of vertex attributes, by Metal's names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VertexFormat {
    Float,
    Float2,
    Float3,
    Float4,
    UChar4,
    UChar4Normalized,
    UInt,
    Int,
}

/// A two-dimensional texture with one level, one layer and one sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureDesc {
    pub format: PixelFormat,
    pub width: u32,
    pub height: u32,
    /// Whether a pass may draw to it.
    pub target: bool,
    /// Whether a shader may read it.
    pub sampled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Requirements {
    pub size: u64,
    pub align: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Topology {
    Points,
    Lines,
    LineStrip,
    Triangles,
    TriangleStrip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cull {
    None,
    Front,
    Back,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VertexBuffer {
    /// Metal's buffer index: `notvm_msl::layout::vertex_buffer_index`.
    pub index: u32,
    pub stride: u32,
    pub per_instance: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VertexAttribute {
    pub location: u32,
    /// Metal's buffer index, one of the pipeline's [`VertexBuffer`]s.
    pub index: u32,
    pub format: VertexFormat,
    pub offset: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ColorTarget {
    pub format: PixelFormat,
    /// Red 1, green 2, blue 4, alpha 8, as in Vulkan. Metal's bits are the other way round.
    pub write_mask: u8,
}

/// A function of a library.
#[derive(Debug)]
pub struct Function<'a, L> {
    pub library: &'a L,
    pub name: &'a str,
}

#[derive(Debug)]
pub struct PipelineDesc<'a, L> {
    pub vertex: Function<'a, L>,
    /// Without one nothing is drawn, only the vertex shader runs.
    pub fragment: Option<Function<'a, L>>,
    pub buffers: &'a [VertexBuffer],
    pub attributes: &'a [VertexAttribute],
    pub topology: Topology,
    pub colors: &'a [ColorTarget],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Load {
    /// Keeps what is there.
    Load,
    Clear([f32; 4]),
    /// Whatever: it is all drawn over.
    DontCare,
}

#[derive(Debug)]
pub struct ColorAttachment<'a, T> {
    pub texture: &'a T,
    pub load: Load,
    pub store: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Viewport {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub near: f32,
    pub far: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Draw {
    pub topology: Topology,
    pub first: u32,
    pub count: u32,
    pub first_instance: u32,
    pub instances: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawIndexed {
    pub topology: Topology,
    /// The GPU address of the first index, and the bytes that may be read from there.
    pub address: u64,
    pub length: u64,
    /// Indices of four bytes; otherwise of two.
    pub wide: bool,
    pub count: u32,
    pub vertex_offset: i32,
    pub first_instance: u32,
    pub instances: u32,
}

/// Where the rows of a picture are in a heap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rows {
    pub offset: u64,
    pub bytes_per_row: u32,
}

/// A GPU. One value is one device, shared by every thread.
pub trait Gpu: Send + Sync + Sized + 'static {
    /// Shared memory that the processor and the GPU both see. Buffers are ranges of it, and
    /// textures are placed in it.
    type Heap: Send + Sync;
    type Texture: Send + Sync;
    type Library: Send + Sync;
    type Pipeline: Send + Sync;
    type Queue: Send + Sync;
    type Frame: Frame<Self>;

    fn info(&self) -> &Info;

    /// A zeroed heap. `size` is a multiple of [`PAGE`]. The GPU cannot reach it until
    /// [`set_resident`](Self::set_resident).
    fn new_heap(&self, size: u64) -> Result<Self::Heap>;
    fn heap_size(&self, heap: &Self::Heap) -> u64;
    /// The GPU's address of the heap's first byte. It never changes.
    fn heap_address(&self, heap: &Self::Heap) -> u64;
    /// The processor's address of the first byte, good while the heap lives. Only the C interface,
    /// which must hand out pointers, has a use for it.
    fn heap_host_address(&self, heap: &Self::Heap) -> usize;
    /// The guest or the GPU may be writing the same bytes: a mix is what is read then.
    fn write(&self, heap: &Self::Heap, offset: u64, bytes: &[u8]) -> Result<()>;
    fn read(&self, heap: &Self::Heap, offset: u64, bytes: &mut [u8]) -> Result<()>;
    /// Changes what the GPU can reach, on every queue, and commits the change once.
    fn set_resident(&self, add: &[&Self::Heap], remove: &[&Self::Heap]) -> Result<()>;

    fn texture_requirements(&self, desc: &TextureDesc) -> Result<Requirements>;
    /// Places a texture at an offset that meets its requirements.
    fn new_texture(&self, heap: &Self::Heap, offset: u64, desc: &TextureDesc) -> Result<Self::Texture>;
    /// The number by which a shader finds the texture in a descriptor.
    fn texture_id(&self, texture: &Self::Texture) -> u64;

    /// Compiles Metal source. This takes tens of milliseconds.
    fn new_library(&self, source: &str) -> Result<Self::Library>;
    fn new_pipeline(&self, desc: &PipelineDesc<'_, Self::Library>) -> Result<Self::Pipeline>;

    fn new_queue(&self) -> Result<Self::Queue>;
    fn new_frame(&self) -> Result<Self::Frame>;
    /// Gives ended frames to the GPU in this order, then has it set the queue's counter to
    /// `value`, which must grow. An empty list only moves the counter. A frame runs once: it is
    /// begun again before the next commit.
    fn commit(&self, queue: &Self::Queue, frames: &[&Self::Frame], value: u64) -> Result<()>;
    /// The queue's counter, or [`Error::Lost`].
    fn completed(&self, queue: &Self::Queue) -> Result<u64>;
    /// Sleeps until the counter is at least `value`. False when `nanoseconds` have passed first.
    fn wait(&self, queue: &Self::Queue, value: u64, nanoseconds: u64) -> Result<bool>;
}

/// The commands of one submission and the memory they are in: Metal's command allocator, command
/// buffer and argument table. [`begin`](Self::begin) may only be called when the GPU is done with
/// the frame's last commit.
///
/// Calls in the wrong order, such as a draw outside a pass, are remembered and make
/// [`end`](Self::end) fail; so are the errors of calls that return nothing.
pub trait Frame<G: Gpu>: Send {
    fn begin(&mut self) -> Result<()>;
    fn end(&mut self) -> Result<()>;

    /// Starts a pass. The addresses of [`set_address`](Self::set_address) last from pass to pass;
    /// pipeline, viewport, scissor, culling and winding start anew.
    fn begin_pass(&mut self, colors: &[ColorAttachment<'_, G::Texture>]);
    fn end_pass(&mut self);
    fn set_pipeline(&mut self, pipeline: &G::Pipeline);
    fn set_viewport(&mut self, viewport: Viewport);
    /// It must lie inside the attachments.
    fn set_scissor(&mut self, rect: Rect);
    fn set_cull(&mut self, cull: Cull, front_counter_clockwise: bool);
    /// Puts a GPU address at a buffer index, for the vertex and the fragment shader alike. The next
    /// draws take it; earlier ones keep what they had.
    fn set_address(&mut self, index: u32, address: u64);
    fn draw(&mut self, draw: Draw);
    fn draw_indexed(&mut self, draw: DrawIndexed);

    /// Outside a pass: everything before is finished, and its writes seen, before anything after.
    /// Without it Metal 4 promises no order between passes and copies.
    fn barrier(&mut self);
    /// Outside a pass, like the copies after it.
    fn copy_buffer(&mut self, from: &G::Heap, from_offset: u64, to: &G::Heap, to_offset: u64, size: u64);
    fn copy_texture_to_buffer(&mut self, from: &G::Texture, area: Rect, to: &G::Heap, rows: Rows);
    fn copy_buffer_to_texture(&mut self, from: &G::Heap, rows: Rows, to: &G::Texture, area: Rect);
}
