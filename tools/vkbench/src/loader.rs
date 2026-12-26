//! The Vulkan loader, opened at run time: nothing here links against it.

use std::ffi::{CStr, CString};

/// Where Homebrew puts it, which `dlopen` does not look at by itself.
const BY_NAME: &str = "libvulkan.1.dylib";
const HOMEBREW: &str = "/opt/homebrew/lib/libvulkan.1.dylib";

/// Opens the loader: `VKBENCH_LOADER` when it is set, otherwise by name and then in Homebrew.
/// The library stays open for the life of the program.
pub fn open() -> Result<ash::Entry, String> {
    let tried = match std::env::var("VKBENCH_LOADER") {
        Ok(path) => vec![path],
        Err(_) => vec![BY_NAME.into(), HOMEBREW.into()],
    };
    for path in &tried {
        let name = CString::new(path.as_str()).map_err(|_| "a path with a zero byte".to_string())?;
        // SAFETY: a C string.
        let library = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if library.is_null() {
            continue;
        }
        // SAFETY: an open library and a C string.
        let symbol = unsafe { libc::dlsym(library, c"vkGetInstanceProcAddr".as_ptr()) };
        if symbol.is_null() {
            return Err(format!("{path} has no vkGetInstanceProcAddr"));
        }
        // SAFETY: the symbol of that name has that signature in every Vulkan loader.
        let get_instance_proc_addr =
            unsafe { std::mem::transmute::<*mut libc::c_void, ash::vk::PFN_vkGetInstanceProcAddr>(symbol) };
        // SAFETY: a good function, in a library that is never closed.
        return Ok(unsafe { ash::Entry::from_static_fn(ash::StaticFn { get_instance_proc_addr }) });
    }
    let why = last_error();
    Err(format!("no Vulkan loader at {}: {why}", tried.join(" or ")))
}

fn last_error() -> String {
    // SAFETY: `dlerror` gives null or a C string that lives until the next call.
    let error = unsafe { libc::dlerror() };
    if error.is_null() {
        return "no reason given".into();
    }
    // SAFETY: not null.
    unsafe { CStr::from_ptr(error) }.to_string_lossy().into_owned()
}
