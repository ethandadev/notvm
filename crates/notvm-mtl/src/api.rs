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
    Depth16Unorm,
    Depth32Float,
}

impl PixelFormat {
    /// The bytes of one pixel.
    pub fn size(self) -> u32 {
        match self {
            Self::R8Unorm => 1,
            Self::RG8Unorm | Self::R16Float | Self::Depth16Unorm => 2,
            Self::RGBA16Float => 8,
            Self::RGBA32Float => 16,
            _ => 4,
        }
    }

    pub fn is_depth(self) -> bool {
        matches!(self, Self::Depth16Unorm | Self::Depth32Float)
    }

    /// Whether the two differ in nothing but how the numbers are read: sRGB or not.
    pub fn differs_in_srgb_only(self, other: Self) -> bool {
        use PixelFormat::{BGRA8Unorm, BGRA8UnormSrgb, RGBA8Unorm, RGBA8UnormSrgb};
        matches!(
            (self, other),
            (RGBA8Unorm, RGBA8UnormSrgb)
                | (RGBA8UnormSrgb, RGBA8Unorm)
                | (BGRA8Unorm, BGRA8UnormSrgb)
                | (BGRA8UnormSrgb, BGRA8Unorm)
        )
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

/// A two-dimensional texture with one sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureDesc {
    pub format: PixelFormat,
    pub width: u32,
    pub height: u32,
    /// Whether a pass may draw to it.
    pub target: bool,
    /// Whether a shader may read it.
    pub sampled: bool,
    pub levels: u32,
    pub layers: u32,
    /// The bytes from one row to the next of a texture whose pixels lie in the heap as in a buffer,
    /// so that others can read them there. It has one level and one layer. `None` leaves the order
    /// of the pixels to Metal.
    pub bytes_per_row: Option<u32>,
    /// Whether a view or a copy may read it as another format of the same pixel size. Metal
    /// then does without some of its compression. sRGB and not are read as each other without it.
    pub views: bool,
}

impl TextureDesc {
    /// One level, one layer, in Metal's own order, for copies only.
    pub fn new(format: PixelFormat, width: u32, height: u32) -> Self {
        let (levels, layers, bytes_per_row) = (1, 1, None);
        Self { format, width, height, target: false, sampled: false, levels, layers, bytes_per_row, views: false }
    }

    /// The most levels a texture of this size can have: down to one of one pixel.
    pub fn most_levels(width: u32, height: u32) -> u32 {
        32 - width.max(height).leading_zeros()
    }

