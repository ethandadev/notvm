//! The way in for a front end: one device with one queue. Its functions follow Vulkan's, and any
//! thread may call them.

use std::sync::{Arc, Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use notvm_msl::{Layout, SetLayout};
use notvm_mtl::api::TextureDesc;
use notvm_mtl::{Gpu, Info};

use crate::descriptor::{Pool, Set};
use crate::encode::{encode, Encoded};
use crate::memory::{Memory, Uploads};
use crate::objects::{Allocation, Buffer, Image, Objects, PipelineLayout, Placed, View};
use crate::pipeline::{Pipeline, Pipelines, Shader};
use crate::queue::Queue;
use crate::record::{CommandList, Recorder};
use crate::sync::{Fence, Semaphore};
use crate::*;

pub struct Device<G: Gpu> {
    gpu: Arc<G>,
    memory: Arc<Memory<G>>,
    uploads: Uploads<G>,
    pipelines: Pipelines<G>,
    queue: Queue<G>,
    objects: RwLock<Objects<G>>,
    /// Held while sets are written or freed, and from the check of a submit's sets until it is
    /// made. Taken after `objects`, never before.
    sets_in_use: Mutex<()>,
}

/// `VkCommandBuffer`. The front end keeps it, and uses it from one thread at a time.
pub struct CommandBuffer<G: Gpu> {
    state: State<G>,
    /// `VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT`.
    once: bool,
}

enum State<G: Gpu> {
    Initial,
    /// With the first error, which `end` reports.
    Recording(Box<Recorder<G>>, Result<()>),
    Executable {
        list: CommandList<G>,
        /// Encoded when recording ended; taken by the first submit.
        ready: Option<Encoded<G>>,
    },
    /// Its commands failed, or it was submitted for the one time.
    Invalid,
}

impl<G: Gpu> Default for CommandBuffer<G> {
    fn default() -> Self {
        Self { state: State::Initial, once: false }
    }
}

/// One `VkSubmitInfo`. The numbers are the values of timelines; of binary semaphores they mean
/// nothing.
pub struct Submit<'a, G: Gpu> {
    pub waits: &'a [(&'a Semaphore, u64)],
    pub commands: Vec<&'a mut CommandBuffer<G>>,
    pub signals: &'a [(&'a Semaphore, u64)],
}

