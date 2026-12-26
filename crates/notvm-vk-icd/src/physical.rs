//! What the physical device says about itself: only what works.

use std::ffi::c_char;
use std::sync::OnceLock;

use ash::vk;
use notvm_mtl::api::{Address, Border, Filter, SamplerDesc};
use notvm_vk::{
    caps, Attachment, Cmd, CommandBuffer, DepthAttachment, DepthLoad, Device as Core, Format, ImageDesc, Load, Rect,
    ViewDesc,
};

use crate::handle::*;
use crate::instance::{Physical, API_VERSION};

fn version() -> u32 {
    let part = |text: &str| text.parse::<u32>().unwrap_or(0);
    vk::make_api_version(
        0,
        part(env!("CARGO_PKG_VERSION_MAJOR")),
        part(env!("CARGO_PKG_VERSION_MINOR")),
        part(env!("CARGO_PKG_VERSION_PATCH")),
    )
}

/// Apple's number among PCI vendors.
const VENDOR: u32 = 0x106b;
/// Changes when a cache of pipelines from one build means nothing to the next.
pub const CACHE_UUID: [u8; vk::UUID_SIZE] = *b"notvm-vk-cache-0";

fn name<const N: usize>(text: &str) -> [c_char; N] {
    let mut name = [0; N];
    // The last byte stays zero.
    for (place, &byte) in name.iter_mut().take(N - 1).zip(text.as_bytes()) {
        *place = byte as c_char;
    }
    name
}

/// What of pictures the core can make on this GPU. It is asked rather than written down, so that
/// nothing is reported that does not work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pictures {
    pub samplers: bool,
    pub depth: bool,
    pub linear: bool,
    /// Images of more levels and layers than one.
    pub levels: bool,
}

/// Whether the core makes such an image and gives it memory.
fn makes(core: &Core<crate::Gpu>, desc: &ImageDesc) -> bool {
    let tried = || {
        let image = core.create_image(desc).ok()?;
        let memory = core.allocate(core.image_requirements(image).ok()?.size).ok()?;
        let bound = core.bind_image(image, memory, 0).ok();
        core.destroy_image(image).ok()?;
        core.free(memory).ok()?;
        bound
    };
    tried().is_some()
}

/// Whether a rendering with a depth attachment can be recorded: an image of depth alone says
/// nothing of that.
fn draws_depth(core: &Core<crate::Gpu>) -> bool {
    let tried = || {
        let image = |format| {
            let desc = ImageDesc { target: true, ..ImageDesc::new(format, 4, 4) };
            let image = core.create_image(&desc).ok()?;
            let memory = core.allocate(core.image_requirements(image).ok()?.size).ok()?;
            core.bind_image(image, memory, 0).ok()?;
            core.create_view(image, &ViewDesc::whole(format)).ok()
        };
        let color = Attachment { view: image(Format::R8G8B8A8Unorm)?, load: Load::DontCare, store: false };
        let depth = DepthAttachment { view: image(Format::D32Sfloat)?, load: DepthLoad::Clear(1.0), store: false };
        let mut commands = CommandBuffer::default();
        core.begin(&mut commands, true).ok()?;
        let area = Rect { x: 0, y: 0, width: 4, height: 4 };
        core.push(&mut commands, Cmd::BeginRendering { area, colors: &[color], depth: Some(depth) });
        core.push(&mut commands, Cmd::EndRendering);
        core.end(&mut commands).ok()
    };
    // What it made goes with the core, which was made to be asked.
    tried().is_some()
}

fn probe(core: &Core<crate::Gpu>) -> Pictures {
    let sampler = SamplerDesc {
        min: Filter::Linear,
        mag: Filter::Linear,
        mip: None,
        address: [Address::Repeat; 3],
        border: Border::TransparentBlack,
        min_lod: 0.0,
        max_lod: 0.0,
        anisotropy: 1,
        compare: None,
        normalized: true,
    };
    let samplers = core.create_sampler(&sampler).map(|made| core.destroy_sampler(made)).is_ok();
    let color = ImageDesc { sampled: true, ..ImageDesc::new(Format::R8G8B8A8Unorm, 4, 4) };
    Pictures {
        samplers,
        depth: draws_depth(core),
        linear: makes(core, &ImageDesc { linear: true, ..color }),
        levels: makes(core, &ImageDesc { levels: 2, layers: 2, ..color }),
    }
}

