//! The device and its queue, memory, buffers, images and views.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ash::vk;
use notvm_vk::sync::{Fence, Semaphore};
use notvm_vk::{BufferDesc, Device as Core, Format, ImageDesc, Table};

use crate::command::CommandPool;
use crate::handle::*;
use crate::instance::Physical;
use crate::Gpu;

pub struct Device {
    pub core: Core<Gpu>,
    front: Mutex<Front>,
    queue: *mut Dispatch<Queue>,
}

pub struct Queue {
    pub device: *const Device,
}

/// What Vulkan keeps and the core does not.
#[derive(Default)]
pub struct Front {
    pub fences: Table<Arc<Fence>>,
    pub semaphores: Table<Arc<Semaphore>>,
    /// By a number that is never used twice.
    pub command_pools: HashMap<u64, CommandPool>,
    pub last_command_pool: u64,
    /// The sets of each descriptor pool, by the pool's handle.
    pub pool_sets: HashMap<u64, HashSet<u64>>,
    /// Sets that were asked to hold what the core has no value for. Binding one fails.
    pub bad_sets: HashSet<u64>,
    /// Pipeline caches hold nothing.
    pub caches: Table<()>,
}

impl Device {
    pub fn front(&self) -> MutexGuard<'_, Front> {
        self.front.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        for (_, pool) in self.front.get_mut().unwrap_or_else(PoisonError::into_inner).command_pools.drain() {
            pool.destroy();
        }
        // SAFETY: made with the device and ended with it.
        unsafe { unmake(self.queue) };
    }
}

/// The device of a handle.
///
/// # Safety
/// The handle is null or a device of ours that lives as long as the result is used.
pub unsafe fn device<'a>(handle: vk::Device) -> VkResult<&'a Device> {
    // SAFETY: the caller's promise.
    unsafe { object::<Device>(handle) }.ok_or(BAD)
}

/// The `VkBool32`s of a structure from `from` bytes up to and with the one at `last`.
///
/// # Safety
/// `structure` holds `VkBool32`s there.
unsafe fn bools<'a>(structure: *const u8, from: usize, last: usize) -> &'a [vk::Bool32] {
    // SAFETY: the caller's promise.
    unsafe { std::slice::from_raw_parts(structure.add(from).cast(), (last - from) / 4 + 1) }
}

/// Each feature structure of Vulkan 1.3's core, with its last feature.
macro_rules! feature_structures {
    ($($type:ident: $last:ident,)*) => {
        /// The features a structure of a chain asks for; `None` when it is of another kind.
        ///
        /// # Safety
        /// `one` is a good structure.
        unsafe fn asked<'a>(one: *const vk::BaseInStructure<'static>) -> Option<&'a [vk::Bool32]> {
            let header = std::mem::size_of::<vk::BaseInStructure<'_>>();
            // SAFETY: the type number says what the structure is.
            unsafe {
                $(
                    if (*one).s_type == <vk::$type<'_> as vk::TaggedStructure>::STRUCTURE_TYPE {
                        let last = std::mem::offset_of!(vk::$type<'_>, $last);
                        return Some(bools(one.cast(), header, last));
                    }
                )*
            }
            None
        }
    };
}

