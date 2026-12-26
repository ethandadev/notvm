//! The commands of Vulkan 1.3 for which the core has no value: each answers that it cannot, and
//! those of a command buffer make `vkEndCommandBuffer` fail.

use ash::vk;
use std::ffi::c_void;

use crate::command::refuse;
use crate::handle::REFUSED;

/// # Safety
/// `out` is null or good for a write.
unsafe fn nothing<T: vk::Handle>(out: *mut T) {
    // SAFETY: the caller's promise.
    if let Some(out) = unsafe { out.as_mut() } {
        *out = T::from_raw(0);
    }
}

pub extern "system" fn queue_bind_sparse(
    _: vk::Queue,
    _: u32,
    _: *const vk::BindSparseInfo<'_>,
    _: vk::Fence,
) -> vk::Result {
    REFUSED
}

pub unsafe extern "system" fn create_event(
    _: vk::Device,
    _: *const vk::EventCreateInfo<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::Event,
) -> vk::Result {
    // SAFETY: the caller's place for one handle.
    unsafe { nothing(out) };
    REFUSED
}

pub extern "system" fn destroy_event(_: vk::Device, _: vk::Event, _: *const vk::AllocationCallbacks<'_>) {}

pub extern "system" fn get_event_status(_: vk::Device, _: vk::Event) -> vk::Result {
    REFUSED
}

pub extern "system" fn set_event(_: vk::Device, _: vk::Event) -> vk::Result {
    REFUSED
}

pub extern "system" fn reset_event(_: vk::Device, _: vk::Event) -> vk::Result {
    REFUSED
}

pub unsafe extern "system" fn create_query_pool(
    _: vk::Device,
    _: *const vk::QueryPoolCreateInfo<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::QueryPool,
) -> vk::Result {
    // SAFETY: the caller's place for one handle.
    unsafe { nothing(out) };
    REFUSED
}

pub extern "system" fn destroy_query_pool(_: vk::Device, _: vk::QueryPool, _: *const vk::AllocationCallbacks<'_>) {}

pub extern "system" fn get_query_pool_results(
    _: vk::Device,
    _: vk::QueryPool,
    _: u32,
    _: u32,
    _: usize,
    _: *mut c_void,
    _: vk::DeviceSize,
    _: vk::QueryResultFlags,
) -> vk::Result {
    REFUSED
}

pub unsafe extern "system" fn create_buffer_view(
    _: vk::Device,
    _: *const vk::BufferViewCreateInfo<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::BufferView,
) -> vk::Result {
    // SAFETY: the caller's place for one handle.
    unsafe { nothing(out) };
    REFUSED
}

pub extern "system" fn destroy_buffer_view(_: vk::Device, _: vk::BufferView, _: *const vk::AllocationCallbacks<'_>) {}

pub unsafe extern "system" fn create_sampler(
    _: vk::Device,
    _: *const vk::SamplerCreateInfo<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::Sampler,
) -> vk::Result {
    // SAFETY: the caller's place for one handle.
    unsafe { nothing(out) };
    REFUSED
}

pub extern "system" fn destroy_sampler(_: vk::Device, _: vk::Sampler, _: *const vk::AllocationCallbacks<'_>) {}

pub unsafe extern "system" fn create_framebuffer(
    _: vk::Device,
    _: *const vk::FramebufferCreateInfo<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::Framebuffer,
) -> vk::Result {
    // SAFETY: the caller's place for one handle.
    unsafe { nothing(out) };
    REFUSED
}

pub extern "system" fn destroy_framebuffer(_: vk::Device, _: vk::Framebuffer, _: *const vk::AllocationCallbacks<'_>) {}

pub unsafe extern "system" fn create_render_pass(
    _: vk::Device,
    _: *const vk::RenderPassCreateInfo<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::RenderPass,
) -> vk::Result {
    // SAFETY: the caller's place for one handle.
    unsafe { nothing(out) };
    REFUSED
}

pub extern "system" fn destroy_render_pass(_: vk::Device, _: vk::RenderPass, _: *const vk::AllocationCallbacks<'_>) {}

pub extern "system" fn get_render_area_granularity(_: vk::Device, _: vk::RenderPass, _: *mut vk::Extent2D) {}

pub unsafe extern "system" fn cmd_set_line_width(commands: vk::CommandBuffer, _: f32) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_set_depth_bias(commands: vk::CommandBuffer, _: f32, _: f32, _: f32) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_set_blend_constants(commands: vk::CommandBuffer, _: *const [f32; 4usize]) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_set_depth_bounds(commands: vk::CommandBuffer, _: f32, _: f32) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_set_stencil_compare_mask(
    commands: vk::CommandBuffer,
    _: vk::StencilFaceFlags,
    _: u32,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_set_stencil_write_mask(commands: vk::CommandBuffer, _: vk::StencilFaceFlags, _: u32) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_set_stencil_reference(commands: vk::CommandBuffer, _: vk::StencilFaceFlags, _: u32) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_draw_indirect(
    commands: vk::CommandBuffer,
    _: vk::Buffer,
    _: vk::DeviceSize,
    _: u32,
    _: u32,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_draw_indexed_indirect(
    commands: vk::CommandBuffer,
    _: vk::Buffer,
    _: vk::DeviceSize,
    _: u32,
    _: u32,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_dispatch(commands: vk::CommandBuffer, _: u32, _: u32, _: u32) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_dispatch_indirect(commands: vk::CommandBuffer, _: vk::Buffer, _: vk::DeviceSize) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_copy_image(
    commands: vk::CommandBuffer,
    _: vk::Image,
    _: vk::ImageLayout,
    _: vk::Image,
    _: vk::ImageLayout,
    _: u32,
    _: *const vk::ImageCopy,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_blit_image(
    commands: vk::CommandBuffer,
    _: vk::Image,
    _: vk::ImageLayout,
    _: vk::Image,
    _: vk::ImageLayout,
    _: u32,
    _: *const vk::ImageBlit,
    _: vk::Filter,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_update_buffer(
    commands: vk::CommandBuffer,
    _: vk::Buffer,
    _: vk::DeviceSize,
    _: vk::DeviceSize,
    _: *const c_void,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_fill_buffer(
    commands: vk::CommandBuffer,
    _: vk::Buffer,
    _: vk::DeviceSize,
    _: vk::DeviceSize,
    _: u32,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_clear_color_image(
    commands: vk::CommandBuffer,
    _: vk::Image,
    _: vk::ImageLayout,
    _: *const vk::ClearColorValue,
    _: u32,
    _: *const vk::ImageSubresourceRange,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_clear_depth_stencil_image(
    commands: vk::CommandBuffer,
    _: vk::Image,
    _: vk::ImageLayout,
    _: *const vk::ClearDepthStencilValue,
    _: u32,
    _: *const vk::ImageSubresourceRange,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_clear_attachments(
    commands: vk::CommandBuffer,
    _: u32,
    _: *const vk::ClearAttachment,
    _: u32,
    _: *const vk::ClearRect,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_resolve_image(
    commands: vk::CommandBuffer,
    _: vk::Image,
    _: vk::ImageLayout,
    _: vk::Image,
    _: vk::ImageLayout,
    _: u32,
    _: *const vk::ImageResolve,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_set_event(commands: vk::CommandBuffer, _: vk::Event, _: vk::PipelineStageFlags) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_reset_event(commands: vk::CommandBuffer, _: vk::Event, _: vk::PipelineStageFlags) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_wait_events(
    commands: vk::CommandBuffer,
    _: u32,
    _: *const vk::Event,
    _: vk::PipelineStageFlags,
    _: vk::PipelineStageFlags,
    _: u32,
    _: *const vk::MemoryBarrier<'_>,
    _: u32,
    _: *const vk::BufferMemoryBarrier<'_>,
    _: u32,
    _: *const vk::ImageMemoryBarrier<'_>,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_begin_query(
    commands: vk::CommandBuffer,
    _: vk::QueryPool,
    _: u32,
    _: vk::QueryControlFlags,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_end_query(commands: vk::CommandBuffer, _: vk::QueryPool, _: u32) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_reset_query_pool(commands: vk::CommandBuffer, _: vk::QueryPool, _: u32, _: u32) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_write_timestamp(
    commands: vk::CommandBuffer,
    _: vk::PipelineStageFlags,
    _: vk::QueryPool,
    _: u32,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_copy_query_pool_results(
    commands: vk::CommandBuffer,
    _: vk::QueryPool,
    _: u32,
    _: u32,
    _: vk::Buffer,
    _: vk::DeviceSize,
    _: vk::DeviceSize,
    _: vk::QueryResultFlags,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_begin_render_pass(
    commands: vk::CommandBuffer,
    _: *const vk::RenderPassBeginInfo<'_>,
    _: vk::SubpassContents,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_next_subpass(commands: vk::CommandBuffer, _: vk::SubpassContents) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_end_render_pass(commands: vk::CommandBuffer) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_execute_commands(commands: vk::CommandBuffer, _: u32, _: *const vk::CommandBuffer) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub extern "system" fn get_device_group_peer_memory_features(
    _: vk::Device,
    _: u32,
    _: u32,
    _: u32,
    _: *mut vk::PeerMemoryFeatureFlags,
) {
}

pub unsafe extern "system" fn cmd_set_device_mask(commands: vk::CommandBuffer, _: u32) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_dispatch_base(
    commands: vk::CommandBuffer,
    _: u32,
    _: u32,
    _: u32,
    _: u32,
    _: u32,
    _: u32,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn create_sampler_ycbcr_conversion(
    _: vk::Device,
    _: *const vk::SamplerYcbcrConversionCreateInfo<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::SamplerYcbcrConversion,
) -> vk::Result {
    // SAFETY: the caller's place for one handle.
    unsafe { nothing(out) };
    REFUSED
}

pub extern "system" fn destroy_sampler_ycbcr_conversion(
    _: vk::Device,
    _: vk::SamplerYcbcrConversion,
    _: *const vk::AllocationCallbacks<'_>,
) {
}

pub unsafe extern "system" fn create_descriptor_update_template(
    _: vk::Device,
    _: *const vk::DescriptorUpdateTemplateCreateInfo<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::DescriptorUpdateTemplate,
) -> vk::Result {
    // SAFETY: the caller's place for one handle.
    unsafe { nothing(out) };
    REFUSED
}

pub extern "system" fn destroy_descriptor_update_template(
    _: vk::Device,
    _: vk::DescriptorUpdateTemplate,
    _: *const vk::AllocationCallbacks<'_>,
) {
}

pub extern "system" fn update_descriptor_set_with_template(
    _: vk::Device,
    _: vk::DescriptorSet,
    _: vk::DescriptorUpdateTemplate,
    _: *const c_void,
) {
}

pub unsafe extern "system" fn cmd_draw_indirect_count(
    commands: vk::CommandBuffer,
    _: vk::Buffer,
    _: vk::DeviceSize,
    _: vk::Buffer,
    _: vk::DeviceSize,
    _: u32,
    _: u32,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_draw_indexed_indirect_count(
    commands: vk::CommandBuffer,
    _: vk::Buffer,
    _: vk::DeviceSize,
    _: vk::Buffer,
    _: vk::DeviceSize,
    _: u32,
    _: u32,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn create_render_pass2(
    _: vk::Device,
    _: *const vk::RenderPassCreateInfo2<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::RenderPass,
) -> vk::Result {
    // SAFETY: the caller's place for one handle.
    unsafe { nothing(out) };
    REFUSED
}

pub unsafe extern "system" fn cmd_begin_render_pass2(
    commands: vk::CommandBuffer,
    _: *const vk::RenderPassBeginInfo<'_>,
    _: *const vk::SubpassBeginInfo<'_>,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_next_subpass2(
    commands: vk::CommandBuffer,
    _: *const vk::SubpassBeginInfo<'_>,
    _: *const vk::SubpassEndInfo<'_>,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_end_render_pass2(commands: vk::CommandBuffer, _: *const vk::SubpassEndInfo<'_>) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub extern "system" fn reset_query_pool(_: vk::Device, _: vk::QueryPool, _: u32, _: u32) {}

pub extern "system" fn get_semaphore_counter_value(_: vk::Device, _: vk::Semaphore, _: *mut u64) -> vk::Result {
    REFUSED
}

pub extern "system" fn wait_semaphores(_: vk::Device, _: *const vk::SemaphoreWaitInfo<'_>, _: u64) -> vk::Result {
    REFUSED
}

pub extern "system" fn signal_semaphore(_: vk::Device, _: *const vk::SemaphoreSignalInfo<'_>) -> vk::Result {
    REFUSED
}

pub extern "system" fn get_buffer_device_address(
    _: vk::Device,
    _: *const vk::BufferDeviceAddressInfo<'_>,
) -> vk::DeviceAddress {
    0
}

pub extern "system" fn get_buffer_opaque_capture_address(
    _: vk::Device,
    _: *const vk::BufferDeviceAddressInfo<'_>,
) -> u64 {
    0
}

pub extern "system" fn get_device_memory_opaque_capture_address(
    _: vk::Device,
    _: *const vk::DeviceMemoryOpaqueCaptureAddressInfo<'_>,
) -> u64 {
    0
}

pub unsafe extern "system" fn create_private_data_slot(
    _: vk::Device,
    _: *const vk::PrivateDataSlotCreateInfo<'_>,
    _: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::PrivateDataSlot,
) -> vk::Result {
    // SAFETY: the caller's place for one handle.
    unsafe { nothing(out) };
    REFUSED
}

pub extern "system" fn destroy_private_data_slot(
    _: vk::Device,
    _: vk::PrivateDataSlot,
    _: *const vk::AllocationCallbacks<'_>,
) {
}

pub extern "system" fn set_private_data(
    _: vk::Device,
    _: vk::ObjectType,
    _: u64,
    _: vk::PrivateDataSlot,
    _: u64,
) -> vk::Result {
    REFUSED
}

pub extern "system" fn get_private_data(_: vk::Device, _: vk::ObjectType, _: u64, _: vk::PrivateDataSlot, _: *mut u64) {
}

pub unsafe extern "system" fn cmd_set_event2(
    commands: vk::CommandBuffer,
    _: vk::Event,
    _: *const vk::DependencyInfo<'_>,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_reset_event2(commands: vk::CommandBuffer, _: vk::Event, _: vk::PipelineStageFlags2) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_wait_events2(
    commands: vk::CommandBuffer,
    _: u32,
    _: *const vk::Event,
    _: *const vk::DependencyInfo<'_>,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_pipeline_barrier2(commands: vk::CommandBuffer, _: *const vk::DependencyInfo<'_>) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_write_timestamp2(
    commands: vk::CommandBuffer,
    _: vk::PipelineStageFlags2,
    _: vk::QueryPool,
    _: u32,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub extern "system" fn queue_submit2(_: vk::Queue, _: u32, _: *const vk::SubmitInfo2<'_>, _: vk::Fence) -> vk::Result {
    REFUSED
}

pub unsafe extern "system" fn cmd_copy_image2(commands: vk::CommandBuffer, _: *const vk::CopyImageInfo2<'_>) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_blit_image2(commands: vk::CommandBuffer, _: *const vk::BlitImageInfo2<'_>) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_resolve_image2(commands: vk::CommandBuffer, _: *const vk::ResolveImageInfo2<'_>) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_set_cull_mode(commands: vk::CommandBuffer, _: vk::CullModeFlags) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_set_front_face(commands: vk::CommandBuffer, _: vk::FrontFace) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_set_primitive_topology(commands: vk::CommandBuffer, _: vk::PrimitiveTopology) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_set_viewport_with_count(commands: vk::CommandBuffer, _: u32, _: *const vk::Viewport) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_set_scissor_with_count(commands: vk::CommandBuffer, _: u32, _: *const vk::Rect2D) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_set_depth_test_enable(commands: vk::CommandBuffer, _: vk::Bool32) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_set_depth_write_enable(commands: vk::CommandBuffer, _: vk::Bool32) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_set_depth_compare_op(commands: vk::CommandBuffer, _: vk::CompareOp) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_set_depth_bounds_test_enable(commands: vk::CommandBuffer, _: vk::Bool32) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_set_stencil_test_enable(commands: vk::CommandBuffer, _: vk::Bool32) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_set_stencil_op(
    commands: vk::CommandBuffer,
    _: vk::StencilFaceFlags,
    _: vk::StencilOp,
    _: vk::StencilOp,
    _: vk::StencilOp,
    _: vk::CompareOp,
) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_set_rasterizer_discard_enable(commands: vk::CommandBuffer, _: vk::Bool32) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_set_depth_bias_enable(commands: vk::CommandBuffer, _: vk::Bool32) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub unsafe extern "system" fn cmd_set_primitive_restart_enable(commands: vk::CommandBuffer, _: vk::Bool32) {
    // SAFETY: the caller's promise.
    unsafe { refuse(commands) };
}

pub extern "system" fn get_device_buffer_memory_requirements(
    _: vk::Device,
    _: *const vk::DeviceBufferMemoryRequirements<'_>,
    _: *mut vk::MemoryRequirements2<'_>,
) {
}

pub extern "system" fn get_device_image_memory_requirements(
    _: vk::Device,
    _: *const vk::DeviceImageMemoryRequirements<'_>,
    _: *mut vk::MemoryRequirements2<'_>,
) {
}

pub extern "system" fn get_device_image_sparse_memory_requirements(
    _: vk::Device,
    _: *const vk::DeviceImageMemoryRequirements<'_>,
    _: *mut u32,
    _: *mut vk::SparseImageMemoryRequirements2<'_>,
) {
}
