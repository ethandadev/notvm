//! A frame: a command allocator, a command buffer and one argument table for both stages.
//!
//! Metal 4 keeps no order between encoders, so [`Frame::barrier`] is made real at the next encoder:
//! it waits for everything the queue was given before, and later encoders wait for everything
//! before the barrier.

use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSRange;
use objc2_metal::{
    MTL4ArgumentTable, MTL4ArgumentTableDescriptor, MTL4CommandAllocator, MTL4CommandBuffer, MTL4CommandEncoder,
    MTL4ComputeCommandEncoder, MTL4RenderCommandEncoder, MTL4RenderPassDescriptor, MTL4VisibilityOptions, MTLBuffer,
    MTLClearColor, MTLCullMode, MTLDevice, MTLIndexType, MTLLoadAction, MTLOrigin, MTLPrimitiveType, MTLRenderStages,
    MTLScissorRect, MTLSize, MTLStages, MTLStoreAction, MTLViewport, MTLWinding,
};

use super::shared::{lock, QueueShared};
use super::{inside, Heap, Metal, Pipeline, Texture, BUFFER_INDICES};
use crate::api::*;

/// How long dropping a frame waits for the GPU before it gives up on freeing it.
const DROP_WAIT: u64 = 10_000_000_000;

type Render = Retained<ProtocolObject<dyn MTL4RenderCommandEncoder>>;
type Compute = Retained<ProtocolObject<dyn MTL4ComputeCommandEncoder>>;

enum Encoder {
    None,
    Render(Render),
    Compute(Compute),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Not begun, or ended: the command buffer takes no commands.
    Closed,
    Open,
    Pass,
}

pub struct Frames {
    allocator: Retained<ProtocolObject<dyn MTL4CommandAllocator>>,
    buffer: Retained<ProtocolObject<dyn MTL4CommandBuffer>>,
    table: Retained<ProtocolObject<dyn MTL4ArgumentTable>>,
    scratch: Retained<ProtocolObject<dyn MTLBuffer>>,
    encoder: Encoder,
    stage: Stage,
    /// A barrier that the next encoder has still to make.
    barrier: bool,
    error: Option<Error>,
    /// Of the pass: whether a pipeline is set, how large the targets are, and whether the scissor
    /// leaves nothing.
    pipeline: bool,
    target: (u32, u32),
    empty: bool,
    /// Ended, and not committed since.
    ready: AtomicBool,
    /// Where it was committed, and the value that says it is done.
    flight: Mutex<Option<(Arc<QueueShared>, u64)>>,
}

// SAFETY: a command buffer, its allocator, encoders and table may be used from one thread at a
// time, which `&mut self` and the absence of `Sync` see to; they are not tied to a thread.
unsafe impl Send for Frames {}

impl Frames {
    pub(super) fn new(metal: &Metal) -> Result<Self> {
        autoreleasepool(|_| {
            let descriptor = MTL4ArgumentTableDescriptor::new();
            descriptor.setMaxBufferBindCount(BUFFER_INDICES as usize);
            descriptor.setInitializeBindings(true);
            Ok(Self {
                allocator: metal.device.newCommandAllocator().ok_or(Error::OutOfMemory)?,
                buffer: metal.device.newCommandBuffer().ok_or(Error::OutOfMemory)?,
                table: metal
                    .device
                    .newArgumentTableWithDescriptor_error(&descriptor)
                    .map_err(|_| Error::OutOfMemory)?,
                scratch: metal.scratch.clone(),
                encoder: Encoder::None,
                stage: Stage::Closed,
                barrier: false,
                error: None,
                pipeline: false,
                target: (0, 0),
                empty: false,
                ready: AtomicBool::new(false),
                flight: Mutex::new(None),
            })
        })
    }

    /// Takes an ended frame for a commit; false if there is none.
    pub(super) fn claim(&self) -> bool {
        self.ready.swap(false, Ordering::AcqRel)
    }

