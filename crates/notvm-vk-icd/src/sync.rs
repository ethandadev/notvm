//! Fences, binary semaphores and the queue's submits. Timelines are not offered.

use std::collections::HashSet;
use std::sync::Arc;

use ash::vk::{self, Handle};
use notvm_vk::sync::{Fence, Semaphore};
use notvm_vk::{CommandBuffer, Submit};

use crate::command::commands;
use crate::device::{device, Device, Queue};
use crate::handle::*;
use crate::Gpu;

fn fence(device: &Device, fence: vk::Fence) -> VkResult<Arc<Fence>> {
    device.front().fences.get(id(fence)).map(Arc::clone).map_err(code)
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn create_fence(
    handle_: vk::Device,
    info: *const vk::FenceCreateInfo<'_>,
    _allocator: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::Fence,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info, out) = unsafe { (device(handle_)?, info.as_ref().ok_or(BAD)?, out.as_mut().ok_or(BAD)?) };
        *out = vk::Fence::null();
        let new = Arc::new(Fence::new(info.flags.contains(vk::FenceCreateFlags::SIGNALED)));
        *out = handle(device.front().fences.insert(new).map_err(code)?);
        Ok(())
    })
}

/// # Safety
/// The device is null or one of ours.
pub unsafe extern "system" fn destroy_fence(
    handle: vk::Device,
    fence: vk::Fence,
    _allocator: *const vk::AllocationCallbacks<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let device = unsafe { device(handle) }.ok()?;
        let gone = device.front().fences.remove(id(fence));
        gone.ok().map(drop)
    });
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn reset_fences(handle: vk::Device, count: u32, fences: *const vk::Fence) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, fences) = unsafe { (device(handle)?, array(fences, count).ok_or(BAD)?) };
        for &one in fences {
            fence(device, one)?.reset();
        }
        Ok(())
    })
}

/// # Safety
/// The device is null or one of ours.
pub unsafe extern "system" fn get_fence_status(handle: vk::Device, one: vk::Fence) -> vk::Result {
    status(|| {
        // SAFETY: the caller's promise.
        let device = unsafe { device(handle) }?;
        let done = fence(device, one)?.is_signaled(device.core.queue()).map_err(code)?;
        Ok(if done { vk::Result::SUCCESS } else { vk::Result::NOT_READY })
    })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn wait_for_fences(
    handle: vk::Device,
    count: u32,
    fences: *const vk::Fence,
    all: vk::Bool32,
    nanoseconds: u64,
) -> vk::Result {
    status(|| {
        // SAFETY: the caller's promise.
        let (device, fences) = unsafe { (device(handle)?, array(fences, count).ok_or(BAD)?) };
        // The fences are kept, and no lock is held while the GPU is waited for.
        let fences: Vec<_> = fences.iter().map(|&one| fence(device, one)).collect::<VkResult<_>>()?;
        let fences: Vec<&Fence> = fences.iter().map(Arc::as_ref).collect();
        let done = device.core.wait_fences(&fences, all != vk::FALSE, nanoseconds).map_err(code)?;
        Ok(if done { vk::Result::SUCCESS } else { vk::Result::TIMEOUT })
    })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn create_semaphore(
    handle_: vk::Device,
    info: *const vk::SemaphoreCreateInfo<'_>,
    _allocator: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::Semaphore,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info, out) = unsafe { (device(handle_)?, info.as_ref().ok_or(BAD)?, out.as_mut().ok_or(BAD)?) };
        *out = vk::Semaphore::null();
        // SAFETY: the caller's chain.
        let kind = unsafe { find::<vk::SemaphoreTypeCreateInfo<'_>>(info.p_next) };
        if kind.is_some_and(|kind| kind.semaphore_type != vk::SemaphoreType::BINARY) {
            return Err(REFUSED);
        }
        let new = Arc::new(Semaphore::binary());
        *out = handle(device.front().semaphores.insert(new).map_err(code)?);
        Ok(())
    })
}

