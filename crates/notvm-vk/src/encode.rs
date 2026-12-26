//! Encoding: from a checked list to Metal's commands.
//!
//! State is set when a draw needs it and only when it is not set already. A pass starts with no
//! pipeline, viewport, scissor or culling ([`notvm_mtl::Frame::begin_pass`]); the addresses in the
//! table stay. A root is written, straight where the GPU reads it, only when a command changed a
//! value of it or the pipeline's layout.

mod passes;

use std::any::Any;
use std::sync::Arc;

use notvm_msl::layout::{vertex_buffer_index, Layout, MAX_PUSH, MAX_SETS, ROOT_BUFFER};
use notvm_mtl::api::Stages;
use notvm_mtl::{Frame, Gpu};

use crate::memory::Writer;
use crate::pipeline::State;
use crate::record::{BoundSet, CommandList, Kept, Op};
use crate::{caps, Cull, Error, Rect, Result, Viewport};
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
    blend_color: Option<[f32; 4]>,
    area: Rect,
    /// Whether the table's root may not be the one the next draw needs.
    changed: bool,

    set_pipeline: Option<u32>,
    set_cull: Option<(Cull, bool)>,
    set_viewport: Option<Viewport>,
    set_scissor: Option<Rect>,
    set_blend_color: Option<[f32; 4]>,
    set_vertex: [u64; VERTEX_BUFFERS],
    /// The layout the table's root was written for.
    root_layout: Option<&'a Layout>,
}

impl<'a, G: Gpu> Bound<'a, G> {
    fn new() -> Self {
        Self {
            pipeline: None,
            vertex: [0; VERTEX_BUFFERS],
            sets: [BoundSet { address: 0, at: 0, len: 0 }; MAX_SETS],
            push: [0; MAX_PUSH as usize],
            viewport: None,
            scissor: None,
            blend_color: None,
            area: Rect::default(),
            changed: true,
            set_pipeline: None,
            set_cull: None,
            set_viewport: None,
            set_scissor: None,
            set_blend_color: None,
            set_vertex: [0; VERTEX_BUFFERS],
            root_layout: None,
        }
    }

    fn bind_pipeline(&mut self, number: u32, pipeline: &'a State<G>) {
        self.pipeline = Some((number, pipeline));
        // Pipelines of one layout nearly always share it.
        let same = |of: &Layout| std::ptr::eq(of, &*pipeline.layout) || *of == *pipeline.layout;
        self.changed |= !self.root_layout.is_some_and(same);
    }

    /// Takes the sets from number `first`. Binding what is bound changes no root.
    fn bind_sets(&mut self, list: &CommandList<G>, first: u32, sets: &[BoundSet]) {
        let offsets = |set: &BoundSet| &list.offsets[set.at as usize..(set.at + set.len) as usize];
        for (bound, set) in self.sets[first as usize..][..sets.len()].iter_mut().zip(sets) {
            // Word by word: a few of them are compared sooner than the C library is called.
            self.changed |= bound.address != set.address || offsets(bound).iter().ne(offsets(set));
            *bound = *set;
        }
    }

    fn bind_push(&mut self, offset: u32, data: &[u8]) {
        let bound = &mut self.push[offset as usize..][..data.len()];
        if *bound != *data {
            bound.copy_from_slice(data);
            self.changed = true;
        }
    }

    fn new_pass(&mut self, area: Rect) {
        self.area = area;
        self.set_pipeline = None;
        self.set_cull = None;
        self.set_viewport = None;
        self.set_scissor = None;
        self.set_blend_color = None;
    }

