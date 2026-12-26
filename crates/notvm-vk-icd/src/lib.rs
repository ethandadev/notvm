//! Our own Vulkan driver, as the Vulkan loader loads it (`docs/own-vulkan-plan.md`).
//! **Not part of the notvm binary yet.**
//!
//! This crate turns C into the values of [`notvm_vk`] and back, and nothing more: handles into
//! ids, chains of structures into descriptions, errors into `VkResult`. All its `unsafe` is about
//! pointers that Vulkan says are good. What the numbers behind them mean is checked by the core.

mod command;
mod descriptor;
mod device;
mod draw;
mod external;
mod handle;
mod image;
mod instance;
mod physical;
mod pipeline;
mod refused;
mod render_pass;
mod sampler;
mod sync;
mod table;

use std::ffi::{c_char, CStr};

use ash::vk::{self, Handle};

use crate::table::{Level, COMMANDS};

/// The GPU the driver runs on.
#[cfg(not(feature = "fake"))]
pub type Gpu = notvm_mtl::metal::Metal;
#[cfg(feature = "fake")]
pub type Gpu = notvm_mtl::fake::Fake;

/// Opens the GPU. An error means that the driver lists no physical device.
pub fn open() -> notvm_mtl::Result<Gpu> {
    #[cfg(not(feature = "fake"))]
    return Gpu::new();
    #[cfg(feature = "fake")]
    Ok(Gpu::new())
}

/// The newest version of the loader's interface that we speak.
const INTERFACE: u32 = 5;

/// The first call of the loader: both sides name the newest version they know, and take the older.
///
/// # Safety
/// `version` is null or good for a read and a write.
#[no_mangle]
pub unsafe extern "system" fn vk_icdNegotiateLoaderICDInterfaceVersion(version: *mut u32) -> vk::Result {
    // SAFETY: the caller's promise.
    let Some(version) = (unsafe { version.as_mut() }) else {
        return vk::Result::ERROR_INITIALIZATION_FAILED;
    };
    if *version < INTERFACE {
        return vk::Result::ERROR_INCOMPATIBLE_DRIVER;
    }
    *version = INTERFACE;
    vk::Result::SUCCESS
}

fn find(name: &CStr, known: impl Fn(Level) -> bool) -> vk::PFN_vkVoidFunction {
    let name = name.to_bytes();
    let command = COMMANDS.iter().find(|(other, level, _)| other.as_bytes() == name && known(*level));
    command.map(|&(_, _, function)| function)
}

/// Finds a function by its name. Without an instance only the functions that make one are found.
///
/// # Safety
/// `name` is null or a C string.
#[no_mangle]
pub unsafe extern "system" fn vk_icdGetInstanceProcAddr(
    instance: vk::Instance,
    name: *const c_char,
) -> vk::PFN_vkVoidFunction {
    handle::or(None, || {
        // SAFETY: the caller's promise.
        let name = (!name.is_null()).then(|| unsafe { CStr::from_ptr(name) })?;
        // The one command that finds itself before there is an instance.
        let early = instance.as_raw() == 0 && name != c"vkGetInstanceProcAddr";
        Some(find(name, |level| !early || level == Level::Global))
    })
}

/// `vkGetInstanceProcAddr`, under the name by which the table finds it.
///
/// # Safety
/// As [`vk_icdGetInstanceProcAddr`].
unsafe extern "system" fn get_instance_proc_addr(
    instance: vk::Instance,
    name: *const c_char,
) -> vk::PFN_vkVoidFunction {
    // SAFETY: the caller's promise.
    unsafe { vk_icdGetInstanceProcAddr(instance, name) }
}

/// # Safety
/// `name` is null or a C string.
unsafe extern "system" fn get_device_proc_addr(_device: vk::Device, name: *const c_char) -> vk::PFN_vkVoidFunction {
    handle::or(None, || {
        // SAFETY: the caller's promise.
        let name = (!name.is_null()).then(|| unsafe { CStr::from_ptr(name) })?;
        Some(find(name, |level| level == Level::Device))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_older_interface_is_taken_and_one_too_old_is_refused() {
        let mut version = 7;
        // SAFETY: a pointer to a local.
        unsafe {
            assert_eq!(vk_icdNegotiateLoaderICDInterfaceVersion(&mut version), vk::Result::SUCCESS);
            assert_eq!(version, 5);
            version = 4;
            let old = vk_icdNegotiateLoaderICDInterfaceVersion(&mut version);
            assert_eq!(old, vk::Result::ERROR_INCOMPATIBLE_DRIVER);
        }
    }
}
