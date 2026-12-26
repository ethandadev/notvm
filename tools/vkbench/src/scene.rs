//! The frames, on one driver: what `g0bench.c` asks of it, and in [`extra`] the rows beyond that.

mod extra;

use std::io::Cursor;
use std::time::Instant;

use ash::vk;

use extra::{Cube, Pass};

/// The size of the picture that every row draws.
pub const WIDTH: u32 = 1280;
pub const HEIGHT: u32 = 720;
/// The bytes of a picture: four a pixel.
pub const PICTURE: usize = (WIDTH * HEIGHT * 4) as usize;
/// Frames drawn before the timed ones.
const WARM: usize = 20;

const FORMAT: vk::Format = vk::Format::B8G8R8A8_UNORM;
const EXTENT: vk::Extent2D = vk::Extent2D { width: WIDTH, height: HEIGHT };
const AREA: vk::Rect2D = vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent: EXTENT };

/// A frame that is timed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    /// A command buffer with nothing in it.
    Empty,
    /// Clear and one triangle.
    Triangle,
    /// Draws with a vertex buffer, a dynamic offset and 64 bytes of push constants each, and
    /// another pipeline every ten.
    Draws(u32),
    /// Draws with nothing changed between them.
    Plain(u32),
    /// Render passes of one draw each.
    Passes(u32),
    /// [`Self::Draws`] inside a `VkRenderPass`, with pipelines made for it. Not of the default list.
    RenderPass(u32),
    /// Two textured cubes that run into each other, with depth. Not of the default list.
    Cube,
}

impl Row {
    pub const ALL: [Self; 6] =
        [Self::Empty, Self::Triangle, Self::Draws(2000), Self::Draws(10000), Self::Plain(10000), Self::Passes(100)];
    /// Drawn only when `--rows` names them, so that the figures of the others stay comparable.
    pub const EXTRA: [Self; 2] = [Self::RenderPass(2000), Self::Cube];

