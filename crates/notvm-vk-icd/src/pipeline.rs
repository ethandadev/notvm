//! Shader modules, set and pipeline layouts, pipeline caches and graphics pipelines.

use std::ffi::{c_void, CStr};
use std::sync::Arc;

use ash::vk::{self, Handle};
use notvm_vk::{
    Binding, Blend, BlendOp, BlendPart, ColorTarget, Compare, Cull, DepthDesc, DepthTarget, DescriptorKind, Factor,
    Format, PipelineDesc, Rect, StageDesc, Topology, VertexAttribute, VertexBinding, Viewport,
};

use crate::device::{device, Device};
use crate::handle::*;
use crate::render_pass::Pass;
use crate::sampler::compare;
use crate::Gpu;

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn create_shader_module(
    handle_: vk::Device,
    info: *const vk::ShaderModuleCreateInfo<'_>,
    _allocator: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::ShaderModule,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info, out) = unsafe { (device(handle_)?, info.as_ref().ok_or(BAD)?, out.as_mut().ok_or(BAD)?) };
        *out = vk::ShaderModule::null();
        let words = u32::try_from(info.code_size / 4).map_err(|_| BAD)?;
        if !info.code_size.is_multiple_of(4) {
            return Err(BAD);
        }
        // SAFETY: the caller's promise.
        let words = unsafe { array(info.p_code, words) }.ok_or(BAD)?;
        *out = handle(device.core.create_shader(words).map_err(code)?);
        Ok(())
    })
}

/// # Safety
/// The device is null or one of ours.
pub unsafe extern "system" fn destroy_shader_module(
    handle: vk::Device,
    module: vk::ShaderModule,
    _allocator: *const vk::AllocationCallbacks<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let device = unsafe { device(handle) }.ok()?;
        device.core.destroy_shader(id(module)).ok()
    });
}

/// The core's kind of a descriptor, for the kinds the core has a value for.
pub fn kind(of: vk::DescriptorType) -> Option<DescriptorKind> {
    Some(match of {
        vk::DescriptorType::UNIFORM_BUFFER => DescriptorKind::UniformBuffer,
        vk::DescriptorType::STORAGE_BUFFER => DescriptorKind::StorageBuffer,
        vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC => DescriptorKind::UniformBufferDynamic,
        vk::DescriptorType::STORAGE_BUFFER_DYNAMIC => DescriptorKind::StorageBufferDynamic,
        vk::DescriptorType::SAMPLER => DescriptorKind::Sampler,
        vk::DescriptorType::SAMPLED_IMAGE => DescriptorKind::SampledImage,
        vk::DescriptorType::COMBINED_IMAGE_SAMPLER => DescriptorKind::CombinedImageSampler,
        _ => return None,
    })
}

