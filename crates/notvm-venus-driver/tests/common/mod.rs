//! The bench program's frames as a guest writes them: the scene of `tools/vkbench/src/scene.rs`
//! with its real shaders, and a guest that submits the bytes and reads the replies.
//!
//! The stream is that of `crates/notvm-venus/tests/common/mod.rs` without the queries, which the
//! core has none of, and with the one type of memory that this driver lists.

// Some commands have every field named, and not every target uses all of this.
#![allow(dead_code, clippy::needless_update)]

use std::sync::Arc;

use notvm_mtl::Gpu;
use notvm_venus::codec::{VkClearColorValue, VkClearValue, Writer};
use notvm_venus::command::{Range, GENERATE_REPLY};
use notvm_venus::encode::Stream;
use notvm_venus::generated::*;
use notvm_venus::memory::{Plain, Resources, SharedMemory};
use notvm_venus::wire::Reader;
use notvm_venus::Context;
use notvm_venus_driver::CoreDriver;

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
pub const READBACK_BUFFER: u64 = 0x28;
pub const READBACK_MEMORY: u64 = 0x29;

pub const WIDTH: u32 = 1280;
pub const HEIGHT: u32 = 720;
pub const PICTURE: u64 = WIDTH as u64 * HEIGHT as u64 * 4;
const BGRA: i32 = 44;
/// What the driver says of uniform offsets, and at least 16, as the bench takes it.
const STRIDE: u32 = 16;

const SHADERS: [&[u8]; 3] = [
    include_bytes!("../../../../tools/vkbench/shaders/bench.vert.spv"),
    include_bytes!("../../../../tools/vkbench/shaders/bench.frag.spv"),
    include_bytes!("../../../../tools/vkbench/shaders/half.frag.spv"),
];
const MATRIX: [f32; 16] = [0.1, 0.0, 0.0, 0.0, 0.0, 0.1, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

/// The hash of `tools/vkbench/src/report.rs`.
pub fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(1_469_598_103_934_665_603, |h, &b| (h ^ u64::from(b)).wrapping_mul(1_099_511_628_211))
}

/// A frame of the bench.
#[derive(Clone, Copy, Debug)]
pub enum Row {
    Triangle,
    Draws(u32),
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

fn buffer_with_memory(steps: &mut Vec<Step>, size: u64, usage: u32, id: u64, backing: u64) {
    steps.push(asks(cmd!(CreateBuffer {
        device: DEVICE,
        create_info: VkBufferCreateInfo { size, usage, ..Default::default() },
        buffer: id,
    })));
    steps.push(asks(cmd!(GetBufferMemoryRequirements2 {
        device: DEVICE,
        info: VkBufferMemoryRequirementsInfo2 { buffer: id, ..Default::default() },
    })));
    steps.push(asks(cmd!(AllocateMemory {
        device: DEVICE,
        allocate_info: VkMemoryAllocateInfo { allocation_size: size, ..Default::default() },
        memory: backing,
    })));
    steps.push(asks(cmd!(BindBufferMemory2 {
        device: DEVICE,
        bind_info_count: 1,
        bind_infos: vec![VkBindBufferMemoryInfo { buffer: id, memory: backing, ..Default::default() }],
    })));
}

fn module(id: u64, code: &[u8]) -> Step {
    let words: Vec<u32> =
        code.chunks_exact(4).map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]])).collect();
    asks(cmd!(CreateShaderModule {
        device: DEVICE,
        create_info: VkShaderModuleCreateInfo {
            code_size: code.len() as u64,
            code: words,
            ..Default::default()
        },
        shader_module: id,
    }))
}

fn stage(stage: i32, module: u64) -> VkPipelineShaderStageCreateInfo {
    VkPipelineShaderStageCreateInfo { stage, module, name: Some(b"main".to_vec()), ..Default::default() }
}

