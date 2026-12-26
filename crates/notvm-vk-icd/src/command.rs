//! Command pools and buffers, and recording. A command the core has no value for, or one that
//! cannot be read, makes `vkEndCommandBuffer` fail.

use std::collections::HashSet;

use ash::vk::{self, Handle};
use notvm_mtl::api::Part;
use notvm_vk::{Attachment, BufferDesc, Cmd, CommandBuffer, DepthAttachment, DepthLoad, Id, Load, Rows};

use crate::device::{device, Device};
use crate::handle::*;
use crate::pipeline::rect;
use crate::render_pass::Active;
use crate::Gpu;

pub(crate) type Set = Id<notvm_vk::descriptor::Set<Gpu>>;
pub(crate) type BoundBuffer = (Option<Id<notvm_vk::objects::Buffer<Gpu>>>, u64);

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
    pub buffers: Vec<BoundBuffer>,
    pub sets: Vec<Set>,
    pub attachments: Vec<Attachment<Gpu>>,
    /// The render pass that is being recorded.
    pub pass: Option<Active>,
}

impl Commands {
    fn reset(&mut self) {
        self.core = CommandBuffer::default();
        self.failed = None;
        self.pass = None;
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
                pass: None,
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
        commands.pass = None;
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

// Passes and barriers.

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

fn depth_attachment(of: &vk::RenderingAttachmentInfo<'_>) -> Option<DepthAttachment<Gpu>> {
    if of.resolve_mode != vk::ResolveModeFlags::NONE {
        return None;
    }
    let load = match of.load_op {
        vk::AttachmentLoadOp::LOAD => DepthLoad::Load,
        // SAFETY: a depth attachment is cleared to a depth.
        vk::AttachmentLoadOp::CLEAR => DepthLoad::Clear(unsafe { of.clear_value.depth_stencil.depth }),
        vk::AttachmentLoadOp::DONT_CARE => DepthLoad::DontCare,
        _ => return None,
    };
    let store = of.store_op != vk::AttachmentStoreOp::DONT_CARE;
    Some(DepthAttachment { view: id(of.image_view), load, store })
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
                && unused(info.p_stencil_attachment);
            if !plain {
                return None;
            }
            commands.attachments.clear();
            for one in colors {
                commands.attachments.push(attachment(one)?);
            }
            let depth = match info.p_depth_attachment.as_ref() {
                Some(one) if !one.image_view.is_null() => Some(depth_attachment(one)?),
                _ => None,
            };
            let area = rect(&info.render_area)?;
            device.core.push(&mut commands.core, Cmd::BeginRendering { area, colors: &commands.attachments, depth });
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

/// Every barrier is the one the core has: all before, then all after. Inside a render pass there is
/// nothing for one to do: what a subpass may wait for there is its own attachments, which Metal
/// keeps in order.
fn barrier(commands: &mut Commands, device: &Device) {
    if commands.pass.is_none() {
        device.core.push(&mut commands.core, Cmd::Barrier);
    }
}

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
            barrier(commands, device);
            Some(())
        });
    }
}

pub unsafe extern "system" fn cmd_pipeline_barrier2(handle: vk::CommandBuffer, _info: *const vk::DependencyInfo<'_>) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            barrier(commands, device);
            Some(())
        });
    }
}

pub unsafe extern "system" fn cmd_set_blend_constants(handle: vk::CommandBuffer, constants: *const [f32; 4]) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            device.core.push(&mut commands.core, Cmd::SetBlendColor(*constants.as_ref()?));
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

/// The bytes of one buffer of a repeated word, and how many words there may be at once.
const FILL_CHUNK: u64 = 1 << 16;
const FILL_WORDS: usize = 64;

/// A buffer of [`FILL_CHUNK`] bytes that all say `word`, made the first time it is asked for.
fn filled(device: &Device, word: u32) -> Option<notvm_vk::Id<notvm_vk::objects::Buffer<Gpu>>> {
    let mut front = device.front();
    if let Some(&buffer) = front.fills.get(&word) {
        return Some(buffer);
    }
    if front.fills.len() >= FILL_WORDS {
        return None;
    }
    let core = &device.core;
    let buffer = core.create_buffer(&BufferDesc { size: FILL_CHUNK }).ok()?;
    let memory = core.allocate(core.buffer_requirements(buffer).ok()?.size).ok()?;
    core.write_memory(memory, 0, &word.to_le_bytes().repeat(FILL_CHUNK as usize / 4)).ok()?;
    core.bind_buffer(buffer, memory, 0).ok()?;
    front.fills.insert(word, buffer);
    Some(buffer)
}

