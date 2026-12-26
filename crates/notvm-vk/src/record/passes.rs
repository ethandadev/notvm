//! Recording what is no draw: where a rendering starts and ends, and copies.

use std::sync::Arc;

use notvm_mtl::api::{self, PixelFormat};
use notvm_mtl::Gpu;

use super::{Kept, Op, Recorder};
use crate::objects::{Buffer, Objects, Placed, View};
use crate::pipeline::State;
use crate::{
    caps, Attachment, Cmd, DepthAttachment, DepthLoad, Error, ImageDesc, Load, Part, Range, Rect, Result, Rows,
};

/// The open rendering.
pub(super) struct Pass {
    colors: [Option<PixelFormat>; caps::MAX_COLOR_TARGETS],
    depth: Option<PixelFormat>,
}

impl Pass {
    /// Whether a pipeline draws to what is attached.
    pub(super) fn check<G: Gpu>(&self, pipeline: &State<G>) -> Result<()> {
        if !self.colors.iter().flatten().eq(pipeline.colors.iter()) || pipeline.depth != self.depth {
            return Err(Error::Invalid("pipeline for other attachments"));
        }
        Ok(())
    }
}

/// Where in which image a view used as an attachment is.
type Spot<G> = (*const Placed<G>, u32, u32);

impl<G: Gpu> Recorder<G> {
    pub(super) fn begin(
        &mut self,
        objects: &Objects<G>,
        area: Rect,
        colors: &[Attachment<G>],
        depth: Option<DepthAttachment<G>>,
    ) -> Result<()> {
        self.outside()?;
        if colors.is_empty() && depth.is_none() {
            return Err(Error::Unsupported("rendering without attachments"));
        }
        if colors.len() > caps::MAX_COLOR_TARGETS {
            return Err(Error::Invalid("number of attachments"));
        }
        let mut pass = Pass { colors: Default::default(), depth: None };
        let at = self.list.attachments.len() as u32;
        let mut spots: [Option<Spot<G>>; caps::MAX_COLOR_TARGETS] = [None; caps::MAX_COLOR_TARGETS];
        for (number, color) in colors.iter().enumerate() {
            let view = attachment(objects, color.view, area, false, color.load == Load::Load && color.store)?;
            let spot = Some((Arc::as_ptr(&view.of), view.first_level, view.first_layer));
            if spots.contains(&spot) {
                return Err(Error::Invalid("one image as two attachments"));
            }
            spots[number] = spot;
            pass.colors[number] = view.format.pixel();
            let place = self.keep_image(&view.image);
            self.list.attachments.push((place, color.load, color.store));
        }
        let depth = match depth {
            None => None,
            Some(DepthAttachment { view, load, store }) => {
                if let DepthLoad::Clear(value) = load {
                    // A NaN is in no range.
                    if !(0.0..=1.0).contains(&value) {
                        return Err(Error::Invalid("depth to clear to"));
                    }
                }
                let view = attachment(objects, view, area, true, load == DepthLoad::Load && store)?;
                pass.depth = view.format.pixel();
                Some((self.keep_image(&view.image), load, store))
            }
        };
        self.pass = Some(pass);
        self.ready = false;
        self.list.ops.push(Op::Begin { area, at, len: colors.len() as u32, depth });
        Ok(())
    }

