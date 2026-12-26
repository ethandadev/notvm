//! Encoding what is no draw: where a pass starts, and copies.

use notvm_mtl::api::{ColorAttachment, DepthAttachment};
use notvm_mtl::{Frame, Gpu};

use crate::record::{CommandList, Kept, Op};
use crate::{Error, Result};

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

pub(super) fn encode<G: Gpu>(list: &CommandList<G>, op: &Op, frame: &mut G::Frame) -> Result<()> {
    match *op {
        Op::Begin { at, len, depth, .. } => {
            let colors = list.attachments[at as usize..(at + len) as usize]
                .iter()
                .map(|&(image, load, store)| Ok(ColorAttachment { texture: texture(list, image)?, load, store }))
                .collect::<Result<Vec<_>>>()?;
            let depth = match depth {
                Some((image, load, store)) => Some(DepthAttachment { texture: texture(list, image)?, load, store }),
                None => None,
            };
            frame.begin_pass(&colors, depth);
        }
        Op::CopyBuffer { from, from_offset, to, to_offset, size } => {
            let (from, to) = (memory(list, from)?, memory(list, to)?);
            frame.copy_buffer(from.heap(), from_offset, to.heap(), to_offset, size);
        }
        Op::ImageToBuffer { image, part, buffer, rows } => {
            let (image, buffer) = (texture(list, image)?, memory(list, buffer)?);
            frame.copy_texture_to_buffer(image, part, buffer.heap(), rows);
        }
        Op::BufferToImage { buffer, rows, image, part } => {
            let (buffer, image) = (memory(list, buffer)?, texture(list, image)?);
            frame.copy_buffer_to_texture(buffer.heap(), rows, image, part);
        }
        Op::CopyImage { from, from_part, to, to_part } => {
            frame.copy_texture(texture(list, from)?, from_part, texture(list, to)?, to_part);
        }
        _ => return Err(Error::Invalid("draw where a copy belongs")),
    }
    Ok(())
}
