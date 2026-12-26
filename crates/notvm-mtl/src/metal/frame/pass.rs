//! Where a pass starts, and the copies between passes. The draws are in the module above.

use super::*;

impl Frames {
    pub(super) fn start_pass(
        &mut self,
        colors: &[ColorAttachment<'_, Texture>],
        depth: Option<DepthAttachment<'_, Texture>>,
    ) {
        if !self.at(Stage::Open) {
            return;
        }
        self.close();
        self.stage = Stage::Pass;
        self.pipeline = false;
        self.empty = false;
        if depth.is_some() {
            return self.fail(Error::Unsupported("depth"));
        }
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

    pub(super) fn buffer_to_buffer(&mut self, from: &Heap, from_offset: u64, to: &Heap, to_offset: u64, size: u64) {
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

    pub(super) fn texture_to_buffer(&mut self, from: &Texture, part: Part, to: &Heap, rows: Rows) {
        if !self.at(Stage::Open) {
            return;
        }
        let Some((stride, origin, size)) = self.rows(from, part, to, rows) else { return };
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

    pub(super) fn buffer_to_texture(&mut self, from: &Heap, rows: Rows, to: &Texture, part: Part) {
        if !self.at(Stage::Open) {
            return;
        }
        let Some((stride, origin, size)) = self.rows(to, part, from, rows) else { return };
        if let Some(compute) = self.compute() {
            // SAFETY: as in `texture_to_buffer`.
            unsafe {
                compute.copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                    &from.buffer, rows.offset as usize, stride, 0, size, &to.raw, 0, 0, origin,
                );
            }
        }
    }

    pub(super) fn texture_to_texture(&mut self, _from: &Texture, _from_part: Part, _to: &Texture, _to_part: Part) {
        self.fail(Error::Unsupported("copies between textures"));
    }

    /// The rows of a picture, checked: they lie inside the texture and the heap.
    fn rows(&mut self, texture: &Texture, part: Part, heap: &Heap, rows: Rows) -> Option<(usize, MTLOrigin, MTLSize)> {
        let Part { level, layer, area } = part;
        if level != 0 || layer != 0 {
            self.fail(Error::Unsupported("levels and layers"));
            return None;
        }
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
