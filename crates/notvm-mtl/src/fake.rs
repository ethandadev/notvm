//! A GPU that draws nothing and remembers everything, for tests without Metal.
//!
//! Work is done as soon as it is committed, unless [`Fake::hold`] says otherwise. Buffer copies
//! are carried out; copies of textures are only written down.

use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::api::*;

/// What a frame was asked to do. Textures and pipelines are named by their numbers.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    BeginPass(Vec<(u64, Load, bool)>, Option<(u64, DepthLoad, bool)>),
    EndPass,
    SetPipeline(u64),
    SetViewport(Viewport),
    SetScissor(Rect),
    SetCull(Cull, bool),
    SetDepthState(DepthDesc),
    SetBlendColor([f32; 4]),
    SetAddress(Stages, u32, u64),
    Draw(Draw),
    DrawIndexed(DrawIndexed),
    Barrier,
    /// The heaps by their GPU addresses.
    CopyBuffer {
        from: u64,
        from_offset: u64,
        to: u64,
        to_offset: u64,
        size: u64,
    },
    CopyTextureToBuffer {
        from: u64,
        part: Part,
        to: u64,
        rows: Rows,
    },
    CopyBufferToTexture {
        from: u64,
        rows: Rows,
        to: u64,
        part: Part,
    },
    CopyTexture {
        from: u64,
        from_part: Part,
        to: u64,
        to_part: Part,
    },
}

/// A copy to carry out at the commit.
type Copy = (Arc<[AtomicU8]>, u64, Arc<[AtomicU8]>, u64, u64);

pub struct Heap {
    bytes: Arc<[AtomicU8]>,
    address: u64,
}

pub struct Texture {
    pub id: u64,
    pub desc: TextureDesc,
}

pub struct Sampler {
    pub id: u64,
    pub desc: SamplerDesc,
}

pub struct Library {
    pub source: String,
}

pub struct Pipeline {
    pub id: u64,
}

struct Counter {
    /// What the GPU has reached, and what it was given.
    done: u64,
    given: u64,
}

pub struct Queue {
    counter: Arc<(Mutex<Counter>, Condvar)>,
}

#[derive(Default)]
struct State {
    hold: bool,
    lost: bool,
    log: Vec<Call>,
    resident: Vec<u64>,
    commits: usize,
    queues: Vec<Arc<(Mutex<Counter>, Condvar)>>,
}

pub struct Fake {
    info: Info,
    /// The next heap, texture or pipeline.
    next: AtomicU64,
    state: Mutex<State>,
}

