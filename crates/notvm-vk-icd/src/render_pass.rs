//! Render passes and framebuffers. The core knows only plain renderings, so a subpass is one
//! rendering with a barrier between two of them. Input attachments, resolves, more samples than one
//! and multiview are refused.

use std::sync::Arc;

use ash::vk::{self, Handle};
use notvm_vk::{Attachment, Cmd, DepthAttachment, DepthLoad, Load, Rect};

use crate::command::{record, Commands};
use crate::device::{device, Device};
use crate::handle::*;
use crate::pipeline::rect;
use crate::Gpu;

/// What a render pass says of one attachment.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Attached {
    pub format: vk::Format,
    samples: vk::SampleCountFlags,
    load: vk::AttachmentLoadOp,
    store: vk::AttachmentStoreOp,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Subpass {
    /// The attachment of each colour slot. There is no empty slot in the middle.
    pub colors: Vec<u32>,
    pub depth: Option<u32>,
}

#[derive(PartialEq, Eq)]
pub struct Pass {
    pub attachments: Vec<Attached>,
    pub subpasses: Vec<Subpass>,
}

impl Pass {
    /// Puts a pass together, or says why it cannot be drawn.
    fn new(attachments: Vec<Attached>, subpasses: Vec<Subpass>) -> VkResult<Self> {
        let good = |&index: &u32| (index as usize) < attachments.len();
        let used = subpasses.iter().flat_map(|one| one.colors.iter().chain(&one.depth));
        if subpasses.is_empty() || !used.clone().all(good) {
            return Err(BAD);
        }
        if used.into_iter().any(|&index| attachments[index as usize].samples != vk::SampleCountFlags::TYPE_1) {
            return Err(REFUSED);
        }
        Ok(Self { attachments, subpasses })
    }

    /// The colour formats and the depth format of a subpass, as a pipeline for it has them.
    pub fn formats(&self, subpass: u32) -> Option<(Vec<vk::Format>, vk::Format)> {
        let subpass = self.subpasses.get(subpass as usize)?;
        let format = |index: u32| self.attachments[index as usize].format;
        let colors = subpass.colors.iter().map(|&index| format(index)).collect();
        Some((colors, subpass.depth.map_or(vk::Format::UNDEFINED, format)))
    }

    fn uses(&self, subpass: usize, attachment: u32) -> bool {
        let one = &self.subpasses[subpass];
        one.colors.contains(&attachment) || one.depth == Some(attachment)
    }

    /// The load operation of an attachment in a subpass: the pass's own in the first that uses it.
    fn load(&self, subpass: usize, attachment: u32) -> vk::AttachmentLoadOp {
        if (0..subpass).any(|earlier| self.uses(earlier, attachment)) {
            vk::AttachmentLoadOp::LOAD
        } else {
            self.attachments[attachment as usize].load
        }
    }

    /// Whether the pixels are kept after a subpass: always while a later one uses them.
    fn store(&self, subpass: usize, attachment: u32) -> bool {
        let later = (subpass + 1..self.subpasses.len()).any(|later| self.uses(later, attachment));
        // `NONE` keeps what was there when nothing was written, so it cannot be thrown away.
        later || self.attachments[attachment as usize].store != vk::AttachmentStoreOp::DONT_CARE
    }
}

pub struct Framebuffer {
    views: Vec<vk::ImageView>,
}

/// The render pass a command buffer is inside.
pub struct Active {
    pass: Arc<Pass>,
    framebuffer: Arc<Framebuffer>,
    clears: Vec<vk::ClearValue>,
    area: Rect,
    subpass: usize,
}

/// The attachments of one subpass's rendering. `None` when a clear value is missing or an operation
/// is one we do not have.
#[allow(clippy::type_complexity)]
fn rendering(active: &Active, colors: &mut Vec<Attachment<Gpu>>) -> Option<Option<DepthAttachment<Gpu>>> {
    let Active { pass, framebuffer, clears, subpass, .. } = active;
    let view = |index: u32| framebuffer.views.get(index as usize).map(|&view| id(view));
    colors.clear();
    for &index in &pass.subpasses[*subpass].colors {
        let load = match pass.load(*subpass, index) {
            vk::AttachmentLoadOp::LOAD => Load::Load,
            // SAFETY: the colour formats that can be drawn to take floats.
            vk::AttachmentLoadOp::CLEAR => Load::Clear(unsafe { clears.get(index as usize)?.color.float32 }),
            vk::AttachmentLoadOp::DONT_CARE => Load::DontCare,
            _ => return None,
        };
        colors.push(Attachment { view: view(index)?, load, store: pass.store(*subpass, index) });
    }
    let Some(index) = pass.subpasses[*subpass].depth else { return Some(None) };
    let load = match pass.load(*subpass, index) {
        vk::AttachmentLoadOp::LOAD => DepthLoad::Load,
        // SAFETY: a depth attachment is cleared to a depth.
        vk::AttachmentLoadOp::CLEAR => DepthLoad::Clear(unsafe { clears.get(index as usize)?.depth_stencil.depth }),
        vk::AttachmentLoadOp::DONT_CARE => DepthLoad::DontCare,
        _ => return None,
    };
    Some(Some(DepthAttachment { view: view(index)?, load, store: pass.store(*subpass, index) }))
}

