//! Encoding: from a checked list to Metal's commands.
//!
//! State is set when a draw needs it and only when it is not set already. A pass starts with no
//! pipeline, viewport, scissor or culling ([`notvm_mtl::Frame::begin_pass`]); the addresses in the
//! table stay. A root is uploaded only when its bytes differ from the one the table names.

use std::any::Any;
use std::sync::Arc;

use notvm_msl::layout::{vertex_buffer_index, MAX_PUSH, MAX_SETS, ROOT_BUFFER};
use notvm_mtl::api::ColorAttachment;
use notvm_mtl::{Frame, Gpu};

use crate::memory::Writer;
use crate::pipeline::State;
use crate::record::{BoundSet, CommandList, Kept, Op};
use crate::{caps, Cull, Error, Rect, Result, Viewport};

/// The most bytes of a root: the addresses of the sets, the dynamic offsets, the push constants.
const MAX_ROOT: usize = (MAX_SETS * 8 + caps::MAX_DYNAMIC as usize * 4).next_multiple_of(16) + MAX_PUSH as usize;
const VERTEX_BUFFERS: usize = caps::MAX_VERTEX_BUFFERS as usize;

/// A list ready for the GPU, with everything that must live until the GPU is done.
pub struct Encoded<G: Gpu> {
    /// Ended.
    pub frame: G::Frame,
    /// Holds the memory of the draws' roots.
    pub uploads: Writer<G>,
    /// Pipelines, textures and memory the frame uses.
    pub keep: Vec<Arc<dyn Any + Send + Sync>>,
}

/// What the commands have bound, and what the frame has been told of it.
struct Bound<'a, G: Gpu> {
    pipeline: Option<(u32, &'a State<G>)>,
    vertex: [u64; VERTEX_BUFFERS],
    sets: [BoundSet; MAX_SETS],
    push: [u8; MAX_PUSH as usize],
    viewport: Option<Viewport>,
    scissor: Option<Rect>,
    area: Rect,
    /// Whether something of a root may have changed since the last draw.
    changed: bool,

    set_pipeline: Option<u32>,
    set_cull: Option<(Cull, bool)>,
    set_viewport: Option<Viewport>,
    set_scissor: Option<Rect>,
    set_vertex: [u64; VERTEX_BUFFERS],
    root: [u8; MAX_ROOT],
    /// 0 before the first root.
    root_size: usize,
}

