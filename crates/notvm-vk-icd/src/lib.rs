//! Our own Vulkan driver, as the Vulkan loader loads it (`docs/own-vulkan-plan.md`).
//! **Not part of the notvm binary yet.** **A stub:** the loader finds a driver that has nothing.
//!
//! This crate turns C into the values of [`notvm_vk`] and back, and nothing more: handles into
//! ids, chains of structures into descriptions, errors into `VkResult`. All its `unsafe` is about
//! pointers that Vulkan says are good. What the numbers behind them mean is checked by the core.

use std::ffi::c_char;

use ash::vk;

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

/// Finds a function by its name.
///
/// # Safety
/// `name` is null or a C string.
#[no_mangle]
pub unsafe extern "system" fn vk_icdGetInstanceProcAddr(
    _instance: vk::Instance,
    _name: *const c_char,
) -> vk::PFN_vkVoidFunction {
    None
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