/// Everything before is done, then the rendering of the current subpass begins.
fn start(commands: &mut Commands, device: &Device) -> Option<()> {
    let mut colors = std::mem::take(&mut commands.attachments);
    let done = commands.pass.as_ref().and_then(|active| {
        let depth = rendering(active, &mut colors)?;
        device.core.push(&mut commands.core, Cmd::Barrier);
        device.core.push(&mut commands.core, Cmd::BeginRendering { area: active.area, colors: &colors, depth });
        Some(())
    });
    commands.attachments = colors;
    done
}

unsafe fn begin(handle: vk::CommandBuffer, info: *const vk::RenderPassBeginInfo<'_>, contents: vk::SubpassContents) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            let info = info.as_ref()?;
            // Secondary command buffers are not offered.
            if commands.pass.is_some() || contents != vk::SubpassContents::INLINE {
                return None;
            }
            let (pass, framebuffer) = {
                let front = device.front();
                let pass = Arc::clone(front.render_passes.get(id(info.render_pass)).ok()?);
                (pass, Arc::clone(front.framebuffers.get(id(info.framebuffer)).ok()?))
            };
            if framebuffer.views.len() != pass.attachments.len() {
                return None;
            }
            let clears = array(info.p_clear_values, info.clear_value_count)?.to_vec();
            let area = rect(&info.render_area)?;
            commands.pass = Some(Active { pass, framebuffer, clears, area, subpass: 0 });
            start(commands, device)
        });
    }
}

unsafe fn next(handle: vk::CommandBuffer, contents: vk::SubpassContents) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            let active = commands.pass.as_mut()?;
            if contents != vk::SubpassContents::INLINE || active.subpass + 1 >= active.pass.subpasses.len() {
                return None;
            }
            active.subpass += 1;
            device.core.push(&mut commands.core, Cmd::EndRendering);
            start(commands, device)
        });
    }
}

unsafe fn end(handle: vk::CommandBuffer) {
    // SAFETY: the caller's promise.
    unsafe {
        record(handle, |commands, device| {
            let active = commands.pass.take()?;
            if active.subpass + 1 != active.pass.subpasses.len() {
                return None;
            }
            device.core.push(&mut commands.core, Cmd::EndRendering);
            // What the pass drew may be read by what comes next, by its dependencies.
            device.core.push(&mut commands.core, Cmd::Barrier);
            Some(())
        });
    }
}

/// # Safety
/// For all the commands: the handle and pointers are as Vulkan says.
pub unsafe extern "system" fn cmd_begin_render_pass(
    handle: vk::CommandBuffer,
    info: *const vk::RenderPassBeginInfo<'_>,
    contents: vk::SubpassContents,
) {
    // SAFETY: the caller's promise.
    unsafe { begin(handle, info, contents) };
}

pub unsafe extern "system" fn cmd_begin_render_pass2(
    handle: vk::CommandBuffer,
    info: *const vk::RenderPassBeginInfo<'_>,
    subpass: *const vk::SubpassBeginInfo<'_>,
) {
    // SAFETY: the caller's promise.
    unsafe {
        let contents = subpass.as_ref().map_or(vk::SubpassContents::SECONDARY_COMMAND_BUFFERS, |one| one.contents);
        begin(handle, info, contents);
    }
}

pub unsafe extern "system" fn cmd_next_subpass(handle: vk::CommandBuffer, contents: vk::SubpassContents) {
    // SAFETY: the caller's promise.
    unsafe { next(handle, contents) };
}