/// The core has no fill: the word is copied from a buffer that holds nothing else.
pub unsafe extern "system" fn cmd_fill_buffer(
    handle: vk::CommandBuffer,
    to: vk::Buffer,
    offset: vk::DeviceSize,
    size: vk::DeviceSize,
    word: u32,
) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            let all = *device.front().buffer_sizes.get(&to.as_raw())?;
            let size = if size == vk::WHOLE_SIZE { all.checked_sub(offset)? & !3 } else { size };
            let end = offset.checked_add(size).filter(|&end| end <= all)?;
            if !offset.is_multiple_of(4) || !size.is_multiple_of(4) {
                return None;
            }
            let from = filled(device, word)?;
            for at in (offset..end).step_by(FILL_CHUNK as usize) {
                let size = (end - at).min(FILL_CHUNK);
                let command = Cmd::CopyBuffer { from, from_offset: 0, to: id(to), to_offset: at, size };
                device.core.push(&mut commands.core, command);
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

/// A rectangle of one level of one layer, of colour or of depth.
fn part(layers: vk::ImageSubresourceLayers, at: vk::Offset3D, extent: vk::Extent3D) -> Option<Part> {
    let aspect = [vk::ImageAspectFlags::COLOR, vk::ImageAspectFlags::DEPTH];
    let one = aspect.contains(&layers.aspect_mask) && layers.layer_count == 1 && at.z == 0 && extent.depth == 1;
    let area = rect(&vk::Rect2D {
        offset: vk::Offset2D { x: at.x, y: at.y },
        extent: vk::Extent2D { width: extent.width, height: extent.height },
    })?;
    one.then_some(Part { level: layers.mip_level, layer: layers.base_array_layer, area })
}

/// The rows of a buffer and the part of an image.
fn region(
    offset: u64,
    row_length: u32,
    layers: vk::ImageSubresourceLayers,
    at: vk::Offset3D,
    extent: vk::Extent3D,
) -> Option<(Rows, Part)> {
    Some((Rows { offset, row_length }, part(layers, at, extent)?))
}

/// The two parts of a copy between images.
fn parts(
    from: (vk::ImageSubresourceLayers, vk::Offset3D),
    to: (vk::ImageSubresourceLayers, vk::Offset3D),
    extent: vk::Extent3D,
) -> Option<(Part, Part)> {
    if from.0.aspect_mask != to.0.aspect_mask {
        return None;
    }
    Some((part(from.0, from.1, extent)?, part(to.0, to.1, extent)?))
}

pub unsafe extern "system" fn cmd_copy_image(
    handle: vk::CommandBuffer,
    from: vk::Image,
    _from_layout: vk::ImageLayout,
    to: vk::Image,
    _to_layout: vk::ImageLayout,
    count: u32,
    regions: *const vk::ImageCopy,
) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            for one in array(regions, count)? {
                let source = (one.src_subresource, one.src_offset);
                let (from_part, to_part) = parts(source, (one.dst_subresource, one.dst_offset), one.extent)?;
                let command = Cmd::CopyImage { from: id(from), from_part, to: id(to), to_part };
                device.core.push(&mut commands.core, command);
            }
            Some(())
        });
    }
}

pub unsafe extern "system" fn cmd_copy_image2(handle: vk::CommandBuffer, info: *const vk::CopyImageInfo2<'_>) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            let info = info.as_ref()?;
            for one in array(info.p_regions, info.region_count)? {
                let source = (one.src_subresource, one.src_offset);
                let (from_part, to_part) = parts(source, (one.dst_subresource, one.dst_offset), one.extent)?;
                let (from, to) = (id(info.src_image), id(info.dst_image));
                device.core.push(&mut commands.core, Cmd::CopyImage { from, from_part, to, to_part });
            }
            Some(())
        });
    }
}

