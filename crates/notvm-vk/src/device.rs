//! The way in for a front end: one device with one queue. Its functions follow Vulkan's, and any
//! thread may call them.

mod commands;

use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use notvm_msl::{Layout, SetLayout};
use notvm_mtl::api::{Address, TextureDesc};
use notvm_mtl::{Gpu, Info};

use crate::descriptor::{Nothing, Pool, Set};
use crate::memory::{Memory, Uploads};
use crate::objects::{Allocation, Buffer, Image, Objects, PipelineLayout, Placed, Sampler, View};
use crate::pipeline::{Pipeline, Pipelines, Shader};
use crate::queue::Queue;
use crate::sync::Fence;
use crate::*;

pub use commands::{CommandBuffer, Submit};

pub struct Device<G: Gpu> {
    gpu: Arc<G>,
    memory: Arc<Memory<G>>,
    uploads: Uploads<G>,
    pipelines: Pipelines<G>,
    queue: Queue<G>,
    objects: RwLock<Objects<G>>,
    /// Made with the first set that has a descriptor of an image or a sampler.
    nothing: OnceLock<Nothing<G>>,
    /// Held while sets are written or freed, and from the check of a submit's sets until it is
    /// made. Taken after `objects`, never before.
    sets_in_use: Mutex<()>,
}

impl<G: Gpu> Device<G> {
    pub fn new(gpu: G) -> Result<Self> {
        let gpu = Arc::new(gpu);
        let memory = Arc::new(Memory::new(gpu.clone()));
        Ok(Self {
            uploads: Uploads::new(memory.clone()),
            pipelines: Pipelines::new(gpu.clone()),
            queue: Queue::new(gpu.clone(), memory.clone())?,
            objects: RwLock::new(Objects { gpu: Some(gpu.clone()), ..Objects::default() }),
            nothing: OnceLock::new(),
            sets_in_use: Mutex::default(),
            memory,
            gpu,
        })
    }

    pub fn info(&self) -> &Info {
        self.gpu.info()
    }

    pub fn gpu(&self) -> &G {
        &self.gpu
    }

    pub fn queue(&self) -> &Queue<G> {
        &self.queue
    }