/// # Safety
/// `info` is good.
unsafe fn bindings(info: &vk::DescriptorSetLayoutCreateInfo<'_>) -> VkResult<Vec<Binding>> {
    // SAFETY: the caller's promise.
    let (bindings, flags) = unsafe {
        let flags = find::<vk::DescriptorSetLayoutBindingFlagsCreateInfo<'_>>(info.p_next);
        let flags = match flags {
            Some(flags) => array(flags.p_binding_flags, flags.binding_count).ok_or(BAD)?,
            None => &[],
        };
        (array(info.p_bindings, info.binding_count).ok_or(BAD)?, flags)
    };
    if !info.flags.is_empty() || flags.iter().any(|flags| !flags.is_empty()) {
        return Err(REFUSED);
    }
    bindings
        .iter()
        .map(|binding| {
            // Samplers that are part of a layout are not offered.
            let samples = [vk::DescriptorType::SAMPLER, vk::DescriptorType::COMBINED_IMAGE_SAMPLER];
            if samples.contains(&binding.descriptor_type) && !binding.p_immutable_samplers.is_null() {
                return Err(REFUSED);
            }
            // A binding of no descriptors only keeps its number, whatever its type says.
            let kind = match kind(binding.descriptor_type) {
                Some(kind) => kind,
                None if binding.descriptor_count == 0 => DescriptorKind::UniformBuffer,
                None => return Err(REFUSED),
            };
            Ok(Binding { number: binding.binding, kind, count: binding.descriptor_count })
        })
        .collect()
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn create_descriptor_set_layout(
    handle_: vk::Device,
    info: *const vk::DescriptorSetLayoutCreateInfo<'_>,
    _allocator: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::DescriptorSetLayout,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info, out) = unsafe { (device(handle_)?, info.as_ref().ok_or(BAD)?, out.as_mut().ok_or(BAD)?) };
        *out = vk::DescriptorSetLayout::null();
        // SAFETY: the caller's promise.
        let bindings = unsafe { bindings(info) }?;
        *out = handle(device.core.create_set_layout(bindings).map_err(code)?);
        Ok(())
    })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_descriptor_set_layout_support(
    _device: vk::Device,
    info: *const vk::DescriptorSetLayoutCreateInfo<'_>,
    out: *mut vk::DescriptorSetLayoutSupport<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let (info, out) = unsafe { (info.as_ref()?, out.as_mut()?) };
        // SAFETY: the caller's promise.
        let bindings = unsafe { bindings(info) };
        let fits = bindings.is_ok_and(|bindings| notvm_msl::SetLayout::new(bindings).is_ok());
        out.supported = fits.into();
        // SAFETY: the caller's chain.
        for one in unsafe { chain(out.p_next) } {
            // SAFETY: the structure's type says what it is, and it is the caller's to be written.
            unsafe {
                if (*one).s_type == vk::StructureType::DESCRIPTOR_SET_VARIABLE_DESCRIPTOR_COUNT_LAYOUT_SUPPORT {
                    let count = one.cast_mut().cast::<vk::DescriptorSetVariableDescriptorCountLayoutSupport<'_>>();
                    (*count).max_variable_descriptor_count = 0;
                }
            }
        }
        Some(())
    });
}

/// # Safety
/// The device is null or one of ours.
pub unsafe extern "system" fn destroy_descriptor_set_layout(
    handle: vk::Device,
    layout: vk::DescriptorSetLayout,
    _allocator: *const vk::AllocationCallbacks<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let device = unsafe { device(handle) }.ok()?;
        device.core.destroy_set_layout(id(layout)).ok()
    });
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn create_pipeline_layout(
    handle_: vk::Device,
    info: *const vk::PipelineLayoutCreateInfo<'_>,
    _allocator: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::PipelineLayout,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info, out) = unsafe { (device(handle_)?, info.as_ref().ok_or(BAD)?, out.as_mut().ok_or(BAD)?) };
        *out = vk::PipelineLayout::null();
        // SAFETY: the caller's promise.
        let (sets, ranges) = unsafe {
            (
                array(info.p_set_layouts, info.set_layout_count).ok_or(BAD)?,
                array(info.p_push_constant_ranges, info.push_constant_range_count).ok_or(BAD)?,
            )
        };
        if !info.flags.is_empty() {
            return Err(REFUSED);
        }
        let sets: Vec<_> = sets.iter().map(|&set| id(set)).collect();
        let push = ranges.iter().map(|range| range.offset.saturating_add(range.size)).max().unwrap_or(0);
        *out = handle(device.core.create_pipeline_layout(&sets, push).map_err(code)?);
        Ok(())
    })
}

/// # Safety
/// The device is null or one of ours.
pub unsafe extern "system" fn destroy_pipeline_layout(
    handle: vk::Device,
    layout: vk::PipelineLayout,
    _allocator: *const vk::AllocationCallbacks<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let device = unsafe { device(handle) }.ok()?;
        device.core.destroy_pipeline_layout(id(layout)).ok()
    });
}