    /// Tells the frame what the next draw needs and it does not have.
    fn flush(&mut self, list: &CommandList<G>, frame: &mut G::Frame, uploads: &mut Writer<G>) -> Result<()> {
        // The recorder saw to all of this.
        let missing = Error::Invalid("draw in a list");
        let (number, pipeline) = self.pipeline.ok_or(missing.clone())?;
        if self.set_pipeline != Some(number) {
            frame.set_pipeline(&pipeline.metal);
            if let Some(state) = &pipeline.depth_state {
                frame.set_depth_state(state);
            }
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
        let blend_color = pipeline.blend_color.or(self.blend_color);
        if let Some(color) = blend_color.filter(|_| self.set_blend_color != blend_color) {
            frame.set_blend_color(color);
            self.set_blend_color = blend_color;
        }
        let mut buffers = pipeline.vertex_buffers;
        while buffers != 0 {
            let binding = buffers.trailing_zeros();
            buffers &= buffers - 1;
            let address = self.vertex[binding as usize];
            if self.set_vertex[binding as usize] != address {
                let index = vertex_buffer_index(binding).ok_or(missing.clone())?;
                frame.set_address(Stages::Vertex, index, address);
                self.set_vertex[binding as usize] = address;
            }
        }
        if self.changed {
            self.root(list, pipeline, frame, uploads)?;
        }
        Ok(())
    }

    fn root(
        &mut self,
        list: &CommandList<G>,
        pipeline: &'a State<G>,
        frame: &mut G::Frame,
        uploads: &mut Writer<G>,
    ) -> Result<()> {
        let layout = &*pipeline.layout;
        // The root ends at the next multiple of 16 after the push constants, as
        // [`Layout::root_size`] says; `push_offset` adds up the sets each time it is asked.
        let (at, len) = (layout.push_offset() as usize, layout.push_size() as usize);
        let size = (at + len).next_multiple_of(16);
        // A pipeline without a root leaves it to be written for the next one.
        if size == 0 {
            return Ok(());
        }
        let address = uploads.push_with(size, |root| {
            let sets = layout.sets().len();
            let mut dynamic = sets * 8;
            for (set, bound) in self.sets[..sets].iter().enumerate() {
                root[set * 8..][..8].copy_from_slice(&bound.address.to_le_bytes());
                for offset in &list.offsets[bound.at as usize..(bound.at + bound.len) as usize] {
                    root[dynamic..][..4].copy_from_slice(&offset.to_le_bytes());
                    dynamic += 4;
                }
            }
            root[dynamic..at].fill(0);
            root[at..at + len].copy_from_slice(&self.push[..len]);
            root[at + len..].fill(0);
        })?;
        frame.set_address(Stages::Both, ROOT_BUFFER, address);
        self.changed = false;
        self.root_layout = Some(layout);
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

/// Encodes a list into a frame that the GPU does not use. The same list can be encoded again.
pub fn encode<G: Gpu>(list: &CommandList<G>, mut frame: G::Frame, mut uploads: Writer<G>) -> Result<Encoded<G>> {
    frame.begin()?;
    let mut bound = Bound::<G>::new();
    for op in &list.ops {
        match *op {
            Op::Begin { area, .. } => {
                passes::encode(list, op, &mut frame)?;
                bound.new_pass(area);
            }
            Op::End => frame.end_pass(),
            Op::Pipeline(number) => {
                let Some(Kept::Pipeline(pipeline)) = list.keep.get(number as usize) else {
                    return Err(Error::Invalid("pipeline in a list"));
                };
                bound.bind_pipeline(number, pipeline);
            }
            Op::Vertex { first, at, len } => {
                let addresses = &list.addresses[at as usize..(at + len) as usize];
                bound.vertex[first as usize..][..len as usize].copy_from_slice(addresses);
            }
            Op::Sets { first, at, len } => {
                bound.bind_sets(list, first, &list.sets[at as usize..(at + len) as usize]);
            }
            Op::Push { offset, at, len } => {
                bound.bind_push(offset, &list.bytes[at as usize..(at + len) as usize]);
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
            Op::BlendColor(color) => bound.blend_color = Some(color),
            Op::CopyBuffer { .. } | Op::ImageToBuffer { .. } | Op::BufferToImage { .. } | Op::CopyImage { .. } => {
                passes::encode(list, op, &mut frame)?;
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
