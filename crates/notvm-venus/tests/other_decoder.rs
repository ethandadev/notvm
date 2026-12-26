//! A recorded stream and what is in it, field by field. The same file of fields is what
//! virglrenderer's generated decoder (`vn_protocol_renderer.h`, 1.3.0) prints for the same bytes:
//! it was fed to it by a small C program that is kept outside of this repository.
//!
//! The comparison found that an output structure does not carry the counts of its arrays of a
//! constant size. That program answers no command and only reads.
//!
//! `data/bench_small.bin` is the bench with three draws and a few structures with chains, with no
//! command asking for a reply. To write both files anew: `NOTVM_VENUS_RECORD=1 cargo test`.

mod common;

use std::fmt::Write as _;

use notvm_venus::generated::*;
use notvm_venus::wire::Reader;

use common::*;

/// The fields of the commands that are compared, one line a command.
fn fields(command: &Command) -> Option<String> {
    let mut out = command.name().to_owned();
    macro_rules! f {
        ($($name:literal $value:expr),* $(,)?) => {{ $( write!(out, " {}={}", $name, $value).unwrap(); )* }};
    }
    fn list<T: std::fmt::Display>(values: impl IntoIterator<Item = T>) -> String {
        let values: Vec<String> = values.into_iter().map(|v| v.to_string()).collect();
        format!("[{}]", values.join(","))
    }
    fn text(value: &Option<Vec<u8>>) -> String {
        value.as_ref().map_or("-".into(), |v| String::from_utf8_lossy(v).into_owned())
    }
    match command {
        Command::CreateInstance(c) => {
            let i = &c.create_info;
            let a = i.application_info.as_ref().expect("an application");
            f!("flags" i.flags, "app" text(&a.application_name), "api" a.api_version,
               "extensions" list(i.enabled_extension_names.iter().map(|n| String::from_utf8_lossy(n))),
               "instance" c.instance);
        }
        Command::EnumeratePhysicalDevices(c) => {
            f!("instance" c.instance, "count" c.physical_device_count, "ids" list(&c.physical_devices_ids));
        }
        Command::GetPhysicalDeviceProperties2(c) => {
            f!("physical" c.physical_device, "chain" list(c.properties.next.iter().map(|n| n.stype())));
            for n in &c.properties.next {
                if let VkPhysicalDeviceProperties2Next::PhysicalDeviceVulkan14Properties(p) = n {
                    f!("src" p.copy_src_layout_count, "src_room" p.copy_src_layouts.len(),
                       "dst" p.copy_dst_layout_count, "dst_room" p.copy_dst_layouts.len());
                }
            }
        }
        Command::GetPhysicalDeviceFeatures2(c) => {
            f!("physical" c.physical_device, "chain" list(c.features.next.iter().map(|n| n.stype())));
        }
        Command::GetPhysicalDeviceQueueFamilyProperties2(c) => {
            f!("physical" c.physical_device, "count" c.queue_family_property_count);
        }
        Command::CreateDevice(c) => {
            let i = &c.create_info;
            f!("physical" c.physical_device, "chain" list(i.next.iter().map(|n| n.stype())));
            for n in &i.next {
                if let VkDeviceCreateInfoNext::PhysicalDeviceVulkan13Features(v) = n {
                    f!("dynamic_rendering" v.dynamic_rendering, "synchronization2" v.synchronization2);
                }
            }
            for q in &i.queue_create_infos {
                f!("family" q.queue_family_index, "queues" q.queue_count, "priorities" list(&q.queue_priorities));
            }
            f!("device" c.device);
        }
        Command::GetDeviceQueue2(c) => {
            let i = &c.queue_info;
            f!("device" c.device, "family" i.queue_family_index, "index" i.queue_index, "queue" c.queue);
        }
        Command::CreateImage(c) => {
            let i = &c.create_info;
            f!("device" c.device, "type" i.image_type, "format" i.format, "width" i.extent.width,
               "height" i.extent.height, "mips" i.mip_levels, "layers" i.array_layers, "samples" i.samples,
               "tiling" i.tiling, "usage" i.usage, "image" c.image);
        }
        Command::AllocateMemory(c) => {
            let i = &c.allocate_info;
            f!("device" c.device, "size" i.allocation_size, "type" i.memory_type_index,
               "chain" list(i.next.iter().map(|n| n.stype())));
            for n in &i.next {
                match n {
                    VkMemoryAllocateInfoNext::MemoryDedicatedAllocateInfo(d) => {
                        f!("dedicated_image" d.image, "dedicated_buffer" d.buffer);
                    }
                    VkMemoryAllocateInfoNext::ImportMemoryResourceInfoMESA(m) => f!("resource" m.resource_id),
                    _ => {}
                }
            }
            f!("memory" c.memory);
        }
        Command::BindImageMemory2(c) => {
            for b in &c.bind_infos {
                f!("device" c.device, "image" b.image, "memory" b.memory, "offset" b.memory_offset);
            }
        }
        Command::CreateBuffer(c) => {
            let i = &c.create_info;
            f!("device" c.device, "flags" i.flags, "size" i.size, "usage" i.usage, "sharing" i.sharing_mode,
               "buffer" c.buffer);
        }
        Command::CreateImageView(c) => {
            let i = &c.create_info;
            f!("image" i.image, "type" i.view_type, "format" i.format,
               "aspect" i.subresource_range.aspect_mask, "levels" i.subresource_range.level_count,
               "layers" i.subresource_range.layer_count, "view" c.view);
        }
        Command::CreateDescriptorSetLayout(c) => {
            for b in &c.create_info.bindings {
                f!("binding" b.binding, "type" b.descriptor_type, "count" b.descriptor_count,
                   "stages" b.stage_flags);
            }
            f!("layout" c.set_layout);
        }
        Command::CreatePipelineLayout(c) => {
            let i = &c.create_info;
            f!("sets" list(&i.set_layouts));
            for r in &i.push_constant_ranges {
                f!("stages" r.stage_flags, "offset" r.offset, "size" r.size);
            }
            f!("layout" c.pipeline_layout);
        }
        Command::CreateShaderModule(c) => {
            let i = &c.create_info;
            f!("size" i.code_size, "code" list(&i.code), "module" c.shader_module);
        }
        Command::CreateGraphicsPipelines(c) => {
            let i = &c.create_infos[0];
            f!("chain" list(i.next.iter().map(|n| n.stype())));
            for n in &i.next {
                if let VkGraphicsPipelineCreateInfoNext::PipelineRenderingCreateInfo(r) = n {
                    f!("color_formats" list(&r.color_attachment_formats));
                }
            }
            for s in &i.stages {
                f!("stage" s.stage, "module" s.module, "name" text(&s.name));
            }
            let vertex = i.vertex_input_state.as_ref().expect("vertex input");
            for b in &vertex.vertex_binding_descriptions {
                f!("vbinding" b.binding, "stride" b.stride);
            }
            for a in &vertex.vertex_attribute_descriptions {
                f!("location" a.location, "attribute_format" a.format);
            }
            f!("topology" i.input_assembly_state.as_ref().expect("assembly").topology);
            let viewport = i.viewport_state.as_ref().expect("viewport");
            f!("vp_width" viewport.viewports[0].width, "vp_height" viewport.viewports[0].height,
               "max_depth" viewport.viewports[0].max_depth, "sc_width" viewport.scissors[0].extent.width);
            f!("line_width" i.rasterization_state.as_ref().expect("rasterization").line_width);
            f!("samples" i.multisample_state.as_ref().expect("multisample").rasterization_samples);
            let blend = i.color_blend_state.as_ref().expect("blend");
            f!("write_mask" blend.attachments[0].color_write_mask, "layout" i.layout,
               "pipelines" list(&c.pipelines));
        }
        Command::CreateDescriptorPool(c) => {
            let i = &c.create_info;
            f!("max_sets" i.max_sets, "type" i.pool_sizes[0].r#type, "count" i.pool_sizes[0].descriptor_count,
               "pool" c.descriptor_pool);
        }
        Command::AllocateDescriptorSets(c) => {
            let i = &c.allocate_info;
            f!("pool" i.descriptor_pool, "layouts" list(&i.set_layouts), "sets" list(&c.descriptor_sets));
        }
        Command::UpdateDescriptorSets(c) => {
            for w in &c.descriptor_writes {
                f!("set" w.dst_set, "binding" w.dst_binding, "count" w.descriptor_count, "type" w.descriptor_type);
                for b in &w.buffer_info {
                    f!("buffer" b.buffer, "offset" b.offset, "range" b.range);
                }
            }
        }
        Command::CreateSemaphore(c) => {
            for n in &c.create_info.next {
                let VkSemaphoreCreateInfoNext::SemaphoreTypeCreateInfo(t) = n else { continue };
                f!("type" t.semaphore_type, "value" t.initial_value);
            }
            f!("semaphore" c.semaphore);
        }
        Command::AllocateCommandBuffers(c) => {
            let i = &c.allocate_info;
            f!("pool" i.command_pool, "level" i.level, "count" i.command_buffer_count,
               "buffers" list(&c.command_buffers));
        }
        Command::CmdBindVertexBuffers(c) => {
            f!("command_buffer" c.command_buffer, "first" c.first_binding, "buffers" list(&c.buffers),
               "offsets" list(&c.offsets));
        }
        Command::CmdBindDescriptorSets(c) => {
            f!("command_buffer" c.command_buffer, "layout" c.layout, "sets" list(&c.descriptor_sets),
               "dynamic" list(&c.dynamic_offsets));
        }
        Command::CmdPushConstants(c) => {
            f!("layout" c.layout, "stages" c.stage_flags, "offset" c.offset, "size" c.size,
               "values" list(&c.values));
        }
        Command::CmdBeginRendering(c) => {
            let i = &c.rendering_info;
            let a = &i.color_attachments[0];
            f!("width" i.render_area.extent.width, "height" i.render_area.extent.height, "layers" i.layer_count,
               "view" a.image_view, "image_layout" a.image_layout, "load" a.load_op, "store" a.store_op);
        }
        Command::CmdDraw(c) => {
            f!("vertices" c.vertex_count, "instances" c.instance_count, "first" c.first_vertex);
        }
        Command::CmdPipelineBarrier(c) => {
            f!("src" c.src_stage_mask, "dst" c.dst_stage_mask);
            for b in &c.memory_barriers {
                f!("src_access" b.src_access_mask, "dst_access" b.dst_access_mask);
            }
            for b in &c.image_memory_barriers {
                f!("src_access" b.src_access_mask, "dst_access" b.dst_access_mask, "old" b.old_layout,
                   "new" b.new_layout, "family" b.src_queue_family_index, "image" b.image,
                   "layers" b.subresource_range.layer_count);
            }
        }
        Command::QueueSubmit(c) => {
            f!("queue" c.queue);
            for s in &c.submits {
                f!("chain" list(s.next.iter().map(|n| n.stype())));
                for n in &s.next {
                    if let VkSubmitInfoNext::TimelineSemaphoreSubmitInfo(t) = n {
                        f!("signal_values" list(&t.signal_semaphore_values));
                    }
                }
                f!("buffers" list(&s.command_buffers), "signal" list(&s.signal_semaphores));
            }
            f!("fence" c.fence);
        }
        Command::WaitForFences(c) => {
            f!("fences" list(&c.fences), "all" c.wait_all, "timeout" c.timeout);
        }
        Command::GetPhysicalDeviceFormatProperties2(c) => {
            f!("physical" c.physical_device, "format" c.format,
               "chain" list(c.format_properties.next.iter().map(|n| n.stype())));
            for n in &c.format_properties.next {
                if let VkFormatProperties2Next::DrmFormatModifierPropertiesListEXT(m) = n {
                    f!("modifiers" m.drm_format_modifier_count, "room" m.drm_format_modifier_properties.len());
                }
            }
        }
        Command::GetQueryPoolResults(c) => {
            f!("pool" c.query_pool, "first" c.first_query, "count" c.query_count, "size" c.data_size,
               "stride" c.stride, "flags" c.flags);
        }
        Command::CmdCopyImageToBuffer(c) => {
            let r = &c.regions[0];
            f!("image" c.src_image, "image_layout" c.src_image_layout, "buffer" c.dst_buffer,
               "layers" r.image_subresource.layer_count, "width" r.image_extent.width,
               "height" r.image_extent.height, "depth" r.image_extent.depth);
        }
        _ => return None,
    }
    Some(out)
}

