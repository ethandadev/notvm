//! Images and views of them.

use ash::vk;
use notvm_mtl::api::{Shape, Swizzle};
use notvm_vk::{Format, ImageDesc, ViewDesc};

use crate::device::{device, requirements, requirements2};
use crate::handle::*;

/// The core's description of an image, or why there is none. What of it can be made is the core's
/// to say.
///
/// # Safety
/// The chain of `info` is good.
pub(crate) unsafe fn image_desc(info: &vk::ImageCreateInfo<'_>) -> VkResult<ImageDesc> {
    let format = u32::try_from(info.format.as_raw()).ok().and_then(Format::from_vulkan);
    let format = format.filter(|format| format.pixel().is_some());
    let format = format.ok_or(vk::Result::ERROR_FORMAT_NOT_SUPPORTED)?;
    // SAFETY: the caller's promise.
    let external = unsafe { find::<vk::ExternalMemoryImageCreateInfo<'_>>(info.p_next) };
    let tiling = [vk::ImageTiling::OPTIMAL, vk::ImageTiling::LINEAR];
    // A view of six layers as a cube is the core's to refuse.
    let plain = info.image_type == vk::ImageType::TYPE_2D
        && info.extent.depth == 1
        && info.samples == vk::SampleCountFlags::TYPE_1
        && tiling.contains(&info.tiling)
        && crate::physical::IMAGE_FLAGS.contains(info.flags)
        && crate::physical::IMAGE_USAGE.contains(info.usage)
        && !external.is_some_and(|external| !external.handle_types.is_empty());
    if !plain {
        return Err(REFUSED);
    }
    let target = vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT;
    Ok(ImageDesc {
        target: info.usage.intersects(target),
        sampled: info.usage.contains(vk::ImageUsageFlags::SAMPLED),
        levels: info.mip_levels,
        layers: info.array_layers,
        linear: info.tiling == vk::ImageTiling::LINEAR,
        mutable: info.flags.contains(vk::ImageCreateFlags::MUTABLE_FORMAT),
        ..ImageDesc::new(format, info.extent.width, info.extent.height)
    })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn create_image(
    handle_: vk::Device,
    info: *const vk::ImageCreateInfo<'_>,
    _allocator: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::Image,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info, out) = unsafe { (device(handle_)?, info.as_ref().ok_or(BAD)?, out.as_mut().ok_or(BAD)?) };
        *out = vk::Image::null();
        // SAFETY: the caller's promise.
        let desc = unsafe { image_desc(info) }?;
        *out = handle(device.core.create_image(&desc).map_err(code)?);
        Ok(())
    })
}

/// # Safety
/// The device is null or one of ours.
pub unsafe extern "system" fn destroy_image(
    handle: vk::Device,
    image: vk::Image,
    _allocator: *const vk::AllocationCallbacks<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let device = unsafe { device(handle) }.ok()?;
        device.core.destroy_image(id(image)).ok()
    });
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_image_memory_requirements(
    handle: vk::Device,
    image: vk::Image,
    out: *mut vk::MemoryRequirements,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let (device, out) = unsafe { (device(handle).ok()?, out.as_mut()?) };
        *out = Default::default();
        *out = requirements(device.core.image_requirements(id(image)).ok()?);
        Some(())
    });
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_image_memory_requirements2(
    handle: vk::Device,
    info: *const vk::ImageMemoryRequirementsInfo2<'_>,
    out: *mut vk::MemoryRequirements2<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let (device, info) = unsafe { (device(handle).ok()?, info.as_ref()?) };
        let of = device.core.image_requirements(id(info.image)).ok();
        // SAFETY: the caller's promise.
        unsafe { requirements2(out, of.map(requirements).unwrap_or_default()) };
        Some(())
    });
}

