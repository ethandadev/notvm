//! The objects of a device that are little more than their values. Those with work of their own
//! are in [`crate::pipeline`] and [`crate::descriptor`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use notvm_msl::{Layout, SetLayout};
use notvm_mtl::api::{Shape, Swizzle, ViewDesc};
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

/// Parts of an image by level and layer.
type Parts<G> = HashMap<(u32, u32), Arc<Placed<G>>>;

/// A texture and the memory it is in: an image's, or a part of one that a view shows.
pub struct Placed<G: Gpu> {
    pub texture: G::Texture,
    /// Of what the texture shows: the sides are those of its first level.
    pub desc: ImageDesc,
    pub memory: Arc<Slice<G>>,
    /// Single levels of single layers, made when something first clears them.
    pub(crate) parts: Mutex<Parts<G>>,
}

impl<G: Gpu> Placed<G> {
    pub(crate) fn new(texture: G::Texture, desc: ImageDesc, memory: Arc<Slice<G>>) -> Self {
        Self { texture, desc, memory, parts: Mutex::default() }
    }

    /// One level of one layer, which the caller checked to be there.
    pub(crate) fn part(self: &Arc<Self>, gpu: &G, level: u32, layer: u32) -> Result<Arc<Self>> {
        if self.desc.levels == 1 && self.desc.layers == 1 {
            return Ok(self.clone());
        }
        let mut parts = crate::lock(&self.parts);
        if let Some(part) = parts.get(&(level, layer)) {
            return Ok(part.clone());
        }
        let format = self.desc.format.pixel().ok_or(Error::Unsupported("image format"))?;
        let view = ViewDesc {
            format,
            shape: Shape::Flat,
            first_level: level,
            levels: 1,
            first_layer: layer,
            layers: 1,
            swizzle: Swizzle::IDENTITY,
        };
        let texture = gpu.new_view(&self.texture, &view)?;
        let side = |side: u32| (side >> level).max(1);
        let (width, height) = (side(self.desc.width), side(self.desc.height));
        let desc = ImageDesc { width, height, levels: 1, layers: 1, ..self.desc };
        let part = Arc::new(Self::new(texture, desc, self.memory.clone()));
        parts.insert((level, layer), part.clone());
        Ok(part)
    }
}

pub struct View<G: Gpu> {
    /// What it shows.
    pub image: Arc<Placed<G>>,
    /// The image it shows that of, and where in it.
    pub of: Arc<Placed<G>>,
    pub first_level: u32,
    pub first_layer: u32,
    pub format: Format,
    /// Whether it shows the colours as they are, as an attachment must.
    pub unswizzled: bool,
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
    /// The device's, for what is made while commands are recorded and descriptors written.
    pub gpu: Option<Arc<G>>,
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
            gpu: None,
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
