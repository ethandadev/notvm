//! `VK_KHR_external_fence_fd` and `VK_KHR_external_semaphore_fd`, as far as a `SYNC_FD` of -1
//! goes: a file that is "signaled already". There are no sync files on macOS, but virglrenderer
//! asks for exactly this much, and the Venus driver in a guest offers no swapchain without it.
//! Giving a payload away waits on the processor until the GPU is done, so -1 is true; taking one in
//! signals. A file of any other number is refused.

use std::ffi::CStr;
use std::sync::Arc;

use ash::vk;
use notvm_vk::Submit;

use crate::device::{device, Device};
use crate::handle::*;

pub const EXTENSIONS: [&CStr; 2] = [vk::KHR_EXTERNAL_FENCE_FD_NAME, vk::KHR_EXTERNAL_SEMAPHORE_FD_NAME];

pub fn extension_properties() -> [vk::ExtensionProperties; 2] {
    EXTENSIONS.map(|name| {
        let mut out = vk::ExtensionProperties { spec_version: 1, ..Default::default() };
        for (place, &byte) in out.extension_name.iter_mut().zip(name.to_bytes()) {
            *place = byte as _;
        }
        out
    })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_physical_device_external_fence_properties(
    _physical: vk::PhysicalDevice,
    info: *const vk::PhysicalDeviceExternalFenceInfo<'_>,
    out: *mut vk::ExternalFenceProperties<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let (info, out) = unsafe { (info.as_ref()?, out.as_mut()?) };
        let kind = vk::ExternalFenceHandleTypeFlags::SYNC_FD;
        let ours = info.handle_type == kind;
        let pick = |yes| if ours { yes } else { Default::default() };
        out.export_from_imported_handle_types = pick(kind);
        out.compatible_handle_types = pick(kind);
        let both = vk::ExternalFenceFeatureFlags::EXPORTABLE | vk::ExternalFenceFeatureFlags::IMPORTABLE;
        out.external_fence_features = if ours { both } else { Default::default() };
        Some(())
    });
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_physical_device_external_semaphore_properties(
    _physical: vk::PhysicalDevice,
    info: *const vk::PhysicalDeviceExternalSemaphoreInfo<'_>,
    out: *mut vk::ExternalSemaphoreProperties<'_>,
) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let (info, out) = unsafe { (info.as_ref()?, out.as_mut()?) };
        // SAFETY: the caller's chain.
        let kind_of = unsafe { find::<vk::SemaphoreTypeCreateInfo<'_>>(info.p_next) };
        let binary = kind_of.is_none_or(|kind| kind.semaphore_type == vk::SemaphoreType::BINARY);
        let kind = vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD;
        let ours = binary && info.handle_type == kind;
        let pick = |yes| if ours { yes } else { Default::default() };
        out.export_from_imported_handle_types = pick(kind);
        out.compatible_handle_types = pick(kind);
        let both = vk::ExternalSemaphoreFeatureFlags::EXPORTABLE | vk::ExternalSemaphoreFeatureFlags::IMPORTABLE;
        out.external_semaphore_features = if ours { both } else { Default::default() };
        Some(())
    });
}

fn binary(device: &Device, one: vk::Semaphore) -> VkResult<Arc<notvm_vk::sync::Semaphore>> {
    let found = device.front().semaphores.get(id(one)).map(Arc::clone).map_err(code)?;
    (!found.is_timeline()).then_some(found).ok_or(BAD)
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn import_semaphore_fd(
    handle: vk::Device,
    info: *const vk::ImportSemaphoreFdInfoKHR<'_>,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info) = unsafe { (device(handle)?, info.as_ref().ok_or(BAD)?) };
        if info.handle_type != vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD || info.fd != -1 {
            return Err(vk::Result::ERROR_INVALID_EXTERNAL_HANDLE);
        }
        let semaphore = binary(device, info.semaphore)?;
        let signals: &[_] = &[(semaphore.as_ref(), 0)];
        let batch = Submit { waits: &[], commands: Vec::new(), signals };
        device.core.submit(vec![batch], None).map_err(code)
    })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_semaphore_fd(
    handle: vk::Device,
    info: *const vk::SemaphoreGetFdInfoKHR<'_>,
    out: *mut std::ffi::c_int,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info, out) = unsafe { (device(handle)?, info.as_ref().ok_or(BAD)?, out.as_mut().ok_or(BAD)?) };
        if info.handle_type != vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD {
            return Err(vk::Result::ERROR_INVALID_EXTERNAL_HANDLE);
        }
        // Giving the payload away takes it, as a wait does.
        let semaphore = binary(device, info.semaphore)?;
        let waits: &[_] = &[(semaphore.as_ref(), 0)];
        // The signal may be in a batch that is set aside.
        crate::sync::wait_idle(device)?;
        let batch = Submit { waits, commands: Vec::new(), signals: &[] };
        device.core.submit(vec![batch], None).map_err(code)?;
        device.core.wait_idle().map_err(code)?;
        *out = -1;
        Ok(())
    })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn import_fence_fd(
    handle: vk::Device,
    info: *const vk::ImportFenceFdInfoKHR<'_>,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info) = unsafe { (device(handle)?, info.as_ref().ok_or(BAD)?) };
        if info.handle_type != vk::ExternalFenceHandleTypeFlags::SYNC_FD || info.fd != -1 {
            return Err(vk::Result::ERROR_INVALID_EXTERNAL_HANDLE);
        }
        let fence = device.front().fences.get(id(info.fence)).map(Arc::clone).map_err(code)?;
        // A submit of nothing signals it when all before it is done.
        fence.reset();
        device.core.submit(Vec::new(), Some(&fence)).map_err(code)
    })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn get_fence_fd(
    handle: vk::Device,
    info: *const vk::FenceGetFdInfoKHR<'_>,
    out: *mut std::ffi::c_int,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (device, info, out) = unsafe { (device(handle)?, info.as_ref().ok_or(BAD)?, out.as_mut().ok_or(BAD)?) };
        if info.handle_type != vk::ExternalFenceHandleTypeFlags::SYNC_FD {
            return Err(vk::Result::ERROR_INVALID_EXTERNAL_HANDLE);
        }
        let fence = device.front().fences.get(id(info.fence)).map(Arc::clone).map_err(code)?;
        // No lock is held while the GPU is waited for.
        if !device.core.wait_fences(&[&fence], true, u64::MAX).map_err(code)? {
            return Err(vk::Result::ERROR_DEVICE_LOST);
        }
        fence.reset();
        *out = -1;
        Ok(())
    })
}