    /// The name in the JSON and after `--rows`.
    pub fn name(self) -> String {
        match self {
            Self::Empty => "empty".into(),
            Self::Triangle => "triangle".into(),
            Self::Draws(draws) => format!("draws_{draws}"),
            Self::Plain(draws) => format!("draws_{draws}_plain"),
            Self::Passes(passes) => format!("passes_{passes}"),
            Self::RenderPass(draws) => format!("render_pass_{draws}"),
            Self::Cube => "cube".into(),
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().chain(Self::EXTRA).find(|row| row.name() == name)
    }

    /// Timed frames, when nothing else is asked.
    pub fn loops(self) -> usize {
        match self {
            Self::Empty | Self::Triangle => 1500,
            Self::Draws(2000) | Self::RenderPass(2000) => 300,
            Self::Cube => 600,
            _ => 60,
        }
    }

    /// An empty frame draws nothing, so what the image holds after it says nothing.
    pub fn draws_something(self) -> bool {
        self != Self::Empty
    }
}

fn check<T>(what: &str, result: Result<T, vk::Result>) -> Result<T, String> {
    result.map_err(|error| format!("{what}: VkResult {}", error.as_raw()))
}

struct Buffer {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    /// Null when it is not mapped.
    address: *mut u8,
}

pub struct Scene {
    instance: ash::Instance,
    device: ash::Device,
    queue: vk::Queue,
    fence: vk::Fence,
    image: vk::Image,
    image_memory: vk::DeviceMemory,
    view: vk::ImageView,
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    modules: Vec<vk::ShaderModule>,
    /// The second halves the colour and leaves alpha alone.
    pipelines: [vk::Pipeline; 2],
    vertices: Buffer,
    uniforms: Buffer,
    picture: Buffer,
    uniform_stride: u32,
    descriptor_pool: vk::DescriptorPool,
    set: vk::DescriptorSet,
    command_pool: vk::CommandPool,
    commands: vk::CommandBuffer,
    pub device_name: String,
    pub driver_version: u32,
    pub api_version: u32,
    memory_types: vk::PhysicalDeviceMemoryProperties,
    pass: Option<Pass>,
    cube: Option<Cube>,
}

const MATRIX: [f32; 16] = [0.1, 0.0, 0.0, 0.0, 0.0, 0.1, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

fn bytes(floats: &[f32]) -> Vec<u8> {
    floats.iter().flat_map(|float| float.to_le_bytes()).collect()
}

impl Scene {
    /// Makes everything the rows need. Every call is one that must succeed.
    pub fn new(entry: &ash::Entry) -> Result<Self, String> {
        // SAFETY, for the whole function: every structure given to the driver lives until the call
        // returns, and every handle is used with the object that made it.
        unsafe {
            let extensions = [vk::KHR_PORTABILITY_ENUMERATION_NAME.as_ptr()];
            let application = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_3);
            let info = vk::InstanceCreateInfo::default()
                .flags(vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR)
                .application_info(&application)
                .enabled_extension_names(&extensions);
            let instance = check("vkCreateInstance", entry.create_instance(&info, None))?;
            let physical = check("vkEnumeratePhysicalDevices", instance.enumerate_physical_devices())?;
            let physical = *physical.first().ok_or("the driver lists no device")?;
            let properties = instance.get_physical_device_properties(physical);
            let device_name = properties
                .device_name_as_c_str()
                .map_or_else(|_| "?".into(), |name| name.to_string_lossy().into_owned());
            let uniform_stride = u32::try_from(properties.limits.min_uniform_buffer_offset_alignment)
                .map_err(|_| "an alignment too large")?
                .max(16);

            let priorities = [1.0];
            let queues = [vk::DeviceQueueCreateInfo::default().queue_priorities(&priorities)];
            let mut features = vk::PhysicalDeviceVulkan13Features::default().dynamic_rendering(true);
            let info = vk::DeviceCreateInfo::default().queue_create_infos(&queues).push_next(&mut features);
            let device = check("vkCreateDevice", instance.create_device(physical, &info, None))?;
            let queue = device.get_device_queue(0, 0);
            let memory_types = instance.get_physical_device_memory_properties(physical);
            let fence = check("vkCreateFence", device.create_fence(&vk::FenceCreateInfo::default(), None))?;

            let info = vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(FORMAT)
                .extent(EXTENT.into())
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .usage(vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::COLOR_ATTACHMENT);
            let image = check("vkCreateImage", device.create_image(&info, None))?;
            let needs = device.get_image_memory_requirements(image);
            let image_memory = allocate(&device, &memory_types, needs, false)?;
            check("vkBindImageMemory", device.bind_image_memory(image, image_memory, 0))?;
            let whole = vk::ImageSubresourceRange::default()
                .aspect_mask(vk::ImageAspectFlags::COLOR)
                .level_count(1)
                .layer_count(1);
            let info = vk::ImageViewCreateInfo::default()
                .image(image)
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(FORMAT)
                .subresource_range(whole);
            let view = check("vkCreateImageView", device.create_image_view(&info, None))?;

            let bindings = [vk::DescriptorSetLayoutBinding::default()
                .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::VERTEX)];
            let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
            let set_layout = check("vkCreateDescriptorSetLayout", device.create_descriptor_set_layout(&info, None))?;
            let push = [vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::VERTEX).size(64)];
            let set_layouts = [set_layout];
            let info = vk::PipelineLayoutCreateInfo::default().set_layouts(&set_layouts).push_constant_ranges(&push);
            let layout = check("vkCreatePipelineLayout", device.create_pipeline_layout(&info, None))?;

            let mut modules = Vec::new();
            for code in [
                &include_bytes!("../shaders/bench.vert.spv")[..],
                &include_bytes!("../shaders/bench.frag.spv")[..],
                &include_bytes!("../shaders/half.frag.spv")[..],
            ] {
                let words = ash::util::read_spv(&mut Cursor::new(code)).map_err(|error| error.to_string())?;
                let info = vk::ShaderModuleCreateInfo::default().code(&words);
                modules.push(check("vkCreateShaderModule", device.create_shader_module(&info, None))?);
            }
            let pipelines = [
                pipeline(
                    &device,
                    layout,
                    modules[0],
                    modules[1],
                    vk::ColorComponentFlags::RGBA,
                    vk::RenderPass::null(),
                )?,
                pipeline(
                    &device,
                    layout,
                    modules[0],
                    modules[2],
                    vk::ColorComponentFlags::R | vk::ColorComponentFlags::G | vk::ColorComponentFlags::B,
                    vk::RenderPass::null(),
                )?,
            ];

            let vertices = buffer(&device, &memory_types, 65536, vk::BufferUsageFlags::VERTEX_BUFFER)?;
            let triangle = [-0.1, -0.1, 0.0, 1.0, 0.1, -0.1, 0.0, 1.0, 0.0, 0.1, 0.0, 1.0];
            fill(&vertices, &bytes(&[triangle; 64].concat()));
            let uniforms = buffer(&device, &memory_types, 131_072, vk::BufferUsageFlags::UNIFORM_BUFFER)?;
            if uniform_stride > 256 {
                return Err(format!("uniform offsets of {uniform_stride} bytes do not fit the buffer"));
            }
            let mut halves = vec![0.0f32; 256 * uniform_stride as usize / 4];
            for one in halves.chunks_mut(uniform_stride as usize / 4) {
                one[..4].fill(0.5);
            }
            fill(&uniforms, &bytes(&halves));
            let picture = buffer(&device, &memory_types, PICTURE as u64, vk::BufferUsageFlags::TRANSFER_DST)?;

            let sizes =
                [vk::DescriptorPoolSize::default().ty(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC).descriptor_count(1)];
            let info = vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes);
            let descriptor_pool = check("vkCreateDescriptorPool", device.create_descriptor_pool(&info, None))?;
            let info =
                vk::DescriptorSetAllocateInfo::default().descriptor_pool(descriptor_pool).set_layouts(&set_layouts);
            let set = check("vkAllocateDescriptorSets", device.allocate_descriptor_sets(&info))?[0];
            let range = [vk::DescriptorBufferInfo::default().buffer(uniforms.buffer).range(16)];
            let writes = [vk::WriteDescriptorSet::default()
                .dst_set(set)
                .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
                .buffer_info(&range)];
            device.update_descriptor_sets(&writes, &[]);

