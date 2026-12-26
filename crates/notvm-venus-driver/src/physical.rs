//! What the instance and the physical device say of themselves: only what works.

use notvm_mtl::{Gpu, Info};
use notvm_venus::generated::{
    Command, Reply, VkDeviceCreateInfo, VkDeviceCreateInfoNext, VkExtensionProperties, VkFormatProperties,
    VkFormatProperties2Next, VkInstanceCreateInfo, VkPhysicalDeviceFeatures, VkPhysicalDeviceFeatures2Next,
    VkPhysicalDeviceLimits, VkPhysicalDeviceProperties, VkPhysicalDeviceProperties2Next,
    VkPhysicalDeviceVulkan13Features, VkQueueFamilyProperties2,
};
use notvm_vk::{caps, Format};

use crate::pipelines::format;
use crate::{CoreDriver, VkResult, EXTENSION_NOT_PRESENT, REFUSED, SUCCESS, UNKNOWN};

/// The version of Vulkan we speak: 1.3.
const API_VERSION: u32 = 1 << 22 | 3 << 12;
/// Apple's number among PCI vendors.
const VENDOR: u32 = 0x106b;
/// Changes when a cache of pipelines from one build means nothing to the next.
pub(crate) const CACHE_UUID: [u8; 16] = *b"notvm-vk-cache-0";
const PORTABILITY: &[u8] = b"VK_KHR_portability_enumeration";

fn named(name: &[u8]) -> &[u8] {
    name.strip_suffix(&[0]).unwrap_or(name)
}

pub(crate) fn check_instance(info: &VkInstanceCreateInfo) -> VkResult {
    if info.enabled_extension_names.iter().any(|name| named(name) != PORTABILITY) {
        return Err(EXTENSION_NOT_PRESENT);
    }
    Ok(())
}

/// Refuses every feature but `dynamicRendering`, and structures we do not know.
pub(crate) fn check_device(info: &VkDeviceCreateInfo) -> VkResult {
    if !info.enabled_extension_names.is_empty() {
        return Err(EXTENSION_NOT_PRESENT);
    }
    let off = VkPhysicalDeviceFeatures::default();
    let mut wrong = info.enabled_features.as_deref().is_some_and(|features| *features != off);
    for next in &info.next {
        wrong |= match next {
            VkDeviceCreateInfoNext::PhysicalDeviceFeatures2(two) => two.features != off || !two.next.is_empty(),
            VkDeviceCreateInfoNext::PhysicalDeviceVulkan11Features(f) => **f != Default::default(),
            VkDeviceCreateInfoNext::PhysicalDeviceVulkan12Features(f) => **f != Default::default(),
            VkDeviceCreateInfoNext::PhysicalDeviceVulkan13Features(f) => {
                let allowed =
                    VkPhysicalDeviceVulkan13Features { dynamic_rendering: f.dynamic_rendering, ..Default::default() };
                **f != allowed
            }
            VkDeviceCreateInfoNext::PhysicalDeviceDynamicRenderingFeatures(_) => false,
            _ => true,
        };
    }
    let queues = &info.queue_create_infos;
    let one = queues.iter().all(|q| q.queue_family_index == 0 && q.queue_count <= 1 && q.flags == 0);
    if wrong || !one {
        return Err(REFUSED);
    }
    Ok(())
}

impl<G: Gpu> CoreDriver<G> {
    /// What the GPU says of itself; `None` when there is none.
    pub(crate) fn info(&mut self) -> Option<&Info> {
        if self.info.is_none() {
            self.info = (self.open)().ok().map(|gpu| gpu.info().clone());
        }
        self.info.as_ref()
    }

    fn of(&mut self, physical_device: u64) -> VkResult<Info> {
        if !self.instances.contains(&physical_device) {
            return Err(UNKNOWN);
        }
        self.info().cloned().ok_or(UNKNOWN)
    }
}