// Pipeline caches keep nothing yet.

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn create_pipeline_cache(
    handle_: vk::Device,
    _info: *const vk::PipelineCacheCreateInfo<'_>,
    _allocator: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::PipelineCache,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, out) = unsafe { (device(handle_)?, out.as_mut().ok_or(BAD)?) };
        *out = vk::PipelineCache::null();
        *out = handle(device.front().caches.insert(()).map_err(code)?);
        Ok(())
    })
}

/// # Safety
/// The device is null or one of ours.
pub unsafe extern "system" fn destroy_pipeline_cache(
    handle: vk::Device,
    cache: vk::PipelineCache,
    _allocator: *const vk::AllocationCallbacks<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let device = unsafe { device(handle) }.ok()?;
        let gone = device.front().caches.remove(id(cache));
        gone.ok()
    });
}

/// An empty cache is its header.
///
/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_pipeline_cache_data(
    handle: vk::Device,
    cache: vk::PipelineCache,
    size: *mut usize,
    data: *mut c_void,
) -> vk::Result {
    status(|| {
        // SAFETY: the caller's promise.
        let (device, size) = unsafe { (device(handle)?, size.as_mut().ok_or(BAD)?) };
        device.front().caches.get(id(cache)).map_err(code)?;
        let mut header = [0u8; 32];
        header[0] = 32;
        header[4] = vk::PipelineCacheHeaderVersion::ONE.as_raw() as u8;
        header[8..10].copy_from_slice(&0x106b_u16.to_le_bytes());
        header[16..].copy_from_slice(&crate::physical::CACHE_UUID);
        if data.is_null() {
            *size = header.len();
            return Ok(vk::Result::SUCCESS);
        }
        if *size < header.len() {
            *size = 0;
            return Ok(vk::Result::INCOMPLETE);
        }
        *size = header.len();
        // SAFETY: the caller's `size` bytes, of which there are enough.
        unsafe { std::ptr::copy_nonoverlapping(header.as_ptr(), data.cast(), header.len()) };
        Ok(vk::Result::SUCCESS)
    })
}

pub extern "system" fn merge_pipeline_caches(
    _device: vk::Device,
    _into: vk::PipelineCache,
    _count: u32,
    _from: *const vk::PipelineCache,
) -> vk::Result {
    vk::Result::SUCCESS
}

// Graphics pipelines.

/// # Safety
/// `info` is good.
unsafe fn stage(info: &vk::PipelineShaderStageCreateInfo<'_>) -> VkResult<StageDesc> {
    if !info.flags.is_empty() || info.p_name.is_null() {
        return Err(REFUSED);
    }
    // SAFETY: the caller's promise.
    let entry = unsafe { CStr::from_ptr(info.p_name) }.to_str().map_err(|_| BAD)?.to_owned();
    let mut specialization = Vec::new();
    // SAFETY: the caller's promise.
    if let Some(special) = unsafe { info.p_specialization_info.as_ref() } {
        // SAFETY: the caller's promise.
        let (entries, data) = unsafe {
            (
                array(special.p_map_entries, special.map_entry_count).ok_or(BAD)?,
                array(special.p_data.cast::<u8>(), u32::try_from(special.data_size).map_err(|_| BAD)?).ok_or(BAD)?,
            )
        };
        for entry in entries {
            let start = entry.offset as usize;
            let bytes = start.checked_add(entry.size).and_then(|end| data.get(start..end)).ok_or(BAD)?;
            // Constants of 64 bits are not offered.
            let mut value = [0; 4];
            value.get_mut(..bytes.len()).ok_or(REFUSED)?.copy_from_slice(bytes);
            specialization.push((entry.constant_id, u32::from_le_bytes(value)));
        }
    }
    Ok(StageDesc { shader: id(info.module), entry, specialization })
}