            let info = vk::CommandPoolCreateInfo::default().flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
            let command_pool = check("vkCreateCommandPool", device.create_command_pool(&info, None))?;
            let info = vk::CommandBufferAllocateInfo::default().command_pool(command_pool).command_buffer_count(1);
            let commands = check("vkAllocateCommandBuffers", device.allocate_command_buffers(&info))?[0];

            let scene = Self {
                instance,
                device,
                queue,
                fence,
                image,
                image_memory,
                view,
                set_layout,
                layout,
                modules,
                pipelines,
                vertices,
                uniforms,
                picture,
                uniform_stride,
                descriptor_pool,
                set,
                command_pool,
                commands,
                device_name,
                driver_version: properties.driver_version,
                api_version: properties.api_version,
                memory_types,
                pass: None,
                cube: None,
            };
            scene.prepare_image()?;
            Ok(scene)
        }
    }

    /// Once, so that the image is in the layout every frame names it in. `g0bench.c` left this out,
    /// which no driver of the Mac minds and the validation layers do.
    fn prepare_image(&self) -> Result<(), String> {
        self.begin()?;
        let whole =
            vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR).level_count(1).layer_count(1);
        let barrier = [vk::ImageMemoryBarrier::default()
            .old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(vk::ImageLayout::GENERAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(self.image)
            .subresource_range(whole)];
        let (from, to) = (vk::PipelineStageFlags::TOP_OF_PIPE, vk::PipelineStageFlags::ALL_COMMANDS);
        let flags = vk::DependencyFlags::empty();
        // SAFETY: recording, outside a rendering.
        unsafe { self.device.cmd_pipeline_barrier(self.commands, from, to, flags, &[], &[], &barrier) };
        self.end()?;
        self.run()?;
        self.reset()
    }

    fn begin(&self) -> Result<(), String> {
        let info = vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        // SAFETY: the command buffer is not in use: every submit is waited for.
        check("vkBeginCommandBuffer", unsafe { self.device.begin_command_buffer(self.commands, &info) })
    }

    fn end(&self) -> Result<(), String> {
        // SAFETY: the command buffer is recording.
        check("vkEndCommandBuffer", unsafe { self.device.end_command_buffer(self.commands) })
    }

    /// # Safety
    /// The command buffer is recording, outside a rendering.
    unsafe fn begin_rendering(&self, load: vk::AttachmentLoadOp) {
        let colors = [vk::RenderingAttachmentInfo::default()
            .image_view(self.view)
            .image_layout(vk::ImageLayout::GENERAL)
            .load_op(load)
            .store_op(vk::AttachmentStoreOp::STORE)];
        let info = vk::RenderingInfo::default().render_area(AREA).layer_count(1).color_attachments(&colors);
        // SAFETY: the caller's promise.
        unsafe { self.device.cmd_begin_rendering(self.commands, &info) };
    }

    /// Records the frame of a row.
    pub fn record(&self, row: Row) -> Result<(), String> {
        self.begin()?;
        let (device, commands) = (&self.device, self.commands);
        if row == Row::Cube {
            self.record_cube()?;
            return self.end();
        }
        let pass = match row {
            Row::RenderPass(_) => Some(self.pass.as_ref().ok_or("the render pass was not prepared")?),
            _ => None,
        };
        let pipelines = pass.map_or(&self.pipelines, |pass| &pass.pipelines);
        // SAFETY: recording; everything named lives as long as `self`, and every offset is inside
        // its buffer.
        unsafe {
            if row != Row::Empty {
                let mut matrix = MATRIX;
                device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::GRAPHICS, pipelines[0]);
                device.cmd_bind_vertex_buffers(commands, 0, &[self.vertices.buffer], &[0]);
                self.bind_set(0);
                self.push(&matrix);
                if let Row::Passes(passes) = row {
                    for pass in 0..passes {
                        self.begin_rendering(if pass > 0 {
                            vk::AttachmentLoadOp::LOAD
                        } else {
                            vk::AttachmentLoadOp::CLEAR
                        });
                        device.cmd_draw(commands, 3, 1, 0, 0);
                        device.cmd_end_rendering(commands);
                        let barrier = [vk::MemoryBarrier::default()
                            .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                            .dst_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_READ)];
                        let stage = vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT;
                        let flags = vk::DependencyFlags::empty();
                        device.cmd_pipeline_barrier(commands, stage, stage, flags, &barrier, &[], &[]);
                    }
                } else {
                    let (draws, changing) = match row {
                        Row::Draws(draws) | Row::RenderPass(draws) => (draws, true),
                        Row::Plain(draws) => (draws, false),
                        _ => (1, false),
                    };
                    match pass {
                        Some(pass) => self.begin_pass(pass.pass, pass.framebuffer, 1),
                        None => self.begin_rendering(vk::AttachmentLoadOp::CLEAR),
                    }
                    for i in 0..draws {
                        if changing {
                            if i % 10 == 0 {
                                let pipeline = pipelines[((i / 10) & 1) as usize];
                                device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::GRAPHICS, pipeline);
                            }
                            let offset = u64::from(i & 15) * 48;
                            device.cmd_bind_vertex_buffers(commands, 0, &[self.vertices.buffer], &[offset]);
                            self.bind_set((i & 255) * self.uniform_stride);
                            matrix[12] = i as f32 * 1e-4;
                            self.push(&matrix);
                        }
                        device.cmd_draw(commands, 3, 1, 0, 0);
                    }
                    match pass {
                        Some(_) => device.cmd_end_render_pass(commands),
                        None => device.cmd_end_rendering(commands),
                    }
                }
            }
        }
        self.end()
    }

    /// # Safety
    /// The command buffer is recording.
    unsafe fn bind_set(&self, offset: u32) {
        let point = vk::PipelineBindPoint::GRAPHICS;
        // SAFETY: the caller's promise.
        unsafe { self.device.cmd_bind_descriptor_sets(self.commands, point, self.layout, 0, &[self.set], &[offset]) };
    }

    /// # Safety
    /// The command buffer is recording.
    unsafe fn push(&self, matrix: &[f32; 16]) {
        let mut data = [0; 64];
        for (bytes, float) in data.as_chunks_mut::<4>().0.iter_mut().zip(matrix) {
            bytes.copy_from_slice(&float.to_le_bytes());
        }
        let stage = vk::ShaderStageFlags::VERTEX;
        // SAFETY: the caller's promise.
        unsafe { self.device.cmd_push_constants(self.commands, self.layout, stage, 0, &data) };
    }

    /// Submits the command buffer and waits for it. [`Self::reset`] comes next.
    fn run(&self) -> Result<(), String> {
        let commands = [self.commands];
        let submit = [vk::SubmitInfo::default().command_buffers(&commands)];
        let fences = [self.fence];
        // SAFETY: an ended command buffer and an unsignaled fence.
        unsafe {
            check("vkQueueSubmit", self.device.queue_submit(self.queue, &submit, self.fence))?;
            check("vkWaitForFences", self.device.wait_for_fences(&fences, true, u64::MAX))
        }
    }

    /// Apart from `run`, so that the time of a frame ends where g0bench.c ends it.
    fn reset(&self) -> Result<(), String> {
        // SAFETY: a fence that is waited for.
        check("vkResetFences", unsafe { self.device.reset_fences(&[self.fence]) })
    }

    /// Times `loops` frames of a row: the milliseconds of recording and of the whole frame.
    pub fn time(&self, row: Row, loops: usize) -> Result<(Vec<f64>, Vec<f64>), String> {
        let (mut records, mut wholes) = (Vec::with_capacity(loops), Vec::with_capacity(loops));
        for i in 0..loops + WARM {
            let start = Instant::now();
            self.record(row)?;
            let recorded = start.elapsed();
            self.run()?;
            let whole = start.elapsed();
            self.reset()?;
            if i >= WARM {
                records.push(recorded.as_secs_f64() * 1e3);
                wholes.push(whole.as_secs_f64() * 1e3);
            }
        }
        Ok((records, wholes))
    }

    /// Draws a row once and reads the picture back, as blue, green, red, alpha.
    pub fn picture(&self, row: Row) -> Result<Vec<u8>, String> {
        self.record(row)?;
        self.run()?;
        self.reset()?;
        self.begin()?;
        let layers = vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1);
        let region = [vk::BufferImageCopy::default().image_subresource(layers).image_extent(EXTENT.into())];
        let layout = vk::ImageLayout::GENERAL;
        // SAFETY: recording; the buffer holds a picture of the image.
        unsafe {
            self.device.cmd_copy_image_to_buffer(self.commands, self.image, layout, self.picture.buffer, &region);
        }
        self.end()?;
        self.run()?;
        self.reset()?;
        // SAFETY: the buffer is mapped and as large as this, and the GPU is done with it.
        Ok(unsafe { std::slice::from_raw_parts(self.picture.address, PICTURE) }.to_vec())
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        let device = &self.device;
        // SAFETY: nothing is in use once the device is idle, and each handle is destroyed once.
        unsafe {
            let _ = device.device_wait_idle();
            if let Some(pass) = &self.pass {
                pass.destroy(device);
            }
            if let Some(cube) = &self.cube {
                cube.destroy(device);
            }
            device.free_command_buffers(self.command_pool, &[self.commands]);
            device.destroy_command_pool(self.command_pool, None);
            device.destroy_descriptor_pool(self.descriptor_pool, None);
            for one in [&self.vertices, &self.uniforms, &self.picture] {
                device.unmap_memory(one.memory);
                device.destroy_buffer(one.buffer, None);
                device.free_memory(one.memory, None);
            }
            for &pipeline in &self.pipelines {
                device.destroy_pipeline(pipeline, None);
            }
            for &module in &self.modules {
                device.destroy_shader_module(module, None);
            }
            device.destroy_pipeline_layout(self.layout, None);
            device.destroy_descriptor_set_layout(self.set_layout, None);
            device.destroy_image_view(self.view, None);
            device.destroy_image(self.image, None);
            device.free_memory(self.image_memory, None);
            device.destroy_fence(self.fence, None);
            device.destroy_device(None);
            self.instance.destroy_instance(None);
        }
    }
}

