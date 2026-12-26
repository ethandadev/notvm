//! A recorded command of the decoder as a command of the core. One that has no value there fails
//! the command buffer at its end.

use notvm_mtl::Gpu;
use notvm_venus::codec::{VkClearColorValue, VkClearValue};
use notvm_venus::driver::Cmd;
use notvm_venus::generated::{Command, VkBufferImageCopy, VkImageSubresourceLayers, VkRenderingAttachmentInfo};
use notvm_vk::objects::{Buffer, Image};
use notvm_vk::{Attachment, Cmd as Core, DepthAttachment, DepthLoad, Id, Load, Part, Rect, Rows};

use crate::handles::id;
use crate::pipelines::{rect, viewport};
use crate::{code, State, VkError, VkResult, REFUSED, UNKNOWN};

type Set<G> = Id<notvm_vk::descriptor::Set<G>>;

/// The arrays of handles as the core takes them.
pub(crate) struct Scratch<G: Gpu> {
    buffers: Vec<(Option<Id<Buffer<G>>>, u64)>,
    sets: Vec<Set<G>>,
}

impl<G: Gpu> Default for Scratch<G> {
    fn default() -> Self {
        Self { buffers: Vec::new(), sets: Vec::new() }
    }
}

/// `VK_PIPELINE_BIND_POINT_GRAPHICS`.
const GRAPHICS: u32 = 0;

pub(crate) fn record<G: Gpu>(state: &mut State<G>, buffer: u64, command: Cmd) {
    let State { core, command_buffers, scratch, bad_sets, .. } = state;
    let Ok(recording) = command_buffers.get_mut(id(buffer)) else { return };
    if recording.failed.is_some() {
        return;
    }
    let into = &mut recording.core;
    let mut push = |command: Core<'_, G>| core.push(into, command);
    let result: VkResult = (|| {
        match command {
            Cmd::Draw { vertex_count, instance_count, first_vertex, first_instance } => {
                push(Core::Draw { vertices: vertex_count, instances: instance_count, first_vertex, first_instance })
            }
            Cmd::BindPipeline { bind_point, pipeline } => {
                if bind_point != GRAPHICS {
                    return Err(REFUSED);
                }
                push(Core::BindPipeline(id(pipeline)));
            }
            Cmd::BindVertexBuffers { first, buffers, offsets } => {
                if buffers.len() != offsets.len() {
                    return Err(UNKNOWN);
                }
                scratch.buffers.clear();
                let bound = buffers.iter().zip(offsets).map(|(&buffer, offset)| {
                    // Null descriptors are not offered; an unbound binding is one no draw may read.
                    ((buffer != 0).then(|| id(buffer)), offset)
                });
                scratch.buffers.extend(bound);
                push(Core::BindVertex { first, buffers: &scratch.buffers });
            }
            Cmd::BindDescriptorSets { bind_point, layout, first, sets, dynamic_offsets } => {
                if bind_point != GRAPHICS {
                    return Err(REFUSED);
                }
                if !bad_sets.is_empty() && sets.iter().any(|set| bad_sets.contains(set)) {
                    return Err(REFUSED);
                }
                scratch.sets.clear();
                scratch.sets.extend(sets.iter().map(|&set| -> Set<G> { id(set) }));
                push(Core::BindSets {
                    layout: id(layout),
                    first,
                    sets: &scratch.sets,
                    dynamic_offsets: &dynamic_offsets,
                });
            }
            Cmd::PushConstants { layout, offset, data, stages: _ } => {
                push(Core::Push { layout: id(layout), offset, data: &data });
            }
            Cmd::Other(command) => other(core, &command, scratch, &mut push)?,
        }
        Ok(())
    })();
    if let Err(why) = result {
        recording.failed = Some(why);
    }
}

