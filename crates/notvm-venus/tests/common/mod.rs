//! The stream of the whole bench program, as Mesa's driver would send it: from the instance to
//! the copy of the picture. Built twice from one description: once with the guest's ids, and once
//! with what the driver is to see in their places.

// Some commands have every field named, which makes the macro's `..Default::default()` needless.
#![allow(dead_code, clippy::needless_update)]

use notvm_venus::codec::{VkClearValue, Writer};
use notvm_venus::command::GENERATE_REPLY;
use notvm_venus::generated::*;

/// The guest's ids.
pub const INSTANCE: u64 = 0x10;
pub const PHYSICAL: u64 = 0x11;
pub const DEVICE: u64 = 0x12;
pub const QUEUE: u64 = 0x13;
pub const FENCE: u64 = 0x14;
pub const IMAGE: u64 = 0x15;
pub const IMAGE_MEMORY: u64 = 0x16;
pub const VIEW: u64 = 0x17;
pub const SET_LAYOUT: u64 = 0x18;
pub const PIPELINE_LAYOUT: u64 = 0x19;
pub const VERTEX_MODULE: u64 = 0x1a;
pub const FRAGMENT_MODULE: [u64; 2] = [0x1b, 0x1c];
pub const PIPELINE: [u64; 2] = [0x1d, 0x1e];
pub const VERTEX_BUFFER: u64 = 0x1f;
pub const VERTEX_MEMORY: u64 = 0x20;
pub const UNIFORM_BUFFER: u64 = 0x21;
pub const UNIFORM_MEMORY: u64 = 0x22;
pub const DESCRIPTOR_POOL: u64 = 0x23;
pub const DESCRIPTOR_SET: u64 = 0x24;
pub const COMMAND_POOL: u64 = 0x25;
pub const COMMAND_BUFFER: u64 = 0x26;
pub const QUERY_POOL: u64 = 0x27;
pub const READBACK_BUFFER: u64 = 0x28;
pub const READBACK_MEMORY: u64 = 0x29;

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;
const BGRA: i32 = 44;

/// How the description's ids are put into a command.
pub struct Names<'a> {
    /// A handle that names something that exists.
    pub of: &'a dyn Fn(u64) -> u64,
    /// The id a command gives what it makes; a driver is not told it.
    pub new: &'a dyn Fn(u64) -> u64,
}

pub struct Step {
    pub command: Command,
    /// Whether the guest asks for a reply.
    pub reply: bool,
}

fn asks(command: Command) -> Step {
    Step { command, reply: true }
}

fn says(command: Command) -> Step {
    Step { command, reply: false }
}

macro_rules! cmd {
    // Field by field, so that a comma that is or is not there makes no difference.
    ($name:ident { $($field:ident $(: $value:expr)?),* $(,)? }) => {
        Command::$name(Box::new($name { $($field $(: $value)?,)* ..Default::default() }))
    };
}

fn buffer(n: &Names, size: u64, usage: u32, id: u64) -> Step {
    asks(cmd!(CreateBuffer {
        device: (n.of)(DEVICE),
        create_info: VkBufferCreateInfo { size, usage, ..Default::default() },
        buffer: (n.new)(id),
    }))
}

fn memory(n: &Names, size: u64, kind: u32, id: u64) -> Step {
    asks(cmd!(AllocateMemory {
        device: (n.of)(DEVICE),
        allocate_info: VkMemoryAllocateInfo { allocation_size: size, memory_type_index: kind, ..Default::default() },
        memory: (n.new)(id),
    }))
}

fn buffer_with_memory(n: &Names, steps: &mut Vec<Step>, size: u64, usage: u32, ids: (u64, u64)) {
    let (id, backing) = ids;
    steps.push(buffer(n, size, usage, id));
    steps.push(asks(cmd!(GetBufferMemoryRequirements2 {
        device: (n.of)(DEVICE),
        info: VkBufferMemoryRequirementsInfo2 { buffer: (n.of)(id), ..Default::default() },
    })));
    steps.push(memory(n, size, 1, backing));
    steps.push(asks(cmd!(BindBufferMemory2 {
        device: (n.of)(DEVICE),
        bind_info_count: 1,
        bind_infos: vec![VkBindBufferMemoryInfo { buffer: (n.of)(id), memory: (n.of)(backing), ..Default::default() }],
    })));
}

