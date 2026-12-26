//! Command pools and buffers, and recording. A command the core has no value for, or one that
//! cannot be read, makes `vkEndCommandBuffer` fail.

use std::collections::HashSet;

use ash::vk::{self, Handle};
use notvm_vk::{Attachment, Cmd, CommandBuffer, Id, Load, Rows};

use crate::device::{device, Device};
use crate::handle::*;
use crate::pipeline::{rect, viewport};
use crate::Gpu;

type Set = Id<notvm_vk::descriptor::Set<Gpu>>;
type BoundBuffer = (Option<Id<notvm_vk::objects::Buffer<Gpu>>>, u64);

/// The command buffers of a pool, by their addresses.
#[derive(Default)]
pub struct CommandPool {
    buffers: HashSet<usize>,
}

impl CommandPool {
    /// Ends every buffer of the pool.
    pub fn destroy(self) {
        for buffer in self.buffers {
            // SAFETY: made by `allocate_command_buffers`, and only the pool knows it is alive.
            unsafe { unmake(buffer as *mut Dispatch<Commands>) };
        }
    }
}

/// `VkCommandBuffer`.
pub struct Commands {
    device: *const Device,
    pub core: CommandBuffer<Gpu>,
    /// Why `vkEndCommandBuffer` will fail.
    failed: Option<vk::Result>,
    // What C's arrays are turned into, kept so that recording does not allocate.
    buffers: Vec<BoundBuffer>,
    sets: Vec<Set>,
    attachments: Vec<Attachment<Gpu>>,
}

impl Commands {
    fn reset(&mut self) {
        self.core = CommandBuffer::default();
        self.failed = None;
    }
}

/// # Safety
/// The handle is null or a command buffer of ours that no other thread uses now, as Vulkan asks.
pub unsafe fn commands<'a>(handle: vk::CommandBuffer) -> Option<&'a mut Commands> {
    let object = handle.as_raw() as usize as *mut Dispatch<Commands>;
    // SAFETY: the caller's promise.
    unsafe { object.as_mut() }.map(|object| &mut object.body)
}

/// The body of a command: `None`, or a panic, spoils the command buffer.
///
/// # Safety
/// As [`commands`].
pub unsafe fn record(handle: vk::CommandBuffer, body: impl FnOnce(&mut Commands, &Device) -> Option<()>) {
    // SAFETY: the caller's promise.
    let Some(commands) = (unsafe { commands(handle) }) else { return };
    // SAFETY: a device outlives its command buffers.
    let device = unsafe { &*commands.device };
    let done = or(false, || body(commands, device).map(|()| true));
    if !done {
        commands.failed.get_or_insert(REFUSED);
    }
}

/// A command the core has no value for.
///
/// # Safety
/// As [`commands`].
pub unsafe fn refuse(handle: vk::CommandBuffer) {
    // SAFETY: the caller's promise.
    unsafe { record(handle, |_, _| None) };
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn create_command_pool(
    handle_: vk::Device,
    info: *const vk::CommandPoolCreateInfo<'_>,
    _allocator: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::CommandPool,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info, out) = unsafe { (device(handle_)?, info.as_ref().ok_or(BAD)?, out.as_mut().ok_or(BAD)?) };
        *out = vk::CommandPool::null();
        if info.queue_family_index != 0 || info.flags.contains(vk::CommandPoolCreateFlags::PROTECTED) {
            return Err(REFUSED);
        }
        let mut front = device.front();
        front.last_command_pool += 1;
        let number = front.last_command_pool;
        front.command_pools.insert(number, CommandPool::default());
        *out = vk::CommandPool::from_raw(number);
        Ok(())
    })
}

/// # Safety
/// The device is null or one of ours.
pub unsafe extern "system" fn destroy_command_pool(
    handle: vk::Device,
    pool: vk::CommandPool,
    _allocator: *const vk::AllocationCallbacks<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let device = unsafe { device(handle) }.ok()?;
        let gone = device.front().command_pools.remove(&pool.as_raw())?;
        gone.destroy();
        Some(())
    });
}