fn topology(of: vk::PrimitiveTopology) -> VkResult<Topology> {
    Ok(match of {
        vk::PrimitiveTopology::POINT_LIST => Topology::Points,
        vk::PrimitiveTopology::LINE_LIST => Topology::Lines,
        vk::PrimitiveTopology::LINE_STRIP => Topology::LineStrip,
        vk::PrimitiveTopology::TRIANGLE_LIST => Topology::Triangles,
        vk::PrimitiveTopology::TRIANGLE_STRIP => Topology::TriangleStrip,
        _ => return Err(REFUSED),
    })
}

fn factor(of: vk::BlendFactor) -> VkResult<Factor> {
    use vk::BlendFactor as F;
    // The factors of a second source are not offered.
    Ok(match of {
        F::ZERO => Factor::Zero,
        F::ONE => Factor::One,
        F::SRC_COLOR => Factor::SourceColor,
        F::ONE_MINUS_SRC_COLOR => Factor::OneMinusSourceColor,
        F::DST_COLOR => Factor::DestinationColor,
        F::ONE_MINUS_DST_COLOR => Factor::OneMinusDestinationColor,
        F::SRC_ALPHA => Factor::SourceAlpha,
        F::ONE_MINUS_SRC_ALPHA => Factor::OneMinusSourceAlpha,
        F::DST_ALPHA => Factor::DestinationAlpha,
        F::ONE_MINUS_DST_ALPHA => Factor::OneMinusDestinationAlpha,
        F::CONSTANT_COLOR => Factor::BlendColor,
        F::ONE_MINUS_CONSTANT_COLOR => Factor::OneMinusBlendColor,
        F::CONSTANT_ALPHA => Factor::BlendAlpha,
        F::ONE_MINUS_CONSTANT_ALPHA => Factor::OneMinusBlendAlpha,
        F::SRC_ALPHA_SATURATE => Factor::SourceAlphaSaturated,
        _ => return Err(REFUSED),
    })
}

fn blend_part(op: vk::BlendOp, source: vk::BlendFactor, destination: vk::BlendFactor) -> VkResult<BlendPart> {
    let op = match op {
        vk::BlendOp::ADD => BlendOp::Add,
        vk::BlendOp::SUBTRACT => BlendOp::Subtract,
        vk::BlendOp::REVERSE_SUBTRACT => BlendOp::ReverseSubtract,
        vk::BlendOp::MIN => BlendOp::Min,
        vk::BlendOp::MAX => BlendOp::Max,
        _ => return Err(REFUSED),
    };
    // The smaller and the larger take no factors, so whatever stands there is not read.
    if matches!(op, BlendOp::Min | BlendOp::Max) {
        return Ok(BlendPart { op, source: Factor::One, destination: Factor::One });
    }
    Ok(BlendPart { op, source: factor(source)?, destination: factor(destination)? })
}

fn color_target(format: vk::Format, of: &vk::PipelineColorBlendAttachmentState) -> VkResult<ColorTarget> {
    let format = u32::try_from(format.as_raw()).ok().and_then(Format::from_vulkan).ok_or(REFUSED)?;
    let blend = if of.blend_enable == vk::FALSE {
        None
    } else {
        Some(Blend {
            color: blend_part(of.color_blend_op, of.src_color_blend_factor, of.dst_color_blend_factor)?,
            alpha: blend_part(of.alpha_blend_op, of.src_alpha_blend_factor, of.dst_alpha_blend_factor)?,
        })
    };
    Ok(ColorTarget { format, write_mask: (of.color_write_mask.as_raw() & 0xf) as u8, blend })
}

/// Whether a blend reads the constant colour.
fn constant(blend: &Blend) -> bool {
    use Factor::{BlendAlpha, BlendColor, OneMinusBlendAlpha, OneMinusBlendColor};
    let parts = [blend.color, blend.alpha];
    let factors = parts.iter().flat_map(|part| [part.source, part.destination]);
    factors.into_iter().any(|one| matches!(one, BlendColor | OneMinusBlendColor | BlendAlpha | OneMinusBlendAlpha))
}