    fn read(&self) -> RwLockReadGuard<'_, Objects<G>> {
        self.objects.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self) -> RwLockWriteGuard<'_, Objects<G>> {
        self.objects.write().unwrap_or_else(PoisonError::into_inner)
    }

    // Memory.

    pub fn allocate(&self, size: u64) -> Result<Id<Allocation<G>>> {
        let slice = Arc::new(self.memory.alloc(size)?);
        self.change().allocations.insert(Allocation { slice })
    }

    pub fn free(&self, id: Id<Allocation<G>>) -> Result<()> {
        let gone = self.change().allocations.remove(id)?;
        self.queue.retire(Box::new(gone));
        Ok(())
    }

    /// Where the processor sees the memory, and how much there is.
    pub fn map(&self, id: Id<Allocation<G>>) -> Result<(usize, u64)> {
        let objects = self.read();
        let slice = &objects.allocations.get(id)?.slice;
        Ok((slice.host_address(), slice.size()))
    }

    /// Writes into memory as a front end does through [`map`](Self::map), for one that has no
    /// pointers.
    pub fn write_memory(&self, id: Id<Allocation<G>>, offset: u64, bytes: &[u8]) -> Result<()> {
        self.read().allocations.get(id)?.slice.write(offset, bytes)
    }

    pub fn read_memory(&self, id: Id<Allocation<G>>, offset: u64, bytes: &mut [u8]) -> Result<()> {
        self.read().allocations.get(id)?.slice.read(offset, bytes)
    }

    // Buffers.

    pub fn create_buffer(&self, desc: &BufferDesc) -> Result<Id<Buffer<G>>> {
        if desc.size == 0 {
            return Err(Error::Invalid("buffer size"));
        }
        if desc.size > caps::MAX_BUFFER {
            return Err(Error::OutOfMemory);
        }
        self.change().buffers.insert(Buffer { size: desc.size, memory: None })
    }

    pub fn buffer_requirements(&self, id: Id<Buffer<G>>) -> Result<Requirements> {
        let size = self.read().buffers.get(id)?.size;
        Ok(Requirements { size: size.next_multiple_of(caps::BUFFER_ALIGN), align: caps::BUFFER_ALIGN })
    }

    pub fn bind_buffer(&self, id: Id<Buffer<G>>, memory: Id<Allocation<G>>, offset: u64) -> Result<()> {
        let mut objects = self.change();
        let slice = objects.allocations.get(memory)?.slice.clone();
        let buffer = objects.buffers.get_mut(id)?;
        if buffer.memory.is_some() || !offset.is_multiple_of(caps::BUFFER_ALIGN) {
            return Err(Error::Invalid("buffer binding"));
        }
        Range::new(offset, buffer.size).check(slice.size())?;
        buffer.memory = Some((slice, offset));
        Ok(())
    }

    pub fn destroy_buffer(&self, id: Id<Buffer<G>>) -> Result<()> {
        let gone = self.change().buffers.remove(id)?;
        self.queue.retire(Box::new(gone));
        Ok(())
    }

    // Images.

    /// What Metal is asked for an image, if there may be one.
    fn texture(desc: &ImageDesc) -> Result<TextureDesc> {
        let ImageDesc { width, height, target, sampled, levels, layers, linear, mutable, .. } = *desc;
        let sides = 1..=caps::MAX_IMAGE_SIDE;
        if !sides.contains(&width) || !sides.contains(&height) {
            return Err(Error::Invalid("image size"));
        }
        let format = desc.format.pixel().ok_or(Error::Unsupported("image format"))?;
        let most = TextureDesc::most_levels(width, height);
        if !(1..=most).contains(&levels) || !(1..=caps::MAX_IMAGE_LAYERS).contains(&layers) {
            return Err(Error::Invalid("levels or layers of an image"));
        }
        if format.is_depth() && (sampled || linear) {
            return Err(Error::Unsupported("depth images that are sampled or linear"));
        }
        if linear && (levels != 1 || layers != 1) {
            return Err(Error::Unsupported("linear images with levels or layers"));
        }
        let pixel = u64::from(format.size());
        let side = |side: u32, level: u32| u64::from((side >> level).max(1));
        let pixels: u64 = (0..levels).map(|level| side(width, level) * side(height, level)).sum();
        if pixels * pixel * u64::from(layers) > caps::MAX_ALLOCATION {
            return Err(Error::OutOfMemory);
        }
        let row = (u64::from(width) * pixel).next_multiple_of(caps::LINEAR_ALIGN);
        Ok(TextureDesc {
            // Colour is cleared by drawing, which an image that is only copied to may ask for too.
            target: target || !format.is_depth(),
            sampled,
            levels,
            layers,
            bytes_per_row: linear.then_some(row as u32),
            views: mutable,
            ..TextureDesc::new(format, width, height)
        })
    }

    pub fn create_image(&self, desc: &ImageDesc) -> Result<Id<Image<G>>> {
        Self::texture(desc)?;
        self.change().images.insert(Image { desc: *desc, texture: None })
    }

    /// What an image was made as.
    pub fn image_desc(&self, id: Id<Image<G>>) -> Result<ImageDesc> {
        Ok(self.read().images.get(id)?.desc)
    }

    pub fn image_requirements(&self, id: Id<Image<G>>) -> Result<Requirements> {
        let desc = self.read().images.get(id)?.desc;
        Ok(self.gpu.texture_requirements(&Self::texture(&desc)?)?)
    }

    pub fn bind_image(&self, id: Id<Image<G>>, memory: Id<Allocation<G>>, offset: u64) -> Result<()> {
        let mut objects = self.change();
        let memory = objects.allocations.get(memory)?.slice.clone();
        let image = objects.images.get_mut(id)?;
        let texture = Self::texture(&image.desc)?;
        let needs = self.gpu.texture_requirements(&texture)?;
        if image.texture.is_some() || !offset.is_multiple_of(needs.align) {
            return Err(Error::Invalid("image binding"));
        }
        Range::new(offset, needs.size).check(memory.size())?;
        let texture = self.gpu.new_texture(memory.heap(), memory.offset() + offset, &texture)?;
        image.texture = Some(Arc::new(Placed::new(texture, image.desc, memory)));
        Ok(())
    }

    pub fn destroy_image(&self, id: Id<Image<G>>) -> Result<()> {
        let gone = self.change().images.remove(id)?;
        self.queue.retire(Box::new(gone));
        Ok(())
    }

    /// Where the rows of a linear image are, from the start of the image: `vkGetImageSubresourceLayout`.
    pub fn linear_rows(&self, id: Id<Image<G>>) -> Result<notvm_mtl::api::Rows> {
        let desc = self.read().images.get(id)?.desc;
        let bytes_per_row = Self::texture(&desc)?.bytes_per_row;
        let bytes_per_row = bytes_per_row.ok_or(Error::Invalid("rows of an image that is not linear"))?;
        Ok(notvm_mtl::api::Rows { offset: 0, bytes_per_row })
    }

    /// A part of an image, seen as `desc` says.
    pub fn create_view(&self, image: Id<Image<G>>, desc: &ViewDesc) -> Result<Id<View<G>>> {
        let ViewDesc { format, shape, first_level, levels, first_layer, layers, swizzle } = *desc;
        let mut objects = self.change();
        let image = objects.images.get(image)?.texture.clone().ok_or(Error::Invalid("image without memory"))?;
        let of = image.desc;
        let part = |first: u32, count: Option<u32>, all: u32| {
            let left = all.checked_sub(first).filter(|&left| left > 0).ok_or(Error::Range)?;
            match count.unwrap_or(left) {
                0 => Err(Error::Invalid("view of nothing")),
                count if count <= left => Ok(count),
                _ => Err(Error::Range),
            }
        };
        let levels = part(first_level, levels, of.levels)?;
        let layers = part(first_layer, layers, of.layers)?;
        let side = |side: u32| (side >> first_level).max(1);
        let (width, height) = (side(of.width), side(of.height));
        let cube = width == height && layers.is_multiple_of(6);
        let shaped = match shape {
            Shape::Flat => layers == 1,
            Shape::FlatArray => true,
            Shape::Cube => cube && layers == 6,
            Shape::CubeArray => cube,
        };
        if !shaped {
            return Err(Error::Invalid("shape of a view"));
        }
        let pixel = format.pixel().ok_or(Error::Unsupported("view format"))?;
        let base = of.format.pixel().ok_or(Error::Unsupported("image format"))?;
        if format != of.format {
            if pixel.is_depth() || base.is_depth() || pixel.size() != base.size() {
                return Err(Error::Invalid("view of a format of another size or kind"));
            }
            if !of.mutable && !base.differs_in_srgb_only(pixel) {
                return Err(Error::Invalid("view of another format of an image that is not mutable"));
            }
        }
        let unswizzled = swizzle == Swizzle::IDENTITY;
        if pixel.is_depth() && !unswizzled {
            return Err(Error::Unsupported("swizzled depth"));
        }
        let flat = if of.layers == 1 { Shape::Flat } else { Shape::FlatArray };
        let all = (first_level, first_layer, levels, layers) == (0, 0, of.levels, of.layers);
        let shown = if all && format == of.format && unswizzled && shape == flat {
            image.clone()
        } else {
            let view =
                notvm_mtl::api::ViewDesc { format: pixel, shape, first_level, levels, first_layer, layers, swizzle };
            let texture = self.gpu.new_view(&image.texture, &view)?;
            let desc = ImageDesc { format, width, height, levels, layers, linear: false, ..of };
            Arc::new(Placed::new(texture, desc, image.memory.clone()))
        };
        let view = View { image: shown, of: image, first_level, first_layer, format, unswizzled };
        objects.views.insert(view)
    }

    pub fn destroy_view(&self, id: Id<View<G>>) -> Result<()> {
        let gone = self.change().views.remove(id)?;
        self.queue.retire(Box::new(gone));
        Ok(())
    }

    pub fn create_sampler(&self, desc: &SamplerDesc) -> Result<Id<Sampler<G>>> {
        let SamplerDesc { min, mag, mip, address, min_lod, max_lod, anisotropy, compare, normalized, .. } = *desc;
        if !min_lod.is_finite() || !max_lod.is_finite() || min_lod > max_lod {
            return Err(Error::Invalid("sampler levels"));
        }
        if !(1..=caps::MAX_ANISOTROPY).contains(&anisotropy) {
            return Err(Error::Invalid("sampler anisotropy"));
        }
        let clamps = |mode| matches!(mode, Address::ClampToEdge | Address::ClampToBorder);
        let counts_pixels = min == mag
            && mip.is_none()
            && clamps(address[0])
            && clamps(address[1])
            && anisotropy == 1
            && compare.is_none();
        if !normalized && !counts_pixels {
            return Err(Error::Invalid("sampler of pixel coordinates"));
        }
        let mut objects = self.change();
        if objects.samplers.len() >= caps::MAX_SAMPLERS {
            return Err(Error::OutOfMemory);
        }
        let metal = Arc::new(self.gpu.new_sampler(desc)?);
        objects.samplers.insert(Sampler { metal })
    }

    pub fn destroy_sampler(&self, id: Id<Sampler<G>>) -> Result<()> {
        let gone = self.change().samplers.remove(id)?;
        self.queue.retire(Box::new(gone));
        Ok(())
    }

    /// What descriptors of images and samplers name until they are written.
    fn nothing(&self) -> Result<&Nothing<G>> {
        if let Some(nothing) = self.nothing.get() {
            return Ok(nothing);
        }
        let desc = ImageDesc { sampled: true, ..ImageDesc::new(Format::R8G8B8A8Unorm, 1, 1) };
        let texture = Self::texture(&desc)?;
        // New memory is zeros: a black pixel that is not there at all.
        let memory = Arc::new(self.memory.alloc(self.gpu.texture_requirements(&texture)?.size)?);
        let texture = self.gpu.new_texture(memory.heap(), memory.offset(), &texture)?;
        let sampler = self.gpu.new_sampler(&SamplerDesc {
            min: Filter::Nearest,
            mag: Filter::Nearest,
            mip: None,
            address: [Address::ClampToEdge; 3],
            border: Border::TransparentBlack,
            min_lod: 0.0,
            max_lod: 0.0,
            anisotropy: 1,
            compare: None,
            normalized: true,
        })?;
        let image = Arc::new(Placed::new(texture, desc, memory));
        Ok(self.nothing.get_or_init(|| Nothing { image, sampler: Arc::new(sampler) }))
    }

    // Shaders and pipelines.

    pub fn create_shader(&self, words: &[u32]) -> Result<Id<Shader>> {
        if words.len() > notvm_msl::MAX_WORDS {
            return Err(Error::OutOfMemory);
        }
        self.change().shaders.insert(Shader { words: words.into() })
    }

    /// Takes the translator's place, once. Only for tests with shaders written by hand.
    #[doc(hidden)]
    pub fn translate_by_hand(&self, translator: crate::pipeline::Translator) {
        self.pipelines.translate_by_hand(translator);
    }

    pub fn destroy_shader(&self, id: Id<Shader>) -> Result<()> {
        self.change().shaders.remove(id).map(drop)
    }

    pub fn create_set_layout(&self, bindings: Vec<Binding>) -> Result<Id<Arc<SetLayout>>> {
        self.change().set_layouts.insert(Arc::new(SetLayout::new(bindings)?))
    }

    pub fn destroy_set_layout(&self, id: Id<Arc<SetLayout>>) -> Result<()> {
        self.change().set_layouts.remove(id).map(drop)
    }

    /// `push_size` is where the last push constant range ends.
    pub fn create_pipeline_layout(&self, sets: &[Id<Arc<SetLayout>>], push_size: u32) -> Result<Id<PipelineLayout<G>>> {
        let mut objects = self.change();
        let sets = sets.iter().map(|&id| Ok(SetLayout::clone(objects.set_layouts.get(id)?)));
        let layout = Arc::new(Layout::new(sets.collect::<Result<_>>()?, push_size)?);
        if layout.sets().iter().map(|set| u64::from(set.dynamic_count())).sum::<u64>() > u64::from(caps::MAX_DYNAMIC) {
            return Err(Error::Unsupported("that many dynamic buffers in a pipeline layout"));
        }
        objects.pipeline_layouts.insert(PipelineLayout { layout, kind: std::marker::PhantomData })
    }

    pub fn destroy_pipeline_layout(&self, id: Id<PipelineLayout<G>>) -> Result<()> {
        self.change().pipeline_layouts.remove(id).map(drop)
    }

    pub fn create_pipeline(&self, desc: &PipelineDesc<G>) -> Result<Id<Pipeline<G>>> {
        let prepared = self.pipelines.prepare(&self.read(), desc)?;
        let pipeline = self.pipelines.build(prepared)?;
        self.change().pipelines.insert(pipeline)
    }

    pub fn destroy_pipeline(&self, id: Id<Pipeline<G>>) -> Result<()> {
        let gone = self.change().pipelines.remove(id)?;
        self.queue.retire(Box::new(gone));
        Ok(())
    }

    // Descriptors.

    pub fn create_pool(&self, desc: &PoolDesc) -> Result<Id<Pool<G>>> {
        let pool = Pool::new(&self.memory, desc)?;
        self.change().pools.insert(pool)
    }

    /// Destroys the pool. The front end first forgets its sets with [`free_sets`](Self::free_sets).
    pub fn destroy_pool(&self, id: Id<Pool<G>>) -> Result<()> {
        let gone = self.change().pools.remove(id)?;
        self.queue.retire(Box::new(gone));
        Ok(())
    }

    /// One set for each layout, or none at all.
    pub fn allocate_sets(&self, pool: Id<Pool<G>>, layouts: &[Id<Arc<SetLayout>>]) -> Result<Vec<Id<Set<G>>>> {
        let mut objects = self.change();
        let mut made = Vec::new();
        for &layout in layouts {
            let result = (|| {
                let layout = objects.set_layouts.get(layout)?.clone();
                // Asked first: a set that the table refused would take its room in the pool with it.
                if !objects.sets.has_room() {
                    return Err(Error::OutOfMemory);
                }
                let nothing = Set::<G>::shows_pictures(&layout).then(|| self.nothing()).transpose()?;
                let set = objects.pools.get_mut(pool)?.allocate(&layout)?;
                if let Some(nothing) = nothing {
                    if let Err(error) = set.name_nothing(&self.gpu, nothing) {
                        objects.pools.get_mut(pool)?.free(set);
                        return Err(error);
                    }
                }
                objects.sets.insert(set)
            })();
            match result {
                Ok(id) => made.push(id),
                Err(error) => {
                    // No list has seen them.
                    Self::forget_sets(&mut objects, pool, &made, u64::MAX)?;
                    return Err(error);
                }
            }
        }
        Ok(made)
    }

    /// Frees sets of this pool: the front end knows which sets are whose.
    pub fn free_sets(&self, pool: Id<Pool<G>>, sets: &[Id<Set<G>>]) -> Result<()> {
        let mut objects = self.change();
        let _in_use = lock(&self.sets_in_use);
        Self::forget_sets(&mut objects, pool, sets, self.queue.completed()?)
    }

    /// All of them, or none when one is not this pool's or is in use.
    fn forget_sets(objects: &mut Objects<G>, pool: Id<Pool<G>>, sets: &[Id<Set<G>>], completed: u64) -> Result<()> {
        let owner = objects.pools.get(pool)?;
        for &id in sets {
            if !owner.owns(objects.sets.get(id)?) {
                return Err(Error::Invalid("set of another pool"));
            }
            if objects.sets.get(id)?.stamp().in_use(completed) {
                return Err(Error::Invalid("freeing a set in use"));
            }
        }
        for &id in sets {
            let set = objects.sets.remove(id)?;
            objects.pools.get_mut(pool)?.free(set);
        }
        Ok(())
    }

    pub fn write_sets(&self, writes: &[Write<'_, G>]) -> Result<()> {
        let objects = self.read();
        let _in_use = lock(&self.sets_in_use);
        descriptor::write(&objects, writes, self.queue.completed()?)
    }

    /// `vkWaitForFences`: for all, or for any.
    pub fn wait_fences(&self, fences: &[&Fence], all: bool, nanoseconds: u64) -> Result<bool> {
        let start = std::time::Instant::now();
        loop {
            let left = nanoseconds.saturating_sub(start.elapsed().as_nanos().try_into().unwrap_or(u64::MAX));
            if all || fences.len() == 1 {
                let mut done = true;
                for fence in fences {
                    let left = nanoseconds.saturating_sub(start.elapsed().as_nanos().try_into().unwrap_or(u64::MAX));
                    done &= fence.wait(&self.queue, left)?;
                }
                return Ok(done);
            }
            for fence in fences {
                if fence.is_signaled(&self.queue)? {
                    return Ok(true);
                }
            }
            if left == 0 {
                return Ok(false);
            }
            std::thread::sleep(std::time::Duration::from_micros(100));
        }
    }

    pub fn wait_idle(&self) -> Result<()> {
        self.queue.wait_idle()
    }
}
