//! The calls of `tools/vkbench`, and the ways to get them wrong, through the C interface on the GPU
//! that only remembers. No loader: `ash` is given `vk_icdGetInstanceProcAddr` itself.
#![cfg(feature = "fake")]

use std::ffi::CStr;
use std::io::Cursor;

use ash::vk::{self, Handle};
use notvm_vk_icd::vk_icdGetInstanceProcAddr;

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;
const FORMAT: vk::Format = vk::Format::B8G8R8A8_UNORM;
const AREA: vk::Rect2D =
    vk::Rect2D { offset: vk::Offset2D { x: 0, y: 0 }, extent: vk::Extent2D { width: WIDTH, height: HEIGHT } };
/// A structure type that no version of Vulkan has.
const UNKNOWN: i32 = 0x7fff_0000;

struct Driver {
    instance: ash::Instance,
    physical: vk::PhysicalDevice,
    device: ash::Device,
    queue: vk::Queue,
}

fn entry() -> ash::Entry {
    let get_instance_proc_addr: vk::PFN_vkGetInstanceProcAddr = vk_icdGetInstanceProcAddr;
    // SAFETY: the function does what `vkGetInstanceProcAddr` does.
    unsafe { ash::Entry::from_static_fn(ash::StaticFn { get_instance_proc_addr }) }
}

impl Driver {
    fn new() -> Self {
        let entry = entry();
        // SAFETY: good structures, and handles used with what made them.
        unsafe {
            let application = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_3);
            let extensions = [vk::KHR_PORTABILITY_ENUMERATION_NAME.as_ptr()];
            let info = vk::InstanceCreateInfo::default()
                .flags(vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR)
                .application_info(&application)
                .enabled_extension_names(&extensions);
            let instance = entry.create_instance(&info, None).unwrap();
            let physical = instance.enumerate_physical_devices().unwrap()[0];
            let priorities = [1.0];
            let queues = [vk::DeviceQueueCreateInfo::default().queue_priorities(&priorities)];
            let mut features = vk::PhysicalDeviceVulkan13Features::default().dynamic_rendering(true);
            let info = vk::DeviceCreateInfo::default().queue_create_infos(&queues).push_next(&mut features);
            let device = instance.create_device(physical, &info, None).unwrap();
            let queue = device.get_device_queue(0, 0);
            Self { instance, physical, device, queue }
        }
    }

    fn memory(&self, needs: vk::MemoryRequirements) -> vk::DeviceMemory {
        assert_eq!(needs.memory_type_bits, 1);
        let info = vk::MemoryAllocateInfo::default().allocation_size(needs.size);
        // SAFETY: a good structure.
        unsafe { self.device.allocate_memory(&info, None) }.unwrap()
    }

    fn buffer(&self, size: u64) -> (vk::Buffer, vk::DeviceMemory, *mut u8) {
        let info = vk::BufferCreateInfo::default().size(size).usage(vk::BufferUsageFlags::VERTEX_BUFFER);
        // SAFETY: as above.
        unsafe {
            let buffer = self.device.create_buffer(&info, None).unwrap();
            let memory = self.memory(self.device.get_buffer_memory_requirements(buffer));
            self.device.bind_buffer_memory(buffer, memory, 0).unwrap();
            let flags = vk::MemoryMapFlags::empty();
            let address = self.device.map_memory(memory, 0, vk::WHOLE_SIZE, flags).unwrap();
            (buffer, memory, address.cast())
        }
    }

    fn image_info() -> vk::ImageCreateInfo<'static> {
        vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(FORMAT)
            .extent(vk::Extent3D { width: WIDTH, height: HEIGHT, depth: 1 })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .usage(vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::COLOR_ATTACHMENT)
    }

    fn commands(&self) -> (vk::CommandPool, vk::CommandBuffer) {
        // SAFETY: as above.
        unsafe {
            let info = vk::CommandPoolCreateInfo::default();
            let pool = self.device.create_command_pool(&info, None).unwrap();
            let info = vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1);
            (pool, self.device.allocate_command_buffers(&info).unwrap()[0])
        }
    }

    fn end(self) {
        // SAFETY: what was made on the device is destroyed by now, or goes with it.
        unsafe {
            self.device.destroy_device(None);
            self.instance.destroy_instance(None);
        }
    }
}

/// What a pipeline of the bench is made of.
struct Parts {
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    modules: [vk::ShaderModule; 2],
}