/// What a pipeline does with a depth attachment of this format; `None` when there is none.
/// Stencils and depth bounds are refused.
fn depth_target(
    format: vk::Format,
    state: Option<&vk::PipelineDepthStencilStateCreateInfo<'_>>,
) -> VkResult<Option<DepthTarget>> {
    if format == vk::Format::UNDEFINED {
        return Ok(None);
    }
    if state.is_some_and(|state| state.depth_bounds_test_enable != vk::FALSE || state.stencil_test_enable != vk::FALSE)
    {
        return Err(REFUSED);
    }
    let format = u32::try_from(format.as_raw()).ok().and_then(Format::from_vulkan);
    let format = format.filter(|format| format.is_depth()).ok_or(REFUSED)?;
    let test = match state.filter(|state| state.depth_test_enable != vk::FALSE) {
        Some(state) => {
            DepthDesc { compare: compare(state.depth_compare_op)?, write: state.depth_write_enable != vk::FALSE }
        }
        None => DepthDesc { compare: Compare::Always, write: false },
    };
    Ok(Some(DepthTarget { format, test }))
}

pub fn viewport(of: &vk::Viewport) -> Viewport {
    Viewport { x: of.x, y: of.y, width: of.width, height: of.height, near: of.min_depth, far: of.max_depth }
}

/// A rectangle of Vulkan's signed places; `None` when it starts before 0.
pub fn rect(of: &vk::Rect2D) -> Option<Rect> {
    let (x, y) = (u32::try_from(of.offset.x).ok()?, u32::try_from(of.offset.y).ok()?);
    Some(Rect { x, y, width: of.extent.width, height: of.extent.height })
}