    pub(super) fn unclaim(&self) {
        self.ready.store(true, Ordering::Release);
    }

    pub(super) fn command_buffer(&self) -> NonNull<ProtocolObject<dyn MTL4CommandBuffer>> {
        NonNull::from(&*self.buffer)
    }

    pub(super) fn flying(&self, queue: &Arc<QueueShared>, value: u64) {
        *lock(&self.flight) = Some((queue.clone(), value));
    }

    fn fail(&mut self, error: Error) {
        self.error.get_or_insert(error);
    }

    /// Whether the frame is where a call belongs; if not, the frame fails.
    fn at(&mut self, stage: Stage) -> bool {
        let right = self.stage == stage;
        if !right {
            self.fail(Error::Invalid("order of a frame's calls"));
        }
        right
    }

    fn render(&mut self) -> Option<&ProtocolObject<dyn MTL4RenderCommandEncoder>> {
        if !self.at(Stage::Pass) {
            return None;
        }
        match &self.encoder {
            Encoder::Render(render) => Some(render),
            // The pass was refused, which is remembered already.
            _ => None,
        }
    }

    /// The encoder for what a draw needs: a pass with a pipeline. None also when nothing would show.
    fn drawing(&mut self, count: u32, instances: u32) -> Option<&ProtocolObject<dyn MTL4RenderCommandEncoder>> {
        if self.stage == Stage::Pass && !self.pipeline {
            self.fail(Error::Invalid("draw without a pipeline"));
            return None;
        }
        let nothing = count == 0 || instances == 0 || self.empty;
        self.render().filter(|_| !nothing)
    }

    fn close(&mut self) {
        match std::mem::replace(&mut self.encoder, Encoder::None) {
            Encoder::None => {}
            Encoder::Render(render) => render.endEncoding(),
            Encoder::Compute(compute) => compute.endEncoding(),
        }
    }

    /// The compute encoder, for copies; made when there is none.
    fn compute(&mut self) -> Option<&ProtocolObject<dyn MTL4ComputeCommandEncoder>> {
        if !matches!(self.encoder, Encoder::Compute(_)) {
            self.close();
            let Some(compute) = autoreleasepool(|_| self.buffer.computeCommandEncoder()) else {
                self.fail(Error::OutOfMemory);
                return None;
            };
            if std::mem::take(&mut self.barrier) {
                order(ProtocolObject::from_ref(&*compute), MTLStages::Blit | MTLStages::Dispatch);
            }
            self.encoder = Encoder::Compute(compute);
        }
        match &self.encoder {
            Encoder::Compute(compute) => Some(compute),
            _ => None,
        }
    }

    /// The rows of a picture, checked: they lie inside the texture and the heap.
    fn rows(&mut self, texture: &Texture, area: Rect, heap: &Heap, rows: Rows) -> Option<(usize, MTLOrigin, MTLSize)> {
        let pixel = u64::from(texture.desc.format.size());
        let row = u64::from(area.width) * pixel;
        let stride = u64::from(rows.bytes_per_row);
        let size = u64::from(area.height).saturating_sub(1).saturating_mul(stride).saturating_add(row);
        if !within(area, (texture.desc.width, texture.desc.height)) || area.width == 0 || area.height == 0 {
            self.fail(Error::Invalid("area of a texture"));
            return None;
        }
        let aligned = stride.is_multiple_of(pixel) && rows.offset.is_multiple_of(pixel);
        if row > stride || !aligned || inside(rows.offset, size, heap.size).is_err() {
            self.fail(Error::Invalid("rows of a picture"));
            return None;
        }
        let origin = MTLOrigin { x: area.x as usize, y: area.y as usize, z: 0 };
        let size = MTLSize { width: area.width as usize, height: area.height as usize, depth: 1 };
        Some((stride as usize, origin, size))
    }
}

