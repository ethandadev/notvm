//! The fake GPU, wrapped so that a test can read what is in its heaps and see every address it was
//! given.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use notvm_mtl::api::*;
use notvm_mtl::fake::{self, Call, Fake};

/// An address the GPU was given, and how many bytes from there it may use.
pub type Named = (u64, u64);

#[derive(Default)]
struct Seen {
    /// Every heap ever made, in order.
    heaps: Vec<(u64, u64, Weak<fake::Heap>)>,
    pipelines: Vec<u64>,
    textures: Vec<u64>,
    /// What lives while a texture or a sampler of this number does.
    alive: HashMap<u64, Weak<()>>,
}

/// A texture or a sampler of the fake's that says when it is gone.
pub struct Tracked<T> {
    inner: T,
    _life: Arc<()>,
}

impl<T> std::ops::Deref for Tracked<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.inner
    }
}

pub struct Spy {
    fake: Fake,
    seen: Mutex<Seen>,
    named: Arc<Mutex<Vec<Named>>>,
    roots: Arc<Mutex<Vec<u64>>>,
    pub compiled: AtomicUsize,
    /// How long a compile takes, so that threads meet in it.
    pub compile_time: Duration,
    /// While set the GPU does not say that anything is done.
    pub busy: AtomicBool,
}

impl Default for Spy {
    fn default() -> Self {
        Self::new()
    }
}

impl Spy {
    pub fn new() -> Self {
        Self {
            fake: Fake::new(),
            seen: Mutex::default(),
            named: Arc::default(),
            roots: Arc::default(),
            compiled: AtomicUsize::new(0),
            compile_time: Duration::ZERO,
            busy: AtomicBool::new(false),
        }
    }

    pub fn log(&self) -> Vec<Call> {
        self.fake.log()
    }

    /// The GPU address of a place the processor sees, as [`notvm_vk::Device::map`] says it.
    pub fn address_of(&self, host: usize) -> u64 {
        let seen = self.seen.lock().unwrap();
        let found = seen.heaps.iter().find_map(|(start, size, heap)| {
            let from = host.checked_sub(self.fake.heap_host_address(&*heap.upgrade()?))?;
            (from < *size as usize).then(|| start + from as u64)
        });
        found.expect("no heap there")
    }

    /// The first page of a heap that begins with these bytes. For memory that no call names, such
    /// as a pool's.
    pub fn page_with(&self, wanted: &[u8]) -> u64 {
        let heaps = self.seen.lock().unwrap().heaps.clone();
        for (start, size, heap) in heaps {
            let Some(heap) = heap.upgrade() else { continue };
            let mut bytes = vec![0; wanted.len()];
            for offset in (0..size).step_by(notvm_mtl::PAGE as usize) {
                self.fake.read(&heap, offset, &mut bytes).unwrap();
                if bytes == wanted {
                    return start + offset;
                }
            }
        }
        panic!("no page begins with these bytes")
    }

    pub fn pipelines(&self) -> Vec<u64> {
        self.seen.lock().unwrap().pipelines.clone()
    }

    pub fn textures(&self) -> Vec<u64> {
        self.seen.lock().unwrap().textures.clone()
    }

    fn track<T>(&self, id: u64, inner: T) -> Tracked<T> {
        let life = Arc::new(());
        self.seen.lock().unwrap().alive.insert(id, Arc::downgrade(&life));
        Tracked { inner, _life: life }
    }

    /// Whether the texture or sampler of this number still is. False for one that never was.
    pub fn living(&self, id: u64) -> bool {
        self.seen.lock().unwrap().alive.get(&id).is_some_and(|life| life.strong_count() > 0)
    }

    /// Whether `length` bytes from `address` lie in a heap that still is.
    pub fn alive(&self, address: u64, length: u64) -> bool {
        self.find(address).is_some_and(|(start, size, heap)| {
            address.checked_add(length).is_some_and(|end| end <= start + size) && heap.strong_count() > 0
        })
    }

    /// The heap that has an address. They are in the order of their addresses.
    fn find(&self, address: u64) -> Option<(u64, u64, Weak<fake::Heap>)> {
        let seen = self.seen.lock().unwrap();
        let after = seen.heaps.partition_point(|heap| heap.0 <= address);
        let heap = &seen.heaps[after.checked_sub(1)?];
        (address < heap.0 + heap.1).then(|| heap.clone())
    }

    /// The bytes at a GPU address.
    pub fn bytes(&self, address: u64, length: usize) -> Vec<u8> {
        let (start, _, heap) = self.find(address).expect("no heap there");
        let heap = heap.upgrade().expect("a heap that is gone");
        let mut bytes = vec![0; length];
        self.fake.read(&heap, address - start, &mut bytes).unwrap();
        bytes
    }