fn pipeline(index: usize) -> Step {
    let info = VkGraphicsPipelineCreateInfo {
        next: vec![VkGraphicsPipelineCreateInfoNext::PipelineRenderingCreateInfo(Box::new(
            VkPipelineRenderingCreateInfo {
                color_attachment_count: 1,
                color_attachment_formats: vec![BGRA],
                ..Default::default()
            },
        ))],
        stage_count: 2,
        stages: vec![stage(1, VERTEX_MODULE), stage(16, FRAGMENT_MODULE[index])],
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
        layout: PIPELINE_LAYOUT,
        ..Default::default()
    };
    asks(cmd!(CreateGraphicsPipelines {
        device: DEVICE,
        create_info_count: 1,
        create_infos: vec![info],
        pipelines: vec![PIPELINE[index]],
    }))
}

fn begin() -> Step {
    asks(cmd!(BeginCommandBuffer {
        command_buffer: COMMAND_BUFFER,
        begin_info: VkCommandBufferBeginInfo { flags: 1, ..Default::default() },
    }))
}

fn end() -> Step {
    asks(cmd!(EndCommandBuffer { command_buffer: COMMAND_BUFFER }))
}

/// From the instance to the command buffer: everything that is made once.
pub fn setup() -> Vec<Step> {
    let mut steps = vec![
        asks(cmd!(EnumerateInstanceVersion {})),
        asks(cmd!(CreateInstance {
            create_info: VkInstanceCreateInfo {
                flags: 1,
                enabled_extension_count: 1,
                enabled_extension_names: vec![b"VK_KHR_portability_enumeration".to_vec()],
                ..Default::default()
            },
            instance: INSTANCE,
        })),
        asks(cmd!(EnumeratePhysicalDevices {
            instance: INSTANCE,
            physical_device_count: 1,
            physical_devices: Some(1),
            physical_devices_ids: vec![PHYSICAL],
        })),
        asks(cmd!(EnumerateDeviceExtensionProperties { physical_device: PHYSICAL })),
        asks(cmd!(GetPhysicalDeviceProperties2 {
            physical_device: PHYSICAL,
            properties: VkPhysicalDeviceProperties2 {
                next: vec![VkPhysicalDeviceProperties2Next::PhysicalDeviceVulkan11Properties(Box::default())],
                ..Default::default()
            },
        })),
        asks(cmd!(GetPhysicalDeviceFeatures2 {
            physical_device: PHYSICAL,
            features: VkPhysicalDeviceFeatures2 {
                next: vec![VkPhysicalDeviceFeatures2Next::PhysicalDeviceVulkan13Features(Box::default())],
                ..Default::default()
            },
        })),
        asks(cmd!(GetPhysicalDeviceQueueFamilyProperties2 {
            physical_device: PHYSICAL,
            queue_family_property_count: 1,
            queue_family_properties: Some(1),
            queue_family_properties_asked: vec![VkQueueFamilyProperties2::default()],
        })),
        asks(cmd!(GetPhysicalDeviceMemoryProperties2 { physical_device: PHYSICAL })),
        asks(cmd!(CreateDevice {
            physical_device: PHYSICAL,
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
            device: DEVICE,
        })),
        says(cmd!(GetDeviceQueue2 { device: DEVICE, queue: QUEUE })),
        asks(cmd!(CreateFence { device: DEVICE, fence: FENCE })),
        asks(cmd!(CreateImage {
            device: DEVICE,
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
            image: IMAGE,
        })),
        asks(cmd!(GetImageMemoryRequirements2 {
            device: DEVICE,
            info: VkImageMemoryRequirementsInfo2 { image: IMAGE, ..Default::default() },
        })),
        asks(cmd!(AllocateMemory {
            device: DEVICE,
            allocate_info: VkMemoryAllocateInfo { allocation_size: 8 << 20, ..Default::default() },
            memory: IMAGE_MEMORY,
        })),
        asks(cmd!(BindImageMemory2 {
            device: DEVICE,
            bind_info_count: 1,
            bind_infos: vec![VkBindImageMemoryInfo { image: IMAGE, memory: IMAGE_MEMORY, ..Default::default() }],
        })),
        asks(cmd!(CreateImageView {
            device: DEVICE,
            create_info: VkImageViewCreateInfo {
                image: IMAGE,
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
            view: VIEW,
        })),
        asks(cmd!(CreateDescriptorSetLayout {
            device: DEVICE,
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
            set_layout: SET_LAYOUT,
        })),
        asks(cmd!(CreatePipelineLayout {
            device: DEVICE,
            create_info: VkPipelineLayoutCreateInfo {
                set_layout_count: 1,
                set_layouts: vec![SET_LAYOUT],
                push_constant_range_count: 1,
                push_constant_ranges: vec![VkPushConstantRange { stage_flags: 1, offset: 0, size: 64 }],
                ..Default::default()
            },
            pipeline_layout: PIPELINE_LAYOUT,
        })),
        module(VERTEX_MODULE, SHADERS[0]),
    ];
    for (index, fragment) in FRAGMENT_MODULE.into_iter().enumerate() {
        steps.push(module(fragment, SHADERS[index + 1]));
        steps.push(pipeline(index));
    }
    buffer_with_memory(&mut steps, 65536, 0x80, VERTEX_BUFFER, VERTEX_MEMORY);
    buffer_with_memory(&mut steps, 131_072, 0x10, UNIFORM_BUFFER, UNIFORM_MEMORY);
    buffer_with_memory(&mut steps, PICTURE, 0x2, READBACK_BUFFER, READBACK_MEMORY);
    steps.push(asks(cmd!(CreateDescriptorPool {
        device: DEVICE,
        create_info: VkDescriptorPoolCreateInfo {
            max_sets: 1,
            pool_size_count: 1,
            pool_sizes: vec![VkDescriptorPoolSize { r#type: 8, descriptor_count: 1 }],
            ..Default::default()
        },
        descriptor_pool: DESCRIPTOR_POOL,
    })));
    steps.push(asks(cmd!(AllocateDescriptorSets {
        device: DEVICE,
        allocate_info: VkDescriptorSetAllocateInfo {
            descriptor_pool: DESCRIPTOR_POOL,
            descriptor_set_count: 1,
            set_layouts: vec![SET_LAYOUT],
            ..Default::default()
        },
        descriptor_sets: vec![DESCRIPTOR_SET],
    })));
    steps.push(says(cmd!(UpdateDescriptorSets {
        device: DEVICE,
        descriptor_write_count: 1,
        descriptor_writes: vec![VkWriteDescriptorSet {
            dst_set: DESCRIPTOR_SET,
            descriptor_count: 1,
            descriptor_type: 8,
            buffer_info: vec![VkDescriptorBufferInfo { buffer: UNIFORM_BUFFER, offset: 0, range: 16 }],
            ..Default::default()
        }],
    })));
    steps.push(asks(cmd!(CreateCommandPool {
        device: DEVICE,
        create_info: VkCommandPoolCreateInfo { flags: 2, ..Default::default() },
        command_pool: COMMAND_POOL,
    })));
    steps.push(asks(cmd!(AllocateCommandBuffers {
        device: DEVICE,
        allocate_info: VkCommandBufferAllocateInfo {
            command_pool: COMMAND_POOL,
            command_buffer_count: 1,
            ..Default::default()
        },
        command_buffers: vec![COMMAND_BUFFER],
    })));
    steps
}

/// The command buffer of a row, from its beginning to its end.
pub fn frame(row: Row) -> Vec<Step> {
    let c = COMMAND_BUFFER;
    let pipeline = |i: usize| says(cmd!(CmdBindPipeline { command_buffer: c, pipeline: PIPELINE[i] }));
    let vertices = |offset: u64| {
        says(cmd!(CmdBindVertexBuffers {
            command_buffer: c,
            binding_count: 1,
            buffers: vec![VERTEX_BUFFER],
            offsets: vec![offset],
        }))
    };
    let set = |offset: u32| {
        says(cmd!(CmdBindDescriptorSets {
            command_buffer: c,
            layout: PIPELINE_LAYOUT,
            descriptor_set_count: 1,
            descriptor_sets: vec![DESCRIPTOR_SET],
            dynamic_offset_count: 1,
            dynamic_offsets: vec![offset],
        }))
    };
    let push = |matrix: &[f32; 16]| {
        says(cmd!(CmdPushConstants {
            command_buffer: c,
            layout: PIPELINE_LAYOUT,
            stage_flags: 1,
            size: 64,
            values: matrix.iter().flat_map(|float| float.to_le_bytes()).collect(),
        }))
    };
    let mut matrix = MATRIX;
    let (draws, changing) = match row {
        Row::Triangle => (1, false),
        Row::Draws(draws) => (draws, true),
    };
    let mut steps = vec![begin(), pipeline(0), vertices(0), set(0), push(&matrix)];
    steps.push(says(cmd!(CmdBeginRendering {
        command_buffer: c,
        rendering_info: VkRenderingInfo {
            render_area: VkRect2D { extent: VkExtent2D { width: WIDTH, height: HEIGHT }, ..Default::default() },
            layer_count: 1,
            color_attachment_count: 1,
            color_attachments: vec![VkRenderingAttachmentInfo {
                image_view: VIEW,
                image_layout: 1,
                load_op: 1,
                clear_value: VkClearValue::Color(VkClearColorValue::Float32([0.0; 4])),
                ..Default::default()
            }],
            ..Default::default()
        },
    })));
    for i in 0..draws {
        if changing {
            if i % 10 == 0 {
                steps.push(pipeline((i / 10 & 1) as usize));
            }
            matrix[12] = i as f32 * 1e-4;
            steps.extend([vertices(u64::from(i & 15) * 48), set((i & 255) * STRIDE), push(&matrix)]);
        }
        steps.push(says(cmd!(CmdDraw { command_buffer: c, vertex_count: 3, instance_count: 1 })));
    }
    steps.push(says(cmd!(CmdEndRendering { command_buffer: c })));
    steps.push(end());
    steps
}

/// The copy of the picture into its buffer.
pub fn copy() -> Vec<Step> {
    vec![
        begin(),
        says(cmd!(CmdCopyImageToBuffer {
            command_buffer: COMMAND_BUFFER,
            src_image: IMAGE,
            src_image_layout: 1,
            dst_buffer: READBACK_BUFFER,
            region_count: 1,
            regions: vec![VkBufferImageCopy {
                image_subresource: VkImageSubresourceLayers { aspect_mask: 1, layer_count: 1, ..Default::default() },
                image_extent: VkExtent3D { width: WIDTH, height: HEIGHT, depth: 1 },
                ..Default::default()
            }],
        })),
        end(),
    ]
}

pub fn submit() -> Step {
    asks(cmd!(QueueSubmit {
        queue: QUEUE,
        submit_count: 1,
        submits: vec![VkSubmitInfo {
            command_buffer_count: 1,
            command_buffers: vec![COMMAND_BUFFER],
            ..Default::default()
        }],
        fence: FENCE,
    }))
}

fn wait() -> Step {
    asks(cmd!(WaitForFences { device: DEVICE, fence_count: 1, fences: vec![FENCE], wait_all: 1, timeout: u64::MAX }))
}

fn reset() -> Step {
    asks(cmd!(ResetFences { device: DEVICE, fence_count: 1, fences: vec![FENCE] }))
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

/// The reply stream of the guest.
pub const REPLIES: usize = 64 << 10;

pub struct One(pub Arc<Plain>);

impl Resources for One {
    fn get(&self, resource: u32) -> Option<Arc<dyn SharedMemory>> {
        (resource == 1).then(|| self.0.clone() as Arc<dyn SharedMemory>)
    }
}

/// Points the replies at the start of their resource again.
pub fn rewind() -> Vec<u8> {
    let mut stream = Stream::new();
    stream.set_reply_stream(Range { resource: 1, offset: 0, size: REPLIES as u64 });
    stream.bytes
}

/// A guest with its context on the driver.
pub struct Guest<G: Gpu + 'static> {
    pub context: Context<CoreDriver<G>, One>,
    replies: Arc<Plain>,
}

impl<G: Gpu + 'static> Guest<G> {
    pub fn new(driver: CoreDriver<G>) -> Self {
        let replies = Arc::new(Plain::new(REPLIES));
        Self { context: Context::new(driver, One(replies.clone())), replies }
    }

    /// Submits the steps and gives the results of those that asked for a reply.
    pub fn run(&mut self, steps: &[Step]) -> Vec<i32> {
        self.context.submit(&rewind()).expect("a reply stream");
        self.context.submit(&encode(steps)).expect("a stream that is in order");
        let mut written = vec![0; REPLIES];
        self.replies.read(0, &mut written).expect("replies");
        let mut r = Reader::new(&written);
        let mut results = Vec::new();
        for step in steps.iter().filter(|step| step.reply) {
            let number = r.u32().expect("a number");
            assert_eq!(number, step.command.number(), "reply to {}", step.command.name());
            r.next_command();
            let reply = Reply::read(number, &mut r).expect("a reply").expect("a known number");
            results.push(result(&step.command, &reply));
        }
        results
    }

    /// Runs steps that all have to succeed.
    pub fn must(&mut self, steps: &[Step]) {
        let results = self.run(steps);
        for (step, result) in steps.iter().filter(|step| step.reply).zip(results) {
            assert_eq!(result, 0, "{}", step.command.name());
        }
    }

    /// Submits the command buffer and waits for the GPU, as a guest does: by asking again.
    pub fn finish(&mut self) {
        self.must(&[submit()]);
        let waits = [wait()];
        let mut tries = 0;
        while self.run(&waits) != [0] {
            tries += 1;
            assert!(tries < 30_000, "the GPU does not finish");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        self.must(&[reset()]);
    }

    /// Where the processor sees a memory object of the guest's.
    pub fn map(&self, memory: u64) -> (usize, u64) {
        let (handle, size) = self.context.memory_object(memory).expect("a memory object");
        let (address, length) = self.context.driver().map(handle).expect("mapped");
        assert!(length >= size);
        (address, size)
    }
}

/// The `VkResult` in a reply; 0 where there is none.
fn result(command: &Command, reply: &Reply) -> i32 {
    let bytes = |mut reply: Reply, set: i32| {
        reply.set_result(set);
        let mut w = Writer::default();
        reply.write(&mut w);
        w.bytes
    };
    if bytes(command.reply(), 0) == bytes(command.reply(), -1) {
        return 0;
    }
    let mut w = Writer::default();
    reply.write(&mut w);
    i32::from_le_bytes(w.bytes[..4].try_into().expect("a result"))
}

/// What the vertex buffer holds: one small triangle, again and again.
pub fn vertex_data() -> Vec<u8> {
    let triangle: [f32; 12] = [-0.1, -0.1, 0.0, 1.0, 0.1, -0.1, 0.0, 1.0, 0.0, 0.1, 0.0, 1.0];
    [triangle; 64].concat().iter().flat_map(|float| float.to_le_bytes()).collect()
}

/// What the uniform buffer holds: a half at each of 256 offsets.
pub fn uniform_data() -> Vec<u8> {
    [0.5f32; 256 * STRIDE as usize / 4].iter().flat_map(|float| float.to_le_bytes()).collect()
}