/// # Safety
/// The device is null or one of ours, and no buffer of the pool is in use.
pub unsafe extern "system" fn reset_command_pool(
    handle: vk::Device,
    pool: vk::CommandPool,
    _flags: vk::CommandPoolResetFlags,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let device = unsafe { device(handle) }?;
        let front = device.front();
        for &buffer in &front.command_pools.get(&pool.as_raw()).ok_or(BAD)?.buffers {
            // SAFETY: a buffer of the pool is alive.
            if let Some(commands) = unsafe { commands(vk::CommandBuffer::from_raw(buffer as u64)) } {
                commands.reset();
            }
        }
        Ok(())
    })
}

/// Nothing is held back.
pub extern "system" fn trim_command_pool(_device: vk::Device, _pool: vk::CommandPool, _: vk::CommandPoolTrimFlags) {}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn allocate_command_buffers(
    handle: vk::Device,
    info: *const vk::CommandBufferAllocateInfo<'_>,
    out: *mut vk::CommandBuffer,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info) = unsafe { (device(handle)?, info.as_ref().ok_or(BAD)?) };
        if out.is_null() || info.command_buffer_count > 1 << 16 {
            return Err(BAD);
        }
        // SAFETY: the caller's handles.
        unsafe { std::ptr::write_bytes(out, 0, info.command_buffer_count as usize) };
        if info.level != vk::CommandBufferLevel::PRIMARY {
            return Err(REFUSED);
        }
        let mut front = device.front();
        let pool = front.command_pools.get_mut(&info.command_pool.as_raw()).ok_or(BAD)?;
        for i in 0..info.command_buffer_count as usize {
            let commands = make(Commands {
                device,
                core: CommandBuffer::default(),
                failed: None,
                buffers: Vec::new(),
                sets: Vec::new(),
                attachments: Vec::new(),
            });
            pool.buffers.insert(commands as usize);
            // SAFETY: inside the caller's handles.
            unsafe { out.add(i).write(dispatchable(commands)) };
        }
        Ok(())
    })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn free_command_buffers(
    handle: vk::Device,
    pool: vk::CommandPool,
    count: u32,
    buffers: *const vk::CommandBuffer,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let (device, buffers) = unsafe { (device(handle).ok()?, array(buffers, count)?) };
        let mut front = device.front();
        let pool = front.command_pools.get_mut(&pool.as_raw())?;
        for buffer in buffers {
            let address = buffer.as_raw() as usize;
            // Only what is of this pool, and only once.
            if pool.buffers.remove(&address) {
                // SAFETY: the pool's, and now nobody's.
                unsafe { unmake(address as *mut Dispatch<Commands>) };
            }
        }
        Some(())
    });
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn begin_command_buffer(
    handle: vk::CommandBuffer,
    info: *const vk::CommandBufferBeginInfo<'_>,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (commands, info) = unsafe { (commands(handle).ok_or(BAD)?, info.as_ref().ok_or(BAD)?) };
        // SAFETY: a device outlives its command buffers.
        let device = unsafe { &*commands.device };
        let once = info.flags.contains(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        commands.failed = None;
        device.core.begin(&mut commands.core, once).map_err(code)
    })
}

/// # Safety
/// The handle is null or a command buffer of ours.
pub unsafe extern "system" fn end_command_buffer(handle: vk::CommandBuffer) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let commands = unsafe { commands(handle) }.ok_or(BAD)?;
        // SAFETY: a device outlives its command buffers.
        let device = unsafe { &*commands.device };
        if let Some(why) = commands.failed {
            // Nothing of it can be submitted.
            commands.reset();
            return Err(why);
        }
        device.core.end(&mut commands.core).map_err(code)
    })
}

/// # Safety
/// The handle is null or a command buffer of ours.
pub unsafe extern "system" fn reset_command_buffer(
    handle: vk::CommandBuffer,
    _flags: vk::CommandBufferResetFlags,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        unsafe { commands(handle) }.ok_or(BAD)?.reset();
        Ok(())
    })
}

// Commands.

/// # Safety
/// For all of them: the handle and pointers are as Vulkan says.
pub unsafe extern "system" fn cmd_bind_pipeline(
    handle: vk::CommandBuffer,
    point: vk::PipelineBindPoint,
    pipeline: vk::Pipeline,
) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            (point == vk::PipelineBindPoint::GRAPHICS).then(|| {
                device.core.push(&mut commands.core, Cmd::BindPipeline(id(pipeline)));
            })
        });
    }
}