impl Parts {
    fn new(driver: &Driver) -> Self {
        let device = &driver.device;
        let module = |code: &[u8]| {
            let words = ash::util::read_spv(&mut Cursor::new(code)).unwrap();
            // SAFETY: a good structure.
            unsafe { device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None) }.unwrap()
        };
        let bindings = [vk::DescriptorSetLayoutBinding::default()
            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::VERTEX)];
        let push = [vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::VERTEX).size(64)];
        // SAFETY: good structures.
        unsafe {
            let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
            let set_layout = device.create_descriptor_set_layout(&info, None).unwrap();
            let sets = [set_layout];
            let info = vk::PipelineLayoutCreateInfo::default().set_layouts(&sets).push_constant_ranges(&push);
            let layout = device.create_pipeline_layout(&info, None).unwrap();
            let modules = [
                module(include_bytes!("../../../tools/vkbench/shaders/bench.vert.spv")),
                module(include_bytes!("../../../tools/vkbench/shaders/bench.frag.spv")),
            ];
            Self { set_layout, layout, modules }
        }
    }

    /// The bench's pipeline, after `change` had its way with one of its states.
    fn pipeline(&self, driver: &Driver, change: Change) -> Result<vk::Pipeline, vk::Result> {
        let stage =
            |stage, module| vk::PipelineShaderStageCreateInfo::default().stage(stage).module(module).name(c"main");
        let stages = [
            stage(vk::ShaderStageFlags::VERTEX, self.modules[0]),
            stage(vk::ShaderStageFlags::FRAGMENT, self.modules[1]),
        ];
        let bindings = [vk::VertexInputBindingDescription::default().stride(16)];
        let attributes = [vk::VertexInputAttributeDescription::default().format(vk::Format::R32G32B32A32_SFLOAT)];
        let input = vk::PipelineVertexInputStateCreateInfo::default()
            .vertex_binding_descriptions(&bindings)
            .vertex_attribute_descriptions(&attributes);
        let assembly =
            vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
        let viewports = [vk::Viewport { width: WIDTH as f32, height: HEIGHT as f32, ..Default::default() }];
        let scissors = [AREA];
        let viewport = vk::PipelineViewportStateCreateInfo::default().viewports(&viewports).scissors(&scissors);
        let mut raster = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.0);
        let mut samples =
            vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let mut depth = vk::PipelineDepthStencilStateCreateInfo::default();
        let mut blend =
            [vk::PipelineColorBlendAttachmentState::default().color_write_mask(vk::ColorComponentFlags::RGBA)];
        match change {
            Change::Nothing => {}
            Change::Blend => blend[0].blend_enable = vk::TRUE,
            Change::Depth => depth.depth_test_enable = vk::TRUE,
            Change::Samples => samples.rasterization_samples = vk::SampleCountFlags::TYPE_4,
            Change::Lines => raster.polygon_mode = vk::PolygonMode::LINE,
            Change::NoDepth | Change::NoColor => {}
        }
        let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&blend);
        let formats = [FORMAT];
        let mut rendering = vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats);
        if let Change::NoColor = change {
            rendering = vk::PipelineRenderingCreateInfo::default().depth_attachment_format(vk::Format::D32_SFLOAT);
        }
        let mut info = [vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&input)
            .input_assembly_state(&assembly)
            .viewport_state(&viewport)
            .rasterization_state(&raster)
            .multisample_state(&samples)
            .depth_stencil_state(&depth)
            .color_blend_state(&blend)
            .layout(self.layout)
            .push_next(&mut rendering)];
        // A state whose attachment is not there may be left pointing at nothing.
        match change {
            Change::NoDepth => info[0].p_depth_stencil_state = std::ptr::dangling(),
            Change::NoColor => info[0].p_color_blend_state = std::ptr::dangling(),
            _ => {}
        }
        // SAFETY: a good structure, but for what is not to be read.
        let made = unsafe { driver.device.create_graphics_pipelines(vk::PipelineCache::null(), &info, None) };
        match made {
            Ok(pipelines) => Ok(pipelines[0]),
            Err((pipelines, error)) => {
                assert_eq!(pipelines, [vk::Pipeline::null()]);
                Err(error)
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Change {
    Nothing,
    Blend,
    Depth,
    Samples,
    Lines,
    NoDepth,
    NoColor,
}

/// The first word of a dispatchable object, where the loader puts its table.
fn magic(handle: impl Handle) -> usize {
    // SAFETY: the handle of a living dispatchable object.
    unsafe { *(handle.as_raw() as usize as *const usize) }
}

#[test]
fn the_frame_of_the_bench() {
    let driver = Driver::new();
    let device = &driver.device;
    let (pool, commands) = driver.commands();
    for found in [
        magic(driver.instance.handle()),
        magic(driver.physical),
        magic(device.handle()),
        magic(driver.queue),
        magic(commands),
    ] {
        assert_eq!(found, 0x01CD_C0DE);
    }
    // SAFETY, for the rest: good structures, and handles used with what made them.
    unsafe {
        let properties = driver.instance.get_physical_device_properties(driver.physical);
        assert_eq!(properties.api_version, vk::API_VERSION_1_3);
        assert_eq!(properties.device_name_as_c_str().unwrap(), c"notvm (Fake GPU)");
        assert_eq!(properties.limits.min_uniform_buffer_offset_alignment, 16);
        let memory = driver.instance.get_physical_device_memory_properties(driver.physical);
        assert_eq!((memory.memory_type_count, memory.memory_heap_count), (1, 1));

        let image = device.create_image(&Driver::image_info(), None).unwrap();
        let image_memory = driver.memory(device.get_image_memory_requirements(image));
        device.bind_image_memory(image, image_memory, 0).unwrap();
        let range =
            vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR).level_count(1).layer_count(1);
        let info = vk::ImageViewCreateInfo::default()
            .image(image)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(FORMAT)
            .subresource_range(range);
        let view = device.create_image_view(&info, None).unwrap();

        let parts = Parts::new(&driver);
        let pipeline = parts.pipeline(&driver, Change::Nothing).unwrap();
        let (vertices, vertex_memory, address) = driver.buffer(65536);
        address.write_bytes(1, 65536);
        let (uniforms, uniform_memory, _) = driver.buffer(131_072);
        let (picture, picture_memory, pixels) = driver.buffer(u64::from(WIDTH * HEIGHT * 4));

        let sizes =
            [vk::DescriptorPoolSize::default().ty(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC).descriptor_count(1)];
        let info = vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes);
        let descriptors = device.create_descriptor_pool(&info, None).unwrap();
        let layouts = [parts.set_layout];
        let info = vk::DescriptorSetAllocateInfo::default().descriptor_pool(descriptors).set_layouts(&layouts);
        let set = device.allocate_descriptor_sets(&info).unwrap()[0];
        // The pool has room for one.
        assert_eq!(device.allocate_descriptor_sets(&info), Err(vk::Result::ERROR_OUT_OF_POOL_MEMORY));
        let range = [vk::DescriptorBufferInfo::default().buffer(uniforms).range(16)];
        let write = [vk::WriteDescriptorSet::default()
            .dst_set(set)
            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
            .buffer_info(&range)];
        device.update_descriptor_sets(&write, &[]);
        let fence = device.create_fence(&vk::FenceCreateInfo::default(), None).unwrap();
        assert_eq!(device.get_fence_status(fence), Ok(false));

        for _ in 0..2 {
            let once = vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT;
            device.begin_command_buffer(commands, &vk::CommandBufferBeginInfo::default().flags(once)).unwrap();
            let graphics = vk::PipelineBindPoint::GRAPHICS;
            device.cmd_bind_pipeline(commands, graphics, pipeline);
            let colors = [vk::RenderingAttachmentInfo::default()
                .image_view(view)
                .image_layout(vk::ImageLayout::GENERAL)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .store_op(vk::AttachmentStoreOp::STORE)];
            let rendering = vk::RenderingInfo::default().render_area(AREA).layer_count(1).color_attachments(&colors);
            device.cmd_begin_rendering(commands, &rendering);
            for i in 0..2000u32 {
                device.cmd_bind_vertex_buffers(commands, 0, &[vertices], &[u64::from(i & 15) * 48]);
                device.cmd_bind_descriptor_sets(commands, graphics, parts.layout, 0, &[set], &[(i & 255) * 16]);
                device.cmd_push_constants(commands, parts.layout, vk::ShaderStageFlags::VERTEX, 0, &[0; 64]);
                device.cmd_draw(commands, 3, 1, 0, 0);
            }
            device.cmd_end_rendering(commands);
            let stage = vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT;
            device.cmd_pipeline_barrier(commands, stage, stage, vk::DependencyFlags::empty(), &[], &[], &[]);
            let layers = vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1);
            let extent = vk::Extent3D { width: WIDTH, height: HEIGHT, depth: 1 };
            let region = [vk::BufferImageCopy::default().image_subresource(layers).image_extent(extent)];
            device.cmd_copy_image_to_buffer(commands, image, vk::ImageLayout::GENERAL, picture, &region);
            device.end_command_buffer(commands).unwrap();

            let buffers = [commands];
            let submit = [vk::SubmitInfo::default().command_buffers(&buffers)];
            device.queue_submit(driver.queue, &submit, fence).unwrap();
            device.wait_for_fences(&[fence], true, u64::MAX).unwrap();
            assert_eq!(device.get_fence_status(fence), Ok(true));
            device.reset_fences(&[fence]).unwrap();
        }
        // It was recorded to be submitted once.
        let buffers = [commands];
        let submit = [vk::SubmitInfo::default().command_buffers(&buffers)];
        assert!(device.queue_submit(driver.queue, &submit, vk::Fence::null()).is_err());
        assert_eq!(pixels.read(), 0);

        device.queue_wait_idle(driver.queue).unwrap();
        device.device_wait_idle().unwrap();
        device.destroy_fence(fence, None);
        device.free_descriptor_sets(descriptors, &[set]).unwrap();
        device.destroy_descriptor_pool(descriptors, None);
        device.destroy_pipeline(pipeline, None);
        for module in parts.modules {
            device.destroy_shader_module(module, None);
        }
        device.destroy_pipeline_layout(parts.layout, None);
        device.destroy_descriptor_set_layout(parts.set_layout, None);
        device.destroy_image_view(view, None);
        device.destroy_image(image, None);
        for (buffer, memory) in [(vertices, vertex_memory), (uniforms, uniform_memory), (picture, picture_memory)] {
            device.unmap_memory(memory);
            device.destroy_buffer(buffer, None);
            device.free_memory(memory, None);
        }
        device.free_memory(image_memory, None);
        device.free_command_buffers(pool, &[commands]);
        device.destroy_command_pool(pool, None);
    }
    driver.end();
}

