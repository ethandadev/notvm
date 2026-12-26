//! Fences, semaphores and the queue's submits.
//!
//! The core moves a timeline on when a submit is made, not when the GPU is done with it. So whoever
//! here learns a value also waits for everything submitted by then.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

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
        let new = Arc::new(match kind {
            Some(kind) if kind.semaphore_type == vk::SemaphoreType::TIMELINE => Semaphore::timeline(kind.initial_value),
            Some(kind) if kind.semaphore_type != vk::SemaphoreType::BINARY => return Err(REFUSED),
            _ => Semaphore::binary(),
        });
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

/// One batch of a submit, as its handles and the values of its timelines.
struct Asked {
    waits: Vec<(vk::Semaphore, u64)>,
    commands: Vec<vk::CommandBuffer>,
    signals: Vec<(vk::Semaphore, u64)>,
}

/// Each semaphore with its value. Binary ones have none, and a list of values may then be shorter.
fn valued(semaphores: &[vk::Semaphore], values: &[u64]) -> Vec<(vk::Semaphore, u64)> {
    let values = values.iter().copied().chain(std::iter::repeat(0));
    semaphores.iter().copied().zip(values).collect()
}

/// # Safety
/// `info` and its chain are good.
unsafe fn asked(info: &vk::SubmitInfo<'_>) -> VkResult<Asked> {
    // SAFETY: the caller's promise.
    unsafe {
        let values = find::<vk::TimelineSemaphoreSubmitInfo<'_>>(info.p_next);
        let (waits, signals) = match values {
            Some(values) => (
                array(values.p_wait_semaphore_values, values.wait_semaphore_value_count).ok_or(BAD)?,
                array(values.p_signal_semaphore_values, values.signal_semaphore_value_count).ok_or(BAD)?,
            ),
            None => (&[][..], &[][..]),
        };
        Ok(Asked {
            waits: valued(array(info.p_wait_semaphores, info.wait_semaphore_count).ok_or(BAD)?, waits),
            commands: array(info.p_command_buffers, info.command_buffer_count).ok_or(BAD)?.to_vec(),
            signals: valued(array(info.p_signal_semaphores, info.signal_semaphore_count).ok_or(BAD)?, signals),
        })
    }
}

/// # Safety
/// `info` and its arrays are good.
unsafe fn asked2(info: &vk::SubmitInfo2<'_>) -> VkResult<Asked> {
    // SAFETY: the caller's promise.
    let (waits, buffers, signals) = unsafe {
        (
            array(info.p_wait_semaphore_infos, info.wait_semaphore_info_count).ok_or(BAD)?,
            array(info.p_command_buffer_infos, info.command_buffer_info_count).ok_or(BAD)?,
            array(info.p_signal_semaphore_infos, info.signal_semaphore_info_count).ok_or(BAD)?,
        )
    };
    if !info.flags.is_empty() {
        return Err(REFUSED);
    }
    let valued = |list: &[vk::SemaphoreSubmitInfo<'_>]| list.iter().map(|one| (one.semaphore, one.value)).collect();
    Ok(Asked {
        waits: valued(waits),
        commands: buffers.iter().map(|one| one.command_buffer).collect(),
        signals: valued(signals),
    })
}

/// Looks the handles up and gives the batches to the core.
///
/// # Safety
/// The command buffers are of this device and used by no other thread now.
unsafe fn submit(device: &Device, asked: Vec<Asked>, fence_: vk::Fence) -> VkResult {
    let fence = if fence_.is_null() { None } else { Some(fence(device, fence_)?) };
    let semaphores = |list: &[(vk::Semaphore, u64)]| {
        let front = device.front();
        let find = |&(one, value): &(vk::Semaphore, u64)| {
            front.semaphores.get(id(one)).map(|one| (Arc::clone(one), value)).map_err(code)
        };
        list.iter().map(find).collect::<VkResult<Vec<_>>>()
    };
    let mut seen = HashSet::new();
    let mut lists = Vec::with_capacity(asked.len());
    let mut buffers = Vec::with_capacity(asked.len());
    for batch in &asked {
        lists.push((semaphores(&batch.waits)?, semaphores(&batch.signals)?));
        let these = batch
            .commands
            .iter()
            .map(|&buffer| {
                // The core is given each buffer once: twice would be two names for one thing.
                if !seen.insert(buffer.as_raw()) {
                    return Err(REFUSED);
                }
                // SAFETY: the caller's promise, and no other reference to this one.
                unsafe { commands(buffer) }.map(|commands| &mut commands.core).ok_or(BAD)
            })
            .collect::<VkResult<Vec<&mut CommandBuffer<Gpu>>>>()?;
        buffers.push(these);
    }
    // The core takes references: the semaphores are kept by `lists` until it returns.
    fn name(list: &[(Arc<Semaphore>, u64)]) -> Vec<(&Semaphore, u64)> {
        list.iter().map(|(one, value)| (one.as_ref(), *value)).collect()
    }
    let named: Vec<_> = lists.iter().map(|(waits, signals)| (name(waits), name(signals))).collect();
    let batches = buffers
        .into_iter()
        .zip(&named)
        .map(|(commands, (waits, signals))| Submit { waits, commands, signals })
        .collect();
    device.core.submit(batches, fence.as_deref()).map_err(code)
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn queue_submit(
    handle: vk::Queue,
    count: u32,
    submits: *const vk::SubmitInfo<'_>,
    fence: vk::Fence,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise; a queue lives as long as its device.
        let device = unsafe { &*object::<Queue>(handle).ok_or(BAD)?.device };
        // SAFETY: the caller's promise.
        let submits = unsafe { array(submits, count) }.ok_or(BAD)?;
        // SAFETY: the caller's promise.
        let batches = submits.iter().map(|info| unsafe { asked(info) }).collect::<VkResult<_>>()?;
        // SAFETY: the caller's promise.
        unsafe { submit(device, batches, fence) }
    })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn queue_submit2(
    handle: vk::Queue,
    count: u32,
    submits: *const vk::SubmitInfo2<'_>,
    fence: vk::Fence,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise; a queue lives as long as its device.
        let device = unsafe { &*object::<Queue>(handle).ok_or(BAD)?.device };
        // SAFETY: the caller's promise.
        let submits = unsafe { array(submits, count) }.ok_or(BAD)?;
        // SAFETY: the caller's promise.
        let batches = submits.iter().map(|info| unsafe { asked2(info) }).collect::<VkResult<_>>()?;
        // SAFETY: the caller's promise.
        unsafe { submit(device, batches, fence) }
    })
}