impl<G: Gpu> Device<G> {
    pub fn new(gpu: G) -> Result<Self> {
        let gpu = Arc::new(gpu);
        let memory = Arc::new(Memory::new(gpu.clone()));
        Ok(Self {
            uploads: Uploads::new(memory.clone()),
            pipelines: Pipelines::new(gpu.clone()),
            queue: Queue::new(gpu.clone(), memory.clone())?,
            objects: RwLock::default(),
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

    fn texture(desc: &ImageDesc) -> Result<TextureDesc> {
        let sides = 1..=caps::MAX_IMAGE_SIDE;
        if !sides.contains(&desc.width) || !sides.contains(&desc.height) {
            return Err(Error::Invalid("image size"));
        }
        let format = desc.format.pixel().ok_or(Error::Unsupported("image format"))?;
        let ImageDesc { width, height, target, sampled, .. } = *desc;
        Ok(TextureDesc { format, width, height, target, sampled })
    }

    pub fn create_image(&self, desc: &ImageDesc) -> Result<Id<Image<G>>> {
        Self::texture(desc)?;
        self.change().images.insert(Image { desc: *desc, texture: None })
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
        image.texture = Some(Arc::new(Placed { texture, desc: image.desc, memory }));
        Ok(())
    }

    pub fn destroy_image(&self, id: Id<Image<G>>) -> Result<()> {
        let gone = self.change().images.remove(id)?;
        self.queue.retire(Box::new(gone));
        Ok(())
    }

    /// A view of the whole image. Another format than the image's is a later milestone.
    pub fn create_view(&self, image: Id<Image<G>>, format: Format) -> Result<Id<View<G>>> {
        let mut objects = self.change();
        let image = objects.images.get(image)?;
        if format != image.desc.format {
            return Err(Error::Unsupported("view of another format"));
        }
        let image = image.texture.clone().ok_or(Error::Invalid("image without memory"))?;
        objects.views.insert(View { image, format })
    }

    pub fn destroy_view(&self, id: Id<View<G>>) -> Result<()> {
        let gone = self.change().views.remove(id)?;
        self.queue.retire(Box::new(gone));
        Ok(())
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
                let set = objects.pools.get_mut(pool)?.allocate(&layout)?;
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

    // Command buffers.

    pub fn begin(&self, buffer: &mut CommandBuffer<G>, once: bool) -> Result<()> {
        if matches!(buffer.state, State::Recording(..)) {
            return Err(Error::Invalid("beginning a command buffer twice"));
        }
        *buffer = CommandBuffer { state: State::Recording(Box::default(), Ok(())), once };
        Ok(())
    }

    /// Records a command. An error is remembered for [`end`](Self::end), as in Vulkan.
    pub fn push(&self, buffer: &mut CommandBuffer<G>, command: Cmd<'_, G>) {
        if let State::Recording(recorder, result @ Ok(())) = &mut buffer.state {
            // Most commands of a frame name nothing, and then the lock is not taken.
            *result = recorder.push_alone(&command).unwrap_or_else(|| recorder.push(&self.read(), command));
        }
    }

    pub fn end(&self, buffer: &mut CommandBuffer<G>) -> Result<()> {
        match std::mem::replace(&mut buffer.state, State::Invalid) {
            State::Recording(recorder, result) => {
                result?;
                let list = recorder.finish()?;
                let ready = Some(self.encode(&list)?);
                buffer.state = State::Executable { list, ready };
                Ok(())
            }
            _ => Err(Error::Invalid("ending a command buffer that was not begun")),
        }
    }

    fn encode(&self, list: &CommandList<G>) -> Result<Encoded<G>> {
        encode(list, self.queue.frame()?, self.uploads.writer())
    }

    // The queue.

    /// `vkQueueSubmit`. When it fails nothing of the failing batch was submitted.
    pub fn submit(&self, batches: Vec<Submit<'_, G>>, fence: Option<&Fence>) -> Result<()> {
        let mut last = None;
        for batch in batches {
            // Before anything of the batch is taken, so that a refusal changes nothing.
            if batch.commands.iter().any(|buffer| !matches!(buffer.state, State::Executable { .. })) {
                return Err(Error::Invalid("submitting a command buffer that was not ended"));
            }
            for (semaphore, value) in batch.waits {
                if !semaphore.wait(*value, 10_000_000_000)? {
                    return Err(Error::Lost("a semaphore was not signaled for ten seconds".into()));
                }
            }
            // From here no set is written or freed until the submit is made.
            let in_use = lock(&self.sets_in_use);
            let mut stamps = Vec::new();
            for buffer in &batch.commands {
                if let State::Executable { list, .. } = &buffer.state {
                    list.stamps(&mut stamps)?;
                }
            }
            let mut work = Vec::with_capacity(batch.commands.len());
            for buffer in batch.commands {
                let State::Executable { list, ready } = &mut buffer.state else {
                    return Err(Error::Invalid("submitting a command buffer that was not ended"));
                };
                work.push(match ready.take() {
                    Some(ready) => ready,
                    None => self.encode(list)?,
                });
                if buffer.once {
                    buffer.state = State::Invalid;
                }
            }
            let number = self.queue.submit(work)?;
            for stamp in stamps {
                stamp.submitted(number);
            }
            drop(in_use);
            last = Some(number);
            for (semaphore, value) in batch.signals {
                semaphore.signal(*value)?;
            }
        }
        if let Some(fence) = fence {
            let number = match last {
                Some(number) => number,
                None => self.queue.submit(Vec::new())?,
            };
            fence.submitted(number);
        }
        Ok(())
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
