//! Graphics pipelines for dynamic rendering. Whatever the core has no value for is refused.

use notvm_mtl::Gpu;
use notvm_venus::generated::{
    VkGraphicsPipelineCreateInfo, VkGraphicsPipelineCreateInfoNext, VkPipelineColorBlendAttachmentState,
    VkPipelineShaderStageCreateInfo, VkRect2D, VkViewport,
};
use notvm_vk::{
    Blend, BlendOp, BlendPart, ColorTarget, Compare, Cull, DepthDesc, DepthTarget, Factor, Format, PipelineDesc, Rect,
    StageDesc, Topology, VertexAttribute, VertexBinding, Viewport,
};

use crate::handles::{id, tag};
use crate::{code, State, VkResult, REFUSED, SUCCESS, UNKNOWN};

/// Each pipeline that cannot be made is 0; the result is the first reason.
pub(crate) fn create<G: Gpu>(state: &mut State<G>, infos: &[VkGraphicsPipelineCreateInfo]) -> (Vec<u64>, i32) {
    let mut first = SUCCESS;
    let made = infos
        .iter()
        .map(|info| {
            let made = description(info)
                .and_then(|desc| state.core.create_pipeline(&desc).map_err(code))
                .map(|pipeline| tag(state.slot, pipeline));
            made.unwrap_or_else(|error| {
                if first == SUCCESS {
                    first = error;
                }
                0
            })
        })
        .collect();
    (made, first)
}

pub(crate) fn format(number: i32) -> Option<Format> {
    u32::try_from(number).ok().and_then(Format::from_vulkan)
}

pub(crate) fn viewport(of: &VkViewport) -> Viewport {
    Viewport { x: of.x, y: of.y, width: of.width, height: of.height, near: of.min_depth, far: of.max_depth }
}

/// A rectangle of Vulkan's signed places; `None` when it starts before 0.
pub(crate) fn rect(of: &VkRect2D) -> Option<Rect> {
    let (x, y) = (u32::try_from(of.offset.x).ok()?, u32::try_from(of.offset.y).ok()?);
    Some(Rect { x, y, width: of.extent.width, height: of.extent.height })
}

fn stage<G: Gpu>(info: &VkPipelineShaderStageCreateInfo) -> VkResult<StageDesc> {
    let name = info.name.as_deref().filter(|_| info.flags == 0 && info.next.is_empty()).ok_or(REFUSED)?;
    let entry = std::str::from_utf8(name).map_err(|_| UNKNOWN)?.trim_end_matches('\0').to_owned();
    let mut specialization = Vec::new();
    if let Some(special) = &info.specialization_info {
        for entry in &special.map_entries {
            let start = entry.offset as usize;
            let size = usize::try_from(entry.size).map_err(|_| UNKNOWN)?;
            let bytes = start.checked_add(size).and_then(|end| special.data.get(start..end)).ok_or(UNKNOWN)?;
            // Constants of 64 bits are not offered.
            let mut value = [0; 4];
            value.get_mut(..bytes.len()).ok_or(REFUSED)?.copy_from_slice(bytes);
            specialization.push((entry.constant_id, u32::from_le_bytes(value)));
        }
    }
    Ok(StageDesc { shader: id(info.module), entry, specialization })
}

fn factor(of: i32) -> VkResult<Factor> {
    use Factor as F;
    // Vulkan's numbers; the constant alpha and the second source's factors come after.
    let all = [
        F::Zero,
        F::One,
        F::SourceColor,
        F::OneMinusSourceColor,
        F::DestinationColor,
        F::OneMinusDestinationColor,
        F::SourceAlpha,
        F::OneMinusSourceAlpha,
        F::DestinationAlpha,
        F::OneMinusDestinationAlpha,
        F::BlendColor,
        F::OneMinusBlendColor,
        F::BlendAlpha,
        F::OneMinusBlendAlpha,
        F::SourceAlphaSaturated,
    ];
    usize::try_from(of).ok().and_then(|i| all.get(i)).copied().ok_or(REFUSED)
}