pub fn pictures() -> Pictures {
    static FOUND: OnceLock<Pictures> = OnceLock::new();
    *FOUND.get_or_init(|| {
        let core = crate::open().ok().and_then(|gpu| Core::new(gpu).ok());
        core.as_ref().map(probe).unwrap_or_default()
    })
}

/// The most descriptors of one kind in a set, a stage and a layout.
const DESCRIPTORS: u32 = notvm_msl::layout::MAX_DESCRIPTORS;

pub fn limits() -> vk::PhysicalDeviceLimits {
    let side = caps::MAX_IMAGE_SIDE;
    let one = vk::SampleCountFlags::TYPE_1;
    let pictures = pictures();
    let sampled = if pictures.samplers { DESCRIPTORS } else { 0 };
    vk::PhysicalDeviceLimits {
        max_image_dimension2_d: side,
        max_image_dimension_cube: if pictures.levels { side } else { 0 },
        max_image_array_layers: if pictures.levels { caps::MAX_IMAGE_LAYERS } else { 1 },
        max_sampler_allocation_count: if pictures.samplers { caps::MAX_SAMPLERS as u32 } else { 0 },
        max_per_stage_descriptor_samplers: sampled,
        max_per_stage_descriptor_sampled_images: sampled,
        max_descriptor_set_samplers: sampled,
        max_descriptor_set_sampled_images: sampled,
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
        sub_pixel_precision_bits: 8,
        sub_texel_precision_bits: 8,
        mipmap_precision_bits: 4,
        max_draw_indexed_index_value: (1 << 24) - 1,
        max_draw_indirect_count: 1,
        max_viewports: 1,
        max_viewport_dimensions: [side; 2],
        viewport_bounds_range: [-32768.0, 32767.0],
        min_memory_map_alignment: notvm_mtl::PAGE as usize,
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
        point_size_range: [1.0, 1.0],
        line_width_range: [1.0, 1.0],
        optimal_buffer_copy_offset_alignment: 16,
        optimal_buffer_copy_row_pitch_alignment: 4,
        non_coherent_atom_size: 1,
        ..Default::default()
    }
}

fn properties(physical: &Physical) -> vk::PhysicalDeviceProperties {
    vk::PhysicalDeviceProperties {
        api_version: API_VERSION,
        driver_version: version(),
        vendor_id: VENDOR,
        device_type: vk::PhysicalDeviceType::INTEGRATED_GPU,
        device_name: name(&format!("notvm ({})", physical.info.name)),
        pipeline_cache_uuid: CACHE_UUID,
        limits: limits(),
        ..Default::default()
    }
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_physical_device_properties(
    physical: vk::PhysicalDevice,
    out: *mut vk::PhysicalDeviceProperties,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let (physical, out) = unsafe { (object::<Physical>(physical)?, out.as_mut()?) };
        *out = properties(physical);
        Some(())
    });
}