/// The core's description of a graphics pipeline, or why there is none: whatever it has no value
/// for is refused here.
///
/// `pass` is the render pass the pipeline is for, if it is for one.
///
/// # Safety
/// `info` is good.
unsafe fn description(info: &vk::GraphicsPipelineCreateInfo<'_>, pass: Option<&Pass>) -> VkResult<PipelineDesc<Gpu>> {
    // SAFETY, for every block below: the caller's promise, that a pointer of `info` is null or good.
    if info.flags.contains(vk::PipelineCreateFlags::LIBRARY_KHR) || info.render_pass.is_null() != pass.is_none() {
        return Err(REFUSED);
    }
    let (mut vertex, mut fragment) = (None, None);
    // SAFETY: see above.
    for one in unsafe { array(info.p_stages, info.stage_count) }.ok_or(BAD)? {
        let place = match one.stage {
            vk::ShaderStageFlags::VERTEX => &mut vertex,
            vk::ShaderStageFlags::FRAGMENT => &mut fragment,
            _ => return Err(REFUSED),
        };
        // SAFETY: see above.
        *place = Some(unsafe { stage(one) }?);
    }

    // SAFETY: see above.
    let dynamic = match unsafe { info.p_dynamic_state.as_ref() } {
        // SAFETY: see above.
        Some(state) => unsafe { array(state.p_dynamic_states, state.dynamic_state_count) }.ok_or(BAD)?,
        None => &[],
    };
    let known = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR, vk::DynamicState::BLEND_CONSTANTS];
    if dynamic.iter().any(|state| !known.contains(state)) {
        return Err(REFUSED);
    }

    // SAFETY: see above.
    let input = unsafe { info.p_vertex_input_state.as_ref() }.ok_or(BAD)?;
    // SAFETY: see above.
    let (bindings, attributes) = unsafe {
        (
            array(input.p_vertex_binding_descriptions, input.vertex_binding_description_count).ok_or(BAD)?,
            array(input.p_vertex_attribute_descriptions, input.vertex_attribute_description_count).ok_or(BAD)?,
        )
    };
    let bindings = bindings
        .iter()
        .map(|binding| VertexBinding {
            binding: binding.binding,
            stride: binding.stride,
            per_instance: binding.input_rate == vk::VertexInputRate::INSTANCE,
        })
        .collect();
    let attributes = attributes
        .iter()
        .map(|attribute| {
            let format = u32::try_from(attribute.format.as_raw()).ok().and_then(Format::from_vulkan);
            Ok(VertexAttribute {
                location: attribute.location,
                binding: attribute.binding,
                format: format.ok_or(REFUSED)?,
                offset: attribute.offset,
            })
        })
        .collect::<VkResult<_>>()?;

    // SAFETY: see above.
    let assembly = unsafe { info.p_input_assembly_state.as_ref() }.ok_or(BAD)?;
    if assembly.primitive_restart_enable != vk::FALSE {
        return Err(REFUSED);
    }

    // SAFETY: see above.
    let raster = unsafe { info.p_rasterization_state.as_ref() }.ok_or(BAD)?;
    let plain = raster.depth_clamp_enable == vk::FALSE
        && raster.rasterizer_discard_enable == vk::FALSE
        && raster.polygon_mode == vk::PolygonMode::FILL
        && raster.depth_bias_enable == vk::FALSE
        && raster.line_width == 1.0;
    let cull = match raster.cull_mode {
        vk::CullModeFlags::NONE => Cull::None,
        vk::CullModeFlags::FRONT => Cull::Front,
        vk::CullModeFlags::BACK => Cull::Back,
        _ => return Err(REFUSED),
    };
    if !plain {
        return Err(REFUSED);
    }

    // SAFETY: see above.
    if let Some(samples) = unsafe { info.p_multisample_state.as_ref() } {
        // SAFETY: see above.
        let mask = unsafe { samples.p_sample_mask.as_ref() };
        let plain = samples.rasterization_samples == vk::SampleCountFlags::TYPE_1
            && samples.sample_shading_enable == vk::FALSE
            && samples.alpha_to_coverage_enable == vk::FALSE
            && samples.alpha_to_one_enable == vk::FALSE
            && mask.is_none_or(|mask| mask & 1 == 1);
        if !plain {
            return Err(REFUSED);
        }
    }
    // The formats are the subpass's, or those of the rendering it is for.
    // SAFETY: see above.
    let rendering = unsafe { find::<vk::PipelineRenderingCreateInfo<'_>>(info.p_next) };
    let of_pass;
    let (formats, depth_format): (&[vk::Format], vk::Format) = match (pass, rendering) {
        (Some(pass), _) => {
            of_pass = pass.formats(info.subpass).ok_or(BAD)?;
            (&of_pass.0, of_pass.1)
        }
        (None, Some(rendering)) => {
            if rendering.view_mask != 0 || rendering.stencil_attachment_format != vk::Format::UNDEFINED {
                return Err(REFUSED);
            }
            // SAFETY: see above.
            let colors =
                unsafe { array(rendering.p_color_attachment_formats, rendering.color_attachment_count) }.ok_or(BAD)?;
            (colors, rendering.depth_attachment_format)
        }
        (None, None) => (&[], vk::Format::UNDEFINED),
    };
    // Without an attachment for it, Vulkan lets the pointer to a state be anything: it is not read.
    let depth_state = match depth_format {
        vk::Format::UNDEFINED => None,
        // SAFETY: see above.
        _ => unsafe { info.p_depth_stencil_state.as_ref() },
    };
    let depth = depth_target(depth_format, depth_state)?;
    let blend_state = match formats {
        [] => None,
        // SAFETY: see above.
        _ => unsafe { info.p_color_blend_state.as_ref() },
    };
    let blends = match blend_state {
        Some(blend) => {
            if blend.logic_op_enable != vk::FALSE {
                return Err(REFUSED);
            }
            // SAFETY: see above.
            unsafe { array(blend.p_attachments, blend.attachment_count) }.ok_or(BAD)?
        }
        None => &[],
    };
    // A subpass may have left its empty slots at the end out of the formats.
    if blends.len() < formats.len() || (pass.is_none() && blends.len() != formats.len()) {
        return Err(REFUSED);
    }
    let colors =
        formats.iter().zip(blends).map(|(&format, blend)| color_target(format, blend)).collect::<VkResult<Vec<_>>>()?;
    let reads_constant = colors.iter().any(|one| one.blend.as_ref().is_some_and(constant));
    let blend_color = (reads_constant && !dynamic.contains(&vk::DynamicState::BLEND_CONSTANTS))
        .then(|| blend_state.map(|state| state.blend_constants))
        .flatten();

    // What is not set by a command is in the pipeline, and there is one of each.
    // SAFETY: see above.
    let views = unsafe { info.p_viewport_state.as_ref() };
    let fixed_viewport = if dynamic.contains(&vk::DynamicState::VIEWPORT) {
        None
    } else {
        let views = views.filter(|views| views.viewport_count == 1).ok_or(REFUSED)?;
        // SAFETY: see above.
        Some(viewport(unsafe { views.p_viewports.as_ref() }.ok_or(BAD)?))
    };
    let fixed_scissor = if dynamic.contains(&vk::DynamicState::SCISSOR) {
        None
    } else {
        let views = views.filter(|views| views.scissor_count == 1).ok_or(REFUSED)?;
        // SAFETY: see above.
        Some(rect(unsafe { views.p_scissors.as_ref() }.ok_or(BAD)?).ok_or(BAD)?)
    };

    Ok(PipelineDesc {
        layout: id(info.layout),
        vertex: vertex.ok_or(REFUSED)?,
        fragment,
        bindings,
        attributes,
        topology: topology(assembly.topology)?,
        cull,
        front_counter_clockwise: raster.front_face == vk::FrontFace::COUNTER_CLOCKWISE,
        colors,
        depth,
        blend_color,
        viewport: fixed_viewport,
        scissor: fixed_scissor,
    })
}