#[test]
fn two_semaphores_between_two_submits() {
    let driver = Driver::new();
    let device = &driver.device;
    let (pool, commands) = driver.commands();
    // SAFETY: good structures and handles.
    unsafe {
        let one = device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None).unwrap();
        let two = device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None).unwrap();
        device.begin_command_buffer(commands, &vk::CommandBufferBeginInfo::default()).unwrap();
        device.end_command_buffer(commands).unwrap();
        let (ones, twos, buffers) = ([one], [two], [commands]);
        let stages = [vk::PipelineStageFlags::ALL_COMMANDS];
        let submits = [
            vk::SubmitInfo::default().command_buffers(&buffers).signal_semaphores(&ones),
            vk::SubmitInfo::default().wait_semaphores(&ones).wait_dst_stage_mask(&stages).signal_semaphores(&twos),
        ];
        device.queue_submit(driver.queue, &submits, vk::Fence::null()).unwrap();
        // The same buffer twice in one call is refused.
        let twice = [commands, commands];
        let submit = [vk::SubmitInfo::default().command_buffers(&twice)];
        let answer = device.queue_submit(driver.queue, &submit, vk::Fence::null());
        assert_eq!(answer, Err(vk::Result::ERROR_FEATURE_NOT_PRESENT));
        device.destroy_semaphore(one, None);
        device.destroy_semaphore(two, None);
        // A destroyed one is found out.
        let submit = [vk::SubmitInfo::default().signal_semaphores(&ones)];
        assert!(device.queue_submit(driver.queue, &submit, vk::Fence::null()).is_err());
        device.destroy_command_pool(pool, None);
    }
    driver.end();
}