/// Writes each structure of an output chain that we know, and leaves the others as they are.
///
/// # Safety
/// `first` is null or the start of a chain of good structures.
unsafe fn answer(first: *mut std::ffi::c_void, write: impl Fn(vk::StructureType, *mut vk::BaseOutStructure<'static>)) {
    // SAFETY: the caller's promise; `write` casts only by the type number.
    unsafe {
        for one in chain(first) {
            let one = one.cast_mut().cast::<vk::BaseOutStructure<'static>>();
            write((*one).s_type, one);
        }
    }
}

/// Puts `value` where a structure of its type is, and keeps the structure's link.
///
/// # Safety
/// `place` is a structure of the type of `T`.
unsafe fn keep_link<T: vk::TaggedStructure>(place: *mut vk::BaseOutStructure<'static>, value: T) {
    // SAFETY: the caller's promise; every structure starts with its type and its link.
    unsafe {
        let next = (*place).p_next;
        place.cast::<T>().write(value);
        (*place).p_next = next;
    }
}

/// Writes `value` into the structure when its type is `T`'s.
macro_rules! answers {
    ($s_type:expr, $place:expr, $($value:expr,)*) => {
        $(
            if $s_type == type_of(&$value) {
                // In the caller's `unsafe`: the type number says what the structure is.
                keep_link($place, $value);
            }
        )*
    };
}

fn type_of<T: vk::TaggedStructure>(_: &T) -> vk::StructureType {
    T::STRUCTURE_TYPE
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_physical_device_properties2(
    physical: vk::PhysicalDevice,
    out: *mut vk::PhysicalDeviceProperties2<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let (physical, out) = unsafe { (object::<Physical>(physical)?, out.as_mut()?) };
        out.properties = properties(physical);

        let mut uuid = [0; vk::UUID_SIZE];
        uuid[..8].copy_from_slice(&physical.info.id.to_le_bytes());
        let driver_uuid = CACHE_UUID;
        let driver_name = name("notvm");
        let driver_info = name(concat!("notvm ", env!("CARGO_PKG_VERSION"), ", not conformant"));
        let memory = caps::MAX_ALLOCATION;
        let resolve = vk::ResolveModeFlags::NONE;
        // SAFETY: the caller's chain.
        unsafe {
            answer(out.p_next, |s_type, place| {
                answers!(
                    s_type,
                    place,
                    vk::PhysicalDeviceVulkan11Properties {
                        device_uuid: uuid,
                        driver_uuid,
                        subgroup_size: 1,
                        max_multiview_view_count: 1,
                        max_multiview_instance_index: (1 << 27) - 1,
                        max_per_set_descriptors: DESCRIPTORS,
                        max_memory_allocation_size: memory,
                        ..Default::default()
                    },
                    vk::PhysicalDeviceVulkan12Properties {
                        driver_name,
                        driver_info,
                        max_timeline_semaphore_value_difference: u64::MAX >> 1,
                        supported_depth_resolve_modes: resolve,
                        framebuffer_integer_color_sample_counts: vk::SampleCountFlags::TYPE_1,
                        ..Default::default()
                    },
                    vk::PhysicalDeviceVulkan13Properties {
                        min_subgroup_size: 1,
                        max_subgroup_size: 1,
                        max_buffer_size: caps::MAX_BUFFER,
                        storage_texel_buffer_offset_alignment_bytes: caps::STORAGE_ALIGN,
                        uniform_texel_buffer_offset_alignment_bytes: caps::UNIFORM_ALIGN,
                        ..Default::default()
                    },
                    vk::PhysicalDeviceIDProperties { device_uuid: uuid, driver_uuid, ..Default::default() },
                    vk::PhysicalDeviceSubgroupProperties { subgroup_size: 1, ..Default::default() },
                    vk::PhysicalDeviceMaintenance3Properties {
                        max_per_set_descriptors: DESCRIPTORS,
                        max_memory_allocation_size: memory,
                        ..Default::default()
                    },
                    vk::PhysicalDeviceMaintenance4Properties {
                        max_buffer_size: caps::MAX_BUFFER,
                        ..Default::default()
                    },
                    vk::PhysicalDeviceMultiviewProperties {
                        max_multiview_view_count: 1,
                        max_multiview_instance_index: (1 << 27) - 1,
                        ..Default::default()
                    },
                    vk::PhysicalDeviceDriverProperties { driver_name, driver_info, ..Default::default() },
                    vk::PhysicalDevicePointClippingProperties::default(),
                    vk::PhysicalDeviceProtectedMemoryProperties::default(),
                    vk::PhysicalDeviceFloatControlsProperties::default(),
                    vk::PhysicalDeviceDescriptorIndexingProperties::default(),
                    vk::PhysicalDeviceDepthStencilResolveProperties::default(),
                    vk::PhysicalDeviceSamplerFilterMinmaxProperties::default(),
                    vk::PhysicalDeviceTimelineSemaphoreProperties {
                        max_timeline_semaphore_value_difference: u64::MAX >> 1,
                        ..Default::default()
                    },
                    vk::PhysicalDeviceSubgroupSizeControlProperties {
                        min_subgroup_size: 1,
                        max_subgroup_size: 1,
                        ..Default::default()
                    },
                    vk::PhysicalDeviceInlineUniformBlockProperties::default(),
                    vk::PhysicalDeviceShaderIntegerDotProductProperties::default(),
                    vk::PhysicalDeviceTexelBufferAlignmentProperties {
                        storage_texel_buffer_offset_alignment_bytes: caps::STORAGE_ALIGN,
                        uniform_texel_buffer_offset_alignment_bytes: caps::UNIFORM_ALIGN,
                        ..Default::default()
                    },
                );
            });
        }
        Some(())
    });
}