/// Whether a rectangle lies inside a picture of this size.
fn within(rect: Rect, (width, height): (u32, u32)) -> bool {
    let fits = |at: u32, len: u32, end: u32| at.checked_add(len).is_some_and(|sum| sum <= end);
    fits(rect.x, rect.width, width) && fits(rect.y, rect.height, height)
}

/// Makes a barrier real, at the start of an encoder: it waits for all before it, and later
/// encoders wait for all before it too. The second call covers earlier encoders only in the stages
/// it names, so it names all of them.
fn order(encoder: &ProtocolObject<dyn MTL4CommandEncoder>, stages: MTLStages) {
    let visibility = MTL4VisibilityOptions::Device;
    encoder.barrierAfterQueueStages_beforeStages_visibilityOptions(MTLStages::All, stages, visibility);
    encoder.barrierAfterStages_beforeQueueStages_visibilityOptions(MTLStages::All, MTLStages::All, visibility);
}

fn primitive(topology: Topology) -> MTLPrimitiveType {
    match topology {
        Topology::Points => MTLPrimitiveType::Point,
        Topology::Lines => MTLPrimitiveType::Line,
        Topology::LineStrip => MTLPrimitiveType::LineStrip,
        Topology::Triangles => MTLPrimitiveType::Triangle,
        Topology::TriangleStrip => MTLPrimitiveType::TriangleStrip,
    }
}

impl Frame<Metal> for Frames {
    fn begin(&mut self) -> Result<()> {
        let flight = lock(&self.flight).clone();
        if let Some((queue, value)) = flight {
            // The allocator's memory is what the GPU reads.
            if !queue.finished(value, 0) {
                return Err(Error::Invalid("beginning a frame the GPU still has"));
            }
        }
        autoreleasepool(|_| {
            self.close();
            if self.stage != Stage::Closed {
                self.buffer.endCommandBuffer();
            }
            *lock(&self.flight) = None;
            self.ready.store(false, Ordering::Release);
            self.allocator.reset();
            self.buffer.beginCommandBufferWithAllocator(&self.allocator);
        });
        self.stage = Stage::Open;
        self.barrier = false;
        self.error = None;
        Ok(())
    }

    fn end(&mut self) -> Result<()> {
        if self.stage == Stage::Closed {
            return Err(Error::Invalid("end of a frame"));
        }
        if self.stage == Stage::Pass {
            self.fail(Error::Invalid("end of a frame inside a pass"));
        }
        self.close();
        // A barrier with nothing after it here still holds for the frames after this one.
        if self.barrier {
            let scratch = self.scratch.clone();
            if let Some(compute) = self.compute() {
                // SAFETY: the buffer is 16 bytes long, resident, and only ever written.
                unsafe { compute.fillBuffer_range_value(&scratch, NSRange::new(0, 4), 0) };
            }
            self.close();
        }
        autoreleasepool(|_| self.buffer.endCommandBuffer());
        self.stage = Stage::Closed;
        match self.error.take() {
            Some(error) => Err(error),
            None => {
                self.ready.store(true, Ordering::Release);
                Ok(())
            }
        }
    }