fn other<G: Gpu>(
    core: &notvm_vk::Device<G>,
    command: &Command,
    scratch: &mut Scratch<G>,
    push: &mut impl FnMut(Core<'_, G>),
) -> VkResult {
    match command {
        Command::CmdBeginRendering(c) => {
            let info = &c.rendering_info;
            let used = |one: &Option<Box<VkRenderingAttachmentInfo>>| one.as_ref().is_some_and(|a| a.image_view != 0);
            if info.flags != 0 || info.layer_count != 1 || info.view_mask != 0 || used(&info.stencil_attachment) {
                return Err(REFUSED);
            }
            let colors = info.color_attachments.iter().map(color).collect::<VkResult<Vec<Attachment<G>>>>()?;
            let depth = match &info.depth_attachment {
                Some(one) if one.image_view != 0 => Some(depth(one)?),
                _ => None,
            };
            let area = rect(&info.render_area).ok_or(UNKNOWN)?;
            push(Core::BeginRendering { area, colors: &colors, depth });
        }
        Command::CmdEndRendering(_) => push(Core::EndRendering),
        // Every barrier is the one the core has: all before, then all after.
        Command::CmdPipelineBarrier(_) | Command::CmdPipelineBarrier2(_) => push(Core::Barrier),
        Command::CmdSetViewport(c) => match c.viewports.as_slice() {
            [one] if c.first_viewport == 0 => push(Core::SetViewport(viewport(one))),
            _ => return Err(REFUSED),
        },
        Command::CmdSetScissor(c) => match c.scissors.as_slice() {
            [one] if c.first_scissor == 0 => push(Core::SetScissor(rect(one).ok_or(UNKNOWN)?)),
            _ => return Err(REFUSED),
        },
        Command::CmdSetBlendConstants(c) => {
            let color = c.blend_constants.as_slice().try_into().map_err(|_| UNKNOWN)?;
            push(Core::SetBlendColor(color));
        }
        Command::CmdBindIndexBuffer(c) => {
            let wide = match c.index_type {
                0 => false,
                1 => true,
                _ => return Err(REFUSED),
            };
            push(Core::BindIndex { buffer: id(c.buffer), offset: c.offset, wide });
        }
        Command::CmdDrawIndexed(c) => push(Core::DrawIndexed {
            indices: c.index_count,
            instances: c.instance_count,
            first_index: c.first_index,
            vertex_offset: c.vertex_offset,
            first_instance: c.first_instance,
        }),
        Command::CmdBindVertexBuffers2(c) => {
            // Sizes and strides of a command are not offered.
            if !c.sizes.is_empty() || !c.strides.is_empty() || c.buffers.len() != c.offsets.len() {
                return Err(REFUSED);
            }
            scratch.buffers.clear();
            let bound = c.buffers.iter().zip(&c.offsets);
            scratch.buffers.extend(bound.map(|(&buffer, &offset)| ((buffer != 0).then(|| id(buffer)), offset)));
            push(Core::BindVertex { first: c.first_binding, buffers: &scratch.buffers });
        }
        Command::CmdCopyBuffer(c) => {
            for region in &c.regions {
                push(Core::CopyBuffer {
                    from: id(c.src_buffer),
                    from_offset: region.src_offset,
                    to: id(c.dst_buffer),
                    to_offset: region.dst_offset,
                    size: region.size,
                });
            }
        }
        Command::CmdCopyBuffer2(c) => {
            let info = &c.copy_buffer_info;
            for region in &info.regions {
                push(Core::CopyBuffer {
                    from: id(info.src_buffer),
                    from_offset: region.src_offset,
                    to: id(info.dst_buffer),
                    to_offset: region.dst_offset,
                    size: region.size,
                });
            }
        }
        Command::CmdCopyImageToBuffer(c) => {
            for one in &c.regions {
                image_to_buffer(c.src_image, c.dst_buffer, one, push)?;
            }
        }
        Command::CmdCopyImageToBuffer2(c) => {
            let info = &c.copy_image_to_buffer_info;
            for one in &info.regions {
                let one = VkBufferImageCopy {
                    buffer_offset: one.buffer_offset,
                    buffer_row_length: one.buffer_row_length,
                    buffer_image_height: one.buffer_image_height,
                    image_subresource: one.image_subresource.clone(),
                    image_offset: one.image_offset.clone(),
                    image_extent: one.image_extent.clone(),
                };
                image_to_buffer(info.src_image, info.dst_buffer, &one, push)?;
            }
        }
        Command::CmdCopyBufferToImage(c) => {
            for one in &c.regions {
                buffer_to_image(c.src_buffer, c.dst_image, one, push)?;
            }
        }
        Command::CmdCopyBufferToImage2(c) => {
            let info = &c.copy_buffer_to_image_info;
            for one in &info.regions {
                let one = VkBufferImageCopy {
                    buffer_offset: one.buffer_offset,
                    buffer_row_length: one.buffer_row_length,
                    buffer_image_height: one.buffer_image_height,
                    image_subresource: one.image_subresource.clone(),
                    image_offset: one.image_offset.clone(),
                    image_extent: one.image_extent.clone(),
                };
                buffer_to_image(info.src_buffer, info.dst_image, &one, push)?;
            }
        }
        Command::CmdCopyImage(c) => {
            for one in &c.regions {
                let (from_offset, to_offset) = (&one.src_offset, &one.dst_offset);
                if one.extent.depth != 1 || from_offset.z != 0 || to_offset.z != 0 {
                    return Err(REFUSED);
                }
                let area = |x: i32, y: i32| -> VkResult<Rect> {
                    let (x, y) = (u32::try_from(x).map_err(|_| UNKNOWN)?, u32::try_from(y).map_err(|_| UNKNOWN)?);
                    Ok(Rect { x, y, width: one.extent.width, height: one.extent.height })
                };
                push(Core::CopyImage {
                    from: id(c.src_image),
                    from_part: part(&one.src_subresource, area(from_offset.x, from_offset.y)?)?,
                    to: id(c.dst_image),
                    to_part: part(&one.dst_subresource, area(to_offset.x, to_offset.y)?)?,
                });
            }
        }
        Command::CmdClearColorImage(c) => {
            let Some(VkClearColorValue::Float32(color)) = c.color.as_deref() else { return Err(REFUSED) };
            // The core clears all of an image.
            let desc = core.image_desc(id(c.image)).map_err(code)?;
            let all = |count: u32, of: u32| count == of || count == u32::MAX;
            for range in &c.ranges {
                let whole = range.aspect_mask == 1
                    && range.base_mip_level == 0
                    && range.base_array_layer == 0
                    && all(range.level_count, desc.levels)
                    && all(range.layer_count, desc.layers);
                if !whole {
                    return Err(REFUSED);
                }
                push(Core::ClearImage { image: id(c.image), color: *color });
            }
        }
        // Its inheritance: there are only primary command buffers here, which inherit nothing.
        Command::BeginCommandBuffer(_) => {}
        _ => return Err(REFUSED),
    }
    Ok(())
}

/// `resolveMode` none, and the load and store operations of Vulkan.
fn operations(of: &VkRenderingAttachmentInfo) -> VkResult<(i32, bool)> {
    if of.image_view == 0 || of.resolve_mode != 0 || !(0..=2).contains(&of.load_op) {
        return Err(REFUSED);
    }
    // Only `DONT_CARE` lets what was drawn be thrown away.
    Ok((of.load_op, of.store_op != 1))
}

fn color<G: Gpu>(of: &VkRenderingAttachmentInfo) -> VkResult<Attachment<G>> {
    let (load, store) = operations(of)?;
    let load = match (load, &of.clear_value) {
        (0, _) => Load::Load,
        // The colour formats that can be drawn to take floats.
        (1, VkClearValue::Color(VkClearColorValue::Float32(color))) => Load::Clear(*color),
        (1, _) => return Err(REFUSED),
        _ => Load::DontCare,
    };
    Ok(Attachment { view: id(of.image_view), load, store })
}

fn depth<G: Gpu>(of: &VkRenderingAttachmentInfo) -> VkResult<DepthAttachment<G>> {
    let (load, store) = operations(of)?;
    let load = match (load, &of.clear_value) {
        (0, _) => DepthLoad::Load,
        (1, VkClearValue::DepthStencil { depth, .. }) => DepthLoad::Clear(*depth),
        (1, _) => return Err(REFUSED),
        _ => DepthLoad::DontCare,
    };
    Ok(DepthAttachment { view: id(of.image_view), load, store })
}

/// One level and layer of the colour or the depth of an image.
fn part(of: &VkImageSubresourceLayers, area: Rect) -> VkResult<Part> {
    // The aspects colour and depth.
    if !matches!(of.aspect_mask, 1 | 2) || of.layer_count != 1 {
        return Err(REFUSED);
    }
    Ok(Part { level: of.mip_level, layer: of.base_array_layer, area })
}

fn region(of: &VkBufferImageCopy) -> VkResult<(Rows, Part)> {
    let (at, extent) = (&of.image_offset, &of.image_extent);
    if at.z != 0 || extent.depth != 1 {
        return Err(REFUSED);
    }
    let (x, y) = (u32::try_from(at.x).map_err(|_| UNKNOWN)?, u32::try_from(at.y).map_err(|_| UNKNOWN)?);
    let area = Rect { x, y, width: extent.width, height: extent.height };
    let rows = Rows { offset: of.buffer_offset, row_length: of.buffer_row_length };
    Ok((rows, part(&of.image_subresource, area)?))
}

fn image_to_buffer<G: Gpu>(
    image: u64,
    buffer: u64,
    of: &VkBufferImageCopy,
    push: &mut impl FnMut(Core<'_, G>),
) -> Result<(), VkError> {
    let (copy, part) = region(of)?;
    let image: Id<Image<G>> = id(image);
    push(Core::CopyImageToBuffer { image, part, buffer: id(buffer), copy });
    Ok(())
}

fn buffer_to_image<G: Gpu>(
    buffer: u64,
    image: u64,
    of: &VkBufferImageCopy,
    push: &mut impl FnMut(Core<'_, G>),
) -> Result<(), VkError> {
    let (copy, part) = region(of)?;
    push(Core::CopyBufferToImage { buffer: id(buffer), copy, image: id(image), part });
    Ok(())
}