/// Everything is off.
///
/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_physical_device_features(
    _physical: vk::PhysicalDevice,
    out: *mut vk::PhysicalDeviceFeatures,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        *unsafe { out.as_mut() }? = vk::PhysicalDeviceFeatures::default();
        Some(())
    });
}

/// `dynamicRendering`, `synchronization2` and `timelineSemaphore` are on.
///
/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_physical_device_features2(
    _physical: vk::PhysicalDevice,
    out: *mut vk::PhysicalDeviceFeatures2<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let out = unsafe { out.as_mut() }?;
        out.features = vk::PhysicalDeviceFeatures::default();
        // SAFETY: the caller's chain.
        unsafe {
            answer(out.p_next, |s_type, place| {
                answers!(
                    s_type,
                    place,
                    vk::PhysicalDeviceVulkan11Features::default(),
                    vk::PhysicalDeviceVulkan12Features::default().timeline_semaphore(true),
                    vk::PhysicalDeviceVulkan13Features::default().dynamic_rendering(true).synchronization2(true),
                    vk::PhysicalDeviceDynamicRenderingFeatures::default().dynamic_rendering(true),
                    vk::PhysicalDevice16BitStorageFeatures::default(),
                    vk::PhysicalDevice8BitStorageFeatures::default(),
                    vk::PhysicalDeviceBufferDeviceAddressFeatures::default(),
                    vk::PhysicalDeviceDescriptorIndexingFeatures::default(),
                    vk::PhysicalDeviceHostQueryResetFeatures::default(),
                    vk::PhysicalDeviceImagelessFramebufferFeatures::default(),
                    vk::PhysicalDeviceImageRobustnessFeatures::default(),
                    vk::PhysicalDeviceInlineUniformBlockFeatures::default(),
                    vk::PhysicalDeviceMaintenance4Features::default(),
                    vk::PhysicalDeviceMultiviewFeatures::default(),
                    vk::PhysicalDevicePipelineCreationCacheControlFeatures::default(),
                    vk::PhysicalDevicePrivateDataFeatures::default(),
                    vk::PhysicalDeviceProtectedMemoryFeatures::default(),
                    vk::PhysicalDeviceSamplerYcbcrConversionFeatures::default(),
                    vk::PhysicalDeviceScalarBlockLayoutFeatures::default(),
                    vk::PhysicalDeviceSeparateDepthStencilLayoutsFeatures::default(),
                    vk::PhysicalDeviceShaderAtomicInt64Features::default(),
                    vk::PhysicalDeviceShaderDemoteToHelperInvocationFeatures::default(),
                    vk::PhysicalDeviceShaderDrawParametersFeatures::default(),
                    vk::PhysicalDeviceShaderFloat16Int8Features::default(),
                    vk::PhysicalDeviceShaderIntegerDotProductFeatures::default(),
                    vk::PhysicalDeviceShaderSubgroupExtendedTypesFeatures::default(),
                    vk::PhysicalDeviceShaderTerminateInvocationFeatures::default(),
                    vk::PhysicalDeviceSubgroupSizeControlFeatures::default(),
                    vk::PhysicalDeviceSynchronization2Features::default().synchronization2(true),
                    vk::PhysicalDeviceTextureCompressionASTCHDRFeatures::default(),
                    vk::PhysicalDeviceTimelineSemaphoreFeatures::default().timeline_semaphore(true),
                    vk::PhysicalDeviceUniformBufferStandardLayoutFeatures::default(),
                    vk::PhysicalDeviceVariablePointersFeatures::default(),
                    vk::PhysicalDeviceVulkanMemoryModelFeatures::default(),
                    vk::PhysicalDeviceZeroInitializeWorkgroupMemoryFeatures::default(),
                );
            });
        }
        Some(())
    });
}