impl Default for Fake {
    fn default() -> Self {
        Self::new()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn slice(bytes: &[AtomicU8], offset: u64, len: u64) -> Result<&[AtomicU8]> {
    let end = offset.checked_add(len).filter(|&end| end <= bytes.len() as u64);
    let end = end.ok_or(Error::Invalid("range of a heap"))?;
    Ok(&bytes[offset as usize..end as usize])
}

impl Fake {
    pub fn new() -> Self {
        Self {
            info: Info { name: "Fake GPU".into(), id: 1, memory: 1 << 30 },
            next: AtomicU64::new(1),
            state: Mutex::default(),
        }
    }

    fn number(&self) -> u64 {
        self.next.fetch_add(1, Ordering::Relaxed)
    }

    /// Everything committed so far, in order.
    pub fn log(&self) -> Vec<Call> {
        lock(&self.state).log.clone()
    }

    /// The GPU addresses of the heaps that are resident.
    pub fn resident(&self) -> Vec<u64> {
        lock(&self.state).resident.clone()
    }

    /// How often [`Gpu::set_resident`] was called.
    pub fn residency_commits(&self) -> usize {
        lock(&self.state).commits
    }

    /// While held, work that is committed is not finished. Letting go finishes all of it.
    pub fn hold(&self, hold: bool) {
        let mut state = lock(&self.state);
        state.hold = hold;
        if !hold {
            for queue in &state.queues {
                let mut counter = lock(&queue.0);
                counter.done = counter.given;
                queue.1.notify_all();
            }
        }
    }

    /// From now on the GPU has failed.
    pub fn lose(&self) {
        let mut state = lock(&self.state);
        state.lost = true;
        for queue in &state.queues {
            queue.1.notify_all();
        }
    }

    fn alive(&self) -> Result<()> {
        if lock(&self.state).lost {
            return Err(Error::Lost("told to".into()));
        }
        Ok(())
    }
}

impl Gpu for Fake {
    type Heap = Heap;
    type Texture = Texture;
    type Library = Library;
    type Pipeline = Pipeline;
    type Sampler = Sampler;
    type DepthState = DepthDesc;
    type Queue = Queue;
    type Frame = Frames;

    fn info(&self) -> &Info {
        &self.info
    }

    fn new_heap(&self, size: u64) -> Result<Heap> {
        if size == 0 || !size.is_multiple_of(PAGE) {
            return Err(Error::Invalid("heap size"));
        }
        if size > self.info.memory {
            return Err(Error::OutOfMemory);
        }
        // Heaps are 64 GB apart, so an address that runs out of one is in none.
        Ok(Heap { bytes: (0..size).map(|_| AtomicU8::new(0)).collect(), address: self.number() << 36 })
    }

    fn heap_size(&self, heap: &Heap) -> u64 {
        heap.bytes.len() as u64
    }

    fn heap_address(&self, heap: &Heap) -> u64 {
        heap.address
    }

    fn heap_host_address(&self, heap: &Heap) -> usize {
        heap.bytes.as_ptr() as usize
    }

    fn write(&self, heap: &Heap, offset: u64, bytes: &[u8]) -> Result<()> {
        for (to, from) in slice(&heap.bytes, offset, bytes.len() as u64)?.iter().zip(bytes) {
            to.store(*from, Ordering::Relaxed);
        }
        Ok(())
    }

    fn read(&self, heap: &Heap, offset: u64, bytes: &mut [u8]) -> Result<()> {
        for (from, to) in slice(&heap.bytes, offset, bytes.len() as u64)?.iter().zip(bytes) {
            *to = from.load(Ordering::Relaxed);
        }
        Ok(())
    }

    fn set_resident(&self, add: &[&Heap], remove: &[&Heap]) -> Result<()> {
        let mut state = lock(&self.state);
        state.resident.retain(|address| !remove.iter().any(|heap| heap.address == *address));
        state.resident.extend(add.iter().map(|heap| heap.address));
        state.commits += 1;
        Ok(())
    }

    fn texture_requirements(&self, desc: &TextureDesc) -> Result<Requirements> {
        if desc.width == 0 || desc.height == 0 || desc.width > 16384 || desc.height > 16384 {
            return Err(Error::Invalid("texture size"));
        }
        if desc.levels == 0 || desc.levels > 15 || desc.layers == 0 || desc.layers > 2048 {
            return Err(Error::Invalid("levels or layers of a texture"));
        }
        let row = u64::from(desc.width) * u64::from(desc.format.size());
        let row = match desc.bytes_per_row {
            Some(bytes) if u64::from(bytes) < row || desc.levels > 1 || desc.layers > 1 => {
                return Err(Error::Invalid("linear texture"));
            }
            Some(bytes) => u64::from(bytes),
            None => row,
        };
        // Every level is given the room of the first.
        let size = row * u64::from(desc.height) * u64::from(desc.levels) * u64::from(desc.layers);
        Ok(Requirements { size: size.next_multiple_of(PAGE), align: PAGE })
    }

    fn new_texture(&self, heap: &Heap, offset: u64, desc: &TextureDesc) -> Result<Texture> {
        let needs = self.texture_requirements(desc)?;
        if !offset.is_multiple_of(needs.align) {
            return Err(Error::Invalid("texture offset"));
        }
        slice(&heap.bytes, offset, needs.size)?;
        Ok(Texture { id: self.number(), desc: *desc })
    }

    fn texture_id(&self, texture: &Texture) -> u64 {
        texture.id
    }

    fn new_view(&self, texture: &Texture, desc: &ViewDesc) -> Result<Texture> {
        let of = texture.desc;
        let inside =
            |first: u32, count: u32, all: u32| count > 0 && first.checked_add(count).is_some_and(|end| end <= all);
        if !inside(desc.first_level, desc.levels, of.levels) || !inside(desc.first_layer, desc.layers, of.layers) {
            return Err(Error::Invalid("part of a texture"));
        }
        let side = |side: u32| (side >> desc.first_level).max(1);
        let (width, height) = (side(of.width), side(of.height));
        let cube = desc.layers.is_multiple_of(6) && width == height;
        let shaped = match desc.shape {
            Shape::Flat => desc.layers == 1,
            Shape::FlatArray => true,
            Shape::Cube => cube && desc.layers == 6,
            Shape::CubeArray => cube,
        };
        if !shaped || !of.may_be_read_as(desc.format) {
            return Err(Error::Invalid("view of a texture"));
        }
        let shown = TextureDesc { format: desc.format, width, height, levels: desc.levels, layers: desc.layers, ..of };
        Ok(Texture { id: self.number(), desc: shown })
    }

    fn new_sampler(&self, desc: &SamplerDesc) -> Result<Sampler> {
        Ok(Sampler { id: self.number(), desc: *desc })
    }

    fn sampler_id(&self, sampler: &Sampler) -> u64 {
        sampler.id
    }

    fn new_depth_state(&self, desc: &DepthDesc) -> Result<DepthDesc> {
        Ok(*desc)
    }

    fn new_library(&self, source: &str) -> Result<Library> {
        Ok(Library { source: source.into() })
    }

    fn new_pipeline(&self, desc: &PipelineDesc<'_, Library>) -> Result<Pipeline> {
        for function in [Some(&desc.vertex), desc.fragment.as_ref()].into_iter().flatten() {
            if !function.library.source.contains(function.name) {
                return Err(Error::Compile(format!("no function {}", function.name)));
            }
        }
        Ok(Pipeline { id: self.number() })
    }

    fn new_queue(&self) -> Result<Queue> {
        let counter = Arc::new((Mutex::new(Counter { done: 0, given: 0 }), Condvar::new()));
        lock(&self.state).queues.push(counter.clone());
        Ok(Queue { counter })
    }

    fn new_frame(&self) -> Result<Frames> {
        Ok(Frames { calls: Vec::new(), copies: Vec::new(), stage: Stage::New, error: None })
    }

    fn commit(&self, queue: &Queue, frames: &[&Frames], value: u64) -> Result<()> {
        self.alive()?;
        if frames.iter().any(|frame| frame.stage != Stage::Ended) {
            return Err(Error::Invalid("commit of a frame that has not ended"));
        }
        let mut state = lock(&self.state);
        let mut counter = lock(&queue.counter.0);
        if value <= counter.given {
            return Err(Error::Invalid("queue counter"));
        }
        for frame in frames {
            state.log.extend(frame.calls.iter().cloned());
            for (from, from_offset, to, to_offset, size) in &frame.copies {
                let (from, to) = (slice(from, *from_offset, *size)?, slice(to, *to_offset, *size)?);
                for (from, to) in from.iter().zip(to) {
                    to.store(from.load(Ordering::Relaxed), Ordering::Relaxed);
                }
            }
        }
        counter.given = value;
        if !state.hold {
            counter.done = value;
            queue.counter.1.notify_all();
        }
        Ok(())
    }

    fn completed(&self, queue: &Queue) -> Result<u64> {
        self.alive()?;
        Ok(lock(&queue.counter.0).done)
    }

    fn wait(&self, queue: &Queue, value: u64, nanoseconds: u64) -> Result<bool> {
        let end = Instant::now().checked_add(Duration::from_nanos(nanoseconds));
        loop {
            self.alive()?;
            let counter = lock(&queue.counter.0);
            if counter.done >= value {
                return Ok(true);
            }
            let left = end.map_or(Duration::MAX, |end| end.saturating_duration_since(Instant::now()));
            if left.is_zero() {
                return Ok(false);
            }
            // Short steps, so that a loss just before the wait is seen as well.
            drop(queue.counter.1.wait_timeout(counter, left.min(Duration::from_millis(10))));
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    New,
    Open,
    Pass,
    Ended,
}

pub struct Frames {
    calls: Vec<Call>,
    copies: Vec<Copy>,
    stage: Stage,
    error: Option<Error>,
}

impl Frames {
    fn note(&mut self, stage: Stage, call: Call) {
        if self.stage != stage {
            self.fail(Error::Invalid("order of a frame's calls"));
        }
        self.calls.push(call);
    }

    fn fail(&mut self, error: Error) {
        self.error.get_or_insert(error);
    }
}

impl Frame<Fake> for Frames {
    fn begin(&mut self) -> Result<()> {
        *self = Self { calls: Vec::new(), copies: Vec::new(), stage: Stage::Open, error: None };
        Ok(())
    }

    fn end(&mut self) -> Result<()> {
        if self.stage != Stage::Open {
            self.fail(Error::Invalid("end of a frame"));
        }
        match self.error.take() {
            Some(error) => Err(error),
            None => {
                self.stage = Stage::Ended;
                Ok(())
            }
        }
    }

    fn begin_pass(&mut self, colors: &[ColorAttachment<'_, Texture>], depth: Option<DepthAttachment<'_, Texture>>) {
        let textures = colors.iter().map(|color| color.texture).chain(depth.iter().map(|depth| depth.texture));
        if textures.into_iter().any(|texture| !texture.desc.target) {
            self.fail(Error::Invalid("drawing to a texture that is no target"));
        }
        let colors = colors.iter().map(|color| (color.texture.id, color.load, color.store)).collect();
        let depth = depth.map(|depth| (depth.texture.id, depth.load, depth.store));
        self.note(Stage::Open, Call::BeginPass(colors, depth));
        self.stage = Stage::Pass;
    }

    fn end_pass(&mut self) {
        self.note(Stage::Pass, Call::EndPass);
        self.stage = Stage::Open;
    }

    fn set_pipeline(&mut self, pipeline: &Pipeline) {
        self.note(Stage::Pass, Call::SetPipeline(pipeline.id));
    }

    fn set_viewport(&mut self, viewport: Viewport) {
        self.note(Stage::Pass, Call::SetViewport(viewport));
    }

    fn set_scissor(&mut self, rect: Rect) {
        self.note(Stage::Pass, Call::SetScissor(rect));
    }

    fn set_cull(&mut self, cull: Cull, front_counter_clockwise: bool) {
        self.note(Stage::Pass, Call::SetCull(cull, front_counter_clockwise));
    }

    fn set_depth_state(&mut self, state: &DepthDesc) {
        self.note(Stage::Pass, Call::SetDepthState(*state));
    }

    fn set_blend_color(&mut self, color: [f32; 4]) {
        self.note(Stage::Pass, Call::SetBlendColor(color));
    }

    fn set_address(&mut self, stages: Stages, index: u32, address: u64) {
        if index > 30 {
            self.fail(Error::Invalid("buffer index"));
        }
        // Allowed anywhere between `begin` and `end`: the table is not a pass's.
        let stage = if self.stage == Stage::Pass { Stage::Pass } else { Stage::Open };
        self.note(stage, Call::SetAddress(stages, index, address));
    }

    fn draw(&mut self, draw: Draw) {
        self.note(Stage::Pass, Call::Draw(draw));
    }

    fn draw_indexed(&mut self, draw: DrawIndexed) {
        self.note(Stage::Pass, Call::DrawIndexed(draw));
    }

    fn barrier(&mut self) {
        self.note(Stage::Open, Call::Barrier);
    }

    fn copy_buffer(&mut self, from: &Heap, from_offset: u64, to: &Heap, to_offset: u64, size: u64) {
        for (heap, offset) in [(from, from_offset), (to, to_offset)] {
            if let Err(error) = slice(&heap.bytes, offset, size) {
                self.fail(error);
                return;
            }
        }
        self.copies.push((from.bytes.clone(), from_offset, to.bytes.clone(), to_offset, size));
        let call = Call::CopyBuffer { from: from.address, from_offset, to: to.address, to_offset, size };
        self.note(Stage::Open, call);
    }

    fn copy_texture_to_buffer(&mut self, from: &Texture, part: Part, to: &Heap, rows: Rows) {
        self.check_rows(from, part, to, rows);
        self.note(Stage::Open, Call::CopyTextureToBuffer { from: from.id, part, to: to.address, rows });
    }

    fn copy_buffer_to_texture(&mut self, from: &Heap, rows: Rows, to: &Texture, part: Part) {
        self.check_rows(to, part, from, rows);
        self.note(Stage::Open, Call::CopyBufferToTexture { from: from.address, rows, to: to.id, part });
    }

    fn copy_texture(&mut self, from: &Texture, from_part: Part, to: &Texture, to_part: Part) {
        let size = |part: Part| (part.area.width, part.area.height);
        let formats = from.desc.may_be_read_as(to.desc.format) || to.desc.may_be_read_as(from.desc.format);
        if !has(from, from_part) || !has(to, to_part) || size(from_part) != size(to_part) || !formats {
            self.fail(Error::Invalid("area of a texture"));
        }
        self.note(Stage::Open, Call::CopyTexture { from: from.id, from_part, to: to.id, to_part });
    }
}

/// Whether a part, which is not empty, lies inside a texture.
fn has(texture: &Texture, Part { level, layer, area }: Part) -> bool {
    let TextureDesc { width, height, levels, layers, .. } = texture.desc;
    let inside =
        |at: u32, len: u32, side: u32| at.checked_add(len).is_some_and(|sum| len > 0 && sum <= (side >> level).max(1));
    level < levels && layer < layers && inside(area.x, area.width, width) && inside(area.y, area.height, height)
}

impl Frames {
    fn check_rows(&mut self, texture: &Texture, part: Part, heap: &Heap, rows: Rows) {
        let area = part.area;
        let row = u64::from(area.width) * u64::from(texture.desc.format.size());
        let size = u64::from(area.height).saturating_sub(1) * u64::from(rows.bytes_per_row) + row;
        if !has(texture, part) {
            self.fail(Error::Invalid("area of a texture"));
        } else if row > u64::from(rows.bytes_per_row) || slice(&heap.bytes, rows.offset, size).is_err() {
            self.fail(Error::Invalid("rows of a picture"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_happen_at_the_commit_and_work_can_be_held() {
        let gpu = Fake::new();
        let (one, two) = (gpu.new_heap(PAGE).unwrap(), gpu.new_heap(PAGE).unwrap());
        gpu.write(&one, 4, &[1, 2, 3]).unwrap();
        let queue = gpu.new_queue().unwrap();
        let mut frame = gpu.new_frame().unwrap();
        frame.begin().unwrap();
        frame.copy_buffer(&one, 4, &two, PAGE - 3, 3);
        frame.end().unwrap();
        gpu.hold(true);
        gpu.commit(&queue, &[&frame], 5).unwrap();
        assert_eq!(gpu.completed(&queue), Ok(0));
        assert_eq!(gpu.wait(&queue, 5, 1000), Ok(false));
        gpu.hold(false);
        assert_eq!(gpu.wait(&queue, 5, 1000), Ok(true));
        let mut bytes = [0; 3];
        gpu.read(&two, PAGE - 3, &mut bytes).unwrap();
        assert_eq!(bytes, [1, 2, 3]);
        assert!(gpu.commit(&queue, &[], 5).is_err());
        gpu.lose();
        assert!(matches!(gpu.completed(&queue), Err(Error::Lost(_))));
    }

    #[test]
    fn a_wrong_order_or_range_fails_at_the_end() {
        let gpu = Fake::new();
        let heap = gpu.new_heap(PAGE).unwrap();
        let mut frame = gpu.new_frame().unwrap();
        frame.begin().unwrap();
        frame.draw(Draw { topology: Topology::Triangles, first: 0, count: 3, first_instance: 0, instances: 1 });
        assert!(frame.end().is_err());
        frame.begin().unwrap();
        frame.copy_buffer(&heap, 0, &heap, 1, PAGE);
        assert!(frame.end().is_err());
        frame.begin().unwrap();
        assert!(frame.end().is_ok());
        assert!(gpu.read(&heap, u64::MAX, &mut [0; 2]).is_err());
    }
}
