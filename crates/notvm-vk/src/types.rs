//! What front ends say to the core.

pub use notvm_msl::{Binding, DescriptorKind};
pub use notvm_mtl::api::{
    Address, Blend, BlendOp, BlendPart, Border, Compare, Cull, DepthDesc, DepthLoad, Factor, Filter, Load, Part, Rect,
    Requirements, SamplerDesc, Shape, Swizzle, Topology, Viewport,
};

use crate::descriptor::Set;
use crate::objects::{Buffer, Image, PipelineLayout, Sampler, View};
use crate::pipeline::{Pipeline, Shader};
use crate::{Error, Format, Id, Result};

/// A range inside something that has a size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub offset: u64,
    /// `None` is Vulkan's `VK_WHOLE_SIZE`: up to the end.
    pub size: Option<u64>,
}

impl Range {
    pub fn new(offset: u64, size: u64) -> Self {
        Self { offset, size: Some(size) }
    }

    pub fn from(offset: u64) -> Self {
        Self { offset, size: None }
    }

    /// Its size, if it lies inside `total` bytes.
    pub fn check(self, total: u64) -> Result<u64> {
        let left = total.checked_sub(self.offset).ok_or(Error::Range)?;
        match self.size {
            None => Ok(left),
            Some(size) if size <= left => Ok(size),
            Some(_) => Err(Error::Range),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferDesc {
    pub size: u64,
}

/// A two-dimensional image with one sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageDesc {
    pub format: Format,
    pub width: u32,
    pub height: u32,
    /// Whether it may be an attachment, of colour or depth as its format says.
    pub target: bool,
    pub sampled: bool,
    pub levels: u32,
    pub layers: u32,
    /// `VK_IMAGE_TILING_LINEAR`: the rows lie in memory as [`Device::linear_rows`] says, for the
    /// processor or another device to read. One level, one layer.
    ///
    /// [`Device::linear_rows`]: crate::Device::linear_rows
    pub linear: bool,
    /// `VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT`: views and copies may read it as another format of
    /// the same size. sRGB and not are read as each other without it.
    pub mutable: bool,
}

impl ImageDesc {
    /// One level and one layer, for copies only.
    pub fn new(format: Format, width: u32, height: u32) -> Self {
        let (levels, layers, linear) = (1, 1, false);
        Self { format, width, height, target: false, sampled: false, levels, layers, linear, mutable: false }
    }
}

/// What a view shows of its image. `None` is Vulkan's `VK_REMAINING_*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewDesc {
    pub format: Format,
    pub shape: Shape,
    pub first_level: u32,
    pub levels: Option<u32>,
    pub first_layer: u32,
    pub layers: Option<u32>,
    pub swizzle: [Swizzle; 4],
}

impl ViewDesc {
    /// The whole of an image with one layer.
    pub fn whole(format: Format) -> Self {
        Self {
            format,
            shape: Shape::Flat,
            first_level: 0,
            levels: None,
            first_layer: 0,
            layers: None,
            swizzle: Swizzle::IDENTITY,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolDesc {
    pub max_sets: u32,
    /// Descriptors of all kinds together.
    pub descriptors: u32,
}

/// A new value for one descriptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Write<'a, G: notvm_mtl::Gpu> {
    pub set: Id<Set<G>>,
    pub binding: u32,
    pub element: u32,
    pub values: &'a [Value<G>],
}

/// What a descriptor is to name.
#[derive(Debug, PartialEq, Eq)]
pub enum Value<G: notvm_mtl::Gpu> {
    Buffer {
        buffer: Id<Buffer<G>>,
        range: Range,
    },
    /// A sampled image.
    Image {
        view: Id<View<G>>,
    },
    Sampler {
        sampler: Id<Sampler<G>>,
    },
    ImageAndSampler {
        view: Id<View<G>>,
        sampler: Id<Sampler<G>>,
    },
}

impl<G: notvm_mtl::Gpu> Clone for Value<G> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<G: notvm_mtl::Gpu> Copy for Value<G> {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageDesc {
    pub shader: Id<Shader>,
    pub entry: String,
    /// As in `notvm_msl::Options`.
    pub specialization: Vec<(u32, u32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VertexBinding {
    pub binding: u32,
    pub stride: u32,
    pub per_instance: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VertexAttribute {
    pub location: u32,
    pub binding: u32,
    pub format: Format,
    pub offset: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorTarget {
    pub format: Format,
    /// Vulkan's bits: red 1, green 2, blue 4, alpha 8.
    pub write_mask: u8,
    /// `None` when blending is off.
    pub blend: Option<Blend>,
}

/// How a pipeline uses the depth attachment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DepthTarget {
    pub format: Format,
    /// With the test off: [`Compare::Always`], and no writing.
    pub test: DepthDesc,
}

/// A graphics pipeline for dynamic rendering. A front end turns a render pass into this. Stencils
/// and more samples than one are later milestones: a front end that is asked for them refuses.
#[derive(Clone, Debug, PartialEq)]
pub struct PipelineDesc<G: notvm_mtl::Gpu> {
    pub layout: Id<PipelineLayout<G>>,
    pub vertex: StageDesc,
    pub fragment: Option<StageDesc>,
    pub bindings: Vec<VertexBinding>,
    pub attributes: Vec<VertexAttribute>,
    pub topology: Topology,
    pub cull: Cull,
    pub front_counter_clockwise: bool,
    pub colors: Vec<ColorTarget>,
    /// `None` when the rendering has no depth attachment.
    pub depth: Option<DepthTarget>,
    /// `None` when it is set by a command, or no blending asks for it.
    pub blend_color: Option<[f32; 4]>,
    /// `None` when it is set by a command.
    pub viewport: Option<Viewport>,
    pub scissor: Option<Rect>,
}

#[derive(Debug, PartialEq)]
pub struct Attachment<G: notvm_mtl::Gpu> {
    pub view: Id<View<G>>,
    pub load: Load,
    pub store: bool,
}

impl<G: notvm_mtl::Gpu> Clone for Attachment<G> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<G: notvm_mtl::Gpu> Copy for Attachment<G> {}

#[derive(Debug, PartialEq)]
pub struct DepthAttachment<G: notvm_mtl::Gpu> {
    pub view: Id<View<G>>,
    pub load: DepthLoad,
    pub store: bool,
}

impl<G: notvm_mtl::Gpu> Clone for DepthAttachment<G> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<G: notvm_mtl::Gpu> Copy for DepthAttachment<G> {}

/// A command of a command buffer. It borrows what a front end already has, so that recording
/// copies once.
#[derive(Debug, PartialEq)]
pub enum Cmd<'a, G: notvm_mtl::Gpu> {
    BeginRendering {
        /// Only this part may change.
        area: Rect,
        colors: &'a [Attachment<G>],
        depth: Option<DepthAttachment<G>>,
    },
    EndRendering,
    BindPipeline(Id<Pipeline<G>>),
    BindVertex {
        first: u32,
        /// `None` unbinds.
        buffers: &'a [(Option<Id<Buffer<G>>>, u64)],
    },
    BindIndex {
        buffer: Id<Buffer<G>>,
        offset: u64,
        wide: bool,
    },
    BindSets {
        layout: Id<PipelineLayout<G>>,
        first: u32,
        sets: &'a [Id<Set<G>>],
        /// For all dynamic buffers of `sets`, by set, then binding, then element.
        dynamic_offsets: &'a [u32],
    },
    Push {
        layout: Id<PipelineLayout<G>>,
        offset: u32,
        data: &'a [u8],
    },
    SetViewport(Viewport),
    SetScissor(Rect),
    SetBlendColor([f32; 4]),
    Draw {
        vertices: u32,
        instances: u32,
        first_vertex: u32,
        first_instance: u32,
    },
    DrawIndexed {
        indices: u32,
        instances: u32,
        first_index: u32,
        vertex_offset: i32,
        first_instance: u32,
    },
    CopyBuffer {
        from: Id<Buffer<G>>,
        from_offset: u64,
        to: Id<Buffer<G>>,
        to_offset: u64,
        size: u64,
    },
    CopyImageToBuffer {
        image: Id<Image<G>>,
        part: Part,
        buffer: Id<Buffer<G>>,
        copy: Rows,
    },
    CopyBufferToImage {
        buffer: Id<Buffer<G>>,
        copy: Rows,
        image: Id<Image<G>>,
        part: Part,
    },
    /// The parts have one size.
    CopyImage {
        from: Id<Image<G>>,
        from_part: Part,
        to: Id<Image<G>>,
        to_part: Part,
    },
    /// Outside a rendering: clears every level and layer.
    ClearImage {
        image: Id<Image<G>>,
        color: [f32; 4],
    },
    /// Everything before is done before anything after. Inside a rendering it is refused.
    Barrier,
}

// A derived one would ask the same of `G`, which a GPU need not be.
impl<G: notvm_mtl::Gpu> Clone for Cmd<'_, G> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<G: notvm_mtl::Gpu> Copy for Cmd<'_, G> {}

/// Where a picture's rows are in a buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rows {
    pub offset: u64,
    /// Pixels from one row to the next; 0 when the rows follow each other.
    pub row_length: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_range_never_passes_its_end() {
        assert_eq!(Range::new(4, 12).check(16), Ok(12));
        assert_eq!(Range::new(16, 0).check(16), Ok(0));
        assert_eq!(Range::from(4).check(16), Ok(12));
        for range in [Range::new(4, 13), Range::new(17, 0), Range::from(17), Range::new(u64::MAX, 2)] {
            assert_eq!(range.check(16), Err(Error::Range), "{range:?}");
        }
        assert_eq!(Range::new(1, u64::MAX).check(u64::MAX), Err(Error::Range));
    }
}