/// The core clears all of an image: a part of one is refused.
pub unsafe extern "system" fn cmd_clear_color_image(
    handle: vk::CommandBuffer,
    image: vk::Image,
    _layout: vk::ImageLayout,
    color: *const vk::ClearColorValue,
    count: u32,
    ranges: *const vk::ImageSubresourceRange,
) {
    // SAFETY: the caller's promise. No image of whole numbers is made, so the colour is of floats.
    unsafe {
        record(handle, |commands, device| {
            let color = color.as_ref()?.float32;
            let desc = device.core.image_desc(id(image)).ok()?;
            for range in array(ranges, count)? {
                if !whole(range, desc.levels, desc.layers) {
                    return None;
                }
                device.core.push(&mut commands.core, Cmd::ClearImage { image: id(image), color });
            }
            Some(())
        });
    }
}

/// Whether a range is all of a colour image with so many levels and layers.
fn whole(range: &vk::ImageSubresourceRange, levels: u32, layers: u32) -> bool {
    let all = |count: u32, of: u32| count == of || count == vk::REMAINING_MIP_LEVELS;
    range.aspect_mask == vk::ImageAspectFlags::COLOR
        && (range.base_mip_level, range.base_array_layer) == (0, 0)
        && all(range.level_count, levels)
        && all(range.layer_count, layers)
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
                let (copy, part) = region(
                    one.buffer_offset,
                    one.buffer_row_length,
                    one.image_subresource,
                    one.image_offset,
                    one.image_extent,
                )?;
                let command = Cmd::CopyImageToBuffer { image: id(image), part, buffer: id(buffer), copy };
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
                let (copy, part) = region(
                    one.buffer_offset,
                    one.buffer_row_length,
                    one.image_subresource,
                    one.image_offset,
                    one.image_extent,
                )?;
                let command = Cmd::CopyBufferToImage { buffer: id(buffer), copy, image: id(image), part };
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
                let (copy, part) = region(
                    one.buffer_offset,
                    one.buffer_row_length,
                    one.image_subresource,
                    one.image_offset,
                    one.image_extent,
                )?;
                let command =
                    Cmd::CopyImageToBuffer { image: id(info.src_image), part, buffer: id(info.dst_buffer), copy };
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
                let (copy, part) = region(
                    one.buffer_offset,
                    one.buffer_row_length,
                    one.image_subresource,
                    one.image_offset,
                    one.image_extent,
                )?;
                let command =
                    Cmd::CopyBufferToImage { buffer: id(info.src_buffer), copy, image: id(info.dst_image), part };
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
    fn a_copy_between_images_takes_two_parts_of_one_aspect() {
        let layers = |aspect_mask, mip_level| vk::ImageSubresourceLayers {
            aspect_mask,
            mip_level,
            base_array_layer: 3,
            layer_count: 1,
        };
        let extent = vk::Extent3D { width: 2, height: 3, depth: 1 };
        let at = vk::Offset3D { x: 4, y: 5, z: 0 };
        let color = layers(vk::ImageAspectFlags::COLOR, 1);
        let (from, to) = parts((color, at), (color, vk::Offset3D::default()), extent).unwrap();
        assert_eq!((from.level, from.layer, from.area.x, from.area.y), (1, 3, 4, 5));
        assert_eq!((to.area.x, to.area.width, to.area.height), (0, 2, 3));
        assert!(parts((color, at), (layers(vk::ImageAspectFlags::DEPTH, 1), at), extent).is_none());
        assert!(part(color, vk::Offset3D { x: -1, ..at }, extent).is_none());
    }

    #[test]
    fn only_a_whole_image_is_cleared() {
        let range = |level_count, layer_count| vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            level_count,
            layer_count,
            ..Default::default()
        };
        assert!(whole(&range(3, 2), 3, 2));
        assert!(whole(&range(vk::REMAINING_MIP_LEVELS, vk::REMAINING_ARRAY_LAYERS), 3, 2));
        // One level of three is not the image.
        assert!(!whole(&range(1, 2), 3, 2));
        assert!(!whole(&range(3, 1), 3, 2));
        assert!(!whole(&vk::ImageSubresourceRange { base_mip_level: 1, ..range(3, 2) }, 3, 2));
    }

    #[test]
    fn only_dont_care_lets_an_attachment_be_thrown_away() {
        use vk::AttachmentStoreOp as Op;
        for (op, kept) in [(Op::STORE, true), (Op::NONE, true), (Op::DONT_CARE, false)] {
            let of = vk::RenderingAttachmentInfo::default().image_view(vk::ImageView::from_raw(1)).store_op(op);
            assert_eq!(attachment(&of).map(|attachment| attachment.store), Some(kept), "{}", op.as_raw());
        }
    }
}