fn semaphore(device: &Device, one: vk::Semaphore) -> VkResult<Arc<Semaphore>> {
    let found = device.front().semaphores.get(id(one)).map(Arc::clone).map_err(code)?;
    // These three commands are of timelines only.
    found.is_timeline().then_some(found).ok_or(BAD)
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_semaphore_counter_value(
    handle: vk::Device,
    one: vk::Semaphore,
    out: *mut u64,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, out) = unsafe { (device(handle)?, out.as_mut().ok_or(BAD)?) };
        let value = semaphore(device, one)?.value();
        // Read first, then waited: whatever signaled that value is done now.
        device.core.wait_idle().map_err(code)?;
        *out = value;
        Ok(())
    })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn wait_semaphores(
    handle: vk::Device,
    info: *const vk::SemaphoreWaitInfo<'_>,
    nanoseconds: u64,
) -> vk::Result {
    status(|| {
        // SAFETY: the caller's promise.
        let (device, info) = unsafe { (device(handle)?, info.as_ref().ok_or(BAD)?) };
        // SAFETY: the caller's promise.
        let (handles, values) = unsafe {
            (
                array(info.p_semaphores, info.semaphore_count).ok_or(BAD)?,
                array(info.p_values, info.semaphore_count).ok_or(BAD)?,
            )
        };
        let waited: Vec<_> = handles
            .iter()
            .zip(values)
            .map(|(&one, &value)| Ok((semaphore(device, one)?, value)))
            .collect::<VkResult<_>>()?;
        let any = info.flags.contains(vk::SemaphoreWaitFlags::ANY);
        let done = wait(&waited, any, nanoseconds)?;
        if done {
            device.core.wait_idle().map_err(code)?;
        }
        Ok(if done { vk::Result::SUCCESS } else { vk::Result::TIMEOUT })
    })
}

/// Waits for all of the values, or for any one of them.
fn wait(waited: &[(Arc<Semaphore>, u64)], any: bool, nanoseconds: u64) -> VkResult<bool> {
    let start = Instant::now();
    let left = || nanoseconds.saturating_sub(start.elapsed().as_nanos().try_into().unwrap_or(u64::MAX));
    if !any {
        for (one, value) in waited {
            if !one.wait(*value, left()).map_err(code)? {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    loop {
        if waited.is_empty() || waited.iter().any(|(one, value)| one.value() >= *value) {
            return Ok(true);
        }
        if left() == 0 {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_micros(100));
    }
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn signal_semaphore(
    handle: vk::Device,
    info: *const vk::SemaphoreSignalInfo<'_>,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info) = unsafe { (device(handle)?, info.as_ref().ok_or(BAD)?) };
        semaphore(device, info.semaphore)?.signal(info.value).map_err(code)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_semaphore_without_a_value_gets_0() {
        let handles = [vk::Semaphore::from_raw(1), vk::Semaphore::from_raw(2)];
        assert_eq!(valued(&handles, &[7]), [(handles[0], 7), (handles[1], 0)]);
        assert_eq!(valued(&handles[..1], &[7, 8]), [(handles[0], 7)]);
    }

    #[test]
    fn all_values_or_any_one() {
        let waited = [(Arc::new(Semaphore::timeline(3)), 3), (Arc::new(Semaphore::timeline(0)), 1)];
        assert_eq!(wait(&waited, false, 1000), Ok(false));
        assert_eq!(wait(&waited, true, 0), Ok(true));
        assert_eq!(wait(&waited[1..], true, 1000), Ok(false));
        waited[1].0.signal(1).unwrap();
        assert_eq!(wait(&waited, false, 0), Ok(true));
    }
}
