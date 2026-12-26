//! Recording: from commands to a checked list.
//!
//! Every id is looked up and every range is checked when a command is recorded, so that the list
//! holds nothing but GPU addresses and numbers. It keeps alive, each once, the pipelines, textures
//! and memory it names: what the guest destroys too early stays until the list is gone.
//!
//! **Not checked:** vertex and instance counts, and the values of indices, against the sizes of
//! vertex buffers. That is robust access, a later milestone. The indices themselves are checked to
//! lie inside their buffer. Neither is it checked that the descriptors a shader reads were written:
//! one that was not names address 0.

mod passes;

use std::collections::HashMap;
use std::sync::Arc;

use notvm_msl::layout::{MAX_PUSH, MAX_SETS};
use notvm_msl::SetLayout;
use notvm_mtl::api;
use notvm_mtl::Gpu;

use crate::descriptor::{Contents, Stamp};
use crate::memory::Slice;
use crate::objects::{Buffer, Objects, Placed};
use crate::pipeline::{check_scissor, check_viewport, State};
use crate::{caps, Cmd, DepthLoad, DescriptorKind, Error, Load, Part, Range, Rect, Result, Viewport};

/// The most bytes of what the commands of one list carry with them.
const MAX_DATA: usize = 256 << 20;

/// How long the vectors of a list were, for the next one to start with that much room: a frame is
/// nearly always like the last, and a vector that grows copies all it holds.
#[derive(Clone, Copy, Default)]
pub(crate) struct Room {
    pub(crate) ops: usize,
    addresses: usize,
    sets: usize,
    offsets: usize,
    bytes: usize,
}

/// Something a list keeps alive.
pub(crate) enum Kept<G: Gpu> {
    Pipeline(Arc<State<G>>),
    Memory(Arc<Slice<G>>),
    Image(Arc<Placed<G>>),
    Set(Arc<Contents<G>>),
}

/// A command, with the numbers of things in [`CommandList`]'s other vectors.
pub(crate) enum Op {
    Begin {
        area: Rect,
        at: u32,
        len: u32,
        depth: Option<(u32, DepthLoad, bool)>,
    },
    End,
    Pipeline(u32),
    /// Addresses of vertex buffer bindings from `first`; 0 for one that is unbound.
    Vertex {
        first: u32,
        at: u32,
        len: u32,
    },
    Sets {
        first: u32,
        at: u32,
        len: u32,
    },
    Push {
        offset: u32,
        at: u32,
        len: u32,
    },
    Viewport(Viewport),
    Scissor(Rect),
    BlendColor([f32; 4]),
    Draw(api::Draw),
    DrawIndexed(api::DrawIndexed),
    /// The offsets are in the heaps of the memory.
    CopyBuffer {
        from: u32,
        from_offset: u64,
        to: u32,
        to_offset: u64,
        size: u64,
    },
    ImageToBuffer {
        image: u32,
        part: Part,
        buffer: u32,
        rows: api::Rows,
    },
    BufferToImage {
        buffer: u32,
        rows: api::Rows,
        image: u32,
        part: Part,
    },
    #[expect(dead_code, reason = "the seam of copies between images, which are refused until then")]
    CopyImage {
        from: u32,
        from_part: Part,
        to: u32,
        to_part: Part,
    },
    Barrier,
}

/// A set as it is bound.
#[derive(Clone, Copy)]
pub(crate) struct BoundSet {
    pub address: u64,
    /// Its dynamic offsets in [`CommandList::offsets`].
    pub at: u32,
    pub len: u32,
}

/// A recorded command buffer. It needs no table of objects any more: it holds GPU addresses, and
/// keeps the pipelines and textures it uses alive.
pub struct CommandList<G: Gpu> {
    pub(crate) ops: Vec<Op>,
    pub(crate) keep: Vec<Kept<G>>,
    pub(crate) attachments: Vec<(u32, Load, bool)>,
    pub(crate) addresses: Vec<u64>,
    pub(crate) sets: Vec<BoundSet>,
    pub(crate) offsets: Vec<u32>,
    pub(crate) bytes: Vec<u8>,
}