pub unsafe extern "system" fn cmd_bind_vertex_buffers(
    handle: vk::CommandBuffer,
    first: u32,
    count: u32,
    buffers: *const vk::Buffer,
    offsets: *const vk::DeviceSize,
) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            let (buffers, offsets) = (array(buffers, count)?, array(offsets, count)?);
            commands.buffers.clear();
            commands.buffers.extend(
                buffers.iter().zip(offsets).map(|(&buffer, &offset)| ((!buffer.is_null()).then(|| id(buffer)), offset)),
            );
            device.core.push(&mut commands.core, Cmd::BindVertex { first, buffers: &commands.buffers });
            Some(())
        });
    }
}

/// Sizes and strides of its own are not offered.
pub unsafe extern "system" fn cmd_bind_vertex_buffers2(
    handle: vk::CommandBuffer,
    first: u32,
    count: u32,
    buffers: *const vk::Buffer,
    offsets: *const vk::DeviceSize,
    sizes: *const vk::DeviceSize,
    strides: *const vk::DeviceSize,
) {
    // SAFETY: the caller's promise.
    unsafe {
        if sizes.is_null() && strides.is_null() {
            cmd_bind_vertex_buffers(handle, first, count, buffers, offsets);
        } else {
            refuse(handle);
        }
    }
}

pub unsafe extern "system" fn cmd_bind_index_buffer(
    handle: vk::CommandBuffer,
    buffer: vk::Buffer,
    offset: vk::DeviceSize,
    kind: vk::IndexType,
) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            let wide = match kind {
                vk::IndexType::UINT16 => false,
                vk::IndexType::UINT32 => true,
                _ => return None,
            };
            device.core.push(&mut commands.core, Cmd::BindIndex { buffer: id(buffer), offset, wide });
            Some(())
        });
    }
}

pub unsafe extern "system" fn cmd_bind_descriptor_sets(
    handle: vk::CommandBuffer,
    point: vk::PipelineBindPoint,
    layout: vk::PipelineLayout,
    first: u32,
    count: u32,
    sets: *const vk::DescriptorSet,
    offset_count: u32,
    offsets: *const u32,
) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            if point != vk::PipelineBindPoint::GRAPHICS {
                return None;
            }
            let (sets, dynamic_offsets) = (array(sets, count)?, array(offsets, offset_count)?);
            {
                let front = device.front();
                if !front.bad_sets.is_empty() && sets.iter().any(|set| front.bad_sets.contains(&set.as_raw())) {
                    return None;
                }
            }
            commands.sets.clear();
            commands.sets.extend(sets.iter().map(|&set| id::<notvm_vk::descriptor::Set<Gpu>>(set)));
            let command = Cmd::BindSets { layout: id(layout), first, sets: &commands.sets, dynamic_offsets };
            device.core.push(&mut commands.core, command);
            Some(())
        });
    }
}

pub unsafe extern "system" fn cmd_push_constants(
    handle: vk::CommandBuffer,
    layout: vk::PipelineLayout,
    _stages: vk::ShaderStageFlags,
    offset: u32,
    size: u32,
    values: *const std::ffi::c_void,
) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            let data = array(values.cast::<u8>(), size)?;
            device.core.push(&mut commands.core, Cmd::Push { layout: id(layout), offset, data });
            Some(())
        });
    }
}

/// There is one viewport and one scissor.
pub unsafe extern "system" fn cmd_set_viewport(
    handle: vk::CommandBuffer,
    first: u32,
    count: u32,
    viewports: *const vk::Viewport,
) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            let [one] = array(viewports, count)? else { return None };
            (first == 0).then(|| device.core.push(&mut commands.core, Cmd::SetViewport(viewport(one))))
        });
    }
}

pub unsafe extern "system" fn cmd_set_scissor(
    handle: vk::CommandBuffer,
    first: u32,
    count: u32,
    scissors: *const vk::Rect2D,
) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            let [one] = array(scissors, count)? else { return None };
            let one = rect(one)?;
            (first == 0).then(|| device.core.push(&mut commands.core, Cmd::SetScissor(one)))
        });
    }
}

pub unsafe extern "system" fn cmd_draw(
    handle: vk::CommandBuffer,
    vertices: u32,
    instances: u32,
    first_vertex: u32,
    first_instance: u32,
) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            let command = Cmd::Draw { vertices, instances, first_vertex, first_instance };
            device.core.push(&mut commands.core, command);
            Some(())
        });
    }
}

