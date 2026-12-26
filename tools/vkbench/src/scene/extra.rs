//! The rows that are not of the default list: the draws inside a `VkRenderPass`, and two textured
//! cubes with depth. What they need is made only when one of them is asked for.

use std::io::Cursor;

use ash::vk;

use super::{allocate, buffer, check, fill, pipeline, Row, Scene, AREA, EXTENT, FORMAT, HEIGHT, WIDTH};

const DEPTH: vk::Format = vk::Format::D16_UNORM;
/// The side of the cube's picture.
const SIDE: u32 = 64;

/// A render pass with the scene's image, and the two pipelines of the draws made for it.
pub struct Pass {
    pub pass: vk::RenderPass,
    pub framebuffer: vk::Framebuffer,
    pub pipelines: [vk::Pipeline; 2],
}

impl Pass {
    /// # Safety
    /// Nothing of it is in use, and it is not used again.
    pub unsafe fn destroy(&self, device: &ash::Device) {
        // SAFETY: the caller's promise.
        unsafe {
            for &pipeline in &self.pipelines {
                device.destroy_pipeline(pipeline, None);
            }
            device.destroy_framebuffer(self.framebuffer, None);
            device.destroy_render_pass(self.pass, None);
        }
    }
}

struct Image {
    image: vk::Image,
    memory: vk::DeviceMemory,
    view: vk::ImageView,
}

pub struct Cube {
    pass: vk::RenderPass,
    framebuffer: vk::Framebuffer,
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    modules: [vk::ShaderModule; 2],
    pipeline: vk::Pipeline,
    pool: vk::DescriptorPool,
    set: vk::DescriptorSet,
    sampler: vk::Sampler,
    picture: Image,
    depth: Image,
}

impl Cube {
    /// # Safety
    /// As [`Pass::destroy`].
    pub unsafe fn destroy(&self, device: &ash::Device) {
        // SAFETY: the caller's promise.
        unsafe {
            device.destroy_pipeline(self.pipeline, None);
            device.destroy_framebuffer(self.framebuffer, None);
            device.destroy_render_pass(self.pass, None);
            device.destroy_descriptor_pool(self.pool, None);
            device.destroy_pipeline_layout(self.layout, None);
            device.destroy_descriptor_set_layout(self.set_layout, None);
            for &module in &self.modules {
                device.destroy_shader_module(module, None);
            }
            device.destroy_sampler(self.sampler, None);
            for one in [&self.picture, &self.depth] {
                device.destroy_image_view(one.view, None);
                device.destroy_image(one.image, None);
                device.free_memory(one.memory, None);
            }
        }
    }
}

/// A turn about one axis, a move away from the eye and a perspective, by columns. Depth goes from 0
/// at 1 away to 1 at 100.
fn matrix(turn: f32, tilt: f32, across: f32, away: f32) -> [f32; 16] {
    let (s, c) = turn.sin_cos();
    let (t, u) = tilt.sin_cos();
    // The columns of the turn about y and then about x.
    let model = [[c, t * s, -u * s], [0.0, u, t], [s, -t * c, u * c]];
    let project = |[x, y, z]: [f32; 3], w: f32| {
        let focal = 2.0;
        let aspect = WIDTH as f32 / HEIGHT as f32;
        let far = 100.0;
        [x * focal / aspect, y * focal, (z - w) * far / (far - 1.0), z]
    };
    let mut matrix = [0.0; 16];
    for (place, column) in matrix.chunks_mut(4).zip(model) {
        place.copy_from_slice(&project(column, 0.0));
    }
    matrix[12..].copy_from_slice(&project([across, 0.0, away], 1.0));
    matrix
}

fn whole(aspect: vk::ImageAspectFlags) -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange::default().aspect_mask(aspect).level_count(1).layer_count(1)
}

impl Scene {
    /// Makes what the rows beyond the default list need.
    pub fn prepare(&mut self, rows: &[Row]) -> Result<(), String> {
        if rows.iter().any(|row| matches!(row, Row::RenderPass(_))) {
            self.pass = Some(self.make_pass()?);
        }
        if rows.contains(&Row::Cube) {
            self.cube = Some(self.make_cube()?);
        }
        Ok(())
    }