fn operation(of: i32) -> VkResult<BlendOp> {
    let all = [BlendOp::Add, BlendOp::Subtract, BlendOp::ReverseSubtract, BlendOp::Min, BlendOp::Max];
    usize::try_from(of).ok().and_then(|i| all.get(i)).copied().ok_or(REFUSED)
}

fn blend(of: &VkPipelineColorBlendAttachmentState) -> VkResult<Option<Blend>> {
    if of.blend_enable == 0 {
        return Ok(None);
    }
    let part = |op, source, destination| -> VkResult<BlendPart> {
        Ok(BlendPart { op: operation(op)?, source: factor(source)?, destination: factor(destination)? })
    };
    Ok(Some(Blend {
        color: part(of.color_blend_op, of.src_color_blend_factor, of.dst_color_blend_factor)?,
        alpha: part(of.alpha_blend_op, of.src_alpha_blend_factor, of.dst_alpha_blend_factor)?,
    }))
}

pub(crate) fn compare(of: i32) -> VkResult<Compare> {
    use Compare as C;
    let all = [C::Never, C::Less, C::Equal, C::LessEqual, C::Greater, C::NotEqual, C::GreaterEqual, C::Always];
    usize::try_from(of).ok().and_then(|i| all.get(i)).copied().ok_or(UNKNOWN)
}

/// The dynamic states that the core has commands for.
const VIEWPORT: i32 = 0;
const SCISSOR: i32 = 1;
const BLEND_CONSTANTS: i32 = 4;

