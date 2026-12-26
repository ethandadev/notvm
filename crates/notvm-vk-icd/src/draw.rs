//! The commands of a draw and the state it needs. They are called thousands of times a frame, so
//! each does as little as it can before the core has it.

use ash::vk::{self, Handle};
use notvm_vk::Cmd;

use crate::command::{record, refuse};
use crate::handle::*;
use crate::pipeline::{rect, viewport};
use crate::Gpu;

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