/// A name of a fixed length that ends in zero.
fn name(text: &str) -> Vec<u8> {
    let mut name = vec![0; 256];
    for (place, &byte) in name.iter_mut().take(255).zip(text.as_bytes()) {
        *place = byte;
    }
    name
}

/// The most descriptors of one kind in a set, a stage and a layout.
const DESCRIPTORS: u32 = notvm_msl::layout::MAX_DESCRIPTORS;

fn limits() -> VkPhysicalDeviceLimits {
    let side = caps::MAX_IMAGE_SIDE;
    let one = 1;
    VkPhysicalDeviceLimits {
        max_image_dimension2_d: side,
        max_image_dimension_cube: side,
        max_image_array_layers: caps::MAX_IMAGE_LAYERS,
        max_sampler_allocation_count: caps::MAX_SAMPLERS as u32,
        max_per_stage_descriptor_samplers: DESCRIPTORS,
        max_per_stage_descriptor_sampled_images: DESCRIPTORS,
        max_descriptor_set_samplers: DESCRIPTORS,
        max_descriptor_set_sampled_images: DESCRIPTORS,
        // Without the feature `samplerAnisotropy`.
        max_sampler_anisotropy: 1.0,
        max_uniform_buffer_range: caps::MAX_BUFFER as u32,
        max_storage_buffer_range: caps::MAX_BUFFER as u32,
        max_push_constants_size: caps::MAX_PUSH,
        max_memory_allocation_count: 4096,
        buffer_image_granularity: caps::BUFFER_ALIGN,
        max_bound_descriptor_sets: caps::MAX_SETS,
        max_per_stage_descriptor_uniform_buffers: DESCRIPTORS,
        max_per_stage_descriptor_storage_buffers: DESCRIPTORS,
        max_per_stage_resources: DESCRIPTORS,
        max_descriptor_set_uniform_buffers: DESCRIPTORS,
        max_descriptor_set_uniform_buffers_dynamic: DESCRIPTORS,
        max_descriptor_set_storage_buffers: DESCRIPTORS,
        max_descriptor_set_storage_buffers_dynamic: DESCRIPTORS,
        max_vertex_input_attributes: caps::MAX_ATTRIBUTES,
        max_vertex_input_bindings: caps::MAX_VERTEX_BUFFERS,
        max_vertex_input_attribute_offset: caps::MAX_STRIDE - 1,
        max_vertex_input_binding_stride: caps::MAX_STRIDE,
        max_vertex_output_components: 64,
        max_fragment_input_components: 64,
        max_fragment_output_attachments: caps::MAX_COLOR_TARGETS as u32,
        max_fragment_combined_output_resources: caps::MAX_COLOR_TARGETS as u32,
        max_compute_work_group_count: vec![0; 3],
        max_compute_work_group_size: vec![0; 3],
        sub_pixel_precision_bits: 8,
        sub_texel_precision_bits: 8,
        mipmap_precision_bits: 4,
        max_draw_indexed_index_value: (1 << 24) - 1,
        max_draw_indirect_count: 1,
        max_viewports: 1,
        max_viewport_dimensions: vec![side; 2],
        viewport_bounds_range: vec![-32768.0, 32767.0],
        min_memory_map_alignment: notvm_mtl::PAGE,
        min_texel_buffer_offset_alignment: caps::STORAGE_ALIGN,
        min_uniform_buffer_offset_alignment: caps::UNIFORM_ALIGN,
        min_storage_buffer_offset_alignment: caps::STORAGE_ALIGN,
        max_framebuffer_width: side,
        max_framebuffer_height: side,
        max_framebuffer_layers: 1,
        framebuffer_color_sample_counts: one,
        framebuffer_depth_sample_counts: one,
        framebuffer_stencil_sample_counts: one,
        framebuffer_no_attachments_sample_counts: one,
        max_color_attachments: caps::MAX_COLOR_TARGETS as u32,
        sampled_image_color_sample_counts: one,
        sampled_image_integer_sample_counts: one,
        sampled_image_depth_sample_counts: one,
        sampled_image_stencil_sample_counts: one,
        storage_image_sample_counts: one,
        max_sample_mask_words: 1,
        timestamp_period: 1.0,
        discrete_queue_priorities: 2,
        point_size_range: vec![1.0, 1.0],
        line_width_range: vec![1.0, 1.0],
        optimal_buffer_copy_offset_alignment: 16,
        optimal_buffer_copy_row_pitch_alignment: 4,
        non_coherent_atom_size: 1,
        ..Default::default()
    }
}