impl<G: Gpu> Bound<'_, G> {
    fn new() -> Self {
        Self {
            pipeline: None,
            vertex: [0; VERTEX_BUFFERS],
            sets: [BoundSet { address: 0, at: 0, len: 0 }; MAX_SETS],
            push: [0; MAX_PUSH as usize],
            viewport: None,
            scissor: None,
            area: Rect::default(),
            changed: true,
            set_pipeline: None,
            set_cull: None,
            set_viewport: None,
            set_scissor: None,
            set_vertex: [0; VERTEX_BUFFERS],
            root: [0; MAX_ROOT],
            root_size: 0,
        }
    }

    fn new_pass(&mut self, area: Rect) {
        self.area = area;
        self.set_pipeline = None;
        self.set_cull = None;
        self.set_viewport = None;
        self.set_scissor = None;
    }

    /// Tells the frame what the next draw needs and it does not have.
    fn flush(&mut self, list: &CommandList<G>, frame: &mut G::Frame, uploads: &mut Writer<G>) -> Result<()> {
        // The recorder saw to all of this.
        let missing = Error::Invalid("draw in a list");
        let (number, pipeline) = self.pipeline.ok_or(missing.clone())?;
        if self.set_pipeline != Some(number) {
            frame.set_pipeline(&pipeline.metal);
            self.set_pipeline = Some(number);
        }
        let cull = (pipeline.cull, pipeline.front_counter_clockwise);
        if self.set_cull != Some(cull) {
            frame.set_cull(cull.0, cull.1);
            self.set_cull = Some(cull);
        }
        let viewport = pipeline.viewport.or(self.viewport).ok_or(missing.clone())?;
        if self.set_viewport != Some(viewport) {
            frame.set_viewport(viewport);
            self.set_viewport = Some(viewport);
        }
        let scissor = intersection(pipeline.scissor.or(self.scissor).ok_or(missing.clone())?, self.area);
        if self.set_scissor != Some(scissor) {
            frame.set_scissor(scissor);
            self.set_scissor = Some(scissor);
        }
        let mut buffers = pipeline.vertex_buffers;
        while buffers != 0 {
            let binding = buffers.trailing_zeros();
            buffers &= buffers - 1;
            let address = self.vertex[binding as usize];
            if self.set_vertex[binding as usize] != address {
                frame.set_address(vertex_buffer_index(binding).ok_or(missing.clone())?, address);
                self.set_vertex[binding as usize] = address;
            }
        }
        if self.changed {
            self.changed = false;
            self.root(list, pipeline, frame, uploads)?;
        }
        Ok(())
    }

    fn root(
        &mut self,
        list: &CommandList<G>,
        pipeline: &State<G>,
        frame: &mut G::Frame,
        uploads: &mut Writer<G>,
    ) -> Result<()> {
        let layout = &pipeline.layout;
        let size = layout.root_size() as usize;
        if size == 0 {
            return Ok(());
        }
        let mut root = [0; MAX_ROOT];
        let bytes = root.get_mut(..size).ok_or(Error::Invalid("root size"))?;
        for (set, bound) in (0..layout.sets().len() as u32).zip(&self.sets) {
            let at = layout.set_offset(set).unwrap_or_default() as usize;
            bytes[at..at + 8].copy_from_slice(&bound.address.to_le_bytes());
            let mut at = layout.dynamic_offset(set).unwrap_or_default() as usize;
            for offset in &list.offsets[bound.at as usize..(bound.at + bound.len) as usize] {
                bytes[at..at + 4].copy_from_slice(&offset.to_le_bytes());
                at += 4;
            }
        }
        let (at, len) = (layout.push_offset() as usize, layout.push_size() as usize);
        bytes[at..at + len].copy_from_slice(&self.push[..len]);
        if self.root_size != size || self.root[..size] != *bytes {
            let address = uploads.push(bytes)?;
            frame.set_address(ROOT_BUFFER, address);
            self.root = root;
            self.root_size = size;
        }
        Ok(())
    }
}

/// What a scissor and the area of a rendering both have. One of no pixels is at the area's origin,
/// as a frame takes no rectangle that starts outside the attachments.
fn intersection(scissor: Rect, area: Rect) -> Rect {
    let x = scissor.x.max(area.x);
    let y = scissor.y.max(area.y);
    let width = scissor.x.saturating_add(scissor.width).min(area.x.saturating_add(area.width)).saturating_sub(x);
    let height = scissor.y.saturating_add(scissor.height).min(area.y.saturating_add(area.height)).saturating_sub(y);
    if width == 0 || height == 0 {
        return Rect { width: 0, height: 0, ..area };
    }
    Rect { x, y, width, height }
}

fn memory<G: Gpu>(list: &CommandList<G>, number: u32) -> Result<&crate::memory::Slice<G>> {
    match list.keep.get(number as usize) {
        Some(Kept::Memory(slice)) => Ok(slice),
        _ => Err(Error::Invalid("memory in a list")),
    }
}

fn texture<G: Gpu>(list: &CommandList<G>, number: u32) -> Result<&G::Texture> {
    match list.keep.get(number as usize) {
        Some(Kept::Image(image)) => Ok(&image.texture),
        _ => Err(Error::Invalid("image in a list")),
    }
}