pub unsafe extern "system" fn cmd_draw_indexed(
    handle: vk::CommandBuffer,
    indices: u32,
    instances: u32,
    first_index: u32,
    vertex_offset: i32,
    first_instance: u32,
) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            let command = Cmd::DrawIndexed { indices, instances, first_index, vertex_offset, first_instance };
            device.core.push(&mut commands.core, command);
            Some(())
        });
    }
}

/// An attachment as the core takes it: a whole view, not resolved.
fn attachment(of: &vk::RenderingAttachmentInfo<'_>) -> Option<Attachment<Gpu>> {
    if of.image_view.is_null() || of.resolve_mode != vk::ResolveModeFlags::NONE {
        return None;
    }
    let load = match of.load_op {
        vk::AttachmentLoadOp::LOAD => Load::Load,
        // SAFETY: the colour formats that can be drawn to take floats.
        vk::AttachmentLoadOp::CLEAR => Load::Clear(unsafe { of.clear_value.color.float32 }),
        vk::AttachmentLoadOp::DONT_CARE => Load::DontCare,
        _ => return None,
    };
    // `NONE` keeps what was there when nothing was written, so it cannot be thrown away.
    let store = of.store_op != vk::AttachmentStoreOp::DONT_CARE;
    Some(Attachment { view: id(of.image_view), load, store })
}

pub unsafe extern "system" fn cmd_begin_rendering(handle: vk::CommandBuffer, info: *const vk::RenderingInfo<'_>) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            let info = info.as_ref()?;
            let colors = array(info.p_color_attachments, info.color_attachment_count)?;
            let unused =
                |one: *const vk::RenderingAttachmentInfo<'_>| one.as_ref().is_none_or(|one| one.image_view.is_null());
            let plain = info.flags.is_empty()
                && info.layer_count == 1
                && info.view_mask == 0
                && unused(info.p_depth_attachment)
                && unused(info.p_stencil_attachment);
            if !plain {
                return None;
            }
            commands.attachments.clear();
            for one in colors {
                commands.attachments.push(attachment(one)?);
            }
            let area = rect(&info.render_area)?;
            device.core.push(&mut commands.core, Cmd::BeginRendering { area, colors: &commands.attachments });
            Some(())
        });
    }
}

pub unsafe extern "system" fn cmd_end_rendering(handle: vk::CommandBuffer) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            device.core.push(&mut commands.core, Cmd::EndRendering);
            Some(())
        });
    }
}

/// Every barrier is the one the core has: all before, then all after.
pub unsafe extern "system" fn cmd_pipeline_barrier(
    handle: vk::CommandBuffer,
    _source: vk::PipelineStageFlags,
    _destination: vk::PipelineStageFlags,
    _dependencies: vk::DependencyFlags,
    _memory_count: u32,
    _memory: *const vk::MemoryBarrier<'_>,
    _buffer_count: u32,
    _buffers: *const vk::BufferMemoryBarrier<'_>,
    _image_count: u32,
    _images: *const vk::ImageMemoryBarrier<'_>,
) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            device.core.push(&mut commands.core, Cmd::Barrier);
            Some(())
        });
    }
}

// Copies.

fn copy_buffer(commands: &mut Commands, device: &Device, from: vk::Buffer, to: vk::Buffer, region: [u64; 3]) {
    let [from_offset, to_offset, size] = region;
    let command = Cmd::CopyBuffer { from: id(from), from_offset, to: id(to), to_offset, size };
    device.core.push(&mut commands.core, command);
}

pub unsafe extern "system" fn cmd_copy_buffer(
    handle: vk::CommandBuffer,
    from: vk::Buffer,
    to: vk::Buffer,
    count: u32,
    regions: *const vk::BufferCopy,
) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            for region in array(regions, count)? {
                let region = [region.src_offset, region.dst_offset, region.size];
                copy_buffer(commands, device, from, to, region);
            }
            Some(())
        });
    }
}

pub unsafe extern "system" fn cmd_copy_buffer2(handle: vk::CommandBuffer, info: *const vk::CopyBufferInfo2<'_>) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            let info = info.as_ref()?;
            for region in array(info.p_regions, info.region_count)? {
                let parts = [region.src_offset, region.dst_offset, region.size];
                copy_buffer(commands, device, info.src_buffer, info.dst_buffer, parts);
            }
            Some(())
        });
    }
}

