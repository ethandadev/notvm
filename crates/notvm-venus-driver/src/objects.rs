//! Memory, buffers, images, views, samplers, shaders, layouts, descriptor pools and sets.

use std::collections::HashSet;
use std::sync::Arc;

use notvm_mtl::Gpu;
use notvm_venus::generated::{
    Command, Reply, VkBufferMemoryRequirementsInfo2, VkDescriptorSetAllocateInfo, VkDescriptorSetLayoutCreateInfo,
    VkImageCreateInfo, VkImageCreateInfoNext, VkImageViewCreateInfo, VkMemoryAllocateInfo, VkMemoryAllocateInfoNext,
    VkMemoryRequirements2, VkMemoryRequirements2Next, VkSamplerCreateInfo, VkWriteDescriptorSet,
};
use notvm_venus::handles::Kind;
use notvm_vk::{
    Address, Binding, Border, DescriptorKind, Filter, Id, ImageDesc, PoolDesc, Range, Requirements, SamplerDesc, Shape,
    Swizzle, Value, ViewDesc, Write,
};

use crate::handles::{id, tag};
use crate::pipelines::format;
use crate::{code, submit, CoreDriver, State, VkResult, FORMAT_NOT_SUPPORTED, REFUSED, SUCCESS, UNKNOWN};

fn memory<G: Gpu>(state: &mut State<G>, info: &VkMemoryAllocateInfo) -> VkResult<u64> {
    // There is one type of memory.
    if info.memory_type_index != 0 {
        return Err(REFUSED);
    }
    for next in &info.next {
        match next {
            VkMemoryAllocateInfoNext::MemoryDedicatedAllocateInfo(_) => {}
            VkMemoryAllocateInfoNext::ExportMemoryAllocateInfo(export) if export.handle_types == 0 => {}
            VkMemoryAllocateInfoNext::MemoryAllocateFlagsInfo(flags) if flags.flags == 0 => {}
            // Shared, imported and addressed memory is the render server's work.
            _ => return Err(REFUSED),
        }
    }
    let memory = state.core.allocate(info.allocation_size).map_err(code)?;
    Ok(tag(state.slot, memory))
}

/// `VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT`.
const MUTABLE_FORMAT: u32 = 0x8;

fn image_desc(info: &VkImageCreateInfo) -> VkResult<ImageDesc> {
    let format = format(info.format).ok_or(FORMAT_NOT_SUPPORTED)?;
    let external = info.next.iter().any(|next| match next {
        VkImageCreateInfoNext::ExternalMemoryImageCreateInfo(external) => external.handle_types != 0,
        VkImageCreateInfoNext::ImageFormatListCreateInfo(_) => false,
        _ => true,
    });
    // Two-dimensional images with one sample, for copies, drawing and sampling.
    let known = 0x01 | 0x02 | 0x04 | 0x10 | 0x20;
    // Other formats in views, cubes, and sharing memory with another image.
    let flags = MUTABLE_FORMAT | 0x10 | 0x400;
    let plain = info.image_type == 1
        && info.extent.depth == 1
        && info.samples == 1
        && matches!(info.tiling, 0 | 1)
        && info.flags & !flags == 0
        && info.usage & !known == 0;
    if external || !plain {
        return Err(REFUSED);
    }
    Ok(ImageDesc {
        target: info.usage & (0x10 | 0x20) != 0,
        sampled: info.usage & 0x04 != 0,
        levels: info.mip_levels,
        layers: info.array_layers,
        linear: info.tiling == 1,
        mutable: info.flags & MUTABLE_FORMAT != 0,
        ..ImageDesc::new(format, info.extent.width, info.extent.height)
    })
}

fn view_desc(info: &VkImageViewCreateInfo) -> VkResult<ViewDesc> {
    let format = format(info.format).ok_or(REFUSED)?;
    let shape = match info.view_type {
        1 => Shape::Flat,
        3 => Shape::Cube,
        5 => Shape::FlatArray,
        6 => Shape::CubeArray,
        _ => return Err(REFUSED),
    };
    let range = &info.subresource_range;
    let (parts, own) = (&info.components, Swizzle::IDENTITY);
    let mut swizzle = own;
    for (place, (number, own)) in swizzle.iter_mut().zip([parts.r, parts.g, parts.b, parts.a].into_iter().zip(own)) {
        *place = match number {
            0 => own,
            1 => Swizzle::Zero,
            2 => Swizzle::One,
            3 => Swizzle::Red,
            4 => Swizzle::Green,
            5 => Swizzle::Blue,
            6 => Swizzle::Alpha,
            _ => return Err(UNKNOWN),
        };
    }
    // The aspects colour and depth.
    if info.flags != 0 || !info.next.is_empty() || !matches!(range.aspect_mask, 1 | 2) {
        return Err(REFUSED);
    }
    // All ones is what remains.
    let count = |count: u32| (count != u32::MAX).then_some(count);
    Ok(ViewDesc {
        format,
        shape,
        first_level: range.base_mip_level,
        levels: count(range.level_count),
        first_layer: range.base_array_layer,
        layers: count(range.layer_count),
        swizzle,
    })
}