fn family() -> vk::QueueFamilyProperties {
    vk::QueueFamilyProperties {
        queue_flags: vk::QueueFlags::GRAPHICS | vk::QueueFlags::TRANSFER,
        queue_count: 1,
        timestamp_valid_bits: 0,
        min_image_transfer_granularity: vk::Extent3D { width: 1, height: 1, depth: 1 },
    }
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_physical_device_queue_family_properties(
    _physical: vk::PhysicalDevice,
    count: *mut u32,
    out: *mut vk::QueueFamilyProperties,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let _ = unsafe { enumerate(&[family()], count, out) };
        Some(())
    });
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_physical_device_queue_family_properties2(
    _physical: vk::PhysicalDevice,
    count: *mut u32,
    out: *mut vk::QueueFamilyProperties2<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise; only the inner structure is written.
        let _ = unsafe { fill(1, count, out, |_, place| (*place).queue_family_properties = family()) };
        Some(())
    });
}

fn memory(physical: &Physical) -> vk::PhysicalDeviceMemoryProperties {
    let mut memory =
        vk::PhysicalDeviceMemoryProperties { memory_type_count: 1, memory_heap_count: 1, ..Default::default() };
    memory.memory_types[0].property_flags = vk::MemoryPropertyFlags::DEVICE_LOCAL
        | vk::MemoryPropertyFlags::HOST_VISIBLE
        | vk::MemoryPropertyFlags::HOST_COHERENT
        | vk::MemoryPropertyFlags::HOST_CACHED;
    memory.memory_heaps[0] = vk::MemoryHeap { size: physical.info.memory, flags: vk::MemoryHeapFlags::DEVICE_LOCAL };
    memory
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_physical_device_memory_properties(
    physical: vk::PhysicalDevice,
    out: *mut vk::PhysicalDeviceMemoryProperties,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let (physical, out) = unsafe { (object::<Physical>(physical)?, out.as_mut()?) };
        *out = memory(physical);
        Some(())
    });
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_physical_device_memory_properties2(
    physical: vk::PhysicalDevice,
    out: *mut vk::PhysicalDeviceMemoryProperties2<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let (physical, out) = unsafe { (object::<Physical>(physical)?, out.as_mut()?) };
        out.memory_properties = memory(physical);
        Some(())
    });
}

/// What an image of this format can do, in optimal tiling and with its rows in order.
fn image_features(format: Format, pictures: Pictures) -> [vk::FormatFeatureFlags; 2] {
    use vk::FormatFeatureFlags as F;
    let none = [F::empty(); 2];
    if format.pixel().is_none() {
        return none;
    }
    let copied = F::TRANSFER_SRC | F::TRANSFER_DST;
    // A depth image is neither sampled nor laid out in rows.
    if format.is_depth() {
        return if pictures.depth { [copied | F::DEPTH_STENCIL_ATTACHMENT, F::empty()] } else { none };
    }
    let mut read = F::empty();
    if pictures.samplers {
        read |= F::SAMPLED_IMAGE;
    }
    if pictures.samplers {
        // Whole numbers are not filtered.
        if !matches!(format, Format::R8G8B8A8Uint | Format::R32Uint | Format::R32Sint) {
            read |= F::SAMPLED_IMAGE_FILTER_LINEAR;
        }
    }
    let mut drawn = F::COLOR_ATTACHMENT;
    if pictures.samplers {
        drawn |= F::COLOR_ATTACHMENT_BLEND;
    }
    let linear = if pictures.linear { copied | read } else { F::empty() };
    [copied | read | drawn, linear]
}