/// # Safety
/// `info` is good.
unsafe fn pipeline(device: &Device, info: &vk::GraphicsPipelineCreateInfo<'_>) -> VkResult<vk::Pipeline> {
    let pass = match info.render_pass.is_null() {
        true => None,
        false => Some(Arc::clone(device.front().render_passes.get(id(info.render_pass)).map_err(code)?)),
    };
    // SAFETY: the caller's promise.
    let desc = unsafe { description(info, pass.as_deref()) }?;
    Ok(handle(device.core.create_pipeline(&desc).map_err(code)?))
}

/// Nothing is measured: every feedback that was asked for is left without its `VALID` bit.
///
/// # Safety
/// `info` and its chain are good.
unsafe fn no_feedback(info: &vk::GraphicsPipelineCreateInfo<'_>) {
    // SAFETY: the caller's promise.
    let Some(asked) = (unsafe { find::<vk::PipelineCreationFeedbackCreateInfo<'_>>(info.p_next) }) else { return };
    // SAFETY: the caller's places, `pipeline_stage_creation_feedback_count` of them for the stages.
    unsafe {
        if let Some(whole) = asked.p_pipeline_creation_feedback.as_mut() {
            *whole = Default::default();
        }
        let stages = asked.p_pipeline_stage_creation_feedbacks;
        if !stages.is_null() {
            std::ptr::write_bytes(stages, 0, asked.pipeline_stage_creation_feedback_count as usize);
        }
    }
}

/// Each pipeline that cannot be made is the null handle; the answer is the first reason.
///
/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn create_graphics_pipelines(
    handle: vk::Device,
    _cache: vk::PipelineCache,
    count: u32,
    infos: *const vk::GraphicsPipelineCreateInfo<'_>,
    _allocator: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::Pipeline,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, infos) = unsafe { (device(handle)?, array(infos, count).ok_or(BAD)?) };
        if out.is_null() {
            return Err(BAD);
        }
        // SAFETY: the caller's `count` handles.
        unsafe { std::ptr::write_bytes(out, 0, infos.len()) };
        let mut first = Ok(());
        for (i, info) in infos.iter().enumerate() {
            // SAFETY: the caller's promise.
            unsafe { no_feedback(info) };
            // SAFETY: the caller's promise; inside the `count` handles.
            match unsafe { pipeline(device, info) } {
                // SAFETY: as above.
                Ok(made) => unsafe { out.add(i).write(made) },
                Err(error) => first = first.and(Err(error)),
            }
        }
        first
    })
}