    fn keep_image(&mut self, image: &Arc<Placed<G>>) -> u32 {
        self.keep(Arc::as_ptr(image) as usize, || Kept::Image(image.clone()))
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
            Cmd::CopyImage { from, from_part, to, to_part } => {
                self.outside()?;
                let (from, to) = (placed(objects, from)?, placed(objects, to)?);
                check_part(from, from_part)?;
                check_part(to, to_part)?;
                let (one, two) = (from_part.area, to_part.area);
                if (one.width, one.height) != (two.width, two.height) {
                    return Err(Error::Invalid("copy between areas of different sizes"));
                }
                check_formats(&from.desc, &to.desc)?;
                let overlaps = |a: u32, b: u32, len: u32| u64::from(a) < u64::from(b) + u64::from(len);
                if Arc::ptr_eq(from, to)
                    && (from_part.level, from_part.layer) == (to_part.level, to_part.layer)
                    && overlaps(one.x, two.x, one.width)
                    && overlaps(two.x, one.x, one.width)
                    && overlaps(one.y, two.y, one.height)
                    && overlaps(two.y, one.y, one.height)
                {
                    return Err(Error::Invalid("copy onto itself"));
                }
                let (from, to) = (self.keep_image(from), self.keep_image(to));
                self.list.ops.push(Op::CopyImage { from, from_part, to, to_part });
                Ok(())
            }
            Cmd::ClearImage { image, color } => self.clear(objects, image, color),
            _ => Err(Error::Invalid("command")),
        }
    }

    /// Clearing is a rendering that draws nothing, of each level of each layer.
    fn clear(
        &mut self,
        objects: &Objects<G>,
        image: crate::Id<crate::objects::Image<G>>,
        color: [f32; 4],
    ) -> Result<()> {
        self.outside()?;
        let image = placed(objects, image)?;
        let ImageDesc { format, width, height, levels, layers, .. } = image.desc;
        if format.is_depth() {
            return Err(Error::Invalid("clearing depth as colour"));
        }
        let gpu = objects.gpu.as_deref().ok_or(Error::Invalid("objects of no device"))?;
        for layer in 0..layers {
            for level in 0..levels {
                self.count()?;
                let part = image.part(gpu, level, layer)?;
                let at = self.list.attachments.len() as u32;
                let place = self.keep_image(&part);
                self.list.attachments.push((place, Load::Clear(color), true));
                let side = |side: u32| (side >> level).max(1);
                let area = Rect { x: 0, y: 0, width: side(width), height: side(height) };
                self.list.ops.push(Op::Begin { area, at, len: 1, depth: None });
                self.list.ops.push(Op::End);
            }
        }
        Ok(())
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
        let area = part.area;
        let image = placed(objects, image)?;
        check_part(image, part)?;
        let pixel = image.desc.format.pixel().ok_or(Error::Unsupported("image format"))?.size();
        let row_length = if copy.row_length == 0 { area.width } else { copy.row_length };
        if row_length < area.width || row_length > caps::MAX_ROW_LENGTH {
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
        let image = self.keep_image(image);
        Ok((image, buffer, api::Rows { offset: start + copy.offset, bytes_per_row }))
    }
}

fn placed<G: Gpu>(objects: &Objects<G>, image: crate::Id<crate::objects::Image<G>>) -> Result<&Arc<Placed<G>>> {
    objects.images.get(image)?.texture.as_ref().ok_or(Error::Invalid("image without memory"))
}

/// Whether a part, which is not empty, lies inside an image.
fn check_part<G: Gpu>(image: &Placed<G>, Part { level, layer, area }: Part) -> Result<()> {
    let ImageDesc { width, height, levels, layers, .. } = image.desc;
    let side = |side: u32| (side >> level.min(31)).max(1);
    if level >= levels || layer >= layers || area.width == 0 || area.height == 0 {
        return Err(Error::Range);
    }
    if !inside(area, side(width), side(height)) {
        return Err(Error::Range);
    }
    Ok(())
}

/// Whether pixels of one image may be copied to the other.
fn check_formats(from: &ImageDesc, to: &ImageDesc) -> Result<()> {
    let pixel = |desc: &ImageDesc| desc.format.pixel().ok_or(Error::Unsupported("image format"));
    let (one, two) = (pixel(from)?, pixel(to)?);
    if one == two {
        return Ok(());
    }
    if one.is_depth() || two.is_depth() || one.size() != two.size() {
        return Err(Error::Invalid("copy between formats of different sizes or kinds"));
    }
    if !from.mutable && !to.mutable && !one.differs_in_srgb_only(two) {
        return Err(Error::Unsupported("copy between two formats of images that are not mutable"));
    }
    Ok(())
}

/// A view that is drawn to: one level of one layer, the colours as they are, with the area inside.
fn attachment<G: Gpu>(
    objects: &Objects<G>,
    view: crate::Id<View<G>>,
    area: Rect,
    depth: bool,
    keeps: bool,
) -> Result<&View<G>> {
    let view = objects.views.get(view)?;
    let desc = view.image.desc;
    if !view.of.desc.target || view.format.is_depth() != depth || !view.unswizzled {
        return Err(Error::Invalid("attachment that is no target of its kind"));
    }
    if desc.levels != 1 || desc.layers != 1 {
        return Err(Error::Unsupported("attachment of more than one level or layer"));
    }
    if area.width == 0 || area.height == 0 || !inside(area, desc.width, desc.height) {
        return Err(Error::Range);
    }
    let whole = area == Rect { x: 0, y: 0, width: desc.width, height: desc.height };
    // Metal clears, and forgets, whole textures.
    if !whole && !keeps {
        return Err(Error::Unsupported("clearing or discarding a part of an attachment"));
    }
    Ok(view)
}

/// Whether a rectangle lies inside a picture of this size.
fn inside(rect: Rect, width: u32, height: u32) -> bool {
    let fits = |at: u32, len: u32, end: u32| at.checked_add(len).is_some_and(|sum| sum <= end);
    fits(rect.x, rect.width, width) && fits(rect.y, rect.height, height)
}