    /// A pass of one subpass, over the scene's image and a depth image if there is one.
    fn render_pass(&self, depth: Option<vk::ImageView>) -> Result<(vk::RenderPass, vk::Framebuffer), String> {
        let attachment = |format, store, layout| {
            vk::AttachmentDescription::default()
                .format(format)
                .samples(vk::SampleCountFlags::TYPE_1)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .store_op(store)
                .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                .initial_layout(vk::ImageLayout::UNDEFINED)
                .final_layout(layout)
        };
        let mut attachments = vec![attachment(FORMAT, vk::AttachmentStoreOp::STORE, vk::ImageLayout::GENERAL)];
        let mut views = vec![self.view];
        let depth_layout = vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL;
        if let Some(view) = depth {
            attachments.push(attachment(DEPTH, vk::AttachmentStoreOp::DONT_CARE, depth_layout));
            views.push(view);
        }
        let colors = [vk::AttachmentReference { attachment: 0, layout: vk::ImageLayout::GENERAL }];
        let depths = vk::AttachmentReference { attachment: 1, layout: depth_layout };
        let mut subpass = vk::SubpassDescription::default()
            .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
            .color_attachments(&colors);
        if depth.is_some() {
            subpass = subpass.depth_stencil_attachment(&depths);
        }
        // The frame before has drawn to the same images.
        let stages = vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT
            | vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS
            | vk::PipelineStageFlags::LATE_FRAGMENT_TESTS;
        let access = vk::AccessFlags::COLOR_ATTACHMENT_WRITE | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE;
        let dependencies = [vk::SubpassDependency::default()
            .src_subpass(vk::SUBPASS_EXTERNAL)
            .src_stage_mask(stages)
            .src_access_mask(access)
            .dst_stage_mask(stages)
            .dst_access_mask(access)];
        let subpasses = [subpass];
        let info = vk::RenderPassCreateInfo::default()
            .attachments(&attachments)
            .subpasses(&subpasses)
            .dependencies(&dependencies);
        // SAFETY: good structures; the views live as long as the scene.
        unsafe {
            let pass = check("vkCreateRenderPass", self.device.create_render_pass(&info, None))?;
            let info = vk::FramebufferCreateInfo::default()
                .render_pass(pass)
                .attachments(&views)
                .width(WIDTH)
                .height(HEIGHT)
                .layers(1);
            Ok((pass, check("vkCreateFramebuffer", self.device.create_framebuffer(&info, None))?))
        }
    }

    fn make_pass(&self) -> Result<Pass, String> {
        let (pass, framebuffer) = self.render_pass(None)?;
        let rgb = vk::ColorComponentFlags::R | vk::ColorComponentFlags::G | vk::ColorComponentFlags::B;
        let make = |fragment, mask| {
            // SAFETY: the scene's own layout and modules.
            unsafe { pipeline(&self.device, self.layout, self.modules[0], fragment, mask, pass) }
        };
        let pipelines = [make(self.modules[1], vk::ColorComponentFlags::RGBA)?, make(self.modules[2], rgb)?];
        Ok(Pass { pass, framebuffer, pipelines })
    }

    /// # Safety
    /// The command buffer is recording, outside a rendering, and the pass has `attachments`.
    pub(super) unsafe fn begin_pass(&self, pass: vk::RenderPass, framebuffer: vk::Framebuffer, attachments: usize) {
        let clears = [
            vk::ClearValue::default(),
            vk::ClearValue { depth_stencil: vk::ClearDepthStencilValue { depth: 1.0, stencil: 0 } },
        ];
        let info = vk::RenderPassBeginInfo::default()
            .render_pass(pass)
            .framebuffer(framebuffer)
            .render_area(AREA)
            .clear_values(&clears[..attachments]);
        // SAFETY: the caller's promise.
        unsafe { self.device.cmd_begin_render_pass(self.commands, &info, vk::SubpassContents::INLINE) };
    }

    /// # Safety
    /// The device is good.
    unsafe fn image(
        &self,
        format: vk::Format,
        extent: vk::Extent2D,
        usage: vk::ImageUsageFlags,
        aspect: vk::ImageAspectFlags,
    ) -> Result<Image, String> {
        let device = &self.device;
        // SAFETY: the caller's promise, and handles made here.
        unsafe {
            let info = vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(format)
                .extent(extent.into())
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .usage(usage);
            let image = check("vkCreateImage", device.create_image(&info, None))?;
            let needs = device.get_image_memory_requirements(image);
            let memory = allocate(device, &self.memory_types, needs, false)?;
            check("vkBindImageMemory", device.bind_image_memory(image, memory, 0))?;
            let info = vk::ImageViewCreateInfo::default()
                .image(image)
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(format)
                .subresource_range(whole(aspect));
            let view = check("vkCreateImageView", device.create_image_view(&info, None))?;
            Ok(Image { image, memory, view })
        }
    }