fn description<G: Gpu>(info: &VkGraphicsPipelineCreateInfo) -> VkResult<PipelineDesc<G>> {
    // Pipeline libraries and render passes are not offered.
    if info.flags & 0x800 != 0 || info.render_pass != 0 {
        return Err(REFUSED);
    }
    let (mut vertex, mut fragment) = (None, None);
    for one in &info.stages {
        let place = match one.stage {
            1 => &mut vertex,
            0x10 => &mut fragment,
            _ => return Err(REFUSED),
        };
        *place = Some(stage::<G>(one)?);
    }
    let dynamic: &[i32] = info.dynamic_state.as_ref().map_or(&[], |state| &state.dynamic_states);
    if dynamic.iter().any(|state| ![VIEWPORT, SCISSOR, BLEND_CONSTANTS].contains(state)) {
        return Err(REFUSED);
    }

    let input = info.vertex_input_state.as_ref().ok_or(UNKNOWN)?;
    // Divisors are not offered.
    if !input.next.is_empty() {
        return Err(REFUSED);
    }
    let bindings = input
        .vertex_binding_descriptions
        .iter()
        .map(|binding| VertexBinding {
            binding: binding.binding,
            stride: binding.stride,
            per_instance: binding.input_rate == 1,
        })
        .collect();
    let attributes = input
        .vertex_attribute_descriptions
        .iter()
        .map(|attribute| {
            Ok(VertexAttribute {
                location: attribute.location,
                binding: attribute.binding,
                format: format(attribute.format).ok_or(REFUSED)?,
                offset: attribute.offset,
            })
        })
        .collect::<VkResult<_>>()?;

    let assembly = info.input_assembly_state.as_ref().ok_or(UNKNOWN)?;
    let topology = match assembly.topology {
        0 => Topology::Points,
        1 => Topology::Lines,
        2 => Topology::LineStrip,
        3 => Topology::Triangles,
        4 => Topology::TriangleStrip,
        _ => return Err(REFUSED),
    };
    if assembly.primitive_restart_enable != 0 {
        return Err(REFUSED);
    }

    let raster = info.rasterization_state.as_ref().ok_or(UNKNOWN)?;
    let plain = raster.depth_clamp_enable == 0
        && raster.rasterizer_discard_enable == 0
        && raster.polygon_mode == 0
        && raster.depth_bias_enable == 0
        && raster.line_width == 1.0;
    let cull = match raster.cull_mode {
        0 => Cull::None,
        1 => Cull::Front,
        2 => Cull::Back,
        _ => return Err(REFUSED),
    };
    if !plain {
        return Err(REFUSED);
    }

    if let Some(samples) = &info.multisample_state {
        let plain = samples.rasterization_samples == 1
            && samples.sample_shading_enable == 0
            && samples.alpha_to_coverage_enable == 0
            && samples.alpha_to_one_enable == 0
            && samples.sample_mask.first().is_none_or(|mask| mask & 1 == 1);
        if !plain {
            return Err(REFUSED);
        }
    }

    let rendering = info.next.iter().find_map(|next| match next {
        VkGraphicsPipelineCreateInfoNext::PipelineRenderingCreateInfo(rendering) => Some(rendering),
        _ => None,
    });
    let (formats, depth_format): (&[i32], i32) = match rendering {
        Some(rendering) => {
            if rendering.view_mask != 0 || rendering.stencil_attachment_format != 0 {
                return Err(REFUSED);
            }
            (&rendering.color_attachment_formats, rendering.depth_attachment_format)
        }
        None => (&[], 0),
    };
    let depth = match (depth_format, &info.depth_stencil_state) {
        (0, state) => {
            let off = state.as_ref().is_none_or(|depth| {
                depth.depth_test_enable == 0
                    && depth.depth_write_enable == 0
                    && depth.depth_bounds_test_enable == 0
                    && depth.stencil_test_enable == 0
            });
            if !off {
                return Err(REFUSED);
            }
            None
        }
        (number, state) => {
            let format = format(number).ok_or(REFUSED)?;
            let mut test = DepthDesc { compare: Compare::Always, write: false };
            if let Some(depth) = state {
                if depth.depth_bounds_test_enable != 0 || depth.stencil_test_enable != 0 {
                    return Err(REFUSED);
                }
                if depth.depth_test_enable != 0 {
                    test =
                        DepthDesc { compare: compare(depth.depth_compare_op)?, write: depth.depth_write_enable != 0 };
                }
            }
            Some(DepthTarget { format, test })
        }
    };
    let (blends, constants): (&[VkPipelineColorBlendAttachmentState], &[f32]) = match &info.color_blend_state {
        Some(state) if state.logic_op_enable != 0 => return Err(REFUSED),
        Some(state) => (&state.attachments, &state.blend_constants),
        None => (&[], &[]),
    };
    if blends.len() != formats.len() {
        return Err(REFUSED);
    }
    let colors = formats
        .iter()
        .zip(blends)
        .map(|(&number, state)| {
            Ok(ColorTarget {
                format: format(number).ok_or(REFUSED)?,
                write_mask: (state.color_write_mask & 0xf) as u8,
                blend: blend(state)?,
            })
        })
        .collect::<VkResult<Vec<_>>>()?;
    let blending = colors.iter().any(|color| color.blend.is_some());
    let blend_color = if blending && !dynamic.contains(&BLEND_CONSTANTS) { constants.try_into().ok() } else { None };

    // What is not set by a command is in the pipeline, and there is one of each.
    let views = info.viewport_state.as_ref();
    let fixed_viewport = if dynamic.contains(&VIEWPORT) {
        None
    } else {
        match views.map(|views| views.viewports.as_slice()) {
            Some([one]) => Some(viewport(one)),
            _ => return Err(REFUSED),
        }
    };
    let fixed_scissor = if dynamic.contains(&SCISSOR) {
        None
    } else {
        match views.map(|views| views.scissors.as_slice()) {
            Some([one]) => Some(rect(one).ok_or(UNKNOWN)?),
            _ => return Err(REFUSED),
        }
    };

    Ok(PipelineDesc {
        layout: id(info.layout),
        vertex: vertex.ok_or(REFUSED)?,
        fragment,
        bindings,
        attributes,
        topology,
        cull,
        front_counter_clockwise: raster.front_face == 0,
        colors,
        depth,
        blend_color,
        viewport: fixed_viewport,
        scissor: fixed_scissor,
    })
}