feature_structures! {
    PhysicalDeviceVulkan11Features: shader_draw_parameters,
    PhysicalDeviceVulkan12Features: subgroup_broadcast_dynamic_id,
    PhysicalDeviceVulkan13Features: maintenance4,
    PhysicalDeviceDynamicRenderingFeatures: dynamic_rendering,
    PhysicalDevice16BitStorageFeatures: storage_input_output16,
    PhysicalDevice8BitStorageFeatures: storage_push_constant8,
    PhysicalDeviceBufferDeviceAddressFeatures: buffer_device_address_multi_device,
    PhysicalDeviceDescriptorIndexingFeatures: runtime_descriptor_array,
    PhysicalDeviceHostQueryResetFeatures: host_query_reset,
    PhysicalDeviceImagelessFramebufferFeatures: imageless_framebuffer,
    PhysicalDeviceImageRobustnessFeatures: robust_image_access,
    PhysicalDeviceInlineUniformBlockFeatures: descriptor_binding_inline_uniform_block_update_after_bind,
    PhysicalDeviceMaintenance4Features: maintenance4,
    PhysicalDeviceMultiviewFeatures: multiview_tessellation_shader,
    PhysicalDevicePipelineCreationCacheControlFeatures: pipeline_creation_cache_control,
    PhysicalDevicePrivateDataFeatures: private_data,
    PhysicalDeviceProtectedMemoryFeatures: protected_memory,
    PhysicalDeviceSamplerYcbcrConversionFeatures: sampler_ycbcr_conversion,
    PhysicalDeviceScalarBlockLayoutFeatures: scalar_block_layout,
    PhysicalDeviceSeparateDepthStencilLayoutsFeatures: separate_depth_stencil_layouts,
    PhysicalDeviceShaderAtomicInt64Features: shader_shared_int64_atomics,
    PhysicalDeviceShaderDemoteToHelperInvocationFeatures: shader_demote_to_helper_invocation,
    PhysicalDeviceShaderDrawParametersFeatures: shader_draw_parameters,
    PhysicalDeviceShaderFloat16Int8Features: shader_int8,
    PhysicalDeviceShaderIntegerDotProductFeatures: shader_integer_dot_product,
    PhysicalDeviceShaderSubgroupExtendedTypesFeatures: shader_subgroup_extended_types,
    PhysicalDeviceShaderTerminateInvocationFeatures: shader_terminate_invocation,
    PhysicalDeviceSubgroupSizeControlFeatures: compute_full_subgroups,
    PhysicalDeviceSynchronization2Features: synchronization2,
    PhysicalDeviceTextureCompressionASTCHDRFeatures: texture_compression_astc_hdr,
    PhysicalDeviceTimelineSemaphoreFeatures: timeline_semaphore,
    PhysicalDeviceUniformBufferStandardLayoutFeatures: uniform_buffer_standard_layout,
    PhysicalDeviceVariablePointersFeatures: variable_pointers,
    PhysicalDeviceVulkanMemoryModelFeatures: vulkan_memory_model_availability_visibility_chains,
    PhysicalDeviceZeroInitializeWorkgroupMemoryFeatures: shader_zero_initialize_workgroup_memory,
}

/// Refuses every feature but `dynamicRendering`. Other structures are skipped.
///
/// # Safety
/// `info` is a good `VkDeviceCreateInfo`.
unsafe fn check_features(info: &vk::DeviceCreateInfo<'_>) -> VkResult {
    let on = |flags: &[vk::Bool32]| flags.iter().filter(|&&flag| flag != vk::FALSE).count();
    let plain = |features: &vk::PhysicalDeviceFeatures| {
        let last = std::mem::offset_of!(vk::PhysicalDeviceFeatures, inherited_queries);
        // SAFETY: a structure of `VkBool32`s.
        on(unsafe { bools(std::ptr::from_ref(features).cast(), 0, last) }) != 0
    };
    // SAFETY: the caller's promise.
    unsafe {
        let mut wrong = info.p_enabled_features.as_ref().is_some_and(plain);
        wrong |= find::<vk::PhysicalDeviceFeatures2<'_>>(info.p_next).is_some_and(|two| plain(&two.features));
        for one in chain(info.p_next) {
            let allowed = match (*one).s_type {
                vk::StructureType::PHYSICAL_DEVICE_VULKAN_1_3_FEATURES => {
                    let features = &*one.cast::<vk::PhysicalDeviceVulkan13Features<'_>>();
                    usize::from(features.dynamic_rendering != vk::FALSE)
                }
                vk::StructureType::PHYSICAL_DEVICE_DYNAMIC_RENDERING_FEATURES => 1,
                _ => 0,
            };
            wrong |= asked(one).is_some_and(|flags| on(flags) > allowed);
        }
        if wrong {
            return Err(vk::Result::ERROR_FEATURE_NOT_PRESENT);
        }
    }
    Ok(())
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn create_device(
    physical: vk::PhysicalDevice,
    info: *const vk::DeviceCreateInfo<'_>,
    _allocator: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::Device,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (info, out) = unsafe { (info.as_ref().ok_or(BAD)?, out.as_mut().ok_or(BAD)?) };
        // SAFETY: the caller's promise.
        unsafe { object::<Physical>(physical) }.ok_or(vk::Result::ERROR_INITIALIZATION_FAILED)?;
        if info.enabled_extension_count != 0 {
            return Err(vk::Result::ERROR_EXTENSION_NOT_PRESENT);
        }
        // SAFETY: the caller's promise.
        unsafe { check_features(info) }?;
        // SAFETY: the caller's promise.
        let queues = unsafe { array(info.p_queue_create_infos, info.queue_create_info_count) }.ok_or(BAD)?;
        if queues.iter().any(|queue| queue.queue_family_index != 0 || queue.queue_count > 1) {
            return Err(vk::Result::ERROR_INITIALIZATION_FAILED);
        }
        let gpu = crate::open().map_err(|_| vk::Result::ERROR_INITIALIZATION_FAILED)?;
        let core = Core::new(gpu).map_err(code)?;
        let queue = make(Queue { device: std::ptr::null() });
        let device = make(Device { core, front: Mutex::default(), queue });
        // SAFETY: both were just made, and nobody else has them.
        unsafe { (*queue).body.device = &(*device).body };
        *out = dispatchable(device);
        Ok(())
    })
}

