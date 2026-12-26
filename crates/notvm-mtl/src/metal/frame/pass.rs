//! Where a pass starts, and the copies between passes. The draws are in the module above.

use objc2_metal::MTLTexture;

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
        if colors.len() > 8 || colors.is_empty() && depth.is_none() {
            return self.fail(Error::Unsupported("a pass without attachments, or with more than eight of colour"));
        }
        let wrong = |texture: &Texture, deep: bool| !texture.desc.target || texture.desc.format.is_depth() != deep;
        if colors.iter().any(|color| wrong(color.texture, false))
            || depth.as_ref().is_some_and(|depth| wrong(depth.texture, true))
        {
            return self.fail(Error::Invalid("drawing to a texture that is no target"));
        }
        let textures = colors.iter().map(|color| color.texture).chain(depth.iter().map(|depth| depth.texture));
        self.target = textures.fold((u32::MAX, u32::MAX), |(width, height), texture| {
            (width.min(texture.desc.width), height.min(texture.desc.height))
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
            if let Some(depth) = &depth {
                let attachment = descriptor.depthAttachment();
                attachment.setTexture(Some(&depth.texture.raw));
                attachment.setLoadAction(match depth.load {
                    DepthLoad::Load => MTLLoadAction::Load,
                    DepthLoad::Clear(_) => MTLLoadAction::Clear,
                    DepthLoad::DontCare => MTLLoadAction::DontCare,
                });
                if let DepthLoad::Clear(value) = depth.load {
                    // Metal takes no other.
                    attachment.setClearDepth(f64::from(value).clamp(0.0, 1.0));
                }
                attachment.setStoreAction(if depth.store { MTLStoreAction::Store } else { MTLStoreAction::DontCare });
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
            // SAFETY: the level, layer and area lie inside the texture and the rows inside the
            // buffer, checked by `rows`.
            unsafe {
                compute.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage(
                    &from.raw, part.layer as usize, part.level as usize, origin, size,
                    &to.buffer, rows.offset as usize, stride, 0,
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
                    &from.buffer, rows.offset as usize, stride, 0, size,
                    &to.raw, part.layer as usize, part.level as usize, origin,
                );
            }
        }
    }

    pub(super) fn texture_to_texture(&mut self, from: &Texture, from_part: Part, to: &Texture, to_part: Part) {
        if !self.at(Stage::Open) {
            return;
        }
        let area = |part: Part| (part.area.width, part.area.height);
        if !has(from, from_part) || !has(to, to_part) || area(from_part) != area(to_part) {
            return self.fail(Error::Invalid("area of a texture"));
        }
        // Metal copies between textures of one format: another is read through a view.
        let (read, write) = if from.desc.format == to.desc.format {
            (from.raw.clone(), to.raw.clone())
        } else if from.desc.may_be_read_as(to.desc.format) {
            match cast(from, to.desc.format) {
                Ok(view) => (view, to.raw.clone()),
                Err(error) => return self.fail(error),
            }
        } else if to.desc.may_be_read_as(from.desc.format) {
            match cast(to, from.desc.format) {
                Ok(view) => (from.raw.clone(), view),
                Err(error) => return self.fail(error),
            }
        } else {
            return self.fail(Error::Unsupported("a copy between these formats"));
        };
        let origin = |part: Part| MTLOrigin { x: part.area.x as usize, y: part.area.y as usize, z: 0 };
        let size = MTLSize { width: from_part.area.width as usize, height: from_part.area.height as usize, depth: 1 };
        if let Some(compute) = self.compute() {
            // SAFETY: both parts lie inside their textures, checked above, and both textures have
            // one format. A view made for it is kept by its texture, which the caller keeps.
            unsafe {
                compute.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                    &read, from_part.layer as usize, from_part.level as usize, origin(from_part), size,
                    &write, to_part.layer as usize, to_part.level as usize, origin(to_part),
                );
            }
        }
    }

    /// The rows of a picture, checked: they lie inside the texture and the heap.
    fn rows(&mut self, texture: &Texture, part: Part, heap: &Heap, rows: Rows) -> Option<(usize, MTLOrigin, MTLSize)> {
        let area = part.area;
        let pixel = u64::from(texture.desc.format.size());
        let row = u64::from(area.width) * pixel;
        let stride = u64::from(rows.bytes_per_row);
        let size = u64::from(area.height).saturating_sub(1).saturating_mul(stride).saturating_add(row);
        if !has(texture, part) {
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

/// Whether a part, which is not empty, lies inside a texture.
fn has(texture: &Texture, Part { level, layer, area }: Part) -> bool {
    let TextureDesc { width, height, levels, layers, .. } = texture.desc;
    level < levels
        && layer < layers
        && area.width > 0
        && area.height > 0
        && within(area, ((width >> level).max(1), (height >> level).max(1)))
}

/// All of a texture as `format`, which it may be read as. Made once, and kept by the texture.
fn cast(texture: &Texture, format: PixelFormat) -> Result<Retained<ProtocolObject<dyn MTLTexture>>> {
    let mut casts = lock(&texture.casts);
    if let Some((_, view)) = casts.iter().find(|(known, _)| *known == format) {
        return Ok(view.clone());
    }
    let format_of = super::super::pixel_format(format)?;
    // The format is one the texture may be read as, which the caller checked: Metal ends the process
    // over another.
    let view = autoreleasepool(|_| texture.raw.newTextureViewWithPixelFormat(format_of));
    let view = view.ok_or(Error::OutOfMemory)?;
    casts.push((format, view.clone()));
    Ok(view)
}