#[test]
fn a_render_pass_is_recorded_and_its_pipeline_made() {
    let driver = Driver::new();
    let device = &driver.device;
    let (pool, commands) = driver.commands();
    // SAFETY: good structures and handles.
    unsafe {
        let image = device.create_image(&Driver::image_info(), None).unwrap();
        let memory = driver.memory(device.get_image_memory_requirements(image));
        device.bind_image_memory(image, memory, 0).unwrap();
        let range =
            vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR).level_count(1).layer_count(1);
        let info = vk::ImageViewCreateInfo::default()
            .image(image)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(FORMAT)
            .subresource_range(range);
        let view = device.create_image_view(&info, None).unwrap();

        let attachments = [vk::AttachmentDescription::default()
            .format(FORMAT)
            .samples(vk::SampleCountFlags::TYPE_1)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .store_op(vk::AttachmentStoreOp::STORE)];
        let colors = [vk::AttachmentReference { attachment: 0, layout: vk::ImageLayout::GENERAL }];
        let subpass = vk::SubpassDescription::default().color_attachments(&colors);
        let subpasses = [subpass, subpass];
        let info = vk::RenderPassCreateInfo::default().attachments(&attachments).subpasses(&subpasses);
        let pass = device.create_render_pass(&info, None).unwrap();
        let views = [view];
        let info = vk::FramebufferCreateInfo::default()
            .render_pass(pass)
            .attachments(&views)
            .width(WIDTH)
            .height(HEIGHT)
            .layers(1);
        let framebuffer = device.create_framebuffer(&info, None).unwrap();

        let clears = [vk::ClearValue { color: vk::ClearColorValue { float32: [0.0, 0.0, 0.0, 1.0] } }];
        let begin = vk::RenderPassBeginInfo::default()
            .render_pass(pass)
            .framebuffer(framebuffer)
            .render_area(AREA)
            .clear_values(&clears);
        let info = vk::CommandBufferBeginInfo::default();
        let inline = vk::SubpassContents::INLINE;
        device.begin_command_buffer(commands, &info).unwrap();
        device.cmd_begin_render_pass(commands, &begin, inline);
        // A barrier inside a pass is nothing to the core, which would refuse one.
        let all = vk::PipelineStageFlags::ALL_COMMANDS;
        device.cmd_pipeline_barrier(commands, all, all, vk::DependencyFlags::BY_REGION, &[], &[], &[]);
        device.cmd_next_subpass(commands, inline);
        device.cmd_end_render_pass(commands);
        device.end_command_buffer(commands).unwrap();
        let buffers = [vk::CommandBufferSubmitInfo::default().command_buffer(commands)];
        let submit = [vk::SubmitInfo2::default().command_buffer_infos(&buffers)];
        device.queue_submit2(driver.queue, &submit, vk::Fence::null()).unwrap();

        // Ending before the last subpass spoils the buffer.
        device.begin_command_buffer(commands, &info).unwrap();
        device.cmd_begin_render_pass(commands, &begin, inline);
        device.cmd_end_render_pass(commands);
        assert!(device.end_command_buffer(commands).is_err());

        device.destroy_framebuffer(framebuffer, None);
        device.destroy_render_pass(pass, None);
        device.destroy_image_view(view, None);
        device.destroy_image(image, None);
        device.free_memory(memory, None);
        device.destroy_command_pool(pool, None);
    }
    driver.end();
}

#[test]
fn a_timeline_is_waited_for_signaled_and_read() {
    let driver = Driver::new();
    let device = &driver.device;
    // SAFETY: good structures and handles.
    unsafe {
        let mut kind =
            vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE).initial_value(3);
        let info = vk::SemaphoreCreateInfo::default().push_next(&mut kind);
        let timeline = device.create_semaphore(&info, None).unwrap();
        let semaphores = [timeline];
        assert_eq!(device.get_semaphore_counter_value(timeline), Ok(3));
        let wait = |value: u64| {
            let values = [value];
            let info = vk::SemaphoreWaitInfo::default().semaphores(&semaphores).values(&values);
            device.wait_semaphores(&info, 0)
        };
        assert_eq!(wait(3), Ok(()));
        assert_eq!(wait(4), Err(vk::Result::TIMEOUT));
        device.signal_semaphore(&vk::SemaphoreSignalInfo::default().semaphore(timeline).value(5)).unwrap();
        assert_eq!(wait(5), Ok(()));

        // By the old submit, with the values in its chain, and by the new one.
        let (waits, signals) = ([5], [6]);
        let mut values =
            vk::TimelineSemaphoreSubmitInfo::default().wait_semaphore_values(&waits).signal_semaphore_values(&signals);
        let stages = [vk::PipelineStageFlags::ALL_COMMANDS];
        let submit = [vk::SubmitInfo::default()
            .wait_semaphores(&semaphores)
            .wait_dst_stage_mask(&stages)
            .signal_semaphores(&semaphores)
            .push_next(&mut values)];
        device.queue_submit(driver.queue, &submit, vk::Fence::null()).unwrap();
        let waits = [vk::SemaphoreSubmitInfo::default().semaphore(timeline).value(6)];
        let signals = [vk::SemaphoreSubmitInfo::default().semaphore(timeline).value(9)];
        let submit = [vk::SubmitInfo2::default().wait_semaphore_infos(&waits).signal_semaphore_infos(&signals)];
        device.queue_submit2(driver.queue, &submit, vk::Fence::null()).unwrap();
        assert_eq!(device.get_semaphore_counter_value(timeline), Ok(9));
        device.destroy_semaphore(timeline, None);
    }
    driver.end();
}