    fn begin_pass(&mut self, colors: &[ColorAttachment<'_, Texture>]) {
        if !self.at(Stage::Open) {
            return;
        }
        self.close();
        self.stage = Stage::Pass;
        self.pipeline = false;
        self.empty = false;
        if colors.is_empty() || colors.len() > 8 {
            return self.fail(Error::Unsupported("a pass without one to eight attachments"));
        }
        if colors.iter().any(|color| !color.texture.desc.target) {
            return self.fail(Error::Invalid("drawing to a texture that is no target"));
        }
        self.target = colors.iter().fold((u32::MAX, u32::MAX), |(width, height), color| {
            (width.min(color.texture.desc.width), height.min(color.texture.desc.height))
        });
        let render = autoreleasepool(|_| {
            let descriptor = MTL4RenderPassDescriptor::new();
            for (i, color) in colors.iter().enumerate() {
                // SAFETY: there are at most eight, which was just checked.
                let attachment = unsafe { descriptor.colorAttachments().objectAtIndexedSubscript(i) };
                attachment.setTexture(Some(&color.texture.raw));
                attachment.setLoadAction(match color.load {
                    Load::Load => MTLLoadAction::Load,
                    Load::Clear(_) => MTLLoadAction::Clear,
                    Load::DontCare => MTLLoadAction::DontCare,
                });
                if let Load::Clear([red, green, blue, alpha]) = color.load {
                    let [red, green, blue, alpha] = [red, green, blue, alpha].map(f64::from);
                    attachment.setClearColor(MTLClearColor { red, green, blue, alpha });
                }
                attachment.setStoreAction(if color.store { MTLStoreAction::Store } else { MTLStoreAction::DontCare });
            }
            self.buffer.renderCommandEncoderWithDescriptor(&descriptor)
        });
        let Some(render) = render else {
            return self.fail(Error::OutOfMemory);
        };
        if std::mem::take(&mut self.barrier) {
            order(ProtocolObject::from_ref(&*render), MTLStages::Vertex | MTLStages::Fragment);
        }
        render.setArgumentTable_atStages(&self.table, MTLRenderStages::Vertex | MTLRenderStages::Fragment);
        self.encoder = Encoder::Render(render);
    }

    fn end_pass(&mut self) {
        if self.at(Stage::Pass) {
            self.close();
            self.stage = Stage::Open;
        }
    }

    fn set_pipeline(&mut self, pipeline: &Pipeline) {
        if let Some(render) = self.render() {
            render.setRenderPipelineState(&pipeline.raw);
            self.pipeline = true;
        }
    }

    fn set_viewport(&mut self, viewport: Viewport) {
        let Viewport { x, y, width, height, near, far } = viewport;
        let [left, top, width, height, near, far] = [x, y, width, height, near, far].map(f64::from);
        if let Some(render) = self.render() {
            render.setViewport(MTLViewport { originX: left, originY: top, width, height, znear: near, zfar: far });
        }
    }

    fn set_scissor(&mut self, rect: Rect) {
        if self.stage == Stage::Pass && !within(rect, self.target) {
            return self.fail(Error::Invalid("scissor outside the attachments"));
        }
        // Metal takes no scissor without pixels: the draws are left out instead.
        let empty = rect.width == 0 || rect.height == 0;
        if let Some(render) = self.render() {
            if !empty {
                let (x, y) = (rect.x as usize, rect.y as usize);
                render.setScissorRect(MTLScissorRect {
                    x,
                    y,
                    width: rect.width as usize,
                    height: rect.height as usize,
                });
            }
            self.empty = empty;
        }
    }

    fn set_cull(&mut self, cull: Cull, front_counter_clockwise: bool) {
        if let Some(render) = self.render() {
            render.setCullMode(match cull {
                Cull::None => MTLCullMode::None,
                Cull::Front => MTLCullMode::Front,
                Cull::Back => MTLCullMode::Back,
            });
            render.setFrontFacingWinding(if front_counter_clockwise {
                MTLWinding::CounterClockwise
            } else {
                MTLWinding::Clockwise
            });
        }
    }

    fn set_address(&mut self, index: u32, address: u64) {
        if self.stage == Stage::Closed {
            return self.fail(Error::Invalid("order of a frame's calls"));
        }
        if index >= BUFFER_INDICES {
            return self.fail(Error::Invalid("buffer index"));
        }
        // SAFETY: the table has that index. Metal does not check the address, which the trait
        // leaves to the caller; a wrong one faults on the GPU, which loses the device.
        unsafe { self.table.setAddress_atIndex(address, index as usize) };
    }

    fn draw(&mut self, draw: Draw) {
        if let Some(render) = self.drawing(draw.count, draw.instances) {
            // SAFETY: the pass has a pipeline and the counts are not 0; what the shaders read is
            // the caller's, as for `set_address`.
            unsafe {
                render.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
                    primitive(draw.topology),
                    draw.first as usize,
                    draw.count as usize,
                    draw.instances as usize,
                    draw.first_instance as usize,
                );
            }
        }
    }

