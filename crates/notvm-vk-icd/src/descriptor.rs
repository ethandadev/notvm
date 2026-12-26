//! Descriptor pools and sets. Which sets are of which pool is kept here.

use ash::vk::{self, Handle};
use notvm_vk::{Id, PoolDesc, Range, Value, Write};

use crate::device::{device, Device};
use crate::handle::*;
use crate::pipeline::kind;
use crate::Gpu;

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn create_descriptor_pool(
    handle_: vk::Device,
    info: *const vk::DescriptorPoolCreateInfo<'_>,
    _allocator: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::DescriptorPool,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info, out) = unsafe { (device(handle_)?, info.as_ref().ok_or(BAD)?, out.as_mut().ok_or(BAD)?) };
        *out = vk::DescriptorPool::null();
        // SAFETY: the caller's promise.
        let sizes = unsafe { array(info.p_pool_sizes, info.pool_size_count) }.ok_or(BAD)?;
        if !vk::DescriptorPoolCreateFlags::FREE_DESCRIPTOR_SET.contains(info.flags) {
            return Err(REFUSED);
        }
        let descriptors = sizes.iter().fold(0u32, |sum, size| sum.saturating_add(size.descriptor_count));
        let desc = PoolDesc { max_sets: info.max_sets, descriptors };
        let pool: vk::DescriptorPool = handle(device.core.create_pool(&desc).map_err(code)?);
        device.front().pool_sets.insert(pool.as_raw(), Default::default());
        *out = pool;
        Ok(())
    })
}

/// Frees every set of a pool. False when there is no such pool.
fn empty(device: &Device, pool: vk::DescriptorPool) -> VkResult {
    let mut front = device.front();
    let sets = std::mem::take(front.pool_sets.get_mut(&pool.as_raw()).ok_or(BAD)?);
    for set in &sets {
        front.bad_sets.remove(set);
    }
    let sets: Vec<_> = sets.into_iter().map(Id::from_bits).collect();
    device.core.free_sets(id(pool), &sets).map_err(code)
}

/// # Safety
/// The device is null or one of ours.
pub unsafe extern "system" fn destroy_descriptor_pool(
    handle: vk::Device,
    pool: vk::DescriptorPool,
    _allocator: *const vk::AllocationCallbacks<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let device = unsafe { device(handle) }.ok()?;
        empty(device, pool).ok()?;
        device.front().pool_sets.remove(&pool.as_raw());
        device.core.destroy_pool(id(pool)).ok()
    });
}

/// # Safety
/// The device is null or one of ours.
pub unsafe extern "system" fn reset_descriptor_pool(
    handle: vk::Device,
    pool: vk::DescriptorPool,
    _flags: vk::DescriptorPoolResetFlags,
) -> vk::Result {
    // SAFETY: the caller's promise.
    result(|| empty(unsafe { device(handle) }?, pool))
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn allocate_descriptor_sets(
    handle_: vk::Device,
    info: *const vk::DescriptorSetAllocateInfo<'_>,
    out: *mut vk::DescriptorSet,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info) = unsafe { (device(handle_)?, info.as_ref().ok_or(BAD)?) };
        // SAFETY: the caller's promise.
        let layouts = unsafe { array(info.p_set_layouts, info.descriptor_set_count) }.ok_or(BAD)?;
        if out.is_null() {
            return Err(BAD);
        }
        // SAFETY: a handle for each layout.
        unsafe { std::ptr::write_bytes(out, 0, layouts.len()) };
        let layouts: Vec<_> = layouts.iter().map(|&layout| id(layout)).collect();
        let mut front = device.front();
        let ours = front.pool_sets.get_mut(&info.descriptor_pool.as_raw()).ok_or(BAD)?;
        let made = device.core.allocate_sets(id(info.descriptor_pool), &layouts).map_err(code)?;
        for (i, set) in made.into_iter().enumerate() {
            ours.insert(set.to_bits());
            // SAFETY: a handle for each layout.
            unsafe { out.add(i).write(handle(set)) };
        }
        Ok(())
    })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn free_descriptor_sets(
    handle: vk::Device,
    pool: vk::DescriptorPool,
    count: u32,
    sets: *const vk::DescriptorSet,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, sets) = unsafe { (device(handle)?, array(sets, count).ok_or(BAD)?) };
        let mut front = device.front();
        let ours = front.pool_sets.get_mut(&pool.as_raw()).ok_or(BAD)?;
        // Only what is of this pool: the null handle and sets already freed are passed over.
        let gone: Vec<_> = sets.iter().filter(|set| ours.remove(&set.as_raw())).copied().collect();
        for set in &gone {
            front.bad_sets.remove(&set.as_raw());
        }
        let gone: Vec<_> = gone.into_iter().map(id).collect();
        device.core.free_sets(id(pool), &gone).map_err(code)
    })
}

/// The buffers a write names; `None` when it asks for what the core has no value for.
///
/// # Safety
/// `write` is good.
unsafe fn values(write: &vk::WriteDescriptorSet<'_>) -> Option<Vec<Value<Gpu>>> {
    kind(write.descriptor_type)?;
    // SAFETY: the caller's promise.
    let infos = unsafe { array(write.p_buffer_info, write.descriptor_count) }?;
    let value = |info: &vk::DescriptorBufferInfo| {
        let size = (info.range != vk::WHOLE_SIZE).then_some(info.range);
        Value::Buffer { buffer: id(info.buffer), range: Range { offset: info.offset, size } }
    };
    Some(infos.iter().map(value).collect())
}

/// Vulkan has no answer here, so a set that was asked to hold what the driver does not offer is
/// remembered, and binding it makes the command buffer fail.
///
/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn update_descriptor_sets(
    handle: vk::Device,
    write_count: u32,
    writes: *const vk::WriteDescriptorSet<'_>,
    copy_count: u32,
    copies: *const vk::CopyDescriptorSet<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let (device, writes, copies) =
            unsafe { (device(handle).ok()?, array(writes, write_count)?, array(copies, copy_count)?) };
        // SAFETY: the caller's promise.
        let values: Vec<_> = writes.iter().map(|write| unsafe { values(write) }).collect();
        let good: Vec<_> = writes
            .iter()
            .zip(&values)
            .filter_map(|(write, values)| {
                let values = values.as_deref()?;
                Some(Write {
                    set: id(write.dst_set),
                    binding: write.dst_binding,
                    element: write.dst_array_element,
                    values,
                })
            })
            .collect();
        let written = device.core.write_sets(&good).is_ok();
        let mut front = device.front();
        for (write, values) in writes.iter().zip(&values) {
            if values.is_none() || !written {
                front.bad_sets.insert(write.dst_set.as_raw());
            }
        }
        // The core has no copy.
        for copy in copies {
            front.bad_sets.insert(copy.dst_set.as_raw());
        }
        Some(())
    });
}