/// Before, the first submit sat in `vkQueueSubmit` and lost the device after ten seconds.
#[test]
fn a_submit_that_waits_for_the_host_returns_and_is_made_by_the_signal() {
    let driver = Driver::new();
    let device = &driver.device;
    // SAFETY: good structures and handles.
    unsafe {
        let mut kind = vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE);
        let info = vk::SemaphoreCreateInfo::default().push_next(&mut kind);
        let timeline = device.create_semaphore(&info, None).unwrap();
        let fences = [(); 2].map(|()| device.create_fence(&vk::FenceCreateInfo::default(), None).unwrap());
        let at = |value: u64| [vk::SemaphoreSubmitInfo::default().semaphore(timeline).value(value)];
        let (one, two, three) = (at(1), at(2), at(3));
        let submit = [vk::SubmitInfo2::default().wait_semaphore_infos(&one).signal_semaphore_infos(&two)];
        device.queue_submit2(driver.queue, &submit, fences[0]).unwrap();
        // It waits for nothing, and still keeps its place behind the first.
        let submit = [vk::SubmitInfo2::default().signal_semaphore_infos(&three)];
        device.queue_submit2(driver.queue, &submit, fences[1]).unwrap();
        assert_eq!(device.get_semaphore_counter_value(timeline), Ok(0));
        assert_eq!(device.get_fence_status(fences[0]), Ok(false));
        assert_eq!(device.get_fence_status(fences[1]), Ok(false));

        device.signal_semaphore(&vk::SemaphoreSignalInfo::default().semaphore(timeline).value(1)).unwrap();
        device.wait_for_fences(&fences, true, u64::MAX).unwrap();
        assert_eq!(device.get_semaphore_counter_value(timeline), Ok(3));
        device.queue_wait_idle(driver.queue).unwrap();
        for fence in fences {
            device.destroy_fence(fence, None);
        }
        device.destroy_semaphore(timeline, None);
    }
    driver.end();
}

#[test]
fn a_sync_file_of_minus_one_is_taken_and_given() {
    let driver = Driver::new();
    let device = &driver.device;
    let instance = &driver.instance;
    let semaphores_fd = ash::khr::external_semaphore_fd::Device::new(instance, device);
    let fences_fd = ash::khr::external_fence_fd::Device::new(instance, device);
    // SAFETY: good structures and handles.
    unsafe {
        let kind = vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD;
        let info = vk::PhysicalDeviceExternalSemaphoreInfo::default().handle_type(kind);
        let mut properties = vk::ExternalSemaphoreProperties::default();
        instance.get_physical_device_external_semaphore_properties(driver.physical, &info, &mut properties);
        assert!(properties.external_semaphore_features.contains(vk::ExternalSemaphoreFeatureFlags::IMPORTABLE));

        let semaphore = device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None).unwrap();
        let import = vk::ImportSemaphoreFdInfoKHR::default().semaphore(semaphore).handle_type(kind).fd(-1);
        semaphores_fd.import_semaphore_fd(&import).unwrap();
        let get = vk::SemaphoreGetFdInfoKHR::default().semaphore(semaphore).handle_type(kind);
        assert_eq!(semaphores_fd.get_semaphore_fd(&get), Ok(-1));
        assert!(semaphores_fd.import_semaphore_fd(&import.fd(0)).is_err());

        let kind = vk::ExternalFenceHandleTypeFlags::SYNC_FD;
        let fence = device.create_fence(&vk::FenceCreateInfo::default(), None).unwrap();
        let import = vk::ImportFenceFdInfoKHR::default().fence(fence).handle_type(kind).fd(-1);
        fences_fd.import_fence_fd(&import).unwrap();
        assert_eq!(device.wait_for_fences(&[fence], true, u64::MAX), Ok(()));
        let get = vk::FenceGetFdInfoKHR::default().fence(fence).handle_type(kind);
        assert_eq!(fences_fd.get_fence_fd(&get), Ok(-1));
        // Giving it away left the fence unsignaled.
        assert_eq!(device.get_fence_status(fence), Ok(false));
        device.destroy_fence(fence, None);
        device.destroy_semaphore(semaphore, None);
    }
    driver.end();
}

#[test]
fn a_buffer_is_filled_with_a_word() {
    let driver = Driver::new();
    let device = &driver.device;
    let (pool, commands) = driver.commands();
    let (buffer, memory, address) = driver.buffer(64);
    // SAFETY: good structures and handles; the memory is mapped and 64 bytes long.
    unsafe {
        let info = vk::CommandBufferBeginInfo::default();
        device.begin_command_buffer(commands, &info).unwrap();
        device.cmd_fill_buffer(commands, buffer, 0, vk::WHOLE_SIZE, 7);
        device.cmd_fill_buffer(commands, buffer, 8, 4, 0x0102_0304);
        device.end_command_buffer(commands).unwrap();
        let buffers = [commands];
        let submit = [vk::SubmitInfo::default().command_buffers(&buffers)];
        device.queue_submit(driver.queue, &submit, vk::Fence::null()).unwrap();
        device.device_wait_idle().unwrap();
        let words = std::slice::from_raw_parts(address.cast::<u32>(), 16);
        assert_eq!(&words[..4], &[7, 7, 0x0102_0304, 7]);
        assert_eq!(words[15], 7);

        // Past the end.
        device.begin_command_buffer(commands, &info).unwrap();
        device.cmd_fill_buffer(commands, buffer, 60, 8, 0);
        assert!(device.end_command_buffer(commands).is_err());
        device.destroy_buffer(buffer, None);
        device.free_memory(memory, None);
        device.destroy_command_pool(pool, None);
    }
    driver.end();
}