pub unsafe extern "system" fn cmd_next_subpass2(
    handle: vk::CommandBuffer,
    subpass: *const vk::SubpassBeginInfo<'_>,
    _end: *const vk::SubpassEndInfo<'_>,
) {
    // SAFETY: the caller's promise.
    unsafe {
        let contents = subpass.as_ref().map_or(vk::SubpassContents::SECONDARY_COMMAND_BUFFERS, |one| one.contents);
        next(handle, contents);
    }
}

pub unsafe extern "system" fn cmd_end_render_pass(handle: vk::CommandBuffer) {
    // SAFETY: the caller's promise.
    unsafe { end(handle) };
}

pub unsafe extern "system" fn cmd_end_render_pass2(handle: vk::CommandBuffer, _end: *const vk::SubpassEndInfo<'_>) {
    // SAFETY: the caller's promise.
    unsafe { end(handle) };
}

/// The colour slots of a subpass: the empty ones at the end are left out, one in the middle is
/// refused.
fn slots(colors: impl Iterator<Item = u32>) -> VkResult<Vec<u32>> {
    let mut colors: Vec<u32> = colors.collect();
    while colors.last() == Some(&vk::ATTACHMENT_UNUSED) {
        colors.pop();
    }
    if colors.contains(&vk::ATTACHMENT_UNUSED) {
        return Err(REFUSED);
    }
    Ok(colors)
}

fn used(index: u32) -> Option<u32> {
    (index != vk::ATTACHMENT_UNUSED).then_some(index)
}

/// # Safety
/// `info` is good.
unsafe fn pass(info: &vk::RenderPassCreateInfo<'_>) -> VkResult<Pass> {
    if !info.flags.is_empty() {
        return Err(REFUSED);
    }
    // SAFETY: the caller's promise.
    let (attachments, subpasses, multiview) = unsafe {
        (
            array(info.p_attachments, info.attachment_count).ok_or(BAD)?,
            array(info.p_subpasses, info.subpass_count).ok_or(BAD)?,
            find::<vk::RenderPassMultiviewCreateInfo<'_>>(info.p_next),
        )
    };
    if let Some(multiview) = multiview {
        // SAFETY: the caller's promise.
        let masks = unsafe { array(multiview.p_view_masks, multiview.subpass_count) }.ok_or(BAD)?;
        if masks.iter().any(|&mask| mask != 0) {
            return Err(REFUSED);
        }
    }
    let attachments = attachments
        .iter()
        .map(|one| Attached { format: one.format, samples: one.samples, load: one.load_op, store: one.store_op })
        .collect();
    let subpasses = subpasses
        .iter()
        .map(|one| {
            // SAFETY: the caller's promise.
            let (inputs, colors, resolves, depth) = unsafe {
                let resolves = if one.p_resolve_attachments.is_null() { 0 } else { one.color_attachment_count };
                (
                    array(one.p_input_attachments, one.input_attachment_count).ok_or(BAD)?,
                    array(one.p_color_attachments, one.color_attachment_count).ok_or(BAD)?,
                    array(one.p_resolve_attachments, resolves).ok_or(BAD)?,
                    one.p_depth_stencil_attachment.as_ref(),
                )
            };
            let none = |one: &vk::AttachmentReference| one.attachment == vk::ATTACHMENT_UNUSED;
            if !inputs.iter().all(none) || !resolves.iter().all(none) || !one.flags.is_empty() {
                return Err(REFUSED);
            }
            Ok(Subpass {
                colors: slots(colors.iter().map(|one| one.attachment))?,
                depth: depth.and_then(|one| used(one.attachment)),
            })
        })
        .collect::<VkResult<_>>()?;
    Pass::new(attachments, subpasses)
}