/// # Safety
/// The device is null or one of ours that is idle and not used again.
pub unsafe extern "system" fn destroy_device(handle: vk::Device, _allocator: *const vk::AllocationCallbacks<'_>) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let device = unsafe { object::<Device>(handle) }?;
        let _ = device.core.wait_idle();
        // SAFETY: made by `create_device`, and the last use.
        unsafe { unmake(vk::Handle::as_raw(handle) as usize as *mut Dispatch<Device>) };
        Some(())
    });
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_device_queue(handle: vk::Device, family: u32, index: u32, out: *mut vk::Queue) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let (device, out) = unsafe { (object::<Device>(handle)?, out.as_mut()?) };
        *out = vk::Queue::null();
        if family == 0 && index == 0 {
            *out = dispatchable(device.queue);
        }
        Some(())
    });
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_device_queue2(
    handle: vk::Device,
    info: *const vk::DeviceQueueInfo2<'_>,
    out: *mut vk::Queue,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let info = unsafe { info.as_ref() }?;
        // Protected queues are not offered.
        let family = if info.flags.is_empty() { info.queue_family_index } else { u32::MAX };
        // SAFETY: the caller's promise.
        unsafe { get_device_queue(handle, family, info.queue_index, out) };
        Some(())
    });
}

/// # Safety
/// The device is null or one of ours.
pub unsafe extern "system" fn device_wait_idle(handle: vk::Device) -> vk::Result {
    // SAFETY: the caller's promise.
    result(|| unsafe { device(handle) }?.core.wait_idle().map_err(code))
}

// Memory.

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn allocate_memory(
    handle_: vk::Device,
    info: *const vk::MemoryAllocateInfo<'_>,
    _allocator: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::DeviceMemory,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info, out) = unsafe { (device(handle_)?, info.as_ref().ok_or(BAD)?, out.as_mut().ok_or(BAD)?) };
        *out = vk::DeviceMemory::null();
        // SAFETY: the caller's chain.
        let export = unsafe { find::<vk::ExportMemoryAllocateInfo<'_>>(info.p_next) };
        if info.memory_type_index != 0 || export.is_some_and(|export| !export.handle_types.is_empty()) {
            return Err(REFUSED);
        }
        *out = handle(device.core.allocate(info.allocation_size).map_err(code)?);
        Ok(())
    })
}

/// # Safety
/// The device is null or one of ours.
pub unsafe extern "system" fn free_memory(
    handle: vk::Device,
    memory: vk::DeviceMemory,
    _allocator: *const vk::AllocationCallbacks<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let device = unsafe { device(handle) }.ok()?;
        device.core.free(id(memory)).ok()
    });
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn map_memory(
    handle: vk::Device,
    memory: vk::DeviceMemory,
    offset: vk::DeviceSize,
    _size: vk::DeviceSize,
    _flags: vk::MemoryMapFlags,
    out: *mut *mut std::ffi::c_void,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, out) = unsafe { (device(handle)?, out.as_mut().ok_or(BAD)?) };
        *out = std::ptr::null_mut();
        let (address, size) = device.core.map(id(memory)).map_err(code)?;
        // The address handed out stays inside the allocation.
        if offset >= size {
            return Err(vk::Result::ERROR_MEMORY_MAP_FAILED);
        }
        *out = (address + offset as usize) as *mut std::ffi::c_void;
        Ok(())
    })
}

/// The address stays good while the memory lives.
pub extern "system" fn unmap_memory(_device: vk::Device, _memory: vk::DeviceMemory) {}

/// The memory is coherent.
pub extern "system" fn flush_mapped_memory_ranges(
    _device: vk::Device,
    _count: u32,
    _ranges: *const vk::MappedMemoryRange<'_>,
) -> vk::Result {
    vk::Result::SUCCESS
}

pub extern "system" fn invalidate_mapped_memory_ranges(
    _device: vk::Device,
    _count: u32,
    _ranges: *const vk::MappedMemoryRange<'_>,
) -> vk::Result {
    vk::Result::SUCCESS
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_device_memory_commitment(
    _device: vk::Device,
    _memory: vk::DeviceMemory,
    out: *mut vk::DeviceSize,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        *unsafe { out.as_mut() }? = 0;
        Some(())
    });
}