#[test]
fn destroyed_handles_name_nothing() {
    let driver = Driver::new();
    let device = &driver.device;
    let (pool, commands) = driver.commands();
    // SAFETY: handles that are destroyed, which the driver is to find out.
    unsafe {
        let (buffer, memory, _) = driver.buffer(64);
        device.destroy_buffer(buffer, None);
        device.destroy_buffer(buffer, None);
        assert_eq!(device.get_buffer_memory_requirements(buffer).size, 0);
        assert!(device.bind_buffer_memory(buffer, memory, 0).is_err());
        device.free_memory(memory, None);
        device.free_memory(memory, None);
        assert!(device.map_memory(memory, 0, 1, vk::MemoryMapFlags::empty()).is_err());

        let fence = device.create_fence(&vk::FenceCreateInfo::default(), None).unwrap();
        device.destroy_fence(fence, None);
        device.destroy_fence(fence, None);
        assert!(device.get_fence_status(fence).is_err());
        assert!(device.wait_for_fences(&[fence], true, 0).is_err());
        assert!(device.reset_fences(&[fence]).is_err());

        device.free_command_buffers(pool, &[commands]);
        device.free_command_buffers(pool, &[commands]);
        device.destroy_command_pool(pool, None);
        device.destroy_command_pool(pool, None);
        let info = vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1);
        assert!(device.allocate_command_buffers(&info).is_err());

        let parts = Parts::new(&driver);
        let info = vk::DescriptorPoolCreateInfo::default().max_sets(1);
        let descriptors = device.create_descriptor_pool(&info, None).unwrap();
        device.destroy_descriptor_pool(descriptors, None);
        device.destroy_descriptor_pool(descriptors, None);
        let layouts = [parts.set_layout];
        let info = vk::DescriptorSetAllocateInfo::default().descriptor_pool(descriptors).set_layouts(&layouts);
        assert!(device.allocate_descriptor_sets(&info).is_err());
        device.destroy_shader_module(parts.modules[0], None);
        assert!(parts.pipeline(&driver, Change::Nothing).is_err());
    }
    driver.end();
}

#[test]
fn null_handles_do_nothing() {
    let driver = Driver::new();
    let device = &driver.device;
    let table = device.fp_v1_0();
    let core = driver.instance.fp_v1_0();
    // SAFETY: null handles and null places, which the driver is to find out.
    unsafe {
        device.destroy_buffer(vk::Buffer::null(), None);
        device.destroy_image(vk::Image::null(), None);
        device.destroy_image_view(vk::ImageView::null(), None);
        device.destroy_fence(vk::Fence::null(), None);
        device.destroy_pipeline(vk::Pipeline::null(), None);
        device.destroy_command_pool(vk::CommandPool::null(), None);
        device.destroy_descriptor_pool(vk::DescriptorPool::null(), None);
        device.free_memory(vk::DeviceMemory::null(), None);

        let none = vk::CommandBuffer::null();
        assert_ne!((table.end_command_buffer)(none), vk::Result::SUCCESS);
        (table.cmd_draw)(none, 3, 1, 0, 0);
        assert_ne!((table.queue_wait_idle)(vk::Queue::null()), vk::Result::SUCCESS);
        assert_ne!((table.device_wait_idle)(vk::Device::null()), vk::Result::SUCCESS);
        (table.destroy_device)(vk::Device::null(), std::ptr::null());
        (core.destroy_instance)(vk::Instance::null(), std::ptr::null());
        let mut count = 0;
        let answer = (core.enumerate_physical_devices)(vk::Instance::null(), &mut count, std::ptr::null_mut());
        assert_ne!(answer, vk::Result::SUCCESS);
        let mut buffer = vk::Buffer::null();
        let answer = (table.create_buffer)(device.handle(), std::ptr::null(), std::ptr::null(), &mut buffer);
        assert_ne!(answer, vk::Result::SUCCESS);
    }
    driver.end();
}

/// A structure of a chain that nobody knows, with something behind its head.
#[repr(C)]
struct Stranger {
    s_type: vk::StructureType,
    next: *mut Stranger,
    body: [u32; 8],
}

#[test]
fn unknown_structures_of_a_chain_are_passed_over() {
    let driver = Driver::new();
    let mut stranger =
        Stranger { s_type: vk::StructureType::from_raw(UNKNOWN), next: std::ptr::null_mut(), body: [7; 8] };
    // A chain that bites its tail.
    stranger.next = &mut stranger;
    let chained = std::ptr::from_mut(&mut stranger).cast();
    // SAFETY: good structures; the strange one is as long as it needs to be.
    unsafe {
        let mut properties = vk::PhysicalDeviceProperties2 { p_next: chained, ..Default::default() };
        driver.instance.get_physical_device_properties2(driver.physical, &mut properties);
        let mut features = vk::PhysicalDeviceFeatures2 { p_next: chained, ..Default::default() };
        driver.instance.get_physical_device_features2(driver.physical, &mut features);
        let info = vk::MemoryAllocateInfo { p_next: chained.cast_const(), allocation_size: 1, ..Default::default() };
        let memory = driver.device.allocate_memory(&info, None).unwrap();
        driver.device.free_memory(memory, None);
        let priorities = [1.0];
        let queues = [vk::DeviceQueueCreateInfo::default().queue_priorities(&priorities)];
        let mut info = vk::DeviceCreateInfo::default().queue_create_infos(&queues);
        info.p_next = chained.cast_const();
        let device = driver.instance.create_device(driver.physical, &info, None).unwrap();
        device.destroy_device(None);
    }
    assert_eq!(stranger.body, [7; 8]);
    driver.end();
}

