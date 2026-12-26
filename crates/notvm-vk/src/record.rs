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

use std::collections::HashMap;
use std::sync::Arc;

use notvm_msl::layout::{MAX_PUSH, MAX_SETS};
use notvm_msl::SetLayout;
use notvm_mtl::api::{self, PixelFormat};
use notvm_mtl::Gpu;

use crate::descriptor::{Contents, Stamp};
use crate::memory::Slice;
use crate::objects::{Buffer, Objects, Placed};
use crate::pipeline::{check_scissor, check_viewport, State};
use crate::{caps, Attachment, Cmd, DescriptorKind, Error, Load, Range, Rect, Result, Rows, Viewport};

/// The most bytes of what the commands of one list carry with them.
const MAX_DATA: usize = 256 << 20;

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
        area: Rect,
        buffer: u32,
        rows: api::Rows,
    },
    BufferToImage {
        buffer: u32,
        rows: api::Rows,
        image: u32,
        area: Rect,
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

/// The open rendering.
struct Pass {
    colors: [Option<PixelFormat>; caps::MAX_COLOR_TARGETS],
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
    pass: Option<Pass>,
    pipeline: Option<Arc<State<G>>>,
    /// Bit `n` is set while vertex buffer binding `n` is bound.
    vertex: u32,
    index: Option<Index>,
    sets: [Option<Arc<SetLayout>>; MAX_SETS],
    viewport: Option<Viewport>,
    scissor: Option<Rect>,
    /// Whether all of the above was found good for a draw and has not changed since.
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
            Cmd::BeginRendering { area, colors } => self.begin(objects, area, colors),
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
            Cmd::CopyBuffer { from, from_offset, to, to_offset, size } => {
                self.outside()?;
                if size == 0 {
                    return Err(Error::Invalid("copy of nothing"));
                }
                let (from, to) = (objects.buffers.get(from)?, objects.buffers.get(to)?);
                let (from_address, _) = from.address(Range::new(from_offset, size))?;
                let (to_address, _) = to.address(Range::new(to_offset, size))?;
                if from_address < to_address + size && to_address < from_address + size {
                    return Err(Error::Invalid("copy onto itself"));
                }
                let (from, from_start) = self.keep_memory(from)?;
                let (to, to_start) = self.keep_memory(to)?;
                let (from_offset, to_offset) = (from_start + from_offset, to_start + to_offset);
                self.list.ops.push(Op::CopyBuffer { from, from_offset, to, to_offset, size });
                Ok(())
            }
            Cmd::CopyImageToBuffer { image, area, buffer, copy } => {
                let (image, buffer, rows) = self.image_copy(objects, image, area, buffer, copy)?;
                self.list.ops.push(Op::ImageToBuffer { image, area, buffer, rows });
                Ok(())
            }
            Cmd::CopyBufferToImage { buffer, copy, image, area } => {
                let (image, buffer, rows) = self.image_copy(objects, image, area, buffer, copy)?;
                self.list.ops.push(Op::BufferToImage { buffer, rows, image, area });
                Ok(())
            }
            // `push_alone` has them.
            Cmd::EndRendering
            | Cmd::SetViewport(_)
            | Cmd::SetScissor(_)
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

    fn begin(&mut self, objects: &Objects<G>, area: Rect, colors: &[Attachment<G>]) -> Result<()> {
        self.outside()?;
        if colors.is_empty() {
            return Err(Error::Unsupported("rendering without colour attachments"));
        }
        if colors.len() > caps::MAX_COLOR_TARGETS {
            return Err(Error::Invalid("number of attachments"));
        }
        let mut pass = Pass { colors: Default::default() };
        let at = self.list.attachments.len() as u32;
        for (number, color) in colors.iter().enumerate() {
            let view = objects.views.get(color.view)?;
            let desc = view.image.desc;
            if !desc.target || view.format.is_depth() {
                return Err(Error::Invalid("attachment that is no colour target"));
            }
            if area.width == 0 || area.height == 0 || !inside(area, desc.width, desc.height) {
                return Err(Error::Range);
            }
            let whole = area == Rect { x: 0, y: 0, width: desc.width, height: desc.height };
            // Metal clears, and forgets, whole textures.
            if !whole && (color.load != Load::Load || !color.store) {
                return Err(Error::Unsupported("clearing or discarding a part of an attachment"));
            }
            pass.colors[number] = view.format.pixel();
            let image = &view.image;
            let place = self.keep(Arc::as_ptr(image) as usize, || Kept::Image(image.clone()));
            if self.list.attachments[at as usize..].iter().any(|&(other, _, _)| other == place) {
                return Err(Error::Invalid("one image as two attachments"));
            }
            self.list.attachments.push((place, color.load, color.store));
        }
        self.pass = Some(pass);
        self.ready = false;
        self.list.ops.push(Op::Begin { area, at, len: colors.len() as u32 });
        Ok(())
    }

    fn end(&mut self) -> Result<()> {
        self.pass.take().ok_or(Error::Invalid("end of no rendering"))?;
        self.ready = false;
        self.list.ops.push(Op::End);
        Ok(())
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
                    0
                }
            };
            self.list.addresses.push(address);
        }
        self.ready = false;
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
            self.sets[number] = Some(set.layout().clone());
            self.list.sets.push(BoundSet { address: set.address(), at: start, len: index as u32 });
        }
        if offsets.next().is_some() {
            return Err(Error::Invalid("number of dynamic offsets"));
        }
        self.ready = false;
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
        let attached = pass.colors.iter().flatten();
        if !attached.eq(pipeline.colors.iter()) {
            return Err(Error::Invalid("pipeline for other attachments"));
        }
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

    /// The image, the buffer and the rows of a copy between them.
    fn image_copy(
        &mut self,
        objects: &Objects<G>,
        image: crate::Id<crate::objects::Image<G>>,
        area: Rect,
        buffer: crate::Id<Buffer<G>>,
        copy: Rows,
    ) -> Result<(u32, u32, api::Rows)> {
        self.outside()?;
        let image = objects.images.get(image)?.texture.as_ref().ok_or(Error::Invalid("image without memory"))?;
        if area.width == 0 || area.height == 0 || !inside(area, image.desc.width, image.desc.height) {
            return Err(Error::Range);
        }
        let pixel = image.desc.format.pixel().ok_or(Error::Unsupported("image format"))?.size();
        let row_length = if copy.row_length == 0 { area.width } else { copy.row_length };
        if row_length < area.width {
            return Err(Error::Invalid("row length"));
        }
        let bytes_per_row = row_length.checked_mul(pixel).ok_or(Error::Invalid("row length"))?;
        if !copy.offset.is_multiple_of(u64::from(pixel)) {
            return Err(Error::Invalid("buffer offset of an image copy"));
        }
        let size = u64::from(area.height - 1) * u64::from(bytes_per_row) + u64::from(area.width * pixel);
        let buffer = objects.buffers.get(buffer)?;
        buffer.address(Range::new(copy.offset, size))?;
        let (buffer, start) = self.keep_memory(buffer)?;
        let image = self.keep(Arc::as_ptr(image) as usize, || Kept::Image(image.clone()));
        Ok((image, buffer, api::Rows { offset: start + copy.offset, bytes_per_row }))
    }
}

/// Whether a rectangle lies inside a picture of this size.
fn inside(rect: Rect, width: u32, height: u32) -> bool {
    let fits = |at: u32, len: u32, end: u32| at.checked_add(len).is_some_and(|sum| sum <= end);
    fits(rect.x, rect.width, width) && fits(rect.y, rect.height, height)
}