fn module(n: &Names, id: u64, fill: u32) -> Step {
    says(cmd!(CreateShaderModule {
        device: (n.of)(DEVICE),
        create_info: VkShaderModuleCreateInfo {
            code_size: 64,
            code: (0..16).map(|i| fill + i).collect(),
            ..Default::default()
        },
        shader_module: (n.new)(id),
    }))
}

fn stage(n: &Names, stage: u32, module: u64) -> VkPipelineShaderStageCreateInfo {
    VkPipelineShaderStageCreateInfo {
        stage: stage as i32,
        module: (n.of)(module),
        name: Some(b"main".to_vec()),
        ..Default::default()
    }
}

fn pipeline(n: &Names, index: usize) -> Step {
    let info = VkGraphicsPipelineCreateInfo {
        next: vec![VkGraphicsPipelineCreateInfoNext::PipelineRenderingCreateInfo(Box::new(
            VkPipelineRenderingCreateInfo {
                color_attachment_count: 1,
                color_attachment_formats: vec![BGRA],
                ..Default::default()
            },
        ))],
        stage_count: 2,
        stages: vec![stage(n, 1, VERTEX_MODULE), stage(n, 16, FRAGMENT_MODULE[index])],
        vertex_input_state: Some(Box::new(VkPipelineVertexInputStateCreateInfo {
            vertex_binding_description_count: 1,
            vertex_binding_descriptions: vec![VkVertexInputBindingDescription { stride: 16, ..Default::default() }],
            vertex_attribute_description_count: 1,
            vertex_attribute_descriptions: vec![VkVertexInputAttributeDescription {
                format: 109,
                ..Default::default()
            }],
            ..Default::default()
        })),
        input_assembly_state: Some(Box::new(VkPipelineInputAssemblyStateCreateInfo {
            topology: 3,
            ..Default::default()
        })),
        viewport_state: Some(Box::new(VkPipelineViewportStateCreateInfo {
            viewport_count: 1,
            viewports: vec![VkViewport {
                width: WIDTH as f32,
                height: HEIGHT as f32,
                max_depth: 1.0,
                ..Default::default()
            }],
            scissor_count: 1,
            scissors: vec![VkRect2D { extent: VkExtent2D { width: WIDTH, height: HEIGHT }, ..Default::default() }],
            ..Default::default()
        })),
        rasterization_state: Some(Box::new(VkPipelineRasterizationStateCreateInfo {
            line_width: 1.0,
            ..Default::default()
        })),
        multisample_state: Some(Box::new(VkPipelineMultisampleStateCreateInfo {
            rasterization_samples: 1,
            sample_mask: Vec::new(),
            ..Default::default()
        })),
        color_blend_state: Some(Box::new(VkPipelineColorBlendStateCreateInfo {
            attachment_count: 1,
            attachments: vec![VkPipelineColorBlendAttachmentState {
                color_write_mask: if index == 0 { 15 } else { 7 },
                ..Default::default()
            }],
            blend_constants: vec![0.0; 4],
            ..Default::default()
        })),
        layout: (n.of)(PIPELINE_LAYOUT),
        ..Default::default()
    };
    asks(cmd!(CreateGraphicsPipelines {
        device: (n.of)(DEVICE),
        create_info_count: 1,
        create_infos: vec![info],
        pipelines: vec![(n.new)(PIPELINE[index])],
    }))
}

fn barrier(n: &Names) -> Step {
    says(cmd!(CmdPipelineBarrier {
        command_buffer: (n.of)(COMMAND_BUFFER),
        src_stage_mask: 0x400,
        dst_stage_mask: 0x400,
        memory_barrier_count: 1,
        memory_barriers: vec![VkMemoryBarrier { src_access_mask: 0x100, dst_access_mask: 0x80, ..Default::default() }],
    }))
}

fn begin(n: &Names) -> Step {
    asks(cmd!(BeginCommandBuffer {
        command_buffer: (n.of)(COMMAND_BUFFER),
        begin_info: VkCommandBufferBeginInfo { flags: 1, ..Default::default() },
    }))
}

fn submit(n: &Names) -> Step {
    asks(cmd!(QueueSubmit {
        queue: (n.of)(QUEUE),
        submit_count: 1,
        submits: vec![VkSubmitInfo {
            command_buffer_count: 1,
            command_buffers: vec![(n.of)(COMMAND_BUFFER)],
            ..Default::default()
        }],
        fence: (n.of)(FENCE),
    }))
}

