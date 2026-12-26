//! The objects of a device that are little more than their values. Those with work of their own
//! are in [`crate::pipeline`] and [`crate::descriptor`].

use std::sync::Arc;

use notvm_msl::{Layout, SetLayout};
use notvm_mtl::Gpu;

use crate::descriptor::{Pool, Set};
use crate::memory::Slice;
use crate::pipeline::{Pipeline, Shader};
use crate::{Error, Format, ImageDesc, Range, Result, Table};

/// What `vkAllocateMemory` makes. Buffers and images bound to it keep the slice alive.
pub struct Allocation<G: Gpu> {
    pub slice: Arc<Slice<G>>,
}

pub struct Buffer<G: Gpu> {
    pub size: u64,
    /// The memory it is bound to, and where it starts there.
    pub memory: Option<(Arc<Slice<G>>, u64)>,
}

impl<G: Gpu> Buffer<G> {
    /// The GPU address of a range of it, and how many bytes the range has.
    pub fn address(&self, range: Range) -> Result<(u64, u64)> {
        let size = range.check(self.size)?;
        let (slice, start) = self.memory.as_ref().ok_or(Error::Invalid("buffer without memory"))?;
        Ok((slice.address() + start + range.offset, size))
    }
}

pub struct Image<G: Gpu> {
    pub desc: ImageDesc,
    /// Made when it is bound to its memory, which it keeps alive.
    pub texture: Option<Arc<Placed<G>>>,
}

/// A texture and the memory it is in.
pub struct Placed<G: Gpu> {
    pub texture: G::Texture,
    pub desc: ImageDesc,
    pub memory: Arc<Slice<G>>,
}

/// A view of a whole image, in the image's own format.
pub struct View<G: Gpu> {
    pub image: Arc<Placed<G>>,
    pub format: Format,
}

pub struct Sampler<G: Gpu> {
    /// Sets that name it keep it.
    pub metal: Arc<G::Sampler>,
}

pub struct PipelineLayout<G: Gpu> {
    pub layout: Arc<Layout>,
    pub kind: std::marker::PhantomData<fn() -> G>,
}

/// Every object of a device, by kind.
pub struct Objects<G: Gpu> {
    pub allocations: Table<Allocation<G>>,
    pub buffers: Table<Buffer<G>>,
    pub images: Table<Image<G>>,
    pub views: Table<View<G>>,
    pub samplers: Table<Sampler<G>>,
    pub shaders: Table<Shader>,
    pub set_layouts: Table<Arc<SetLayout>>,
    pub pipeline_layouts: Table<PipelineLayout<G>>,
    pub pipelines: Table<Pipeline<G>>,
    pub pools: Table<Pool<G>>,
    pub sets: Table<Set<G>>,
}

impl<G: Gpu> Default for Objects<G> {
    fn default() -> Self {
        Self {
            allocations: Table::default(),
            buffers: Table::default(),
            images: Table::default(),
            views: Table::default(),
            samplers: Table::default(),
            shaders: Table::default(),
            set_layouts: Table::default(),
            pipeline_layouts: Table::default(),
            pipelines: Table::default(),
            pools: Table::default(),
            sets: Table::default(),
        }
    }
}