/// # Safety
/// The device is null or one of ours.
pub unsafe extern "system" fn destroy_semaphore(
    handle: vk::Device,
    semaphore: vk::Semaphore,
    _allocator: *const vk::AllocationCallbacks<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let device = unsafe { device(handle) }.ok()?;
        let gone = device.front().semaphores.remove(id(semaphore));
        gone.ok().map(drop)
    });
}

/// One `VkSubmitInfo` with its handles looked up.
struct Batch<'a> {
    waits: Vec<Arc<Semaphore>>,
    commands: Vec<&'a mut CommandBuffer<Gpu>>,
    signals: Vec<Arc<Semaphore>>,
}

/// # Safety
/// `info` is good, and its command buffers are used by no other thread now.
unsafe fn batch<'a>(device: &Device, info: &vk::SubmitInfo<'_>, seen: &mut HashSet<u64>) -> VkResult<Batch<'a>> {
    // SAFETY: the caller's promise.
    let (waits, buffers, signals) = unsafe {
        (
            array(info.p_wait_semaphores, info.wait_semaphore_count).ok_or(BAD)?,
            array(info.p_command_buffers, info.command_buffer_count).ok_or(BAD)?,
            array(info.p_signal_semaphores, info.signal_semaphore_count).ok_or(BAD)?,
        )
    };
    let semaphores = |handles: &[vk::Semaphore]| {
        let front = device.front();
        let find = |&one: &vk::Semaphore| front.semaphores.get(id(one)).map(Arc::clone).map_err(code);
        handles.iter().map(find).collect::<VkResult<Vec<_>>>()
    };
    let buffers = buffers
        .iter()
        .map(|&buffer| {
            // The core is given each buffer once: twice would be two names for one thing.
            if !seen.insert(buffer.as_raw()) {
                return Err(REFUSED);
            }
            // SAFETY: the caller's promise, and no other reference to this one.
            unsafe { commands(buffer) }.map(|commands| &mut commands.core).ok_or(BAD)
        })
        .collect::<VkResult<_>>()?;
    Ok(Batch { waits: semaphores(waits)?, commands: buffers, signals: semaphores(signals)? })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn queue_submit(
    handle: vk::Queue,
    count: u32,
    submits: *const vk::SubmitInfo<'_>,
    fence_: vk::Fence,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise; a queue lives as long as its device.
        let device = unsafe { &*object::<Queue>(handle).ok_or(BAD)?.device };
        // SAFETY: the caller's promise.
        let submits = unsafe { array(submits, count) }.ok_or(BAD)?;
        let fence = if fence_.is_null() { None } else { Some(fence(device, fence_)?) };
        let mut seen = HashSet::new();
        let mut batches = submits
            .iter()
            // SAFETY: the caller's promise.
            .map(|info| unsafe { batch(device, info, &mut seen) })
            .collect::<VkResult<Vec<_>>>()?;
        // The core takes references: the semaphores are kept by `batches` until it returns.
        let lists: Vec<_> = batches
            .iter_mut()
            .map(|batch| (std::mem::take(&mut batch.waits), std::mem::take(&mut batch.signals)))
            .collect();
        // A binary semaphore's value means nothing.
        fn name(list: &[Arc<Semaphore>]) -> Vec<(&Semaphore, u64)> {
            list.iter().map(|one| (one.as_ref(), 0)).collect()
        }
        let named: Vec<_> = lists.iter().map(|(waits, signals)| (name(waits), name(signals))).collect();
        let batches = batches
            .into_iter()
            .zip(&named)
            .map(|(batch, (waits, signals))| Submit { waits, commands: batch.commands, signals })
            .collect();
        device.core.submit(batches, fence.as_deref()).map_err(code)
    })
}

/// # Safety
/// The handle is null or a queue of ours.
pub unsafe extern "system" fn queue_wait_idle(handle: vk::Queue) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise; a queue lives as long as its device.
        let device = unsafe { &*object::<Queue>(handle).ok_or(BAD)?.device };
        device.core.wait_idle().map_err(code)
    })
}