/// # Safety
/// The device is null or one of ours.
pub unsafe extern "system" fn bind_image_memory(
    handle: vk::Device,
    image: vk::Image,
    memory: vk::DeviceMemory,
    offset: vk::DeviceSize,
) -> vk::Result {
    // SAFETY: the caller's promise.
    result(|| unsafe { device(handle) }?.core.bind_image(id(image), id(memory), offset).map_err(code))
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn bind_image_memory2(
    handle: vk::Device,
    count: u32,
    binds: *const vk::BindImageMemoryInfo<'_>,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, binds) = unsafe { (device(handle)?, array(binds, count).ok_or(BAD)?) };
        for bind in binds {
            device.core.bind_image(id(bind.image), id(bind.memory), bind.memory_offset).map_err(code)?;
        }
        Ok(())
    })
}

/// Only an image with its rows in order has a layout: its one level of its one layer.
///
/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_image_subresource_layout(
    handle: vk::Device,
    image: vk::Image,
    subresource: *const vk::ImageSubresource,
    out: *mut vk::SubresourceLayout,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let (device, one, out) = unsafe { (device(handle).ok()?, subresource.as_ref()?, out.as_mut()?) };
        *out = Default::default();
        if one.mip_level != 0 || one.array_layer != 0 {
            return None;
        }
        let rows = device.core.linear_rows(id(image)).ok()?;
        let size = device.core.image_requirements(id(image)).ok()?.size;
        let pitch = u64::from(rows.bytes_per_row);
        *out =
            vk::SubresourceLayout { offset: rows.offset, size, row_pitch: pitch, array_pitch: size, depth_pitch: size };
        Some(())
    });
}

fn swizzle(of: vk::ComponentSwizzle, own: Swizzle) -> VkResult<Swizzle> {
    use vk::ComponentSwizzle as S;
    Ok(match of {
        S::IDENTITY => own,
        S::ZERO => Swizzle::Zero,
        S::ONE => Swizzle::One,
        S::R => Swizzle::Red,
        S::G => Swizzle::Green,
        S::B => Swizzle::Blue,
        S::A => Swizzle::Alpha,
        _ => return Err(REFUSED),
    })
}

/// The core's description of a view, or why there is none.
fn view_desc(info: &vk::ImageViewCreateInfo<'_>) -> VkResult<ViewDesc> {
    let format = u32::try_from(info.format.as_raw()).ok().and_then(Format::from_vulkan).ok_or(REFUSED)?;
    let shape = match info.view_type {
        vk::ImageViewType::TYPE_2D => Shape::Flat,
        vk::ImageViewType::TYPE_2D_ARRAY => Shape::FlatArray,
        vk::ImageViewType::CUBE => Shape::Cube,
        vk::ImageViewType::CUBE_ARRAY => Shape::CubeArray,
        _ => return Err(REFUSED),
    };
    let range = info.subresource_range;
    let aspect = if format.is_depth() { vk::ImageAspectFlags::DEPTH } else { vk::ImageAspectFlags::COLOR };
    if range.aspect_mask != aspect || !info.flags.is_empty() {
        return Err(REFUSED);
    }
    let map = info.components;
    let [r, g, b, a] = Swizzle::IDENTITY;
    Ok(ViewDesc {
        format,
        shape,
        first_level: range.base_mip_level,
        levels: (range.level_count != vk::REMAINING_MIP_LEVELS).then_some(range.level_count),
        first_layer: range.base_array_layer,
        layers: (range.layer_count != vk::REMAINING_ARRAY_LAYERS).then_some(range.layer_count),
        swizzle: [swizzle(map.r, r)?, swizzle(map.g, g)?, swizzle(map.b, b)?, swizzle(map.a, a)?],
    })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn create_image_view(
    handle_: vk::Device,
    info: *const vk::ImageViewCreateInfo<'_>,
    _allocator: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::ImageView,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info, out) = unsafe { (device(handle_)?, info.as_ref().ok_or(BAD)?, out.as_mut().ok_or(BAD)?) };
        *out = vk::ImageView::null();
        *out = handle(device.core.create_view(id(info.image), &view_desc(info)?).map_err(code)?);
        Ok(())
    })
}

