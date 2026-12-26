//! Descriptor pools and sets. Which sets are of which pool is kept here.

use std::collections::HashSet;

use ash::vk::{self, Handle};
use notvm_vk::{DescriptorKind, Id, PoolDesc, Range, Value, Write};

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
    let sets = front.pool_sets.get(&pool.as_raw()).ok_or(BAD)?;
    let sets: Vec<_> = sets.iter().copied().map(Id::from_bits).collect();
    device.core.free_sets(id(pool), &sets).map_err(code)?;
    // Only now: a set the core would not free stays the pool's, for the next reset.
    for set in front.pool_sets.get_mut(&pool.as_raw()).map(std::mem::take).unwrap_or_default() {
        front.bad_sets.remove(&set);
    }
    Ok(())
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
        let gone: HashSet<u64> = sets.iter().map(|set| set.as_raw()).filter(|set| ours.contains(set)).collect();
        let ids: Vec<_> = gone.iter().copied().map(Id::from_bits).collect();
        device.core.free_sets(id(pool), &ids).map_err(code)?;
        // Forgotten only once the core has freed them.
        ours.retain(|set| !gone.contains(set));
        front.bad_sets.retain(|set| !gone.contains(set));
        Ok(())
    })
}

/// What a write names; `None` when it asks for what the core has no value for.
///
/// # Safety
/// `write` is good.
unsafe fn values(write: &vk::WriteDescriptorSet<'_>) -> Option<Vec<Value<Gpu>>> {
    let kind = kind(write.descriptor_type)?;
    if kind.is_buffer() {
        // SAFETY: the caller's promise.
        let infos = unsafe { array(write.p_buffer_info, write.descriptor_count) }?;
        let value = |info: &vk::DescriptorBufferInfo| {
            let size = (info.range != vk::WHOLE_SIZE).then_some(info.range);
            Value::Buffer { buffer: id(info.buffer), range: Range { offset: info.offset, size } }
        };
        return Some(infos.iter().map(value).collect());
    }
    // SAFETY: the caller's promise.
    let infos = unsafe { array(write.p_image_info, write.descriptor_count) }?;
    let value = |info: &vk::DescriptorImageInfo| match kind {
        DescriptorKind::Sampler => Value::Sampler { sampler: id(info.sampler) },
        DescriptorKind::SampledImage => Value::Image { view: id(info.image_view) },
        _ => Value::ImageAndSampler { view: id(info.image_view), sampler: id(info.sampler) },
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_names_buffers_or_pictures_by_its_type() {
        let images = [vk::DescriptorImageInfo::default()
            .image_view(vk::ImageView::from_raw(5))
            .sampler(vk::Sampler::from_raw(6))];
        let write = |kind| vk::WriteDescriptorSet::default().image_info(&images).descriptor_type(kind);
        // SAFETY: the slice lives longer than the calls.
        let values = |kind| unsafe { values(&write(kind)) };
        let (picture, filter) = (Id::from_bits(5), Id::from_bits(6));
        let both = values(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).unwrap();
        assert!(matches!(both[..], [Value::ImageAndSampler { view, sampler }] if view == picture && sampler == filter));
        let view = values(vk::DescriptorType::SAMPLED_IMAGE).unwrap();
        assert!(matches!(view[..], [Value::Image { view }] if view == picture));
        let sampler = values(vk::DescriptorType::SAMPLER).unwrap();
        assert!(matches!(sampler[..], [Value::Sampler { sampler }] if sampler == Id::from_bits(6)));
        assert!(values(vk::DescriptorType::STORAGE_IMAGE).is_none());
    }

    #[cfg(feature = "fake")]
    #[test]
    fn a_set_the_core_did_not_free_stays_the_pools() {
        let core = notvm_vk::Device::new(crate::open().unwrap()).unwrap();
        let layout = core.create_set_layout(Vec::new()).unwrap();
        let pool = core.create_pool(&PoolDesc { max_sets: 1, descriptors: 1 }).unwrap();
        let set = core.allocate_sets(pool, &[layout]).unwrap()[0].to_bits();
        let made: vk::Device = dispatchable(Device::make(core));
        // SAFETY: just made, and ended below.
        let device = unsafe { device(made) }.unwrap();
        let sets = || device.front().pool_sets[&pool.to_bits()].clone();
        device.front().pool_sets.insert(pool.to_bits(), HashSet::from([set]));
        device.front().bad_sets.insert(set);
        // The core cannot say any more what the GPU is done with.
        device.core.gpu().lose();
        assert!(empty(device, handle(pool)).is_err());
        assert_eq!(sets(), HashSet::from([set]));
        assert!(device.front().bad_sets.contains(&set));
        // SAFETY: the last use.
        unsafe { crate::device::destroy_device(made, std::ptr::null()) };
    }
}