fn properties(info: &Info) -> VkPhysicalDeviceProperties {
    VkPhysicalDeviceProperties {
        api_version: API_VERSION,
        driver_version: 1,
        vendor_id: VENDOR,
        // An integrated GPU.
        device_type: 1,
        device_name: name(&format!("notvm ({})", info.name)),
        pipeline_cache_uuid: CACHE_UUID.to_vec(),
        limits: limits(),
        ..Default::default()
    }
}

fn chained(info: &Info, next: &mut VkPhysicalDeviceProperties2Next) {
    use VkPhysicalDeviceProperties2Next as Next;
    let mut uuid = vec![0; 16];
    uuid[..8].copy_from_slice(&info.id.to_le_bytes());
    let memory = caps::MAX_ALLOCATION;
    match next {
        Next::PhysicalDeviceVulkan11Properties(p) => {
            p.device_uuid = uuid;
            p.driver_uuid = CACHE_UUID.to_vec();
            p.subgroup_size = 1;
            p.max_multiview_view_count = 1;
            p.max_multiview_instance_index = (1 << 27) - 1;
            p.max_per_set_descriptors = DESCRIPTORS;
            p.max_memory_allocation_size = memory;
        }
        Next::PhysicalDeviceVulkan12Properties(p) => {
            p.driver_name = name("notvm");
            p.driver_info = name("notvm, not conformant");
            p.framebuffer_integer_color_sample_counts = 1;
        }
        Next::PhysicalDeviceVulkan13Properties(p) => {
            p.min_subgroup_size = 1;
            p.max_subgroup_size = 1;
            p.max_buffer_size = caps::MAX_BUFFER;
            p.storage_texel_buffer_offset_alignment_bytes = caps::STORAGE_ALIGN;
            p.uniform_texel_buffer_offset_alignment_bytes = caps::UNIFORM_ALIGN;
        }
        Next::PhysicalDeviceDriverProperties(p) => {
            p.driver_name = name("notvm");
            p.driver_info = name("notvm, not conformant");
        }
        Next::PhysicalDeviceIDProperties(p) => {
            p.device_uuid = uuid;
            p.driver_uuid = CACHE_UUID.to_vec();
        }
        Next::PhysicalDeviceMaintenance3Properties(p) => {
            p.max_per_set_descriptors = DESCRIPTORS;
            p.max_memory_allocation_size = memory;
        }
        Next::PhysicalDeviceMaintenance4Properties(p) => p.max_buffer_size = caps::MAX_BUFFER,
        // Zeros say that nothing of it is offered.
        _ => {}
    }
}

/// Only `dynamicRendering` is on.
fn feature(next: &mut VkPhysicalDeviceFeatures2Next) {
    use VkPhysicalDeviceFeatures2Next as Next;
    match next {
        Next::PhysicalDeviceVulkan13Features(f) => f.dynamic_rendering = 1,
        Next::PhysicalDeviceDynamicRenderingFeatures(f) => f.dynamic_rendering = 1,
        _ => {}
    }
}

/// What an image of this format can do, in optimal tiling and with its rows in order.
fn image_features(format: Format) -> [u32; 2] {
    // Both ends of a copy.
    let copied = 0x4000 | 0x8000;
    // Sampled, also with a linear filter.
    let read = 0x1 | 0x1000;
    match format.pixel() {
        None => [0; 2],
        // A depth image is neither sampled nor laid out in rows.
        Some(_) if format.is_depth() => [copied | 0x200, 0],
        // A colour attachment, also blended.
        Some(_) => [copied | read | 0x80 | 0x100, copied | read],
    }
}