fn sampler_desc(info: &VkSamplerCreateInfo) -> VkResult<SamplerDesc> {
    let filter = |number| match number {
        0 => Ok(Filter::Nearest),
        1 => Ok(Filter::Linear),
        _ => Err(REFUSED),
    };
    let address = |number| match number {
        0 => Ok(Address::Repeat),
        1 => Ok(Address::MirrorRepeat),
        2 => Ok(Address::ClampToEdge),
        3 => Ok(Address::ClampToBorder),
        4 => Ok(Address::MirrorClampToEdge),
        _ => Err(REFUSED),
    };
    if info.flags != 0 || !info.next.is_empty() || info.mip_lod_bias != 0.0 {
        return Err(REFUSED);
    }
    let border = match info.border_color {
        0 | 1 => Border::TransparentBlack,
        2 | 3 => Border::OpaqueBlack,
        4 | 5 => Border::OpaqueWhite,
        _ => return Err(REFUSED),
    };
    let anisotropy = match info.anisotropy_enable {
        0 => 1,
        _ => info.max_anisotropy.clamp(1.0, 16.0) as u8,
    };
    let compare = match info.compare_enable {
        0 => None,
        _ => Some(crate::pipelines::compare(info.compare_op)?),
    };
    Ok(SamplerDesc {
        min: filter(info.min_filter)?,
        mag: filter(info.mag_filter)?,
        mip: Some(filter(info.mipmap_mode)?),
        address: [address(info.address_mode_u)?, address(info.address_mode_v)?, address(info.address_mode_w)?],
        border,
        min_lod: info.min_lod,
        max_lod: info.max_lod,
        anisotropy,
        compare,
        normalized: info.unnormalized_coordinates == 0,
    })
}

fn kind(number: i32) -> Option<DescriptorKind> {
    Some(match number {
        0 => DescriptorKind::Sampler,
        1 => DescriptorKind::CombinedImageSampler,
        2 => DescriptorKind::SampledImage,
        3 => DescriptorKind::StorageImage,
        6 => DescriptorKind::UniformBuffer,
        7 => DescriptorKind::StorageBuffer,
        8 => DescriptorKind::UniformBufferDynamic,
        9 => DescriptorKind::StorageBufferDynamic,
        _ => return None,
    })
}