#[test]
fn what_is_offered_is_little() {
    let driver = Driver::new();
    let instance = &driver.instance;
    // SAFETY: good structures and handles.
    unsafe {
        let mut eleven = vk::PhysicalDeviceVulkan11Features::default().multiview(true);
        let mut thirteen = vk::PhysicalDeviceVulkan13Features::default().synchronization2(true);
        let mut features = vk::PhysicalDeviceFeatures2::default().push_next(&mut eleven).push_next(&mut thirteen);
        instance.get_physical_device_features2(driver.physical, &mut features);
        assert_eq!(features.features.geometry_shader, vk::FALSE);
        assert_eq!((eleven.multiview, thirteen.synchronization2, thirteen.dynamic_rendering), (0, 1, 1));

        assert_eq!(instance.enumerate_device_extension_properties(driver.physical).unwrap().len(), 2);
        let families = instance.get_physical_device_queue_family_properties(driver.physical);
        assert_eq!(families.len(), 1);
        let bgra = instance.get_physical_device_format_properties(driver.physical, FORMAT);
        assert!(bgra.optimal_tiling_features.contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT));
        assert!(bgra.optimal_tiling_features.contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND));
        let depth = instance.get_physical_device_format_properties(driver.physical, vk::Format::D32_SFLOAT);
        assert!(depth.optimal_tiling_features.contains(vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT));
        assert!(!depth.optimal_tiling_features.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE));

        // Asked with no room, the count; with too little, `VK_INCOMPLETE`.
        let table = instance.fp_v1_0();
        let mut count = 0;
        let answer = (table.enumerate_physical_devices)(instance.handle(), &mut count, std::ptr::null_mut());
        assert_eq!((answer, count), (vk::Result::SUCCESS, 1));
        let mut physical = vk::PhysicalDevice::null();
        count = 0;
        let answer = (table.enumerate_physical_devices)(instance.handle(), &mut count, &mut physical);
        assert_eq!((answer, count), (vk::Result::INCOMPLETE, 0));
    }
    driver.end();
}

#[test]
fn what_is_not_offered_is_refused() {
    let driver = Driver::new();
    let device = &driver.device;
    let refused = Err(vk::Result::ERROR_FEATURE_NOT_PRESENT);
    // SAFETY: good structures and handles.
    unsafe {
        let priorities = [1.0];
        let queues = [vk::DeviceQueueCreateInfo::default().queue_priorities(&priorities)];
        let geometry = vk::PhysicalDeviceFeatures::default().geometry_shader(true);
        let info = vk::DeviceCreateInfo::default().queue_create_infos(&queues).enabled_features(&geometry);
        assert_eq!(driver.instance.create_device(driver.physical, &info, None).err(), refused.err());
        let mut twelve = vk::PhysicalDeviceVulkan12Features::default().descriptor_indexing(true);
        let info = vk::DeviceCreateInfo::default().queue_create_infos(&queues).push_next(&mut twelve);
        assert_eq!(driver.instance.create_device(driver.physical, &info, None).err(), refused.err());
        let extensions = [c"VK_KHR_swapchain".as_ptr()];
        let info = vk::DeviceCreateInfo::default().queue_create_infos(&queues).enabled_extension_names(&extensions);
        let answer = driver.instance.create_device(driver.physical, &info, None).err();
        assert_eq!(answer, Some(vk::Result::ERROR_EXTENSION_NOT_PRESENT));

        let parts = Parts::new(&driver);
        // Without a depth attachment the depth state says nothing.
        parts.pipeline(&driver, Change::Depth).unwrap();
        parts.pipeline(&driver, Change::Blend).unwrap();
        parts.pipeline(&driver, Change::NoDepth).unwrap();
        parts.pipeline(&driver, Change::NoColor).unwrap();
        for change in [Change::Samples, Change::Lines] {
            assert_eq!(parts.pipeline(&driver, change).map(drop), refused, "{change:?}");
        }
        device.create_sampler(&vk::SamplerCreateInfo::default(), None).unwrap();
        let edge = vk::SamplerAddressMode::CLAMP_TO_EDGE;
        let pixels = vk::SamplerCreateInfo::default()
            .address_mode_u(edge)
            .address_mode_v(edge)
            .address_mode_w(edge)
            .unnormalized_coordinates(true);
        device.create_sampler(&pixels, None).unwrap();
        let linear_levels = Driver::image_info().tiling(vk::ImageTiling::LINEAR).mip_levels(2);
        assert_eq!(device.create_image(&linear_levels, None).map(drop), refused);
        assert_eq!(device.create_query_pool(&vk::QueryPoolCreateInfo::default(), None).map(drop), refused);
        // A command of a kind that is not there makes the end fail, and nothing can be submitted.
        let (pool, commands) = driver.commands();
        let begin = vk::CommandBufferBeginInfo::default();
        device.begin_command_buffer(commands, &begin).unwrap();
        device.cmd_dispatch(commands, 1, 1, 1);
        assert_eq!(device.end_command_buffer(commands), refused);
        let buffers = [commands];
        let submit = [vk::SubmitInfo::default().command_buffers(&buffers)];
        assert!(device.queue_submit(driver.queue, &submit, vk::Fence::null()).is_err());
        // The next recording is a new one.
        device.begin_command_buffer(commands, &begin).unwrap();
        device.end_command_buffer(commands).unwrap();
        device.queue_submit(driver.queue, &submit, vk::Fence::null()).unwrap();

        // A set that was asked to hold what cannot be written spoils the buffer that binds it.
        let sizes =
            [vk::DescriptorPoolSize::default().ty(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC).descriptor_count(1)];
        let info = vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes);
        let descriptors = device.create_descriptor_pool(&info, None).unwrap();
        let layouts = [parts.set_layout];
        let info = vk::DescriptorSetAllocateInfo::default().descriptor_pool(descriptors).set_layouts(&layouts);
        let set = device.allocate_descriptor_sets(&info).unwrap()[0];
        let images = [vk::DescriptorImageInfo::default()];
        let write = [vk::WriteDescriptorSet::default()
            .dst_set(set)
            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
            .image_info(&images)];
        device.update_descriptor_sets(&write, &[]);
        device.begin_command_buffer(commands, &begin).unwrap();
        let graphics = vk::PipelineBindPoint::GRAPHICS;
        device.cmd_bind_descriptor_sets(commands, graphics, parts.layout, 0, &[set], &[0]);
        assert_eq!(device.end_command_buffer(commands), refused);
        device.destroy_command_pool(pool, None);
    }
    driver.end();
}