    /// Whether its pixels may be read as `format`: its own, or one of the same size that
    /// [`views`](Self::views) or sRGB allow. Depth is only ever itself.
    pub fn may_be_read_as(&self, format: PixelFormat) -> bool {
        let colour = !self.format.is_depth() && !format.is_depth() && self.format.size() == format.size();
        format == self.format || colour && (self.views || self.format.differs_in_srgb_only(format))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Flat,
    FlatArray,
    Cube,
    CubeArray,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Swizzle {
    Zero,
    One,
    Red,
    Green,
    Blue,
    Alpha,
}

impl Swizzle {
    pub const IDENTITY: [Self; 4] = [Self::Red, Self::Green, Self::Blue, Self::Alpha];
}

/// A part of a texture that shaders and passes see as a texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewDesc {
    pub format: PixelFormat,
    pub shape: Shape,
    pub first_level: u32,
    pub levels: u32,
    pub first_layer: u32,
    pub layers: u32,
    pub swizzle: [Swizzle; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Filter {
    Nearest,
    Linear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Address {
    Repeat,
    MirrorRepeat,
    ClampToEdge,
    MirrorClampToEdge,
    ClampToBorder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Border {
    TransparentBlack,
    OpaqueBlack,
    OpaqueWhite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Compare {
    Never,
    Less,
    Equal,
    LessEqual,
    Greater,
    NotEqual,
    GreaterEqual,
    Always,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SamplerDesc {
    pub min: Filter,
    pub mag: Filter,
    /// Between levels; `None` reads the first level of the view only.
    pub mip: Option<Filter>,
    pub address: [Address; 3],
    pub border: Border,
    pub min_lod: f32,
    pub max_lod: f32,
    /// 1 to 16; 1 is none.
    pub anisotropy: u8,
    pub compare: Option<Compare>,
    /// False when coordinates count pixels.
    pub normalized: bool,
}

/// What a draw does with the depth attachment. A pipeline that does not test compares
/// [`Compare::Always`] and does not write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DepthDesc {
    pub compare: Compare,
    pub write: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlendOp {
    Add,
    Subtract,
    ReverseSubtract,
    Min,
    Max,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Factor {
    Zero,
    One,
    SourceColor,
    OneMinusSourceColor,
    DestinationColor,
    OneMinusDestinationColor,
    SourceAlpha,
    OneMinusSourceAlpha,
    DestinationAlpha,
    OneMinusDestinationAlpha,
    BlendColor,
    OneMinusBlendColor,
    BlendAlpha,
    OneMinusBlendAlpha,
    SourceAlphaSaturated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BlendPart {
    pub op: BlendOp,
    pub source: Factor,
    pub destination: Factor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Blend {
    pub color: BlendPart,
    pub alpha: BlendPart,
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
    /// `None` writes the shader's colour as it is.
    pub blend: Option<Blend>,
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DepthLoad {
    Load,
    Clear(f32),
    DontCare,
}

#[derive(Debug)]
pub struct DepthAttachment<'a, T> {
    pub texture: &'a T,
    pub load: DepthLoad,
    pub store: bool,
}

/// The shaders that see an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stages {
    Vertex,
    Fragment,
    Both,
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

/// A rectangle of one level of one layer of a texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub level: u32,
    pub layer: u32,
    /// In pixels of the level.
    pub area: Rect,
}

impl From<Rect> for Part {
    /// Of the first level and layer.
    fn from(area: Rect) -> Self {
        Self { level: 0, layer: 0, area }
    }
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
    type Sampler: Send + Sync;
    type DepthState: Send + Sync;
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
    /// Lets `fill` write `len` bytes, every one of them, where they are to be: what it does not
    /// write has no meaning. Only for memory that no guest and no work of the GPU can reach
    /// meanwhile. This way copies; a GPU that can hand out the memory itself does.
    fn write_with(&self, heap: &Self::Heap, offset: u64, len: usize, fill: impl FnOnce(&mut [u8])) -> Result<()> {
        let mut bytes = vec![0; len];
        fill(&mut bytes);
        self.write(heap, offset, &bytes)
    }
    /// Changes what the GPU can reach, on every queue, and commits the change once.
    fn set_resident(&self, add: &[&Self::Heap], remove: &[&Self::Heap]) -> Result<()>;

    fn texture_requirements(&self, desc: &TextureDesc) -> Result<Requirements>;
    /// Places a texture at an offset that meets its requirements.
    fn new_texture(&self, heap: &Self::Heap, offset: u64, desc: &TextureDesc) -> Result<Self::Texture>;
    /// The number by which a shader finds the texture in a descriptor.
    fn texture_id(&self, texture: &Self::Texture) -> u64;
    /// A texture that shows a part of another, in the same memory. Its heap keeps the pixels, and
    /// the caller keeps the heap.
    fn new_view(&self, texture: &Self::Texture, desc: &ViewDesc) -> Result<Self::Texture>;
    fn new_sampler(&self, desc: &SamplerDesc) -> Result<Self::Sampler>;
    /// The number by which a shader finds the sampler in a descriptor.
    fn sampler_id(&self, sampler: &Self::Sampler) -> u64;
    fn new_depth_state(&self, desc: &DepthDesc) -> Result<Self::DepthState>;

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
    /// pipeline, viewport, scissor, culling, winding, depth state and blend colour start anew.
    fn begin_pass(
        &mut self,
        colors: &[ColorAttachment<'_, G::Texture>],
        depth: Option<DepthAttachment<'_, G::Texture>>,
    );
    fn end_pass(&mut self);
    fn set_pipeline(&mut self, pipeline: &G::Pipeline);
    fn set_viewport(&mut self, viewport: Viewport);
    /// It must lie inside the attachments.
    fn set_scissor(&mut self, rect: Rect);
    fn set_cull(&mut self, cull: Cull, front_counter_clockwise: bool);
    /// Without one depth is neither tested nor written.
    fn set_depth_state(&mut self, state: &G::DepthState);
    /// What [`Factor::BlendColor`] and its like stand for: red, green, blue, alpha.
    fn set_blend_color(&mut self, color: [f32; 4]);
    /// Puts a GPU address at a buffer index of these stages. What another stage has there may stay
    /// or change. The next draws take it; earlier ones keep what they had.
    fn set_address(&mut self, stages: Stages, index: u32, address: u64);
    fn draw(&mut self, draw: Draw);
    fn draw_indexed(&mut self, draw: DrawIndexed);

    /// Outside a pass: everything before is finished, and its writes seen, before anything after.
    /// Without it Metal 4 promises no order between passes and copies.
    fn barrier(&mut self);
    /// Outside a pass, like the copies after it.
    fn copy_buffer(&mut self, from: &G::Heap, from_offset: u64, to: &G::Heap, to_offset: u64, size: u64);
    fn copy_texture_to_buffer(&mut self, from: &G::Texture, part: Part, to: &G::Heap, rows: Rows);
    fn copy_buffer_to_texture(&mut self, from: &G::Heap, rows: Rows, to: &G::Texture, part: Part);
    /// Between formats of one pixel size. The areas have one size, and do not overlap.
    fn copy_texture(&mut self, from: &G::Texture, from_part: Part, to: &G::Texture, to_part: Part);
}