/// # Safety
/// `info` is good.
unsafe fn pass2(info: &vk::RenderPassCreateInfo2<'_>) -> VkResult<Pass> {
    if !info.flags.is_empty() {
        return Err(REFUSED);
    }
    // SAFETY: the caller's promise.
    let (attachments, subpasses) = unsafe {
        (
            array(info.p_attachments, info.attachment_count).ok_or(BAD)?,
            array(info.p_subpasses, info.subpass_count).ok_or(BAD)?,
        )
    };
    let attachments = attachments
        .iter()
        .map(|one| Attached { format: one.format, samples: one.samples, load: one.load_op, store: one.store_op })
        .collect();
    let subpasses = subpasses
        .iter()
        .map(|one| {
            // SAFETY: the caller's promise.
            let (inputs, colors, resolves, depth, depth_resolve) = unsafe {
                let resolves = if one.p_resolve_attachments.is_null() { 0 } else { one.color_attachment_count };
                (
                    array(one.p_input_attachments, one.input_attachment_count).ok_or(BAD)?,
                    array(one.p_color_attachments, one.color_attachment_count).ok_or(BAD)?,
                    array(one.p_resolve_attachments, resolves).ok_or(BAD)?,
                    one.p_depth_stencil_attachment.as_ref(),
                    find::<vk::SubpassDescriptionDepthStencilResolve<'_>>(one.p_next),
                )
            };
            // SAFETY: the caller's promise.
            let depth_resolved = depth_resolve.is_some_and(|resolve| {
                unsafe { resolve.p_depth_stencil_resolve_attachment.as_ref() }
                    .is_some_and(|one| one.attachment != vk::ATTACHMENT_UNUSED)
            });
            let none = |one: &vk::AttachmentReference2<'_>| one.attachment == vk::ATTACHMENT_UNUSED;
            if !inputs.iter().all(none) || !resolves.iter().all(none) || !one.flags.is_empty() {
                return Err(REFUSED);
            }
            if one.view_mask != 0 || depth_resolved {
                return Err(REFUSED);
            }
            Ok(Subpass {
                colors: slots(colors.iter().map(|one| one.attachment))?,
                depth: depth.and_then(|one| used(one.attachment)),
            })
        })
        .collect::<VkResult<_>>()?;
    Pass::new(attachments, subpasses)
}

fn keep(device: &Device, pass: Pass) -> VkResult<vk::RenderPass> {
    Ok(handle(device.front().render_passes.insert(Arc::new(pass)).map_err(code)?))
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn create_render_pass(
    handle_: vk::Device,
    info: *const vk::RenderPassCreateInfo<'_>,
    _allocator: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::RenderPass,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info, out) = unsafe { (device(handle_)?, info.as_ref().ok_or(BAD)?, out.as_mut().ok_or(BAD)?) };
        *out = vk::RenderPass::null();
        // SAFETY: the caller's promise.
        *out = keep(device, unsafe { pass(info) }?)?;
        Ok(())
    })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn create_render_pass2(
    handle_: vk::Device,
    info: *const vk::RenderPassCreateInfo2<'_>,
    _allocator: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::RenderPass,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info, out) = unsafe { (device(handle_)?, info.as_ref().ok_or(BAD)?, out.as_mut().ok_or(BAD)?) };
        *out = vk::RenderPass::null();
        // SAFETY: the caller's promise.
        *out = keep(device, unsafe { pass2(info) }?)?;
        Ok(())
    })
}

/// # Safety
/// The device is null or one of ours.
pub unsafe extern "system" fn destroy_render_pass(
    handle: vk::Device,
    pass: vk::RenderPass,
    _allocator: *const vk::AllocationCallbacks<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let device = unsafe { device(handle) }.ok()?;
        let gone = device.front().render_passes.remove(id(pass));
        gone.ok().map(drop)
    });
}

/// Any area is as good as any other.
///
/// # Safety
/// `out` is null or good for a write.
pub unsafe extern "system" fn get_render_area_granularity(
    _device: vk::Device,
    _pass: vk::RenderPass,
    out: *mut vk::Extent2D,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        *unsafe { out.as_mut() }? = vk::Extent2D { width: 1, height: 1 };
        Some(())
    });
}

/// Imageless framebuffers and more layers than one are refused.
///
/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn create_framebuffer(
    handle_: vk::Device,
    info: *const vk::FramebufferCreateInfo<'_>,
    _allocator: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::Framebuffer,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info, out) = unsafe { (device(handle_)?, info.as_ref().ok_or(BAD)?, out.as_mut().ok_or(BAD)?) };
        *out = vk::Framebuffer::null();
        if !info.flags.is_empty() || info.layers != 1 {
            return Err(REFUSED);
        }
        // SAFETY: the caller's promise.
        let views = unsafe { array(info.p_attachments, info.attachment_count) }.ok_or(BAD)?;
        if views.iter().any(|view| view.is_null()) {
            return Err(BAD);
        }
        let framebuffer = Arc::new(Framebuffer { views: views.to_vec() });
        *out = handle(device.front().framebuffers.insert(framebuffer).map_err(code)?);
        Ok(())
    })
}