/// The rows of a buffer and the rectangle of an image, for the one level and layer there is.
fn region(
    offset: u64,
    row_length: u32,
    layers: vk::ImageSubresourceLayers,
    at: vk::Offset3D,
    extent: vk::Extent3D,
) -> Option<(Rows, notvm_vk::Rect)> {
    let whole = layers.aspect_mask == vk::ImageAspectFlags::COLOR
        && layers.mip_level == 0
        && layers.base_array_layer == 0
        && layers.layer_count == 1
        && at.z == 0
        && extent.depth == 1;
    let area = rect(&vk::Rect2D {
        offset: vk::Offset2D { x: at.x, y: at.y },
        extent: vk::Extent2D { width: extent.width, height: extent.height },
    })?;
    whole.then_some((Rows { offset, row_length }, area))
}

pub unsafe extern "system" fn cmd_copy_image_to_buffer(
    handle: vk::CommandBuffer,
    image: vk::Image,
    _layout: vk::ImageLayout,
    buffer: vk::Buffer,
    count: u32,
    regions: *const vk::BufferImageCopy,
) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            for one in array(regions, count)? {
                let (copy, area) = region(
                    one.buffer_offset,
                    one.buffer_row_length,
                    one.image_subresource,
                    one.image_offset,
                    one.image_extent,
                )?;
                let command = Cmd::CopyImageToBuffer { image: id(image), area, buffer: id(buffer), copy };
                device.core.push(&mut commands.core, command);
            }
            Some(())
        });
    }
}

pub unsafe extern "system" fn cmd_copy_buffer_to_image(
    handle: vk::CommandBuffer,
    buffer: vk::Buffer,
    image: vk::Image,
    _layout: vk::ImageLayout,
    count: u32,
    regions: *const vk::BufferImageCopy,
) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            for one in array(regions, count)? {
                let (copy, area) = region(
                    one.buffer_offset,
                    one.buffer_row_length,
                    one.image_subresource,
                    one.image_offset,
                    one.image_extent,
                )?;
                let command = Cmd::CopyBufferToImage { buffer: id(buffer), copy, image: id(image), area };
                device.core.push(&mut commands.core, command);
            }
            Some(())
        });
    }
}

pub unsafe extern "system" fn cmd_copy_image_to_buffer2(
    handle: vk::CommandBuffer,
    info: *const vk::CopyImageToBufferInfo2<'_>,
) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            let info = info.as_ref()?;
            for one in array(info.p_regions, info.region_count)? {
                let (copy, area) = region(
                    one.buffer_offset,
                    one.buffer_row_length,
                    one.image_subresource,
                    one.image_offset,
                    one.image_extent,
                )?;
                let command =
                    Cmd::CopyImageToBuffer { image: id(info.src_image), area, buffer: id(info.dst_buffer), copy };
                device.core.push(&mut commands.core, command);
            }
            Some(())
        });
    }
}

pub unsafe extern "system" fn cmd_copy_buffer_to_image2(
    handle: vk::CommandBuffer,
    info: *const vk::CopyBufferToImageInfo2<'_>,
) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            let info = info.as_ref()?;
            for one in array(info.p_regions, info.region_count)? {
                let (copy, area) = region(
                    one.buffer_offset,
                    one.buffer_row_length,
                    one.image_subresource,
                    one.image_offset,
                    one.image_extent,
                )?;
                let command =
                    Cmd::CopyBufferToImage { buffer: id(info.src_buffer), copy, image: id(info.dst_image), area };
                device.core.push(&mut commands.core, command);
            }
            Some(())
        });
    }
}

#[cfg(test)]
mod tests {
    use ash::vk::Handle;

    use super::*;

    #[test]
    fn only_dont_care_lets_an_attachment_be_thrown_away() {
        use vk::AttachmentStoreOp as Op;
        for (op, kept) in [(Op::STORE, true), (Op::NONE, true), (Op::DONT_CARE, false)] {
            let of = vk::RenderingAttachmentInfo::default().image_view(vk::ImageView::from_raw(1)).store_op(op);
            assert_eq!(attachment(&of).map(|attachment| attachment.store), Some(kept), "{}", op.as_raw());
        }
    }
}
