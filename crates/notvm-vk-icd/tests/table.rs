//! The driver's functions by their names, asked without a loader.

use std::ffi::{c_void, CStr};

use ash::vk::{self, Handle};
use notvm_vk_icd::vk_icdGetInstanceProcAddr;

fn find(instance: vk::Instance, name: &CStr) -> *const c_void {
    // SAFETY: a C string.
    let found = unsafe { vk_icdGetInstanceProcAddr(instance, name.as_ptr()) };
    found.map_or(std::ptr::null(), |function| function as *const c_void)
}

/// Loads tables of `ash` and returns the names that nothing answered to.
fn missing(load: impl Fn(&mut dyn FnMut(&CStr) -> *const c_void)) -> Vec<String> {
    // An instance that is not null: the table is asked by name alone.
    let instance = vk::Instance::from_raw(1);
    let mut missing = Vec::new();
    load(&mut |name| {
        let found = find(instance, name);
        if found.is_null() {
            missing.push(name.to_string_lossy().into_owned());
        }
        found
    });
    missing
}

#[test]
fn every_command_of_vulkan_1_3_is_found() {
    let none: Vec<String> = Vec::new();
    assert_eq!(missing(|f| drop(ash::InstanceFnV1_0::load(f))), none);
    assert_eq!(missing(|f| drop(ash::InstanceFnV1_1::load(f))), none);
    assert_eq!(missing(|f| drop(ash::InstanceFnV1_3::load(f))), none);
    assert_eq!(missing(|f| drop(ash::DeviceFnV1_0::load(f))), none);
    assert_eq!(missing(|f| drop(ash::DeviceFnV1_1::load(f))), none);
    assert_eq!(missing(|f| drop(ash::DeviceFnV1_2::load(f))), none);
    assert_eq!(missing(|f| drop(ash::DeviceFnV1_3::load(f))), none);
}

#[test]
fn without_an_instance_only_the_functions_that_make_one_are_found() {
    let null = vk::Instance::null();
    for name in [c"vkCreateInstance", c"vkEnumerateInstanceVersion", c"vkEnumerateInstanceExtensionProperties"] {
        assert!(!find(null, name).is_null(), "{name:?}");
    }
    for name in [c"vkDestroyInstance", c"vkCreateDevice", c"vkCmdDraw", c"vkNoSuchThing", c""] {
        assert!(find(null, name).is_null(), "{name:?}");
    }
    assert!(find(vk::Instance::from_raw(1), c"vkNoSuchThing").is_null());
    // SAFETY: a null name is allowed.
    assert!(unsafe { vk_icdGetInstanceProcAddr(null, std::ptr::null()) }.is_none());
}