    fn draw_indexed(&mut self, draw: DrawIndexed) {
        let DrawIndexed { address, length, wide, count, .. } = draw;
        let (kind, size) = if wide { (MTLIndexType::UInt32, 4) } else { (MTLIndexType::UInt16, 2) };
        if address == 0 || !address.is_multiple_of(size) || u64::from(count) * size > length {
            return self.fail(Error::Invalid("indices"));
        }
        if let Some(render) = self.drawing(count, draw.instances) {
            // SAFETY: the indices read lie inside `length`, checked above; that `address` and
            // `length` name memory is the caller's, as for `set_address`.
            unsafe {
                render.drawIndexedPrimitives_indexCount_indexType_indexBuffer_indexBufferLength_instanceCount_baseVertex_baseInstance(
                    primitive(draw.topology),
                    count as usize,
                    kind,
                    address,
                    length as usize,
                    draw.instances as usize,
                    draw.vertex_offset as isize,
                    draw.first_instance as usize,
                );
            }
        }
    }

    fn barrier(&mut self) {
        if self.at(Stage::Open) {
            self.close();
            self.barrier = true;
        }
    }

    fn copy_buffer(&mut self, from: &Heap, from_offset: u64, to: &Heap, to_offset: u64, size: u64) {
        if !self.at(Stage::Open) {
            return;
        }
        if inside(from_offset, size, from.size).is_err() || inside(to_offset, size, to.size).is_err() {
            return self.fail(Error::Invalid("range of a heap"));
        }
        if size == 0 {
            return;
        }
        if let Some(compute) = self.compute() {
            // SAFETY: both ranges lie inside their buffers, checked above.
            unsafe {
                compute.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(
                    &from.buffer,
                    from_offset as usize,
                    &to.buffer,
                    to_offset as usize,
                    size as usize,
                );
            }
        }
    }

    fn copy_texture_to_buffer(&mut self, from: &Texture, area: Rect, to: &Heap, rows: Rows) {
        if !self.at(Stage::Open) {
            return;
        }
        let Some((stride, origin, size)) = self.rows(from, area, to, rows) else { return };
        if let Some(compute) = self.compute() {
            // SAFETY: the area lies inside the texture and the rows inside the buffer, checked by
            // `rows`.
            unsafe {
                compute.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage(
                    &from.raw, 0, 0, origin, size, &to.buffer, rows.offset as usize, stride, 0,
                );
            }
        }
    }

    fn copy_buffer_to_texture(&mut self, from: &Heap, rows: Rows, to: &Texture, area: Rect) {
        if !self.at(Stage::Open) {
            return;
        }
        let Some((stride, origin, size)) = self.rows(to, area, from, rows) else { return };
        if let Some(compute) = self.compute() {
            // SAFETY: as in `copy_texture_to_buffer`.
            unsafe {
                compute.copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                    &from.buffer, rows.offset as usize, stride, 0, size, &to.raw, 0, 0, origin,
                );
            }
        }
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        autoreleasepool(|_| {
            // Metal ends the process over an encoder that is let go without an end.
            self.close();
            if self.stage != Stage::Closed {
                self.buffer.endCommandBuffer();
            }
        });
        if let Some((queue, value)) = lock(&self.flight).take() {
            if !queue.finished(value, DROP_WAIT) {
                // Better never freed than freed under the GPU.
                std::mem::forget(self.allocator.clone());
                std::mem::forget(self.buffer.clone());
                std::mem::forget(self.table.clone());
            }
        }
    }
}