    /// Fills the cube's picture with squares, by way of a buffer.
    fn upload(&self, picture: vk::Image) -> Result<(), String> {
        let texels: Vec<u8> = (0..SIDE * SIDE)
            .flat_map(|i| {
                let (x, y) = (i % SIDE, i / SIDE);
                let dark = (x / 8 + y / 8) % 2 == 0;
                [(x * 4) as u8, (y * 4) as u8, if dark { 40 } else { 230 }, 255]
            })
            .collect();
        let device = &self.device;
        // SAFETY: the device is good.
        let staging =
            unsafe { buffer(device, &self.memory_types, texels.len() as u64, vk::BufferUsageFlags::TRANSFER_SRC)? };
        fill(&staging, &texels);
        let barrier = |old, new, from, to| {
            vk::ImageMemoryBarrier::default()
                .old_layout(old)
                .new_layout(new)
                .src_access_mask(from)
                .dst_access_mask(to)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(picture)
                .subresource_range(whole(vk::ImageAspectFlags::COLOR))
        };
        let (written, read) = (vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
        let before =
            [barrier(vk::ImageLayout::UNDEFINED, written, vk::AccessFlags::empty(), vk::AccessFlags::TRANSFER_WRITE)];
        let after = [barrier(written, read, vk::AccessFlags::TRANSFER_WRITE, vk::AccessFlags::SHADER_READ)];
        let layers = vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1);
        let extent = vk::Extent3D { width: SIDE, height: SIDE, depth: 1 };
        let region = [vk::BufferImageCopy::default().image_subresource(layers).image_extent(extent)];
        let none = vk::DependencyFlags::empty();
        self.begin()?;
        // SAFETY: recording; the buffer holds the picture.
        unsafe {
            let (top, copy) = (vk::PipelineStageFlags::TOP_OF_PIPE, vk::PipelineStageFlags::TRANSFER);
            device.cmd_pipeline_barrier(self.commands, top, copy, none, &[], &[], &before);
            device.cmd_copy_buffer_to_image(self.commands, staging.buffer, picture, written, &region);
            let fragment = vk::PipelineStageFlags::FRAGMENT_SHADER;
            device.cmd_pipeline_barrier(self.commands, copy, fragment, none, &[], &[], &after);
        }
        self.end()?;
        self.run()?;
        self.reset()?;
        // SAFETY: the copy is done.
        unsafe {
            device.destroy_buffer(staging.buffer, None);
            device.free_memory(staging.memory, None);
        }
        Ok(())
    }