/// Encodes a list into a frame that the GPU does not use. The same list can be encoded again.
pub fn encode<G: Gpu>(list: &CommandList<G>, mut frame: G::Frame, mut uploads: Writer<G>) -> Result<Encoded<G>> {
    frame.begin()?;
    let mut bound = Bound::<G>::new();
    for op in &list.ops {
        match *op {
            Op::Begin { area, at, len } => {
                let colors = list.attachments[at as usize..(at + len) as usize]
                    .iter()
                    .map(|&(image, load, store)| Ok(ColorAttachment { texture: texture(list, image)?, load, store }))
                    .collect::<Result<Vec<_>>>()?;
                frame.begin_pass(&colors);
                bound.new_pass(area);
            }
            Op::End => frame.end_pass(),
            Op::Pipeline(number) => {
                let Some(Kept::Pipeline(pipeline)) = list.keep.get(number as usize) else {
                    return Err(Error::Invalid("pipeline in a list"));
                };
                bound.pipeline = Some((number, pipeline));
                bound.changed = true;
            }
            Op::Vertex { first, at, len } => {
                let addresses = &list.addresses[at as usize..(at + len) as usize];
                bound.vertex[first as usize..][..len as usize].copy_from_slice(addresses);
            }
            Op::Sets { first, at, len } => {
                let sets = &list.sets[at as usize..(at + len) as usize];
                bound.sets[first as usize..][..len as usize].copy_from_slice(sets);
                bound.changed = true;
            }
            Op::Push { offset, at, len } => {
                let data = &list.bytes[at as usize..(at + len) as usize];
                bound.push[offset as usize..][..len as usize].copy_from_slice(data);
                bound.changed = true;
            }
            Op::Viewport(viewport) => bound.viewport = Some(viewport),
            Op::Scissor(scissor) => bound.scissor = Some(scissor),
            Op::Draw(draw) => {
                bound.flush(list, &mut frame, &mut uploads)?;
                frame.draw(draw);
            }
            Op::DrawIndexed(draw) => {
                bound.flush(list, &mut frame, &mut uploads)?;
                frame.draw_indexed(draw);
            }
            Op::CopyBuffer { from, from_offset, to, to_offset, size } => {
                let (from, to) = (memory(list, from)?, memory(list, to)?);
                frame.copy_buffer(from.heap(), from_offset, to.heap(), to_offset, size);
            }
            Op::ImageToBuffer { image, area, buffer, rows } => {
                let (image, buffer) = (texture(list, image)?, memory(list, buffer)?);
                frame.copy_texture_to_buffer(image, area, buffer.heap(), rows);
            }
            Op::BufferToImage { buffer, rows, image, area } => {
                let (buffer, image) = (memory(list, buffer)?, texture(list, image)?);
                frame.copy_buffer_to_texture(buffer.heap(), rows, image, area);
            }
            Op::Barrier => frame.barrier(),
        }
    }
    frame.end()?;
    let keep = list
        .keep
        .iter()
        .map(|kept| -> Arc<dyn Any + Send + Sync> {
            match kept {
                Kept::Pipeline(pipeline) => pipeline.clone(),
                Kept::Memory(slice) => slice.clone(),
                Kept::Image(image) => image.clone(),
                Kept::Set(contents) => contents.clone(),
            }
        })
        .collect();
    Ok(Encoded { frame, uploads, keep })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scissor_is_clipped_to_the_area() {
        let area = Rect { x: 8, y: 4, width: 56, height: 60 };
        let rect = |x, y, width, height| Rect { x, y, width, height };
        assert_eq!(intersection(rect(0, 0, u32::MAX, u32::MAX), area), area);
        assert_eq!(intersection(rect(60, 0, 100, 10), area), rect(60, 4, 4, 6));
        for outside in [rect(64, 0, 4, 100), rect(1000, 1000, 4, 4), rect(0, 0, 8, 100), rect(10, 10, 0, 4)] {
            assert_eq!(intersection(outside, area), rect(8, 4, 0, 0), "{outside:?}");
        }
    }
}