#[test]
fn what_an_object_would_need_is_answered_without_it() {
    let driver = Driver::new();
    let device = &driver.device;
    let dirty = || {
        let needs = vk::MemoryRequirements { size: 0xdead, alignment: 0xbeef, memory_type_bits: 0xffff };
        vk::MemoryRequirements2::default().memory_requirements(needs)
    };
    let zero = |needs: vk::MemoryRequirements| (needs.size, needs.alignment, needs.memory_type_bits) == (0, 0, 0);
    // SAFETY: good structures and handles.
    unsafe {
        let good = vk::BufferCreateInfo::default().size(100).usage(vk::BufferUsageFlags::VERTEX_BUFFER);
        let sparse = good.flags(vk::BufferCreateFlags::SPARSE_BINDING);
        let mut out = dirty();
        let info = vk::DeviceBufferMemoryRequirements::default().create_info(&good);
        device.get_device_buffer_memory_requirements(&info, &mut out);
        assert!(out.memory_requirements.size >= 100 && out.memory_requirements.memory_type_bits == 1);
        let mut out = dirty();
        let info = vk::DeviceBufferMemoryRequirements::default().create_info(&sparse);
        device.get_device_buffer_memory_requirements(&info, &mut out);
        assert!(zero(out.memory_requirements));

        let mut out = dirty();
        let good = Driver::image_info();
        let info = vk::DeviceImageMemoryRequirements::default().create_info(&good);
        device.get_device_image_memory_requirements(&info, &mut out);
        assert!(out.memory_requirements.size >= u64::from(WIDTH * HEIGHT * 4));
        assert_eq!(device.get_device_image_sparse_memory_requirements_len(&info), 0);
        let mut out = dirty();
        let samples = Driver::image_info().samples(vk::SampleCountFlags::TYPE_4);
        let info = vk::DeviceImageMemoryRequirements::default().create_info(&samples);
        device.get_device_image_memory_requirements(&info, &mut out);
        assert!(zero(out.memory_requirements));
    }
    driver.end();
}

#[test]
fn what_is_chained_to_an_answer_is_written() {
    let driver = Driver::new();
    let device = &driver.device;
    // SAFETY: good structures and handles.
    unsafe {
        let mut count = vk::DescriptorSetVariableDescriptorCountLayoutSupport {
            max_variable_descriptor_count: 0xdead,
            ..Default::default()
        };
        let mut support = vk::DescriptorSetLayoutSupport::default().push_next(&mut count);
        device.get_descriptor_set_layout_support(&vk::DescriptorSetLayoutCreateInfo::default(), &mut support);
        assert_eq!(count.max_variable_descriptor_count, 0);

        // The feedback is cleared even of a pipeline that is refused.
        let dirty = vk::PipelineCreationFeedback { flags: vk::PipelineCreationFeedbackFlags::VALID, duration: 77 };
        let (mut whole, mut stages) = (dirty, [dirty; 2]);
        let mut feedback = vk::PipelineCreationFeedbackCreateInfo::default()
            .pipeline_creation_feedback(&mut whole)
            .pipeline_stage_creation_feedbacks(&mut stages);
        let info = [vk::GraphicsPipelineCreateInfo::default().push_next(&mut feedback)];
        assert!(device.create_graphics_pipelines(vk::PipelineCache::null(), &info, None).is_err());
        for one in [whole, stages[0], stages[1]] {
            assert_eq!((one.flags.as_raw(), one.duration), (0, 0));
        }
    }
    driver.end();
}

#[test]
fn the_device_finds_its_own_finder() {
    let driver = Driver::new();
    let get = driver.instance.fp_v1_0().get_device_proc_addr;
    // SAFETY: a living device and a C string.
    let found = unsafe { get(driver.device.handle(), c"vkGetDeviceProcAddr".as_ptr()) };
    assert!(found.is_some());
    driver.end();
}

#[test]
fn a_name_is_not_an_extension() {
    let entry = entry();
    let names: [&CStr; 1] = [c"VK_KHR_surface"];
    let names = names.map(CStr::as_ptr);
    let info = vk::InstanceCreateInfo::default().enabled_extension_names(&names);
    // SAFETY: a good structure.
    let answer = unsafe { entry.create_instance(&info, None) };
    assert_eq!(answer.err(), Some(vk::Result::ERROR_EXTENSION_NOT_PRESENT));
}