impl<G: Gpu> CommandList<G> {
    pub fn len(&self) -> usize {
        self.ops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub(crate) fn room(&self) -> Room {
        Room {
            ops: self.ops.len(),
            addresses: self.addresses.len(),
            sets: self.sets.len(),
            offsets: self.offsets.len(),
            bytes: self.bytes.len(),
        }
    }

    /// Adds the stamps of the sets the list binds to `stamps`. Refused when one of them was written
    /// or freed since it was bound, as the list was checked against what it held then.
    pub(crate) fn stamps(&self, stamps: &mut Vec<Arc<Stamp>>) -> Result<()> {
        for kept in &self.keep {
            if let Kept::Set(contents) = kept {
                let stamp = contents.unchanged().ok_or(Error::Invalid("set changed since it was bound"))?;
                stamps.push(stamp.clone());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Index {
    address: u64,
    /// The bytes of the buffer from there.
    size: u64,
    wide: bool,
}

/// A command buffer while it is recorded.
pub struct Recorder<G: Gpu> {
    commands: usize,
    list: CommandList<G>,
    /// Where each kept thing is, by its address in our memory.
    places: HashMap<usize, u32>,
    /// The last few looked up there, which are nearly always the next ones.
    recent: [(usize, u32); 4],
    next_recent: usize,
    pass: Option<passes::Pass>,
    pipeline: Option<Arc<State<G>>>,
    /// Bit `n` is set while vertex buffer binding `n` is bound.
    vertex: u32,
    index: Option<Index>,
    sets: [Option<Arc<SetLayout>>; MAX_SETS],
    viewport: Option<Viewport>,
    scissor: Option<Rect>,
    /// Whether all of the above was found good for a draw, and nothing that the finding rests on
    /// has changed since. A vertex buffer or a set in the place of one like it changes nothing.
    ready: bool,
}

impl<G: Gpu> Default for Recorder<G> {
    fn default() -> Self {
        Self::new()
    }
}

impl<G: Gpu> Recorder<G> {
    pub fn new() -> Self {
        let list = CommandList {
            ops: Vec::new(),
            keep: Vec::new(),
            attachments: Vec::new(),
            addresses: Vec::new(),
            sets: Vec::new(),
            offsets: Vec::new(),
            bytes: Vec::new(),
        };
        Self {
            commands: 0,
            list,
            places: HashMap::new(),
            recent: [(0, 0); 4],
            next_recent: 0,
            pass: None,
            pipeline: None,
            vertex: 0,
            index: None,
            sets: Default::default(),
            viewport: None,
            scissor: None,
            ready: false,
        }
    }

    /// [`new`](Self::new) with room for a list like an earlier one. Without it where there is no
    /// memory for that, as the list may well be shorter.
    pub(crate) fn with_room(room: Room) -> Self {
        let mut new = Self::new();
        let list = &mut new.list;
        let _ = list.ops.try_reserve_exact(room.ops);
        let _ = list.addresses.try_reserve_exact(room.addresses);
        let _ = list.sets.try_reserve_exact(room.sets);
        let _ = list.offsets.try_reserve_exact(room.offsets);
        let _ = list.bytes.try_reserve_exact(room.bytes);
        new
    }

    /// Fails when a rendering is still open.
    pub fn finish(self) -> Result<CommandList<G>> {
        if self.pass.is_some() {
            return Err(Error::Invalid("end inside a rendering"));
        }
        Ok(self.list)
    }

    /// Looks up every id, checks every range, and adds the command. After an error the recorder is
    /// of no more use.
    pub fn push(&mut self, objects: &Objects<G>, command: Cmd<'_, G>) -> Result<()> {
        if let Some(done) = self.push_alone(&command) {
            return done;
        }
        self.count()?;
        match command {
            Cmd::BeginRendering { area, colors, depth } => self.begin(objects, area, colors, depth),
            Cmd::BindPipeline(id) => {
                let state = objects.pipelines.get(id)?.state().clone();
                let place = self.keep(Arc::as_ptr(&state) as usize, || Kept::Pipeline(state.clone()));
                self.pipeline = Some(state);
                self.ready = false;
                self.list.ops.push(Op::Pipeline(place));
                Ok(())
            }
            Cmd::BindVertex { first, buffers } => self.bind_vertex(objects, first, buffers),
            Cmd::BindIndex { buffer, offset, wide } => {
                let buffer = objects.buffers.get(buffer)?;
                let (address, size) = buffer.address(Range::from(offset))?;
                if size == 0 {
                    return Err(Error::Range);
                }
                if !offset.is_multiple_of(if wide { 4 } else { 2 }) {
                    return Err(Error::Invalid("index buffer offset"));
                }
                self.keep_memory(buffer)?;
                self.index = Some(Index { address, size, wide });
                Ok(())
            }
            Cmd::BindSets { layout, first, sets, dynamic_offsets } => {
                self.bind_sets(objects, layout, first, sets, dynamic_offsets)
            }
            Cmd::Push { layout, offset, data } => {
                let size = objects.pipeline_layouts.get(layout)?.layout.push_size();
                let end = u32::try_from(data.len()).ok().and_then(|len| offset.checked_add(len));
                if data.is_empty() || !offset.is_multiple_of(4) || !data.len().is_multiple_of(4) {
                    return Err(Error::Invalid("push constants that are not whole words"));
                }
                if end.is_none_or(|end| end > size || end > MAX_PUSH) {
                    return Err(Error::Range);
                }
                let at = self.list.bytes.len() as u32;
                self.list.bytes.extend_from_slice(data);
                self.list.ops.push(Op::Push { offset, at, len: data.len() as u32 });
                Ok(())
            }
            Cmd::CopyBuffer { .. }
            | Cmd::CopyImageToBuffer { .. }
            | Cmd::CopyBufferToImage { .. }
            | Cmd::CopyImage { .. }
            | Cmd::ClearImage { .. } => self.copy(objects, command),
            // `push_alone` has them.
            Cmd::EndRendering
            | Cmd::SetViewport(_)
            | Cmd::SetScissor(_)
            | Cmd::SetBlendColor(_)
            | Cmd::Draw { .. }
            | Cmd::DrawIndexed { .. }
            | Cmd::Barrier => Err(Error::Invalid("command")),
        }
    }

    /// [`push`](Self::push) for the commands that name no object, which need no lock of the
    /// objects. `None` for the others, and then nothing is done.
    pub(crate) fn push_alone(&mut self, command: &Cmd<'_, G>) -> Option<Result<()>> {
        Some(match *command {
            Cmd::EndRendering => self.count().and_then(|()| self.end()),
            Cmd::SetViewport(viewport) => self.count().and_then(|()| {
                check_viewport(viewport)?;
                self.viewport = Some(viewport);
                self.ready = false;
                self.list.ops.push(Op::Viewport(viewport));
                Ok(())
            }),
            Cmd::SetScissor(scissor) => self.count().and_then(|()| {
                check_scissor(scissor)?;
                self.scissor = Some(scissor);
                self.ready = false;
                self.list.ops.push(Op::Scissor(scissor));
                Ok(())
            }),
            Cmd::SetBlendColor(color) => self.count().map(|()| self.list.ops.push(Op::BlendColor(color))),
            Cmd::Draw { vertices, instances, first_vertex, first_instance } => self.count().and_then(|()| {
                let topology = self.check_draw()?.topology;
                if first_vertex.checked_add(vertices).is_none() || first_instance.checked_add(instances).is_none() {
                    return Err(Error::Range);
                }
                if vertices > 0 && instances > 0 {
                    let draw = api::Draw { topology, first: first_vertex, count: vertices, first_instance, instances };
                    self.list.ops.push(Op::Draw(draw));
                }
                Ok(())
            }),
            Cmd::DrawIndexed { indices, instances, first_index, vertex_offset, first_instance } => {
                self.count().and_then(|()| {
                    let topology = self.check_draw()?.topology;
                    let Index { address, size, wide } = self.index.ok_or(Error::Invalid("draw without indices"))?;
                    let width = if wide { 4 } else { 2 };
                    let (start, length) = (u64::from(first_index) * width, u64::from(indices) * width);
                    if start + length > size || first_instance.checked_add(instances).is_none() {
                        return Err(Error::Range);
                    }
                    if indices > 0 && instances > 0 {
                        self.list.ops.push(Op::DrawIndexed(api::DrawIndexed {
                            topology,
                            address: address + start,
                            length,
                            wide,
                            count: indices,
                            vertex_offset,
                            first_instance,
                            instances,
                        }));
                    }
                    Ok(())
                })
            }
            Cmd::Barrier => self.count().and_then(|()| {
                self.outside()?;
                self.list.ops.push(Op::Barrier);
                Ok(())
            }),
            _ => return None,
        })
    }

    fn count(&mut self) -> Result<()> {
        let list = &self.list;
        let data = list.bytes.len()
            + list.addresses.len() * 8
            + list.attachments.len() * 32
            + list.sets.len() * 16
            + list.offsets.len() * 4;
        if self.commands >= caps::MAX_COMMANDS || data > MAX_DATA {
            return Err(Error::OutOfMemory);
        }
        self.commands += 1;
        Ok(())
    }

    fn outside(&self) -> Result<()> {
        match self.pass {
            Some(_) => Err(Error::Invalid("command inside a rendering")),
            None => Ok(()),
        }
    }

    /// The number of a thing in the list's `keep`, which gets it if it is not there.
    fn keep(&mut self, address: usize, thing: impl FnOnce() -> Kept<G>) -> u32 {
        if let Some(&(_, place)) = self.recent.iter().find(|(known, _)| *known == address) {
            return place;
        }
        let keep = &mut self.list.keep;
        let place = *self.places.entry(address).or_insert_with(|| {
            keep.push(thing());
            keep.len() as u32 - 1
        });
        self.recent[self.next_recent] = (address, place);
        self.next_recent = (self.next_recent + 1) % self.recent.len();
        place
    }

    fn keep_slice(&mut self, slice: &Arc<Slice<G>>) -> u32 {
        self.keep(Arc::as_ptr(slice) as usize, || Kept::Memory(slice.clone()))
    }

    /// Keeps a buffer's memory: its number, and where the buffer starts in its heap.
    fn keep_memory(&mut self, buffer: &Buffer<G>) -> Result<(u32, u64)> {
        let (slice, start) = buffer.memory.as_ref().ok_or(Error::Invalid("buffer without memory"))?;
        Ok((self.keep_slice(slice), slice.offset() + start))
    }

    fn bind_vertex(
        &mut self,
        objects: &Objects<G>,
        first: u32,
        buffers: &[(Option<crate::Id<Buffer<G>>>, u64)],
    ) -> Result<()> {
        let count = u32::try_from(buffers.len()).ok().and_then(|len| first.checked_add(len));
        if count.is_none_or(|end| end > caps::MAX_VERTEX_BUFFERS) {
            return Err(Error::Invalid("vertex buffer bindings"));
        }
        let at = self.list.addresses.len() as u32;
        for (binding, &(buffer, offset)) in (first..).zip(buffers) {
            let address = match buffer {
                Some(buffer) => {
                    let buffer = objects.buffers.get(buffer)?;
                    let (address, size) = buffer.address(Range::from(offset))?;
                    if size == 0 {
                        return Err(Error::Range);
                    }
                    if !offset.is_multiple_of(4) {
                        return Err(Error::Unsupported("vertex buffer offset that is no multiple of 4"));
                    }
                    self.keep_memory(buffer)?;
                    self.vertex |= 1 << binding;
                    address
                }
                None => {
                    self.vertex &= !(1 << binding);
                    self.ready = false;
                    0
                }
            };
            self.list.addresses.push(address);
        }
        self.list.ops.push(Op::Vertex { first, at, len: buffers.len() as u32 });
        Ok(())
    }

    fn bind_sets(
        &mut self,
        objects: &Objects<G>,
        layout: crate::Id<crate::objects::PipelineLayout<G>>,
        first: u32,
        sets: &[crate::Id<crate::descriptor::Set<G>>],
        dynamic_offsets: &[u32],
    ) -> Result<()> {
        let layout = &objects.pipeline_layouts.get(layout)?.layout;
        let wanted = layout.sets().get(first as usize..).and_then(|rest| rest.get(..sets.len()));
        let wanted = wanted.ok_or(Error::Invalid("number of the sets to bind"))?;
        let at = self.list.sets.len() as u32;
        let mut offsets = dynamic_offsets.iter();
        for ((number, &id), wanted) in (first as usize..).zip(sets).zip(wanted) {
            let set = objects.sets.get(id)?;
            if **set.layout() != *wanted {
                return Err(Error::Invalid("set that does not fit the layout"));
            }
            let start = self.list.offsets.len() as u32;
            let mut held = set.held();
            let dynamic = wanted.bindings().iter().filter(|binding| binding.kind.is_dynamic());
            let mut index = 0;
            for binding in dynamic {
                let align = match binding.kind {
                    DescriptorKind::UniformBufferDynamic => caps::UNIFORM_ALIGN,
                    _ => caps::STORAGE_ALIGN,
                };
                for _ in 0..binding.count {
                    let &offset = offsets.next().ok_or(Error::Invalid("number of dynamic offsets"))?;
                    if !u64::from(offset).is_multiple_of(align) {
                        return Err(Error::Invalid("dynamic offset"));
                    }
                    if u64::from(offset) > held.slack(index) {
                        return Err(Error::Range);
                    }
                    self.list.offsets.push(offset);
                    index += 1;
                }
            }
            let contents = set.contents(&mut held);
            drop(held);
            self.keep(Arc::as_ptr(&contents) as usize, || Kept::Set(contents.clone()));
            if !self.sets[number].as_ref().is_some_and(|bound| Arc::ptr_eq(bound, set.layout())) {
                self.sets[number] = Some(set.layout().clone());
                self.ready = false;
            }
            self.list.sets.push(BoundSet { address: set.address(), at: start, len: index as u32 });
        }
        if offsets.next().is_some() {
            return Err(Error::Invalid("number of dynamic offsets"));
        }
        self.list.ops.push(Op::Sets { first, at, len: sets.len() as u32 });
        Ok(())
    }

    /// Whether all that a draw needs is there, and which pipeline draws.
    fn check_draw(&mut self) -> Result<&State<G>> {
        let pipeline = self.pipeline.as_deref().ok_or(Error::Invalid("draw without a pipeline"))?;
        if self.ready {
            return Ok(pipeline);
        }
        let pass = self.pass.as_ref().ok_or(Error::Invalid("draw outside a rendering"))?;
        pass.check(pipeline)?;
        for (wanted, bound) in pipeline.layout.sets().iter().zip(&self.sets) {
            if bound.as_deref() != Some(wanted) {
                return Err(Error::Invalid("draw without a set of its pipeline"));
            }
        }
        if pipeline.vertex_buffers & !self.vertex != 0 {
            return Err(Error::Invalid("draw without a vertex buffer"));
        }
        if pipeline.viewport.or(self.viewport).is_none() {
            return Err(Error::Invalid("draw without a viewport"));
        }
        // It may be larger than the attachments: the encoder clips it to the area of the rendering.
        if pipeline.scissor.or(self.scissor).is_none() {
            return Err(Error::Invalid("draw without a scissor"));
        }
        self.ready = true;
        Ok(pipeline)
    }
}
