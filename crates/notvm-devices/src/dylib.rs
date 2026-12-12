//! Loading the libraries notvm uses on demand (libtpms, libusb, virglrenderer).
//!
//! The app carries them in `Contents/Frameworks`, next to the `Helpers` folder the program is in, so that it works on
//! a Mac that has none of them. A program run from a checkout finds them where Homebrew puts them.

use std::ffi::{c_void, CString};
use std::path::{Path, PathBuf};

/// Where `name` is in an app whose program is at `program`, if it is.
fn bundled(program: &Path, name: &str) -> Option<PathBuf> {
    let found = program.parent()?.parent()?.join("Frameworks").join(name);
    found.is_file().then_some(found)
}

/// What the Vulkan renderer has to be told when the program at `program` is in an app that carries it: where its
/// own process is, and which driver to use. The variables are the ones virglrenderer and the Vulkan loader read.
pub fn renderer_environment(program: &Path) -> Vec<(&'static str, PathBuf)> {
    let Some(helpers) = program.parent() else { return Vec::new() };
    let found = [
        ("RENDER_SERVER_EXEC_PATH", helpers.join("virgl_render_server")),
        ("VK_DRIVER_FILES", helpers.join("../Resources/vulkan/kosmickrisp.json")),
    ];
    found.into_iter().filter(|(_, path)| path.is_file()).collect()
}

/// Open the library `name`: the app's own copy if there is one, else the file at `fallback`. Null if neither loads.
pub fn open(name: &str, fallback: &str) -> *mut c_void {
    let own = std::env::current_exe().ok().and_then(|program| bundled(&program, name));
    for path in own.iter().map(|p| p.to_string_lossy().into_owned()).chain([fallback.to_string()]) {
        let Ok(path) = CString::new(path) else { continue };
        // SAFETY: a null-terminated path; loading a library runs its initialisers, which these libraries do not
        // depend on the caller for.
        let lib = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW) };
        if !lib.is_null() {
            return lib;
        }
    }
    std::ptr::null_mut()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_apps_own_copy_comes_first() {
        let app = std::env::temp_dir().join(format!("notvm-dylib-{}", std::process::id()));
        std::fs::create_dir_all(app.join("Helpers")).unwrap();
        std::fs::create_dir_all(app.join("Frameworks")).unwrap();
        let program = app.join("Helpers/notvm");
        assert_eq!(bundled(&program, "libx.dylib"), None);
        std::fs::write(app.join("Frameworks/libx.dylib"), "").unwrap();
        assert_eq!(bundled(&program, "libx.dylib"), Some(app.join("Frameworks/libx.dylib")));
        assert_eq!(bundled(Path::new("/"), "libx.dylib"), None);
        std::fs::remove_dir_all(app).unwrap();
    }

    #[test]
    fn an_app_says_where_its_renderer_is() {
        let app = std::env::temp_dir().join(format!("notvm-renderer-{}", std::process::id()));
        std::fs::create_dir_all(app.join("Helpers")).unwrap();
        std::fs::create_dir_all(app.join("Resources/vulkan")).unwrap();
        let program = app.join("Helpers/notvm");
        assert!(renderer_environment(&program).is_empty());
        std::fs::write(app.join("Helpers/virgl_render_server"), "").unwrap();
        std::fs::write(app.join("Resources/vulkan/kosmickrisp.json"), "").unwrap();
        let names: Vec<_> = renderer_environment(&program).iter().map(|(name, _)| *name).collect();
        assert_eq!(names, ["RENDER_SERVER_EXEC_PATH", "VK_DRIVER_FILES"]);
        std::fs::remove_dir_all(app).unwrap();
    }

    #[test]
    fn a_library_that_is_nowhere_is_null() {
        assert!(open("libnotthere.dylib", "/nonexistent/libnotthere.dylib").is_null());
    }
}
