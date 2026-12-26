//! Recording what is no draw: where a rendering starts and ends, and copies.

use std::sync::Arc;

use notvm_mtl::api::{self, PixelFormat};
use notvm_mtl::Gpu;

use super::{Kept, Op, Recorder};
use crate::objects::{Buffer, Objects};
use crate::pipeline::State;
use crate::{caps, Attachment, Cmd, DepthAttachment, Error, Load, Part, Range, Rect, Result, Rows};

/// The open rendering.
pub(super) struct Pass {
    colors: [Option<PixelFormat>; caps::MAX_COLOR_TARGETS],
}

impl Pass {
    /// Whether a pipeline draws to what is attached.
    pub(super) fn check<G: Gpu>(&self, pipeline: &State<G>) -> Result<()> {
        if !self.colors.iter().flatten().eq(pipeline.colors.iter()) || pipeline.depth.is_some() {
            return Err(Error::Invalid("pipeline for other attachments"));
        }
        Ok(())
    }
}

impl<G: Gpu> Recorder<G> {
    pub(super) fn begin(
        &mut self,
        objects: &Objects<G>,
        area: Rect,
        colors: &[Attachment<G>],
        depth: Option<DepthAttachment<G>>,
    ) -> Result<()> {
        self.outside()?;
        if depth.is_some() {
            return Err(Error::Unsupported("depth"));
        }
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
        self.list.ops.push(Op::Begin { area, at, len: colors.len() as u32, depth: None });
        Ok(())
    }

    pub(super) fn end(&mut self) -> Result<()> {
        self.pass.take().ok_or(Error::Invalid("end of no rendering"))?;
        self.ready = false;
        self.list.ops.push(Op::End);
        Ok(())
    }

    /// Records a command that copies or clears.
    pub(super) fn copy(&mut self, objects: &Objects<G>, command: Cmd<'_, G>) -> Result<()> {
        match command {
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
            Cmd::CopyImageToBuffer { image, part, buffer, copy } => {
                let (image, buffer, rows) = self.image_copy(objects, image, part, buffer, copy)?;
                self.list.ops.push(Op::ImageToBuffer { image, part, buffer, rows });
                Ok(())
            }
            Cmd::CopyBufferToImage { buffer, copy, image, part } => {
                let (image, buffer, rows) = self.image_copy(objects, image, part, buffer, copy)?;
                self.list.ops.push(Op::BufferToImage { buffer, rows, image, part });
                Ok(())
            }
            _ => Err(Error::Unsupported("copies between images, and clearing them")),
        }
    }

    /// The image, the buffer and the rows of a copy between them.
    fn image_copy(
        &mut self,
        objects: &Objects<G>,
        image: crate::Id<crate::objects::Image<G>>,
        part: Part,
        buffer: crate::Id<Buffer<G>>,
        copy: Rows,
    ) -> Result<(u32, u32, api::Rows)> {
        self.outside()?;
        let Part { level, layer, area } = part;
        let image = objects.images.get(image)?.texture.as_ref().ok_or(Error::Invalid("image without memory"))?;
        if area.width == 0 || area.height == 0 || !inside(area, image.desc.width, image.desc.height) {
            return Err(Error::Range);
        }
        if level != 0 || layer != 0 {
            return Err(Error::Unsupported("copy of another level or layer"));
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