#[test]
fn the_recorded_stream_reads_as_the_other_decoder_reads_it() {
    let mut steps = bench(&guest_names(), 3);
    steps.extend(chained());
    for step in &mut steps {
        step.reply = false;
    }
    let bytes = encode(&steps);
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data");

    let mut reader = Reader::new(&bytes);
    let mut lines = String::new();
    let mut names = std::collections::BTreeSet::new();
    while !reader.is_empty() {
        reader.next_command();
        let number = reader.u32().expect("a number");
        reader.u32().expect("flags");
        let command = Command::read(number, &mut reader).expect("a command").expect("a known one");
        if let Some(line) = fields(&command) {
            names.insert(command.name());
            lines.push_str(&line);
            lines.push('\n');
        }
    }
    assert!(names.len() >= 20, "{}", names.len());

    if std::env::var_os("NOTVM_VENUS_RECORD").is_some() {
        std::fs::write(format!("{directory}/bench_small.bin"), &bytes).expect("the stream");
        std::fs::write(format!("{directory}/bench_small.txt"), &lines).expect("the fields");
    }
    assert_eq!(std::fs::read(format!("{directory}/bench_small.bin")).expect("the stream"), bytes);
    assert_eq!(std::fs::read_to_string(format!("{directory}/bench_small.txt")).expect("the fields"), lines);
}