fn format_properties(format: vk::Format, pictures: Pictures) -> vk::FormatProperties {
    let mut properties = vk::FormatProperties::default();
    let Some(format) = u32::try_from(format.as_raw()).ok().and_then(Format::from_vulkan) else {
        return properties;
    };
    [properties.optimal_tiling_features, properties.linear_tiling_features] = image_features(format, pictures);
    if format.vertex().is_some() {
        properties.buffer_features = vk::FormatFeatureFlags::VERTEX_BUFFER;
    }
    properties
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_physical_device_format_properties(
    _physical: vk::PhysicalDevice,
    format: vk::Format,
    out: *mut vk::FormatProperties,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        *unsafe { out.as_mut() }? = format_properties(format, pictures());
        Some(())
    });
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_physical_device_format_properties2(
    _physical: vk::PhysicalDevice,
    format: vk::Format,
    out: *mut vk::FormatProperties2<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let out = unsafe { out.as_mut() }?;
        out.format_properties = format_properties(format, pictures());
        // SAFETY: the caller's chain. `VkFormatProperties3` says the same in 64 bits.
        unsafe {
            answer(out.p_next, |s_type, place| {
                let old = out.format_properties;
                let wide = |flags: vk::FormatFeatureFlags| vk::FormatFeatureFlags2::from_raw(flags.as_raw().into());
                let properties = vk::FormatProperties3::default()
                    .linear_tiling_features(wide(old.linear_tiling_features))
                    .optimal_tiling_features(wide(old.optimal_tiling_features))
                    .buffer_features(wide(old.buffer_features));
                answers!(s_type, place, properties,);
            });
        }
        Some(())
    });
}

/// The flags of an image that we know.
pub const IMAGE_FLAGS: vk::ImageCreateFlags = vk::ImageCreateFlags::from_raw(
    vk::ImageCreateFlags::CUBE_COMPATIBLE.as_raw() | vk::ImageCreateFlags::MUTABLE_FORMAT.as_raw(),
);

/// The usages of an image that we know.
pub const IMAGE_USAGE: vk::ImageUsageFlags = vk::ImageUsageFlags::from_raw(
    vk::ImageUsageFlags::TRANSFER_SRC.as_raw()
        | vk::ImageUsageFlags::TRANSFER_DST.as_raw()
        | vk::ImageUsageFlags::SAMPLED.as_raw()
        | vk::ImageUsageFlags::COLOR_ATTACHMENT.as_raw()
        | vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT.as_raw(),
);

/// The usages that a format with these features allows.
fn usages(features: vk::FormatFeatureFlags) -> vk::ImageUsageFlags {
    use vk::{FormatFeatureFlags as F, ImageUsageFlags as U};
    let pairs = [
        (F::TRANSFER_SRC, U::TRANSFER_SRC),
        (F::TRANSFER_DST, U::TRANSFER_DST),
        (F::SAMPLED_IMAGE, U::SAMPLED),
        (F::COLOR_ATTACHMENT, U::COLOR_ATTACHMENT),
        (F::DEPTH_STENCIL_ATTACHMENT, U::DEPTH_STENCIL_ATTACHMENT),
    ];
    let allowed = pairs.iter().filter(|(feature, _)| features.contains(*feature));
    allowed.fold(U::empty(), |all, &(_, usage)| all | usage)
}