fn bindings(info: &VkDescriptorSetLayoutCreateInfo) -> VkResult<Vec<Binding>> {
    // Flags of the layout and of its bindings are not offered.
    if info.flags != 0 || !info.next.is_empty() {
        return Err(REFUSED);
    }
    info.bindings
        .iter()
        .map(|binding| {
            if !binding.immutable_samplers.is_empty() {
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

pub(crate) fn create<G: Gpu>(driver: &mut CoreDriver<G>, command: &Command) -> VkResult<u64> {
    let handle = match command {
        Command::AllocateMemory(c) => memory(driver.state(c.device)?, &c.allocate_info)?,
        Command::CreateImage(c) => {
            let state = driver.state(c.device)?;
            let image = state.core.create_image(&image_desc(&c.create_info)?).map_err(code)?;
            tag(state.slot, image)
        }
        Command::CreateImageView(c) => {
            let state = driver.state(c.device)?;
            let desc = view_desc(&c.create_info)?;
            let view = state.core.create_view(id(c.create_info.image), &desc).map_err(code)?;
            tag(state.slot, view)
        }
        Command::CreateSampler(c) => {
            let state = driver.state(c.device)?;
            let sampler = state.core.create_sampler(&sampler_desc(&c.create_info)?).map_err(code)?;
            tag(state.slot, sampler)
        }
        Command::CreateShaderModule(c) => {
            let state = driver.state(c.device)?;
            let info = &c.create_info;
            if info.flags != 0 || info.code_size != info.code.len() as u64 * 4 {
                return Err(UNKNOWN);
            }
            let shader = state.core.create_shader(&info.code).map_err(code)?;
            tag(state.slot, shader)
        }
        Command::CreateDescriptorSetLayout(c) => {
            let state = driver.state(c.device)?;
            let layout = state.core.create_set_layout(bindings(&c.create_info)?).map_err(code)?;
            tag(state.slot, layout)
        }
        Command::CreatePipelineLayout(c) => {
            let state = driver.state(c.device)?;
            let info = &c.create_info;
            if info.flags != 0 {
                return Err(REFUSED);
            }
            let sets: Vec<_> = info.set_layouts.iter().map(|&set| id(set)).collect();
            let ends = info.push_constant_ranges.iter().map(|range| range.offset.saturating_add(range.size));
            let layout = state.core.create_pipeline_layout(&sets, ends.max().unwrap_or(0)).map_err(code)?;
            tag(state.slot, layout)
        }
        Command::CreateDescriptorPool(c) => {
            let state = driver.state(c.device)?;
            let info = &c.create_info;
            // Only `FREE_DESCRIPTOR_SET`.
            if info.flags & !1 != 0 || !info.next.is_empty() {
                return Err(REFUSED);
            }
            let sum = info.pool_sizes.iter().fold(0u32, |sum, size| sum.saturating_add(size.descriptor_count));
            let desc = PoolDesc { max_sets: info.max_sets, descriptors: sum };
            let pool = state.core.create_pool(&desc).map_err(code)?;
            let handle = tag(state.slot, pool);
            state.pool_sets.insert(handle, Default::default());
            handle
        }
        Command::CreateFence(c) => {
            let state = driver.state(c.device)?;
            let info = &c.create_info;
            // Only `SIGNALED`, and nothing exported.
            if info.flags & !1 != 0 || !info.next.is_empty() {
                return Err(REFUSED);
            }
            let fence = Arc::new(notvm_vk::sync::Fence::new(info.flags & 1 != 0));
            let fence = state.fences.insert(fence).map_err(code)?;
            tag(state.slot, fence)
        }
        Command::CreateSemaphore(c) => submit::create_semaphore(driver.state(c.device)?, &c.create_info)?,
        Command::CreatePipelineCache(c) => {
            let state = driver.state(c.device)?;
            let cache = state.caches.insert(()).map_err(code)?;
            tag(state.slot, cache)
        }
        // Events, queries, render passes, buffer views and conversions are not offered.
        _ => return Err(REFUSED),
    };
    Ok(handle)
}

/// Frees every set of a pool. Those that the GPU still reads are waited for, within a limit.
fn empty_pool<G: Gpu>(state: &mut State<G>, pool: u64) -> VkResult {
    let sets: Vec<_> = state.pool_sets.get(&pool).ok_or(UNKNOWN)?.iter().map(|&set| id(set)).collect();
    state.core.free_sets(id(pool), &sets).or_else(|_| {
        state.idle(notvm_venus::MAX_WAIT);
        state.core.free_sets(id(pool), &sets).map_err(code)
    })?;
    // Only now: a set the core would not free stays the pool's, for the next reset.
    for set in state.pool_sets.get_mut(&pool).into_iter().flat_map(std::mem::take) {
        state.bad_sets.remove(&set);
    }
    Ok(())
}

pub(crate) fn destroy<G: Gpu>(state: &mut State<G>, kind: Kind, handle: u64) {
    let core = &state.core;
    // What the core no longer knows is gone already.
    let _ = match kind {
        Kind::DeviceMemory => core.free(id(handle)),
        Kind::Image => core.destroy_image(id(handle)),
        Kind::ImageView => core.destroy_view(id(handle)),
        Kind::Sampler => core.destroy_sampler(id(handle)),
        Kind::ShaderModule => core.destroy_shader(id(handle)),
        Kind::DescriptorSetLayout => core.destroy_set_layout(id(handle)),
        Kind::PipelineLayout => core.destroy_pipeline_layout(id(handle)),
        Kind::Pipeline => core.destroy_pipeline(id(handle)),
        Kind::DescriptorPool => {
            let _ = empty_pool(state, handle);
            for set in state.pool_sets.remove(&handle).unwrap_or_default() {
                state.bad_sets.remove(&set);
            }
            state.core.destroy_pool(id(handle))
        }
        Kind::Fence => state.fences.remove(id(handle)).map(drop),
        Kind::Semaphore => state.semaphores.remove(id(handle)).map(drop),
        Kind::PipelineCache => state.caches.remove(id(handle)),
        _ => Ok(()),
    };
}

pub(crate) fn allocate_sets<G: Gpu>(state: &mut State<G>, info: &VkDescriptorSetAllocateInfo) -> VkResult<Vec<u64>> {
    let pool = info.descriptor_pool;
    let ours = state.pool_sets.get_mut(&pool).ok_or(UNKNOWN)?;
    // Variable counts are not offered.
    if !info.next.is_empty() {
        return Err(REFUSED);
    }
    let layouts: Vec<_> = info.set_layouts.iter().map(|&layout| id(layout)).collect();
    let made = state.core.allocate_sets(id(pool), &layouts).map_err(code)?;
    let made: Vec<u64> = made.into_iter().map(|set| tag(state.slot, set)).collect();
    ours.extend(&made);
    Ok(made)
}

/// What a write names; `None` when there is no value for it.
fn values<G: Gpu>(write: &VkWriteDescriptorSet) -> Option<Vec<Value<G>>> {
    let kind = kind(write.descriptor_type)?;
    let count = write.descriptor_count as usize;
    let values: Vec<Value<G>> = match kind {
        DescriptorKind::UniformBuffer
        | DescriptorKind::StorageBuffer
        | DescriptorKind::UniformBufferDynamic
        | DescriptorKind::StorageBufferDynamic => write
            .buffer_info
            .iter()
            .map(|info| {
                // All ones is `VK_WHOLE_SIZE`.
                let size = (info.range != u64::MAX).then_some(info.range);
                Value::Buffer { buffer: id(info.buffer), range: Range { offset: info.offset, size } }
            })
            .collect(),
        _ => write
            .image_info
            .iter()
            .map(|info| match kind {
                DescriptorKind::Sampler => Value::Sampler { sampler: id(info.sampler) },
                DescriptorKind::CombinedImageSampler => {
                    Value::ImageAndSampler { view: id(info.image_view), sampler: id(info.sampler) }
                }
                _ => Value::Image { view: id(info.image_view) },
            })
            .collect(),
    };
    (values.len() == count && write.next.is_empty()).then_some(values)
}

/// Vulkan has no answer here, so a set that was asked to hold what there is no value for is
/// remembered, and binding it fails the command buffer.
fn update<G: Gpu>(state: &mut State<G>, writes: &[VkWriteDescriptorSet], copies: impl Iterator<Item = u64>) {
    let values: Vec<Option<Vec<Value<G>>>> = writes.iter().map(values).collect();
    let good: Vec<_> = writes
        .iter()
        .zip(&values)
        .filter_map(|(write, values)| {
            Some(Write {
                set: id(write.dst_set),
                binding: write.dst_binding,
                element: write.dst_array_element,
                values: values.as_deref()?,
            })
        })
        .collect();
    let written = state.core.write_sets(&good).is_ok();
    for (write, values) in writes.iter().zip(&values) {
        if values.is_none() || !written {
            state.bad_sets.insert(write.dst_set);
        }
    }
    // The core has no copy.
    state.bad_sets.extend(copies);
}

fn requirements(out: &mut VkMemoryRequirements2, of: Requirements) {
    out.memory_requirements.size = of.size;
    out.memory_requirements.alignment = of.align;
    out.memory_requirements.memory_type_bits = 1;
    // No memory of its own is wanted: what is there says so already.
    for next in &mut out.next {
        let VkMemoryRequirements2Next::MemoryDedicatedRequirements(dedicated) = next;
        dedicated.prefers_dedicated_allocation = 0;
        dedicated.requires_dedicated_allocation = 0;
    }
}

fn buffer_requirements<G: Gpu>(state: &State<G>, info: &VkBufferMemoryRequirementsInfo2) -> VkResult<Requirements> {
    state.core.buffer_requirements(id(info.buffer)).map_err(code)
}

/// Every command that is left.
pub(crate) fn answer<G: Gpu>(driver: &mut CoreDriver<G>, command: &Command, reply: &mut Reply) -> VkResult<i32> {
    match command {
        Command::GetBufferMemoryRequirements2(c) => {
            let of = buffer_requirements(driver.state(c.device)?, &c.info)?;
            if let Reply::GetBufferMemoryRequirements2(reply) = reply {
                requirements(&mut reply.memory_requirements, of);
            }
        }
        Command::GetImageMemoryRequirements2(c) => {
            let state = driver.state(c.device)?;
            let of = state.core.image_requirements(id(c.info.image)).map_err(code)?;
            if let Reply::GetImageMemoryRequirements2(reply) = reply {
                requirements(&mut reply.memory_requirements, of);
            }
        }
        Command::BindBufferMemory(c) => {
            let core = &driver.state(c.device)?.core;
            core.bind_buffer(id(c.buffer), id(c.memory), c.memory_offset).map_err(code)?;
        }
        Command::BindBufferMemory2(c) => {
            let core = &driver.state(c.device)?.core;
            for bind in &c.bind_infos {
                core.bind_buffer(id(bind.buffer), id(bind.memory), bind.memory_offset).map_err(code)?;
            }
        }
        Command::BindImageMemory(c) => {
            let core = &driver.state(c.device)?.core;
            core.bind_image(id(c.image), id(c.memory), c.memory_offset).map_err(code)?;
        }
        Command::BindImageMemory2(c) => {
            let core = &driver.state(c.device)?.core;
            for bind in &c.bind_infos {
                // A swapchain's image has no memory of the guest's: no swapchain is offered.
                if !bind.next.is_empty() {
                    return Err(REFUSED);
                }
                core.bind_image(id(bind.image), id(bind.memory), bind.memory_offset).map_err(code)?;
            }
        }
        Command::GetDescriptorSetLayoutSupport(c) => {
            let fits = bindings(&c.create_info).is_ok_and(|bindings| notvm_msl::SetLayout::new(bindings).is_ok());
            if let Reply::GetDescriptorSetLayoutSupport(reply) = reply {
                reply.support.supported = fits.into();
            }
        }
        Command::UpdateDescriptorSets(c) => {
            let copies = c.descriptor_copies.iter().map(|copy| copy.dst_set);
            update(driver.state(c.device)?, &c.descriptor_writes, copies);
        }
        Command::FreeDescriptorSets(c) => {
            let state = driver.state(c.device)?;
            let ours = state.pool_sets.get_mut(&c.descriptor_pool).ok_or(UNKNOWN)?;
            let gone: HashSet<u64> = c.descriptor_sets.iter().copied().filter(|set| ours.contains(set)).collect();
            let ids: Vec<_> = gone.iter().map(|&set| -> Id<_> { id(set) }).collect();
            state.core.free_sets(id(c.descriptor_pool), &ids).map_err(code)?;
            // Forgotten only once the core has freed them.
            for set in &gone {
                ours.remove(set);
                state.bad_sets.remove(set);
            }
        }
        Command::ResetDescriptorPool(c) => empty_pool(driver.state(c.device)?, c.descriptor_pool)?,
        Command::ResetCommandBuffer(c) => {
            let state = driver.state(c.command_buffer)?;
            let recording = state.command_buffers.get_mut(id(c.command_buffer)).map_err(code)?;
            recording.core.reset();
            recording.failed = None;
        }
        Command::ResetCommandPool(c) => {
            let state = driver.state(c.device)?;
            for &buffer in state.command_pools.get(id(c.command_pool)).map_err(code)? {
                let recording = state.command_buffers.get_mut(id(buffer)).map_err(code)?;
                debug_assert_eq!(recording.pool, c.command_pool);
                recording.core.reset();
                recording.failed = None;
            }
        }
        // Nothing is held back, and the memory is coherent.
        Command::TrimCommandPool(_)
        | Command::FlushMappedMemoryRanges(_)
        | Command::InvalidateMappedMemoryRanges(_)
        | Command::MergePipelineCaches(_) => {}
        Command::GetPipelineCacheData(c) => {
            driver.state(c.device)?.caches.get(id(c.pipeline_cache)).map_err(code)?;
            // An empty cache is its header: its length, version 1, the vendor, and no more.
            let mut header = [0u8; 32];
            header[0] = 32;
            header[4] = 1;
            header[8..10].copy_from_slice(&0x106b_u16.to_le_bytes());
            header[16..].copy_from_slice(&crate::physical::CACHE_UUID);
            if let Reply::GetPipelineCacheData(reply) = reply {
                reply.data_size = header.len() as u64;
                reply.data = Some(header.to_vec());
            }
        }
        _ => return Err(REFUSED),
    }
    Ok(SUCCESS)
}