/// Fills a `VkMemoryRequirements2` and says that no memory of its own is wanted.
///
/// # Safety
/// `out` is null or a good structure.
unsafe fn requirements2(out: *mut vk::MemoryRequirements2<'_>, requirements: vk::MemoryRequirements) {
    // SAFETY: the caller's promise.
    unsafe {
        let Some(out) = out.as_mut() else { return };
        out.memory_requirements = requirements;
        for one in chain(out.p_next) {
            if (*one).s_type == vk::StructureType::MEMORY_DEDICATED_REQUIREMENTS {
                let dedicated = one.cast_mut().cast::<vk::MemoryDedicatedRequirements<'_>>();
                (*dedicated).prefers_dedicated_allocation = vk::FALSE;
                (*dedicated).requires_dedicated_allocation = vk::FALSE;
            }
        }
    }
}

fn requirements(of: notvm_vk::Requirements) -> vk::MemoryRequirements {
    vk::MemoryRequirements { size: of.size, alignment: of.align, memory_type_bits: 1 }
}

// Buffers.

/// The core's description of a buffer, or why there is none.
///
/// # Safety
/// The chain of `info` is good.
unsafe fn buffer_desc(info: &vk::BufferCreateInfo<'_>) -> VkResult<BufferDesc> {
    // SAFETY: the caller's promise.
    let external = unsafe { find::<vk::ExternalMemoryBufferCreateInfo<'_>>(info.p_next) };
    if !info.flags.is_empty() || external.is_some_and(|external| !external.handle_types.is_empty()) {
        return Err(REFUSED);
    }
    Ok(BufferDesc { size: info.size })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn create_buffer(
    handle_: vk::Device,
    info: *const vk::BufferCreateInfo<'_>,
    _allocator: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::Buffer,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info, out) = unsafe { (device(handle_)?, info.as_ref().ok_or(BAD)?, out.as_mut().ok_or(BAD)?) };
        *out = vk::Buffer::null();
        // SAFETY: the caller's chain.
        let desc = unsafe { buffer_desc(info) }?;
        *out = handle(device.core.create_buffer(&desc).map_err(code)?);
        Ok(())
    })
}

/// # Safety
/// The device is null or one of ours.
pub unsafe extern "system" fn destroy_buffer(
    handle: vk::Device,
    buffer: vk::Buffer,
    _allocator: *const vk::AllocationCallbacks<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let device = unsafe { device(handle) }.ok()?;
        device.core.destroy_buffer(id(buffer)).ok()
    });
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_buffer_memory_requirements(
    handle: vk::Device,
    buffer: vk::Buffer,
    out: *mut vk::MemoryRequirements,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let (device, out) = unsafe { (device(handle).ok()?, out.as_mut()?) };
        *out = Default::default();
        *out = requirements(device.core.buffer_requirements(id(buffer)).ok()?);
        Some(())
    });
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_buffer_memory_requirements2(
    handle: vk::Device,
    info: *const vk::BufferMemoryRequirementsInfo2<'_>,
    out: *mut vk::MemoryRequirements2<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let (device, info) = unsafe { (device(handle).ok()?, info.as_ref()?) };
        let of = device.core.buffer_requirements(id(info.buffer)).ok();
        // SAFETY: the caller's promise.
        unsafe { requirements2(out, of.map(requirements).unwrap_or_default()) };
        Some(())
    });
}

/// # Safety
/// The device is null or one of ours.
pub unsafe extern "system" fn bind_buffer_memory(
    handle: vk::Device,
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    offset: vk::DeviceSize,
) -> vk::Result {
    // SAFETY: the caller's promise.
    result(|| unsafe { device(handle) }?.core.bind_buffer(id(buffer), id(memory), offset).map_err(code))
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn bind_buffer_memory2(
    handle: vk::Device,
    count: u32,
    binds: *const vk::BindBufferMemoryInfo<'_>,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, binds) = unsafe { (device(handle)?, array(binds, count).ok_or(BAD)?) };
        for bind in binds {
            device.core.bind_buffer(id(bind.buffer), id(bind.memory), bind.memory_offset).map_err(code)?;
        }
        Ok(())
    })
}

// Images.