fn wait(n: &Names) -> [Step; 3] {
    let device = (n.of)(DEVICE);
    let fences = vec![(n.of)(FENCE)];
    [
        asks(cmd!(GetFenceStatus { device, fence: (n.of)(FENCE) })),
        asks(cmd!(WaitForFences { device, fence_count: 1, fences: fences.clone(), wait_all: 1, timeout: u64::MAX })),
        says(cmd!(ResetFences { device, fence_count: 1, fences })),
    ]
}

/// The frame the bench records: `draws` heavy draws.
fn frame(n: &Names, steps: &mut Vec<Step>, draws: u64) {
    let c = (n.of)(COMMAND_BUFFER);
    steps.push(begin(n));
    steps.push(says(cmd!(CmdResetQueryPool { command_buffer: c, query_pool: (n.of)(QUERY_POOL), query_count: 2 })));
    steps.push(says(cmd!(CmdWriteTimestamp { command_buffer: c, pipeline_stage: 1, query_pool: (n.of)(QUERY_POOL) })));
    let bind_pipeline = |i: usize| says(cmd!(CmdBindPipeline { command_buffer: c, pipeline: (n.of)(PIPELINE[i]) }));
    let vertices = |offset: u64| {
        says(cmd!(CmdBindVertexBuffers {
            command_buffer: c,
            binding_count: 1,
            buffers: vec![(n.of)(VERTEX_BUFFER)],
            offsets: vec![offset],
        }))
    };
    let sets = |offset: u32| {
        says(cmd!(CmdBindDescriptorSets {
            command_buffer: c,
            layout: (n.of)(PIPELINE_LAYOUT),
            descriptor_set_count: 1,
            descriptor_sets: vec![(n.of)(DESCRIPTOR_SET)],
            dynamic_offset_count: 1,
            dynamic_offsets: vec![offset],
        }))
    };
    let push = |x: u8| {
        says(cmd!(CmdPushConstants {
            command_buffer: c,
            layout: (n.of)(PIPELINE_LAYOUT),
            stage_flags: 1,
            size: 64,
            values: vec![x; 64],
        }))
    };
    steps.extend([bind_pipeline(0), vertices(0), sets(0), push(0)]);
    steps.push(says(cmd!(CmdBeginRendering {
        command_buffer: c,
        rendering_info: VkRenderingInfo {
            render_area: VkRect2D { extent: VkExtent2D { width: WIDTH, height: HEIGHT }, ..Default::default() },
            layer_count: 1,
            color_attachment_count: 1,
            color_attachments: vec![VkRenderingAttachmentInfo {
                image_view: (n.of)(VIEW),
                image_layout: 1,
                load_op: 1,
                clear_value: VkClearValue::default(),
                ..Default::default()
            }],
            ..Default::default()
        },
    })));
    for i in 0..draws {
        if i % 10 == 0 {
            steps.push(bind_pipeline((i / 10 % 2) as usize));
        }
        steps.extend([vertices((i & 15) * 48), sets((i & 255) as u32 * 256), push(i as u8)]);
        steps.push(says(cmd!(CmdDraw { command_buffer: c, vertex_count: 3, instance_count: 1 })));
    }
    steps.push(says(cmd!(CmdEndRendering { command_buffer: c })));
    steps.push(barrier(n));
    steps.push(says(cmd!(CmdWriteTimestamp {
        command_buffer: c,
        pipeline_stage: 0x2000,
        query_pool: (n.of)(QUERY_POOL),
        query: 1,
    })));
    steps.push(asks(cmd!(EndCommandBuffer { command_buffer: c })));
}