/// # Safety
/// The device is good.
unsafe fn allocate(
    device: &ash::Device,
    types: &vk::PhysicalDeviceMemoryProperties,
    needs: vk::MemoryRequirements,
    mapped: bool,
) -> Result<vk::DeviceMemory, String> {
    let wanted = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
    let index = types
        .memory_types_as_slice()
        .iter()
        .enumerate()
        .find(|(i, kind)| needs.memory_type_bits >> i & 1 != 0 && (!mapped || kind.property_flags.contains(wanted)))
        .map(|(i, _)| i as u32)
        .ok_or("no memory type fits")?;
    let info = vk::MemoryAllocateInfo::default().allocation_size(needs.size).memory_type_index(index);
    // SAFETY: the caller's promise.
    check("vkAllocateMemory", unsafe { device.allocate_memory(&info, None) })
}

/// A mapped buffer.
///
/// # Safety
/// The device is good.
unsafe fn buffer(
    device: &ash::Device,
    types: &vk::PhysicalDeviceMemoryProperties,
    size: u64,
    usage: vk::BufferUsageFlags,
) -> Result<Buffer, String> {
    // SAFETY: the caller's promise, and handles made here.
    unsafe {
        let info = vk::BufferCreateInfo::default().size(size).usage(usage);
        let buffer = check("vkCreateBuffer", device.create_buffer(&info, None))?;
        let needs = device.get_buffer_memory_requirements(buffer);
        let memory = allocate(device, types, needs, true)?;
        check("vkBindBufferMemory", device.bind_buffer_memory(buffer, memory, 0))?;
        let flags = vk::MemoryMapFlags::empty();
        let address = check("vkMapMemory", device.map_memory(memory, 0, vk::WHOLE_SIZE, flags))?;
        Ok(Buffer { buffer, memory, address: address.cast() })
    }
}