/// # Safety
/// The device is null or one of ours.
pub unsafe extern "system" fn destroy_framebuffer(
    handle: vk::Device,
    framebuffer: vk::Framebuffer,
    _allocator: *const vk::AllocationCallbacks<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let device = unsafe { device(handle) }.ok()?;
        let gone = device.front().framebuffers.remove(id(framebuffer));
        gone.ok().map(drop)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attached(load: vk::AttachmentLoadOp, store: vk::AttachmentStoreOp) -> Attached {
        Attached { format: vk::Format::B8G8R8A8_UNORM, samples: vk::SampleCountFlags::TYPE_1, load, store }
    }

    fn two_subpasses() -> Pass {
        use vk::{AttachmentLoadOp as Load, AttachmentStoreOp as Store};
        let color = attached(Load::CLEAR, Store::STORE);
        let depth = Attached { format: vk::Format::D32_SFLOAT, ..attached(Load::CLEAR, Store::DONT_CARE) };
        let subpass = Subpass { colors: vec![0], depth: Some(1) };
        Pass::new(vec![color, depth], vec![subpass.clone(), subpass]).unwrap()
    }

    #[test]
    fn a_later_subpass_loads_what_an_earlier_one_kept() {
        let pass = two_subpasses();
        assert!(pass.load(0, 0) == vk::AttachmentLoadOp::CLEAR);
        assert!(pass.load(1, 0) == vk::AttachmentLoadOp::LOAD);
        assert_eq!([pass.store(0, 1), pass.store(1, 1)], [true, false]);
        assert_eq!([pass.store(0, 0), pass.store(1, 0)], [true, true]);
        assert!(pass.formats(1) == Some((vec![vk::Format::B8G8R8A8_UNORM], vk::Format::D32_SFLOAT)));
        assert!(pass.formats(2).is_none());
    }

    #[test]
    fn a_subpass_becomes_the_attachments_of_a_rendering() {
        let mut active = Active {
            pass: Arc::new(two_subpasses()),
            framebuffer: Arc::new(Framebuffer { views: vec![vk::ImageView::from_raw(7), vk::ImageView::from_raw(8)] }),
            clears: vec![
                vk::ClearValue { color: vk::ClearColorValue { float32: [0.25, 0.5, 0.75, 1.0] } },
                vk::ClearValue { depth_stencil: vk::ClearDepthStencilValue { depth: 0.5, stencil: 0 } },
            ],
            area: Rect::default(),
            subpass: 0,
        };
        let mut colors = Vec::new();
        let depth = rendering(&active, &mut colors).unwrap().unwrap();
        assert_eq!(colors[0].load, Load::Clear([0.25, 0.5, 0.75, 1.0]));
        assert_eq!((depth.load, depth.store), (DepthLoad::Clear(0.5), true));
        active.subpass = 1;
        let depth = rendering(&active, &mut colors).unwrap().unwrap();
        assert_eq!((colors[0].load, depth.load, depth.store), (Load::Load, DepthLoad::Load, false));
        active.clears.clear();
        active.subpass = 0;
        assert!(rendering(&active, &mut colors).is_none());
    }

    #[test]
    fn what_cannot_be_drawn_is_refused() {
        let subpass = vk::SubpassDescription::default();
        let one = |attachment| vk::AttachmentReference { attachment, layout: vk::ImageLayout::GENERAL };
        let attachments = [vk::AttachmentDescription::default()
            .format(vk::Format::B8G8R8A8_UNORM)
            .samples(vk::SampleCountFlags::TYPE_4)];
        let (used, unused) = ([one(0)], [one(vk::ATTACHMENT_UNUSED)]);
        let make = |subpasses: &[vk::SubpassDescription<'_>]| {
            let info = vk::RenderPassCreateInfo::default().attachments(&attachments).subpasses(subpasses);
            // SAFETY: the slices live longer than the call.
            unsafe { pass(&info) }.map(drop)
        };
        assert_eq!(make(&[subpass]), Ok(()));
        assert_eq!(make(&[subpass.color_attachments(&unused)]), Ok(()));
        assert_eq!(make(&[subpass.color_attachments(&used)]), Err(REFUSED));
        assert_eq!(make(&[subpass.input_attachments(&used)]), Err(REFUSED));
        assert_eq!(make(&[]), Err(BAD));
        assert_eq!(slots([0, vk::ATTACHMENT_UNUSED].into_iter()), Ok(vec![0]));
        assert_eq!(slots([vk::ATTACHMENT_UNUSED, 0].into_iter()), Err(REFUSED));
    }
}