/// Everything, in order.
pub fn bench(n: &Names, draws: u64) -> Vec<Step> {
    let device = (n.of)(DEVICE);
    let mut steps = vec![
        asks(cmd!(EnumerateInstanceVersion {})),
        asks(cmd!(CreateInstance {
            create_info: VkInstanceCreateInfo {
                flags: 1,
                application_info: Some(Box::new(VkApplicationInfo {
                    application_name: Some(b"g0bench".to_vec()),
                    api_version: (1 << 22) | (3 << 12),
                    ..Default::default()
                })),
                enabled_extension_count: 1,
                enabled_extension_names: vec![b"VK_KHR_portability_enumeration".to_vec()],
                ..Default::default()
            },
            instance: (n.new)(INSTANCE),
        })),
    ];
    let physical = (n.of)(PHYSICAL);
    let instance = (n.of)(INSTANCE);
    steps.push(asks(cmd!(EnumeratePhysicalDevices { instance })));
    steps.push(asks(cmd!(EnumeratePhysicalDevices {
        instance,
        physical_device_count: 1,
        physical_devices: Some(1),
        physical_devices_ids: vec![PHYSICAL],
    })));
    steps.push(asks(cmd!(EnumerateDeviceExtensionProperties { physical_device: physical })));
    steps.push(asks(cmd!(GetPhysicalDeviceProperties2 {
        physical_device: physical,
        properties: VkPhysicalDeviceProperties2 {
            next: vec![VkPhysicalDeviceProperties2Next::PhysicalDeviceVulkan11Properties(Box::default())],
            ..Default::default()
        },
    })));
    steps.push(asks(cmd!(GetPhysicalDeviceFeatures2 {
        physical_device: physical,
        features: VkPhysicalDeviceFeatures2 {
            next: vec![VkPhysicalDeviceFeatures2Next::PhysicalDeviceVulkan13Features(Box::default())],
            ..Default::default()
        },
    })));
    steps.push(asks(cmd!(GetPhysicalDeviceQueueFamilyProperties2 {
        physical_device: physical,
        queue_family_property_count: 1,
        queue_family_properties: Some(1),
        queue_family_properties_asked: vec![VkQueueFamilyProperties2::default()],
    })));
    steps.push(asks(cmd!(GetPhysicalDeviceMemoryProperties2 { physical_device: physical })));
    steps.push(asks(cmd!(CreateDevice {
        physical_device: physical,
        create_info: VkDeviceCreateInfo {
            next: vec![VkDeviceCreateInfoNext::PhysicalDeviceVulkan13Features(Box::new(
                VkPhysicalDeviceVulkan13Features { dynamic_rendering: 1, ..Default::default() },
            ))],
            queue_create_info_count: 1,
            queue_create_infos: vec![VkDeviceQueueCreateInfo {
                queue_count: 1,
                queue_priorities: vec![1.0],
                ..Default::default()
            }],
            ..Default::default()
        },
        device: (n.new)(DEVICE),
    })));
    steps.push(says(cmd!(GetDeviceQueue2 { device, queue: QUEUE })));
    steps.push(asks(cmd!(CreateFence { device, fence: (n.new)(FENCE) })));
    steps.push(asks(cmd!(CreateImage {
        device,
        create_info: VkImageCreateInfo {
            image_type: 1,
            format: BGRA,
            extent: VkExtent3D { width: WIDTH, height: HEIGHT, depth: 1 },
            mip_levels: 1,
            array_layers: 1,
            samples: 1,
            usage: 0x11,
            ..Default::default()
        },
        image: (n.new)(IMAGE),
    })));
    steps.push(asks(cmd!(GetImageMemoryRequirements2 {
        device,
        info: VkImageMemoryRequirementsInfo2 { image: (n.of)(IMAGE), ..Default::default() },
    })));
    steps.push(memory(n, 4 << 20, 0, IMAGE_MEMORY));
    steps.push(asks(cmd!(BindImageMemory2 {
        device,
        bind_info_count: 1,
        bind_infos: vec![VkBindImageMemoryInfo {
            image: (n.of)(IMAGE),
            memory: (n.of)(IMAGE_MEMORY),
            ..Default::default()
        }],
    })));
    steps.push(asks(cmd!(CreateImageView {
        device,
        create_info: VkImageViewCreateInfo {
            image: (n.of)(IMAGE),
            view_type: 1,
            format: BGRA,
            subresource_range: VkImageSubresourceRange {
                aspect_mask: 1,
                level_count: 1,
                layer_count: 1,
                ..Default::default()
            },
            ..Default::default()
        },
        view: (n.new)(VIEW),
    })));
    steps.push(says(cmd!(CreateDescriptorSetLayout {
        device,
        create_info: VkDescriptorSetLayoutCreateInfo {
            binding_count: 1,
            bindings: vec![VkDescriptorSetLayoutBinding {
                descriptor_type: 8,
                descriptor_count: 1,
                stage_flags: 1,
                ..Default::default()
            }],
            ..Default::default()
        },
        set_layout: (n.new)(SET_LAYOUT),
    })));
    steps.push(says(cmd!(CreatePipelineLayout {
        device,
        create_info: VkPipelineLayoutCreateInfo {
            set_layout_count: 1,
            set_layouts: vec![(n.of)(SET_LAYOUT)],
            push_constant_range_count: 1,
            push_constant_ranges: vec![VkPushConstantRange { stage_flags: 1, offset: 0, size: 64 }],
            ..Default::default()
        },
        pipeline_layout: (n.new)(PIPELINE_LAYOUT),
    })));
    steps.push(module(n, VERTEX_MODULE, 100));
    for (index, fragment) in FRAGMENT_MODULE.into_iter().enumerate() {
        steps.push(module(n, fragment, 200 + index as u32 * 100));
        steps.push(pipeline(n, index));
    }
    buffer_with_memory(n, &mut steps, 65536, 0x80, (VERTEX_BUFFER, VERTEX_MEMORY));
    buffer_with_memory(n, &mut steps, 131072, 0x10, (UNIFORM_BUFFER, UNIFORM_MEMORY));
    steps.push(says(cmd!(CreateDescriptorPool {
        device,
        create_info: VkDescriptorPoolCreateInfo {
            max_sets: 1,
            pool_size_count: 1,
            pool_sizes: vec![VkDescriptorPoolSize { r#type: 8, descriptor_count: 1 }],
            ..Default::default()
        },
        descriptor_pool: (n.new)(DESCRIPTOR_POOL),
    })));
    steps.push(asks(cmd!(AllocateDescriptorSets {
        device,
        allocate_info: VkDescriptorSetAllocateInfo {
            descriptor_pool: (n.of)(DESCRIPTOR_POOL),
            descriptor_set_count: 1,
            set_layouts: vec![(n.of)(SET_LAYOUT)],
            ..Default::default()
        },
        descriptor_sets: vec![(n.new)(DESCRIPTOR_SET)],
    })));
    steps.push(says(cmd!(UpdateDescriptorSets {
        device,
        descriptor_write_count: 1,
        descriptor_writes: vec![VkWriteDescriptorSet {
            dst_set: (n.of)(DESCRIPTOR_SET),
            descriptor_count: 1,
            descriptor_type: 8,
            buffer_info: vec![VkDescriptorBufferInfo { buffer: (n.of)(UNIFORM_BUFFER), offset: 0, range: 16 }],
            ..Default::default()
        }],
    })));
    steps.push(asks(cmd!(CreateCommandPool {
        device,
        create_info: VkCommandPoolCreateInfo { flags: 2, ..Default::default() },
        command_pool: (n.new)(COMMAND_POOL),
    })));
    steps.push(asks(cmd!(AllocateCommandBuffers {
        device,
        allocate_info: VkCommandBufferAllocateInfo {
            command_pool: (n.of)(COMMAND_POOL),
            command_buffer_count: 1,
            ..Default::default()
        },
        command_buffers: vec![(n.new)(COMMAND_BUFFER)],
    })));
    steps.push(asks(cmd!(CreateQueryPool {
        device,
        create_info: VkQueryPoolCreateInfo { query_type: 2, query_count: 2, ..Default::default() },
        query_pool: (n.new)(QUERY_POOL),
    })));
    frame(n, &mut steps, draws);
    steps.push(submit(n));
    steps.extend(wait(n));
    steps.push(asks(cmd!(GetQueryPoolResults {
        device,
        query_pool: (n.of)(QUERY_POOL),
        query_count: 2,
        data_size: 16,
        data: Some(16),
        stride: 8,
        flags: 3,
    })));
    // The picture: a buffer for it, the frame once more, and the copy.
    buffer_with_memory(n, &mut steps, u64::from(WIDTH * HEIGHT * 4), 0x2, (READBACK_BUFFER, READBACK_MEMORY));
    frame(n, &mut steps, draws);
    steps.push(submit(n));
    steps.extend(wait(n));
    steps.push(begin(n));
    steps.push(says(cmd!(CmdCopyImageToBuffer {
        command_buffer: (n.of)(COMMAND_BUFFER),
        src_image: (n.of)(IMAGE),
        src_image_layout: 1,
        dst_buffer: (n.of)(READBACK_BUFFER),
        region_count: 1,
        regions: vec![VkBufferImageCopy {
            image_subresource: VkImageSubresourceLayers { aspect_mask: 1, layer_count: 1, ..Default::default() },
            image_extent: VkExtent3D { width: WIDTH, height: HEIGHT, depth: 1 },
            ..Default::default()
        }],
    })));
    steps.push(asks(cmd!(EndCommandBuffer { command_buffer: (n.of)(COMMAND_BUFFER) })));
    steps.push(submit(n));
    steps.extend(wait(n));
    steps
}

/// The bytes a guest writes for these steps.
pub fn encode(steps: &[Step]) -> Vec<u8> {
    let mut w = Writer::default();
    for step in steps {
        w.u32(step.command.number());
        w.u32(if step.reply { GENERATE_REPLY } else { 0 });
        step.command.write(&mut w);
    }
    w.bytes
}

pub fn guest_names() -> Names<'static> {
    Names { of: &|id| id, new: &|id| id }
}

pub const SEMAPHORE: u64 = 0x2a;

/// Structures with chains that the bench has none of, for the comparison with another decoder.
pub fn chained() -> Vec<Step> {
    let allocate = cmd!(AllocateMemory {
        device: DEVICE,
        allocate_info: VkMemoryAllocateInfo {
            next: vec![
                VkMemoryAllocateInfoNext::MemoryDedicatedAllocateInfo(Box::new(VkMemoryDedicatedAllocateInfo {
                    image: IMAGE,
                    buffer: 0,
                })),
                VkMemoryAllocateInfoNext::ImportMemoryResourceInfoMESA(Box::new(VkImportMemoryResourceInfoMESA {
                    resource_id: 7,
                })),
            ],
            allocation_size: 0x40_0000,
            memory_type_index: 1,
        },
        memory: IMAGE_MEMORY,
    });
    let semaphore = cmd!(CreateSemaphore {
        device: DEVICE,
        create_info: VkSemaphoreCreateInfo {
            next: vec![VkSemaphoreCreateInfoNext::SemaphoreTypeCreateInfo(Box::new(VkSemaphoreTypeCreateInfo {
                semaphore_type: 1,
                initial_value: 5,
            }))],
            ..Default::default()
        },
        semaphore: SEMAPHORE,
    });
    let submit = cmd!(QueueSubmit {
        queue: QUEUE,
        submit_count: 1,
        submits: vec![VkSubmitInfo {
            next: vec![VkSubmitInfoNext::TimelineSemaphoreSubmitInfo(Box::new(VkTimelineSemaphoreSubmitInfo {
                signal_semaphore_value_count: 1,
                signal_semaphore_values: vec![6],
                ..Default::default()
            }))],
            command_buffer_count: 1,
            command_buffers: vec![COMMAND_BUFFER],
            signal_semaphore_count: 1,
            signal_semaphores: vec![SEMAPHORE],
            ..Default::default()
        }],
        fence: FENCE,
    });
    let barrier = cmd!(CmdPipelineBarrier {
        command_buffer: COMMAND_BUFFER,
        src_stage_mask: 0x400,
        dst_stage_mask: 0x1000,
        image_memory_barrier_count: 1,
        image_memory_barriers: vec![VkImageMemoryBarrier {
            src_access_mask: 0x100,
            dst_access_mask: 0x800,
            old_layout: 2,
            new_layout: 1,
            src_queue_family_index: u32::MAX,
            dst_queue_family_index: u32::MAX,
            image: IMAGE,
            subresource_range: VkImageSubresourceRange {
                aspect_mask: 1,
                level_count: 1,
                layer_count: 1,
                ..Default::default()
            },
            ..Default::default()
        }],
    });
    // Outputs with arrays whose length word comes after the count: Mesa asks both ways.
    let properties = cmd!(GetPhysicalDeviceProperties2 {
        physical_device: PHYSICAL,
        properties: VkPhysicalDeviceProperties2 {
            next: vec![VkPhysicalDeviceProperties2Next::PhysicalDeviceVulkan14Properties(Box::new(
                VkPhysicalDeviceVulkan14Properties {
                    copy_src_layout_count: 2,
                    copy_src_layouts: vec![0; 2],
                    copy_dst_layout_count: 1,
                    copy_dst_layouts: vec![0; 1],
                    ..Default::default()
                },
            ))],
            ..Default::default()
        },
    });
    let modifiers = |count, filled: usize| {
        cmd!(GetPhysicalDeviceFormatProperties2 {
            physical_device: PHYSICAL,
            format: 37,
            format_properties: VkFormatProperties2 {
                next: vec![VkFormatProperties2Next::DrmFormatModifierPropertiesListEXT(Box::new(
                    VkDrmFormatModifierPropertiesListEXT {
                        drm_format_modifier_count: count,
                        drm_format_modifier_properties: vec![Default::default(); filled],
                    },
                ))],
                ..Default::default()
            },
        })
    };
    vec![
        asks(allocate),
        asks(semaphore),
        asks(submit),
        says(barrier),
        asks(properties),
        asks(modifiers(0, 0)),
        asks(modifiers(2, 2)),
    ]
}