fn fill(buffer: &Buffer, bytes: &[u8]) {
    // SAFETY: the callers give no more than the buffer they made holds, and nothing reads it yet.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer.address, bytes.len()) };
}

/// # Safety
/// The device, layout and modules are good.
unsafe fn pipeline(
    device: &ash::Device,
    layout: vk::PipelineLayout,
    vertex: vk::ShaderModule,
    fragment: vk::ShaderModule,
    mask: vk::ColorComponentFlags,
    pass: vk::RenderPass,
) -> Result<vk::Pipeline, String> {
    let stage = |stage, module| vk::PipelineShaderStageCreateInfo::default().stage(stage).module(module).name(c"main");
    let stages = [stage(vk::ShaderStageFlags::VERTEX, vertex), stage(vk::ShaderStageFlags::FRAGMENT, fragment)];
    let bindings = [vk::VertexInputBindingDescription::default().stride(16)];
    let attributes = [vk::VertexInputAttributeDescription::default().format(vk::Format::R32G32B32A32_SFLOAT)];
    let input = vk::PipelineVertexInputStateCreateInfo::default()
        .vertex_binding_descriptions(&bindings)
        .vertex_attribute_descriptions(&attributes);
    let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
    let viewports =
        [vk::Viewport { x: 0.0, y: 0.0, width: WIDTH as f32, height: HEIGHT as f32, min_depth: 0.0, max_depth: 1.0 }];
    let scissors = [AREA];
    let viewport = vk::PipelineViewportStateCreateInfo::default().viewports(&viewports).scissors(&scissors);
    let raster = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.0);
    let samples = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
    let attachments = [vk::PipelineColorBlendAttachmentState::default().color_write_mask(mask)];
    let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&attachments);
    let formats = [FORMAT];
    let mut rendering = vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats);
    let info = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&input)
        .input_assembly_state(&assembly)
        .viewport_state(&viewport)
        .rasterization_state(&raster)
        .multisample_state(&samples)
        .color_blend_state(&blend)
        .layout(layout);
    // For a render pass, or for a rendering with these formats.
    let info = [if pass == vk::RenderPass::null() { info.push_next(&mut rendering) } else { info.render_pass(pass) }];
    // SAFETY: the caller's promise; everything `info` points at lives until here.
    let made = unsafe { device.create_graphics_pipelines(vk::PipelineCache::null(), &info, None) };
    made.map(|pipelines| pipelines[0])
        .map_err(|(_, error)| format!("vkCreateGraphicsPipelines: VkResult {}", error.as_raw()))
}
