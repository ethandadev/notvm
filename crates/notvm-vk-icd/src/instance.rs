//! The instance and its one physical device.

use std::ffi::{c_char, CStr};

use ash::vk;
use notvm_mtl::{Gpu as _, Info};

use crate::handle::*;

pub struct Instance {
    /// Null when there is no GPU that the driver can use.
    pub physical: *mut Dispatch<Physical>,
}

pub struct Physical {
    pub info: Info,
}

/// The one instance extension we know by name: the loader's own, which asks nothing of a driver.
const PORTABILITY: &CStr = c"VK_KHR_portability_enumeration";

/// The version of Vulkan we speak.
pub const API_VERSION: u32 = vk::make_api_version(0, 1, 3, 0);

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn create_instance(
    info: *const vk::InstanceCreateInfo<'_>,
    _allocator: *const vk::AllocationCallbacks<'_>,
    out: *mut vk::Instance,
) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        let (info, out) = unsafe { (info.as_ref().ok_or(BAD)?, out.as_mut().ok_or(BAD)?) };
        // SAFETY: the caller's promise.
        let names = unsafe { array(info.pp_enabled_extension_names, info.enabled_extension_count) }.ok_or(BAD)?;
        for &name in names {
            // SAFETY: a C string.
            if name.is_null() || unsafe { CStr::from_ptr(name) } != PORTABILITY {
                return Err(vk::Result::ERROR_EXTENSION_NOT_PRESENT);
            }
        }
        let physical = match crate::open() {
            Ok(gpu) => make(Physical { info: gpu.info().clone() }),
            Err(_) => std::ptr::null_mut(),
        };
        *out = dispatchable(make(Instance { physical }));
        Ok(())
    })
}

/// # Safety
/// The instance is null or one of ours, its devices are destroyed, and it is not used again.
pub unsafe extern "system" fn destroy_instance(instance: vk::Instance, _allocator: *const vk::AllocationCallbacks<'_>) {
    quietly(|| {
        // SAFETY: the caller's promise.
        let physical = unsafe { object::<Instance>(instance) }?.physical;
        // SAFETY: made by `create_instance`, and the last use.
        unsafe {
            if !physical.is_null() {
                unmake(physical);
            }
            unmake(vk::Handle::as_raw(instance) as usize as *mut Dispatch<Instance>);
        }
        Some(())
    });
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn enumerate_instance_version(version: *mut u32) -> vk::Result {
    result(|| {
        // SAFETY: the caller's promise.
        *unsafe { version.as_mut() }.ok_or(BAD)? = API_VERSION;
        Ok(())
    })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn enumerate_instance_extension_properties(
    layer: *const c_char,
    count: *mut u32,
    out: *mut vk::ExtensionProperties,
) -> vk::Result {
    status(|| {
        if !layer.is_null() {
            return Err(vk::Result::ERROR_LAYER_NOT_PRESENT);
        }
        // SAFETY: the caller's promise.
        Ok(unsafe { enumerate(&[], count, out) })
    })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn enumerate_instance_layer_properties(
    count: *mut u32,
    out: *mut vk::LayerProperties,
) -> vk::Result {
    // SAFETY: the caller's promise.
    status(|| Ok(unsafe { enumerate(&[], count, out) }))
}

/// The handle of the instance's device, if it has one.
///
/// # Safety
/// The instance is null or one of ours.
unsafe fn devices(instance: vk::Instance) -> VkResult<Vec<vk::PhysicalDevice>> {
    // SAFETY: the caller's promise.
    let physical = unsafe { object::<Instance>(instance) }.ok_or(BAD)?.physical;
    Ok((!physical.is_null()).then(|| dispatchable(physical)).into_iter().collect())
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn enumerate_physical_devices(
    instance: vk::Instance,
    count: *mut u32,
    out: *mut vk::PhysicalDevice,
) -> vk::Result {
    status(|| {
        // SAFETY: the caller's promise.
        unsafe { Ok(enumerate(&devices(instance)?, count, out)) }
    })
}

/// # Safety
/// The pointers are as Vulkan says.
pub unsafe extern "system" fn enumerate_physical_device_groups(
    instance: vk::Instance,
    count: *mut u32,
    out: *mut vk::PhysicalDeviceGroupProperties<'_>,
) -> vk::Result {
    status(|| {
        // SAFETY: the caller's promise.
        let devices = unsafe { devices(instance) }?;
        let write = |i: usize, place: *mut vk::PhysicalDeviceGroupProperties<'_>| {
            // SAFETY: a structure of the caller's array, whose chain is kept.
            unsafe {
                let mut handles = [vk::PhysicalDevice::null(); vk::MAX_DEVICE_GROUP_SIZE];
                handles[0] = devices[i];
                let group = vk::PhysicalDeviceGroupProperties {
                    p_next: (*place).p_next,
                    physical_device_count: 1,
                    physical_devices: handles,
                    ..Default::default()
                };
                place.write(group);
            }
        };
        // SAFETY: the caller's promise.
        Ok(unsafe { fill(devices.len(), count, out, write) })
    })
}