    /// The addresses of roots given to frames since the last call.
    pub fn take_roots(&self) -> Vec<u64> {
        std::mem::take(&mut self.roots.lock().unwrap())
    }

    /// The other addresses given to frames since the last call.
    pub fn take_named(&self) -> Vec<Named> {
        std::mem::take(&mut self.named.lock().unwrap())
    }
}

impl Gpu for Spy {
    type Heap = Arc<fake::Heap>;
    type Texture = Tracked<fake::Texture>;
    type Library = fake::Library;
    type Pipeline = fake::Pipeline;
    type Sampler = Tracked<fake::Sampler>;
    type DepthState = DepthDesc;
    type Queue = fake::Queue;
    type Frame = Frames;

    fn info(&self) -> &Info {
        self.fake.info()
    }

    fn new_heap(&self, size: u64) -> Result<Self::Heap> {
        let heap = Arc::new(self.fake.new_heap(size)?);
        let address = self.fake.heap_address(&heap);
        self.seen.lock().unwrap().heaps.push((address, size, Arc::downgrade(&heap)));
        Ok(heap)
    }

    fn heap_size(&self, heap: &Self::Heap) -> u64 {
        self.fake.heap_size(heap)
    }

    fn heap_address(&self, heap: &Self::Heap) -> u64 {
        self.fake.heap_address(heap)
    }

    fn heap_host_address(&self, heap: &Self::Heap) -> usize {
        self.fake.heap_host_address(heap)
    }

    fn write(&self, heap: &Self::Heap, offset: u64, bytes: &[u8]) -> Result<()> {
        self.fake.write(heap, offset, bytes)
    }

    fn read(&self, heap: &Self::Heap, offset: u64, bytes: &mut [u8]) -> Result<()> {
        self.fake.read(heap, offset, bytes)
    }

    fn set_resident(&self, add: &[&Self::Heap], remove: &[&Self::Heap]) -> Result<()> {
        fn plain<'a>(heaps: &[&'a Arc<fake::Heap>]) -> Vec<&'a fake::Heap> {
            heaps.iter().map(|heap| &***heap).collect()
        }
        self.fake.set_resident(&plain(add), &plain(remove))
    }

    fn texture_requirements(&self, desc: &TextureDesc) -> Result<Requirements> {
        self.fake.texture_requirements(desc)
    }

    fn new_texture(&self, heap: &Self::Heap, offset: u64, desc: &TextureDesc) -> Result<Self::Texture> {
        let texture = self.fake.new_texture(heap, offset, desc)?;
        self.seen.lock().unwrap().textures.push(texture.id);
        Ok(self.track(texture.id, texture))
    }

    fn texture_id(&self, texture: &Self::Texture) -> u64 {
        self.fake.texture_id(texture)
    }

    fn new_view(&self, texture: &Self::Texture, desc: &ViewDesc) -> Result<Self::Texture> {
        let view = self.fake.new_view(texture, desc)?;
        self.seen.lock().unwrap().textures.push(view.id);
        Ok(self.track(view.id, view))
    }

    fn new_sampler(&self, desc: &SamplerDesc) -> Result<Self::Sampler> {
        let sampler = self.fake.new_sampler(desc)?;
        Ok(self.track(sampler.id, sampler))
    }

    fn sampler_id(&self, sampler: &Self::Sampler) -> u64 {
        self.fake.sampler_id(sampler)
    }

    fn new_depth_state(&self, desc: &DepthDesc) -> Result<DepthDesc> {
        self.fake.new_depth_state(desc)
    }

    fn new_library(&self, source: &str) -> Result<Self::Library> {
        self.fake.new_library(source)
    }

    fn new_pipeline(&self, desc: &PipelineDesc<'_, Self::Library>) -> Result<Self::Pipeline> {
        std::thread::sleep(self.compile_time);
        self.compiled.fetch_add(1, Ordering::Relaxed);
        let pipeline = self.fake.new_pipeline(desc)?;
        self.seen.lock().unwrap().pipelines.push(pipeline.id);
        Ok(pipeline)
    }

    fn new_queue(&self) -> Result<Self::Queue> {
        self.fake.new_queue()
    }

    fn new_frame(&self) -> Result<Frames> {
        Ok(Frames { frame: self.fake.new_frame()?, named: self.named.clone(), roots: self.roots.clone() })
    }

    fn commit(&self, queue: &Self::Queue, frames: &[&Frames], value: u64) -> Result<()> {
        let frames: Vec<_> = frames.iter().map(|frame| &frame.frame).collect();
        self.fake.commit(queue, &frames, value)
    }

    fn completed(&self, queue: &Self::Queue) -> Result<u64> {
        if self.busy.load(Ordering::Relaxed) {
            return Ok(0);
        }
        self.fake.completed(queue)
    }

    fn wait(&self, queue: &Self::Queue, value: u64, nanoseconds: u64) -> Result<bool> {
        self.fake.wait(queue, value, nanoseconds)
    }
}