fn format_properties(number: i32) -> VkFormatProperties {
    let mut properties = VkFormatProperties::default();
    let Some(format) = format(number) else { return properties };
    [properties.optimal_tiling_features, properties.linear_tiling_features] = image_features(format);
    if format.vertex().is_some() {
        properties.buffer_features = 0x40;
    }
    properties
}

/// `None` for a command that is not one of these.
pub(crate) fn answer<G: Gpu>(
    driver: &mut CoreDriver<G>,
    command: &Command,
    reply: &mut Reply,
) -> VkResult<Option<i32>> {
    match (command, reply) {
        (Command::EnumerateInstanceVersion(_), Reply::EnumerateInstanceVersion(r)) => r.api_version = API_VERSION,
        (Command::EnumerateInstanceExtensionProperties(_), Reply::EnumerateInstanceExtensionProperties(r)) => {
            let portability = VkExtensionProperties { extension_name: name(""), spec_version: 1 };
            let mut portability = portability;
            portability.extension_name[..PORTABILITY.len()].copy_from_slice(PORTABILITY);
            r.properties = Some(vec![portability]);
        }
        (Command::EnumerateDeviceExtensionProperties(_), Reply::EnumerateDeviceExtensionProperties(r)) => {
            r.properties = Some(Vec::new());
        }
        (Command::GetPhysicalDeviceProperties2(c), Reply::GetPhysicalDeviceProperties2(r)) => {
            let info = driver.of(c.physical_device)?;
            r.properties.properties = properties(&info);
            r.properties.next.iter_mut().for_each(|next| chained(&info, next));
        }
        (Command::GetPhysicalDeviceFeatures2(c), Reply::GetPhysicalDeviceFeatures2(r)) => {
            driver.of(c.physical_device)?;
            r.features.next.iter_mut().for_each(feature);
        }
        (Command::GetPhysicalDeviceQueueFamilyProperties2(c), Reply::GetPhysicalDeviceQueueFamilyProperties2(r)) => {
            driver.of(c.physical_device)?;
            let mut family = VkQueueFamilyProperties2::default();
            let properties = &mut family.queue_family_properties;
            // Graphics and transfer.
            properties.queue_flags = 0x1 | 0x4;
            properties.queue_count = 1;
            properties.min_image_transfer_granularity.width = 1;
            properties.min_image_transfer_granularity.height = 1;
            properties.min_image_transfer_granularity.depth = 1;
            r.queue_family_properties = Some(vec![family]);
        }
        (Command::GetPhysicalDeviceMemoryProperties2(c), Reply::GetPhysicalDeviceMemoryProperties2(r)) => {
            let info = driver.of(c.physical_device)?;
            let memory = &mut r.memory_properties.memory_properties;
            memory.memory_type_count = 1;
            memory.memory_heap_count = 1;
            memory.memory_types = vec![Default::default(); 32];
            memory.memory_heaps = vec![Default::default(); 16];
            // Device local, host visible, coherent and cached.
            memory.memory_types[0].property_flags = 0x1 | 0x2 | 0x4 | 0x8;
            memory.memory_heaps[0].size = info.memory;
            memory.memory_heaps[0].flags = 0x1;
        }
        (Command::GetPhysicalDeviceFormatProperties2(c), Reply::GetPhysicalDeviceFormatProperties2(r)) => {
            driver.of(c.physical_device)?;
            r.format_properties.format_properties = format_properties(c.format);
            for next in &mut r.format_properties.next {
                // No image has a layout of its own to share.
                if let VkFormatProperties2Next::DrmFormatModifierPropertiesListEXT(list) = next {
                    list.drm_format_modifier_count = 0;
                    list.drm_format_modifier_properties.clear();
                }
            }
        }
        _ => return Ok(None),
    }
    Ok(Some(SUCCESS))
}