/// Compute is not offered.
///
/// # Safety
/// `out` is null or good for `count` handles.
pub unsafe extern "system" fn create_compute_pipelines(
    _device: vk::Device,
    _cache: vk::PipelineCache,
    count: u32,
    _infos: *const vk::ComputePipelineCreateInfo<'_>,
    _allocator: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::Pipeline,
) -> vk::Result {
    result(|| {
        if !out.is_null() {
            // SAFETY: the caller's promise.
            unsafe { std::ptr::write_bytes(out, 0, count as usize) };
        }
        Err(REFUSED)
    })
}

/// # Safety
/// The device is null or one of ours.
pub unsafe extern "system" fn destroy_pipeline(
    handle: vk::Device,
    pipeline: vk::Pipeline,
    _allocator: *const vk::AllocationCallbacks<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let device = unsafe { device(handle) }.ok()?;
        device.core.destroy_pipeline(id(pipeline)).ok()
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_is_taken_only_where_there_is_a_depth_attachment() {
        let state = vk::PipelineDepthStencilStateCreateInfo::default()
            .depth_test_enable(true)
            .depth_write_enable(true)
            .depth_compare_op(vk::CompareOp::LESS_OR_EQUAL);
        assert_eq!(depth_target(vk::Format::UNDEFINED, Some(&state)), Ok(None));
        let ignored = state.stencil_test_enable(true).depth_bounds_test_enable(true);
        assert_eq!(depth_target(vk::Format::UNDEFINED, Some(&ignored)), Ok(None));
        let on = depth_target(vk::Format::D16_UNORM, Some(&state)).unwrap().unwrap();
        assert_eq!((on.format, on.test), (Format::D16Unorm, DepthDesc { compare: Compare::LessEqual, write: true }));
        let off = depth_target(vk::Format::D32_SFLOAT, Some(&state.depth_test_enable(false))).unwrap().unwrap();
        assert_eq!(off.test, DepthDesc { compare: Compare::Always, write: false });
        assert_eq!(depth_target(vk::Format::D32_SFLOAT, Some(&state.stencil_test_enable(true))), Err(REFUSED));
        assert_eq!(depth_target(vk::Format::B8G8R8A8_UNORM, None), Err(REFUSED));
    }

    #[test]
    fn blending_in_the_words_of_the_core() {
        use vk::{BlendFactor as F, BlendOp as Op};
        let state = vk::PipelineColorBlendAttachmentState::default()
            .color_write_mask(vk::ColorComponentFlags::RGBA)
            .src_color_blend_factor(F::SRC_ALPHA)
            .dst_color_blend_factor(F::ONE_MINUS_SRC_ALPHA)
            .alpha_blend_op(Op::MAX)
            .src_alpha_blend_factor(F::SRC1_ALPHA);
        let format = vk::Format::B8G8R8A8_UNORM;
        assert_eq!(color_target(format, &state).unwrap().blend, None);
        let target = color_target(format, &state.blend_enable(true)).unwrap();
        let blend = target.blend.unwrap();
        assert_eq!((blend.color.source, blend.color.destination), (Factor::SourceAlpha, Factor::OneMinusSourceAlpha));
        assert_eq!((blend.alpha.op, blend.alpha.source, target.write_mask), (BlendOp::Max, Factor::One, 0xf));
        assert!(!constant(&blend));
        let second = state.blend_enable(true).src_color_blend_factor(F::SRC1_COLOR);
        assert_eq!(color_target(format, &second), Err(REFUSED));
        let constants = state.blend_enable(true).src_color_blend_factor(F::CONSTANT_ALPHA);
        assert!(constant(&color_target(format, &constants).unwrap().blend.unwrap()));
    }
}