/// # Safety
/// The device is null or one of ours.
pub unsafe extern "system" fn destroy_image_view(
    handle: vk::Device,
    view: vk::ImageView,
    _allocator: *const vk::AllocationCallbacks<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let device = unsafe { device(handle) }.ok()?;
        device.core.destroy_view(id(view)).ok()
    });
}

/// Sparse memory is not offered, so an image needs none of it.
///
/// # Safety
/// `count` is null or good for a write.
pub unsafe extern "system" fn get_image_sparse_memory_requirements(
    _device: vk::Device,
    _image: vk::Image,
    count: *mut u32,
    _out: *mut vk::SparseImageMemoryRequirements,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        *unsafe { count.as_mut() }? = 0;
        Some(())
    });
}

/// # Safety
/// As [`get_image_sparse_memory_requirements`].
pub unsafe extern "system" fn get_image_sparse_memory_requirements2(
    _device: vk::Device,
    _info: *const vk::ImageSparseMemoryRequirementsInfo2<'_>,
    count: *mut u32,
    _out: *mut vk::SparseImageMemoryRequirements2<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        *unsafe { count.as_mut() }? = 0;
        Some(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_of_vulkan_in_the_words_of_the_core() {
        use vk::ImageUsageFlags as U;
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(vk::Format::D32_SFLOAT)
            .extent(vk::Extent3D { width: 4, height: 8, depth: 1 })
            .mip_levels(3)
            .array_layers(6)
            .samples(vk::SampleCountFlags::TYPE_1)
            .flags(vk::ImageCreateFlags::CUBE_COMPATIBLE)
            .usage(U::DEPTH_STENCIL_ATTACHMENT | U::SAMPLED);
        // SAFETY: no chain.
        let desc = |info: &vk::ImageCreateInfo<'_>| unsafe { image_desc(info) };
        let made = desc(&info).unwrap();
        assert_eq!((made.target, made.sampled, made.linear), (true, true, false));
        assert_eq!((made.levels, made.layers, made.format), (3, 6, Format::D32Sfloat));
        assert!(desc(&info.tiling(vk::ImageTiling::LINEAR)).unwrap().linear);
        assert!(!made.mutable && desc(&info.flags(vk::ImageCreateFlags::MUTABLE_FORMAT)).unwrap().mutable);
        assert_eq!(desc(&info.samples(vk::SampleCountFlags::TYPE_4)), Err(REFUSED));
        assert_eq!(desc(&info.usage(U::STORAGE)), Err(REFUSED));
        let vertex_only = info.format(vk::Format::R32G32B32_SFLOAT);
        assert_eq!(desc(&vertex_only), Err(vk::Result::ERROR_FORMAT_NOT_SUPPORTED));
    }

    #[test]
    fn a_view_of_a_part() {
        use vk::ComponentSwizzle as S;
        let range = vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            base_mip_level: 1,
            level_count: vk::REMAINING_MIP_LEVELS,
            base_array_layer: 2,
            layer_count: 6,
        };
        let info = vk::ImageViewCreateInfo::default()
            .view_type(vk::ImageViewType::CUBE)
            .format(vk::Format::R8G8B8A8_UNORM)
            .components(vk::ComponentMapping { r: S::B, g: S::IDENTITY, b: S::R, a: S::ONE })
            .subresource_range(range);
        let made = view_desc(&info).unwrap();
        assert_eq!((made.shape, made.first_level, made.levels), (Shape::Cube, 1, None));
        assert_eq!((made.first_layer, made.layers), (2, Some(6)));
        assert_eq!(made.swizzle, [Swizzle::Blue, Swizzle::Green, Swizzle::Red, Swizzle::One]);
        assert_eq!(view_desc(&info.format(vk::Format::D32_SFLOAT)), Err(REFUSED));
    }
}