    fn make_cube(&self) -> Result<Cube, String> {
        let device = &self.device;
        // SAFETY: good structures, and handles used with what made them.
        unsafe {
            let usage = vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST;
            let size = vk::Extent2D { width: SIDE, height: SIDE };
            let picture = self.image(vk::Format::R8G8B8A8_UNORM, size, usage, vk::ImageAspectFlags::COLOR)?;
            self.upload(picture.image)?;
            let usage = vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT;
            let depth = self.image(DEPTH, EXTENT, usage, vk::ImageAspectFlags::DEPTH)?;
            let (pass, framebuffer) = self.render_pass(Some(depth.view))?;

            let info = vk::SamplerCreateInfo::default()
                .mag_filter(vk::Filter::LINEAR)
                .min_filter(vk::Filter::LINEAR)
                .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE);
            let sampler = check("vkCreateSampler", device.create_sampler(&info, None))?;
            let bindings = [vk::DescriptorSetLayoutBinding::default()
                .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT)];
            let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
            let set_layout = check("vkCreateDescriptorSetLayout", device.create_descriptor_set_layout(&info, None))?;
            let set_layouts = [set_layout];
            let push = [vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::VERTEX).size(64)];
            let info = vk::PipelineLayoutCreateInfo::default().set_layouts(&set_layouts).push_constant_ranges(&push);
            let layout = check("vkCreatePipelineLayout", device.create_pipeline_layout(&info, None))?;
            let sizes =
                [vk::DescriptorPoolSize::default().ty(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).descriptor_count(1)];
            let info = vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes);
            let pool = check("vkCreateDescriptorPool", device.create_descriptor_pool(&info, None))?;
            let info = vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&set_layouts);
            let set = check("vkAllocateDescriptorSets", device.allocate_descriptor_sets(&info))?[0];
            let images = [vk::DescriptorImageInfo::default()
                .sampler(sampler)
                .image_view(picture.view)
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
            let writes = [vk::WriteDescriptorSet::default()
                .dst_set(set)
                .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                .image_info(&images)];
            device.update_descriptor_sets(&writes, &[]);

            let module = |code: &[u8]| {
                let words = ash::util::read_spv(&mut Cursor::new(code)).map_err(|error| error.to_string())?;
                let info = vk::ShaderModuleCreateInfo::default().code(&words);
                check("vkCreateShaderModule", device.create_shader_module(&info, None))
            };
            let modules = [
                module(include_bytes!("../../shaders/cube.vert.spv"))?,
                module(include_bytes!("../../shaders/cube.frag.spv"))?,
            ];
            let pipeline = cube_pipeline(device, layout, modules, pass)?;
            Ok(Cube { pass, framebuffer, set_layout, layout, modules, pipeline, pool, set, sampler, picture, depth })
        }
    }

    pub(super) fn record_cube(&self) -> Result<(), String> {
        let cube = self.cube.as_ref().ok_or("the cube was not prepared")?;
        let (device, commands) = (&self.device, self.commands);
        // SAFETY: recording; everything named lives as long as `self`.
        unsafe {
            self.begin_pass(cube.pass, cube.framebuffer, 2);
            let point = vk::PipelineBindPoint::GRAPHICS;
            device.cmd_bind_pipeline(commands, point, cube.pipeline);
            device.cmd_bind_descriptor_sets(commands, point, cube.layout, 0, &[cube.set], &[]);
            // The second reaches into the first: only depth says which is in front where.
            for matrix in [matrix(0.6, 0.5, -0.8, 6.0), matrix(-0.4, -0.3, 0.8, 6.3)] {
                let data: Vec<u8> = matrix.iter().flat_map(|float| float.to_le_bytes()).collect();
                device.cmd_push_constants(commands, cube.layout, vk::ShaderStageFlags::VERTEX, 0, &data);
                device.cmd_draw(commands, 36, 1, 0, 0);
            }
            device.cmd_end_render_pass(commands);
        }
        Ok(())
    }
}

/// # Safety
/// The device, layout, modules and pass are good.
unsafe fn cube_pipeline(
    device: &ash::Device,
    layout: vk::PipelineLayout,
    modules: [vk::ShaderModule; 2],
    pass: vk::RenderPass,
) -> Result<vk::Pipeline, String> {
    let stage = |stage, module| vk::PipelineShaderStageCreateInfo::default().stage(stage).module(module).name(c"main");
    let stages = [stage(vk::ShaderStageFlags::VERTEX, modules[0]), stage(vk::ShaderStageFlags::FRAGMENT, modules[1])];
    let input = vk::PipelineVertexInputStateCreateInfo::default();
    let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
    let viewports =
        [vk::Viewport { x: 0.0, y: 0.0, width: WIDTH as f32, height: HEIGHT as f32, min_depth: 0.0, max_depth: 1.0 }];
    let scissors = [AREA];
    let viewport = vk::PipelineViewportStateCreateInfo::default().viewports(&viewports).scissors(&scissors);
    let raster = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.0);
    let samples = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
    let depth = vk::PipelineDepthStencilStateCreateInfo::default()
        .depth_test_enable(true)
        .depth_write_enable(true)
        .depth_compare_op(vk::CompareOp::LESS_OR_EQUAL);
    let attachments =
        [vk::PipelineColorBlendAttachmentState::default().color_write_mask(vk::ColorComponentFlags::RGBA)];
    let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&attachments);
    let info = [vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&input)
        .input_assembly_state(&assembly)
        .viewport_state(&viewport)
        .rasterization_state(&raster)
        .multisample_state(&samples)
        .depth_stencil_state(&depth)
        .color_blend_state(&blend)
        .layout(layout)
        .render_pass(pass)];
    // SAFETY: the caller's promise; everything `info` points at lives until here.
    let made = unsafe { device.create_graphics_pipelines(vk::PipelineCache::null(), &info, None) };
    made.map(|pipelines| pipelines[0])
        .map_err(|(_, error)| format!("vkCreateGraphicsPipelines: VkResult {}", error.as_raw()))
}