fn image_format(
    format: vk::Format,
    kind: vk::ImageType,
    tiling: vk::ImageTiling,
    usage: vk::ImageUsageFlags,
    flags: vk::ImageCreateFlags,
    pictures: Pictures,
) -> VkResult<vk::ImageFormatProperties> {
    let properties = format_properties(format, pictures);
    let linear = tiling == vk::ImageTiling::LINEAR;
    let features = match tiling {
        vk::ImageTiling::OPTIMAL => properties.optimal_tiling_features,
        vk::ImageTiling::LINEAR => properties.linear_tiling_features,
        _ => vk::FormatFeatureFlags::empty(),
    };
    let many = pictures.levels && !linear;
    let known = if many { IMAGE_FLAGS } else { vk::ImageCreateFlags::MUTABLE_FORMAT };
    let good = !features.is_empty()
        && kind == vk::ImageType::TYPE_2D
        && usages(features).contains(usage)
        && known.contains(flags);
    if !good {
        return Err(vk::Result::ERROR_FORMAT_NOT_SUPPORTED);
    }
    let side = caps::MAX_IMAGE_SIDE;
    Ok(vk::ImageFormatProperties {
        max_extent: vk::Extent3D { width: side, height: side, depth: 1 },
        max_mip_levels: if many { side.ilog2() + 1 } else { 1 },
        max_array_layers: if many { caps::MAX_IMAGE_LAYERS } else { 1 },
        sample_counts: vk::SampleCountFlags::TYPE_1,
        max_resource_size: caps::MAX_ALLOCATION,
    })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_physical_device_image_format_properties(
    _physical: vk::PhysicalDevice,
    format: vk::Format,
    kind: vk::ImageType,
    tiling: vk::ImageTiling,
    usage: vk::ImageUsageFlags,
    flags: vk::ImageCreateFlags,
    out: *mut vk::ImageFormatProperties,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let out = unsafe { out.as_mut() }.ok_or(BAD)?;
        *out = Default::default();
        *out = image_format(format, kind, tiling, usage, flags, pictures())?;
        Ok(())
    })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_physical_device_image_format_properties2(
    _physical: vk::PhysicalDevice,
    info: *const vk::PhysicalDeviceImageFormatInfo2<'_>,
    out: *mut vk::ImageFormatProperties2<'_>,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (info, out) = unsafe { (info.as_ref().ok_or(BAD)?, out.as_mut().ok_or(BAD)?) };
        out.image_format_properties = Default::default();
        // SAFETY: the caller's chains. Memory from elsewhere is not offered.
        unsafe {
            let external = find::<vk::PhysicalDeviceExternalImageFormatInfo>(info.p_next);
            if external.is_some_and(|external| !external.handle_type.is_empty()) {
                return Err(vk::Result::ERROR_FORMAT_NOT_SUPPORTED);
            }
            answer(out.p_next, |s_type, place| {
                answers!(
                    s_type,
                    place,
                    vk::ExternalImageFormatProperties::default(),
                    vk::SamplerYcbcrConversionImageFormatProperties::default()
                        .combined_image_sampler_descriptor_count(1),
                );
            });
        }
        out.image_format_properties =
            image_format(info.format, info.ty, info.tiling, info.usage, info.flags, pictures())?;
        Ok(())
    })
}

/// Sparse images are not offered.
///
/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_physical_device_sparse_image_format_properties(
    _physical: vk::PhysicalDevice,
    _format: vk::Format,
    _kind: vk::ImageType,
    _samples: vk::SampleCountFlags,
    _usage: vk::ImageUsageFlags,
    _tiling: vk::ImageTiling,
    count: *mut u32,
    out: *mut vk::SparseImageFormatProperties,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let _ = unsafe { enumerate(&[], count, out) };
        Some(())
    });
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_physical_device_sparse_image_format_properties2(
    _physical: vk::PhysicalDevice,
    _info: *const vk::PhysicalDeviceSparseImageFormatInfo2<'_>,
    count: *mut u32,
    _out: *mut vk::SparseImageFormatProperties2<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        *unsafe { count.as_mut() }? = 0;
        Some(())
    });
}