pub struct Frames {
    frame: fake::Frames,
    named: Arc<Mutex<Vec<Named>>>,
    roots: Arc<Mutex<Vec<u64>>>,
}

impl Frames {
    fn name(&self, address: u64, length: u64) {
        self.named.lock().unwrap().push((address, length));
    }

    /// The GPU address of a place in a heap, which the fake says without its GPU.
    fn place(heap: &fake::Heap, offset: u64) -> u64 {
        Fake::new().heap_address(heap) + offset
    }
}

impl Frame<Spy> for Frames {
    fn begin(&mut self) -> Result<()> {
        self.frame.begin()
    }

    fn end(&mut self) -> Result<()> {
        self.frame.end()
    }

    fn begin_pass(
        &mut self,
        colors: &[ColorAttachment<'_, Tracked<fake::Texture>>],
        depth: Option<DepthAttachment<'_, Tracked<fake::Texture>>>,
    ) {
        let colors: Vec<_> = colors
            .iter()
            .map(|color| ColorAttachment { texture: &color.texture.inner, load: color.load, store: color.store })
            .collect();
        let depth =
            depth.map(|depth| DepthAttachment { texture: &depth.texture.inner, load: depth.load, store: depth.store });
        self.frame.begin_pass(&colors, depth);
    }

    fn end_pass(&mut self) {
        self.frame.end_pass();
    }

    fn set_pipeline(&mut self, pipeline: &fake::Pipeline) {
        self.frame.set_pipeline(pipeline);
    }

    fn set_viewport(&mut self, viewport: Viewport) {
        self.frame.set_viewport(viewport);
    }

    fn set_scissor(&mut self, rect: Rect) {
        self.frame.set_scissor(rect);
    }

    fn set_cull(&mut self, cull: Cull, front_counter_clockwise: bool) {
        self.frame.set_cull(cull, front_counter_clockwise);
    }

    fn set_depth_state(&mut self, state: &DepthDesc) {
        self.frame.set_depth_state(state);
    }

    fn set_blend_color(&mut self, color: [f32; 4]) {
        self.frame.set_blend_color(color);
    }

    fn set_address(&mut self, stages: Stages, index: u32, address: u64) {
        if index == notvm_msl::layout::ROOT_BUFFER {
            self.roots.lock().unwrap().push(address);
        } else {
            self.name(address, 1);
        }
        self.frame.set_address(stages, index, address);
    }

    fn draw(&mut self, draw: Draw) {
        self.frame.draw(draw);
    }

    fn draw_indexed(&mut self, draw: DrawIndexed) {
        self.name(draw.address, draw.length);
        self.frame.draw_indexed(draw);
    }

    fn barrier(&mut self) {
        self.frame.barrier();
    }

    fn copy_buffer(
        &mut self,
        from: &Arc<fake::Heap>,
        from_offset: u64,
        to: &Arc<fake::Heap>,
        to_offset: u64,
        size: u64,
    ) {
        self.name(Self::place(from, from_offset), size);
        self.name(Self::place(to, to_offset), size);
        self.frame.copy_buffer(from, from_offset, to, to_offset, size);
    }

    fn copy_texture_to_buffer(
        &mut self,
        from: &Tracked<fake::Texture>,
        part: Part,
        to: &Arc<fake::Heap>,
        rows: notvm_mtl::api::Rows,
    ) {
        let row = u64::from(part.area.width) * u64::from(from.desc.format.size());
        let length = u64::from(part.area.height - 1) * u64::from(rows.bytes_per_row) + row;
        self.name(Self::place(to, rows.offset), length);
        self.frame.copy_texture_to_buffer(&from.inner, part, to, rows);
    }

    fn copy_texture(
        &mut self,
        from: &Tracked<fake::Texture>,
        from_part: Part,
        to: &Tracked<fake::Texture>,
        to_part: Part,
    ) {
        self.frame.copy_texture(&from.inner, from_part, &to.inner, to_part);
    }

    fn copy_buffer_to_texture(
        &mut self,
        from: &Arc<fake::Heap>,
        rows: notvm_mtl::api::Rows,
        to: &Tracked<fake::Texture>,
        part: Part,
    ) {
        let row = u64::from(part.area.width) * u64::from(to.desc.format.size());
        let length = u64::from(part.area.height - 1) * u64::from(rows.bytes_per_row) + row;
        self.name(Self::place(from, rows.offset), length);
        self.frame.copy_buffer_to_texture(from, rows, &to.inner, part);
    }
}