/// The core's description of an image, or why there is none.
///
/// # Safety
/// The chain of `info` is good.
unsafe fn image_desc(info: &vk::ImageCreateInfo<'_>) -> VkResult<ImageDesc> {
    let format = u32::try_from(info.format.as_raw()).ok().and_then(Format::from_vulkan);
    let format = format.filter(|&format| crate::physical::drawable(format));
    let format = format.ok_or(vk::Result::ERROR_FORMAT_NOT_SUPPORTED)?;
    // SAFETY: the caller's promise.
    let external = unsafe { find::<vk::ExternalMemoryImageCreateInfo<'_>>(info.p_next) };
    let plain = info.image_type == vk::ImageType::TYPE_2D
        && info.extent.depth == 1
        && info.mip_levels == 1
        && info.array_layers == 1
        && info.samples == vk::SampleCountFlags::TYPE_1
        && info.tiling == vk::ImageTiling::OPTIMAL
        && info.flags.is_empty()
        && crate::physical::IMAGE_USAGE.contains(info.usage)
        && !external.is_some_and(|external| !external.handle_types.is_empty());
    if !plain {
        return Err(REFUSED);
    }
    Ok(ImageDesc {
        format,
        width: info.extent.width,
        height: info.extent.height,
        target: info.usage.contains(vk::ImageUsageFlags::COLOR_ATTACHMENT),
        sampled: false,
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

/// Only an image with its rows in order has a layout, and there is none.
///
/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_image_subresource_layout(
    _device: vk::Device,
    _image: vk::Image,
    _subresource: *const vk::ImageSubresource,
    out: *mut vk::SubresourceLayout,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        *unsafe { out.as_mut() }? = Default::default();
        Some(())
    });
}

/// A component mapping that changes nothing.
fn identity(mapping: vk::ComponentMapping) -> bool {
    use vk::ComponentSwizzle as S;
    let parts = [(mapping.r, S::R), (mapping.g, S::G), (mapping.b, S::B), (mapping.a, S::A)];
    parts.iter().all(|&(part, own)| part == S::IDENTITY || part == own)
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
        let range = info.subresource_range;
        let one = |count: u32, all: u32| count == 1 || count == all;
        let whole = info.view_type == vk::ImageViewType::TYPE_2D
            && range.aspect_mask == vk::ImageAspectFlags::COLOR
            && range.base_mip_level == 0
            && one(range.level_count, vk::REMAINING_MIP_LEVELS)
            && range.base_array_layer == 0
            && one(range.layer_count, vk::REMAINING_ARRAY_LAYERS)
            && identity(info.components)
            && info.flags.is_empty();
        let format = u32::try_from(info.format.as_raw()).ok().and_then(Format::from_vulkan);
        let (true, Some(format)) = (whole, format) else { return Err(REFUSED) };
        *out = handle(device.core.create_view(id(info.image), format).map_err(code)?);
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

// What an object would need, asked without making it. The core is asked by making one and taking it
// away again. Zeros say that no such object can be made: these commands return nothing.

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_device_buffer_memory_requirements(
    handle: vk::Device,
    info: *const vk::DeviceBufferMemoryRequirements<'_>,
    out: *mut vk::MemoryRequirements2<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let (device, info) = unsafe { (device(handle).ok()?, info.as_ref()?.p_create_info.as_ref()?) };
        // SAFETY: the caller's promise.
        let of = unsafe { buffer_desc(info) }.ok().and_then(|desc| {
            let buffer = device.core.create_buffer(&desc).ok()?;
            let of = device.core.buffer_requirements(buffer).ok();
            device.core.destroy_buffer(buffer).ok()?;
            of
        });
        // SAFETY: the caller's promise.
        unsafe { requirements2(out, of.map(requirements).unwrap_or_default()) };
        Some(())
    });
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_device_image_memory_requirements(
    handle: vk::Device,
    info: *const vk::DeviceImageMemoryRequirements<'_>,
    out: *mut vk::MemoryRequirements2<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let (device, info) = unsafe { (device(handle).ok()?, info.as_ref()?.p_create_info.as_ref()?) };
        // SAFETY: the caller's promise.
        let of = unsafe { image_desc(info) }.ok().and_then(|desc| {
            let image = device.core.create_image(&desc).ok()?;
            let of = device.core.image_requirements(image).ok();
            device.core.destroy_image(image).ok()?;
            of
        });
        // SAFETY: the caller's promise.
        unsafe { requirements2(out, of.map(requirements).unwrap_or_default()) };
        Some(())
    });
}

/// As [`get_image_sparse_memory_requirements`].
///
/// # Safety
/// `count` is null or good for a write.
pub unsafe extern "system" fn get_device_image_sparse_memory_requirements(
    _device: vk::Device,
    _info: *const vk::DeviceImageMemoryRequirements<'_>,
    count: *mut u32,
    _out: *mut vk::SparseImageMemoryRequirements2<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        *unsafe { count.as_mut() }? = 0;
        Some(())
    });
}