/// Nothing comes from outside or goes there.
///
/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_physical_device_external_buffer_properties(
    _physical: vk::PhysicalDevice,
    _info: *const vk::PhysicalDeviceExternalBufferInfo<'_>,
    out: *mut vk::ExternalBufferProperties<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        unsafe { out.as_mut() }?.external_memory_properties = Default::default();
        Some(())
    });
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_physical_device_external_fence_properties(
    _physical: vk::PhysicalDevice,
    _info: *const vk::PhysicalDeviceExternalFenceInfo<'_>,
    out: *mut vk::ExternalFenceProperties<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let out = unsafe { out.as_mut() }?;
        let next = out.p_next;
        *out = Default::default();
        out.p_next = next;
        Some(())
    });
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_physical_device_external_semaphore_properties(
    _physical: vk::PhysicalDevice,
    _info: *const vk::PhysicalDeviceExternalSemaphoreInfo<'_>,
    out: *mut vk::ExternalSemaphoreProperties<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let out = unsafe { out.as_mut() }?;
        let next = out.p_next;
        *out = Default::default();
        out.p_next = next;
        Some(())
    });
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_physical_device_tool_properties(
    _physical: vk::PhysicalDevice,
    count: *mut u32,
    _out: *mut vk::PhysicalDeviceToolProperties<'_>,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        *unsafe { count.as_mut() }.ok_or(BAD)? = 0;
        Ok(())
    })
}

/// No extensions: what works is all of Vulkan 1.3's own.
///
/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn enumerate_device_extension_properties(
    _physical: vk::PhysicalDevice,
    layer: *const c_char,
    count: *mut u32,
    out: *mut vk::ExtensionProperties,
) -> vk::Result {
    status(|| {
        if !layer.is_null() {
            return Err(vk::Result::ERROR_LAYER_NOT_PRESENT);
        }
        // SAFETY: the caller's promise.
        Ok(unsafe { enumerate(&[], count, out) })
    })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn enumerate_device_layer_properties(
    _physical: vk::PhysicalDevice,
    count: *mut u32,
    out: *mut vk::LayerProperties,
) -> vk::Result {
    // SAFETY: the caller's promise.
    status(|| Ok(unsafe { enumerate(&[], count, out) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_of_pictures_is_reported_without_the_core_making_it() {
        // The core of today refuses all of it; this fails when it no longer does, and then the
        // figures above want looking at.
        let found = pictures();
        assert!(
            found == Pictures::default()
                || found == Pictures { samplers: true, depth: true, linear: true, levels: true }
        );
        use vk::FormatFeatureFlags as F;
        let none = Pictures::default();
        let all = Pictures { samplers: true, depth: true, linear: true, levels: true };
        let color = F::COLOR_ATTACHMENT | F::TRANSFER_SRC | F::TRANSFER_DST;
        assert!(image_features(Format::B8G8R8A8Unorm, none) == [color, F::empty()]);
        assert!(image_features(Format::D32Sfloat, none) == [F::empty(); 2]);
        let [optimal, linear] = image_features(Format::B8G8R8A8Unorm, all);
        assert!(optimal.contains(F::SAMPLED_IMAGE | F::SAMPLED_IMAGE_FILTER_LINEAR | F::COLOR_ATTACHMENT_BLEND));
        assert!(linear.contains(F::SAMPLED_IMAGE) && !linear.contains(F::COLOR_ATTACHMENT));
        let [depth, rows] = image_features(Format::D16Unorm, all);
        assert!(depth.contains(F::DEPTH_STENCIL_ATTACHMENT) && !depth.contains(F::SAMPLED_IMAGE) && rows.is_empty());
        assert!(!image_features(Format::R32Uint, all)[0].contains(F::SAMPLED_IMAGE_FILTER_LINEAR));
    }
}
