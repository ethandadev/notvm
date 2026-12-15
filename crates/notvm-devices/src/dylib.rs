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

/// Whether the program at `program` is inside an app (`Some.app/Contents/Helpers/notvm`), rather than in a checkout.
pub fn in_app(program: &Path) -> bool {
    let Some(helpers) = program.parent().filter(|helpers| helpers.file_name().is_some_and(|name| name == "Helpers"))
    else {
        return false;
    };
    let Some(contents) =
        helpers.parent().filter(|contents| contents.file_name().is_some_and(|name| name == "Contents"))
    else {
        return false;
    };
    contents.parent().is_some_and(|app| app.extension().is_some_and(|ending| ending == "app"))
}

/// Whether the program being run is in an app, which loads only the libraries it carries.
fn running_in_app() -> bool {
    std::env::current_exe().is_ok_and(|program| in_app(&program))
}

/// Whether a path in the environment (`NOTVM_VIRGL_LIBRARY`) may say which library to load. Not in an app: the app is
/// signed to run its own libraries, and the environment of a process is not for others to choose code from.
pub fn override_allowed() -> bool {
    !running_in_app()
}

/// Where to try loading `name` for the program at `program`, in order: the app's own copy, then `fallback`, which a
/// program in an app does not try, since whoever can write there would be running code in a program that holds the
/// hypervisor, the camera and the microphone.
fn candidates(program: Option<&Path>, name: &str, fallback: &str) -> Vec<String> {
    let own = program.and_then(|program| bundled(program, name));
    let outside = !program.is_some_and(in_app);
    own.iter().map(|path| path.to_string_lossy().into_owned()).chain(outside.then(|| fallback.to_string())).collect()
}

/// Open the library `name`: the app's own copy if there is one, else (outside an app) the file at `fallback`. Null if
/// neither loads.
pub fn open(name: &str, fallback: &str) -> *mut c_void {
    let program = std::env::current_exe().ok();
    for path in candidates(program.as_deref(), name, fallback) {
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
    fn an_app_is_known_by_its_layout() {
        assert!(in_app(Path::new("/Applications/notvm.app/Contents/Helpers/notvm")));
        assert!(!in_app(Path::new("/src/notvm/target/release/notvm")));
        assert!(!in_app(Path::new("/Applications/notvm.app/Contents/MacOS/notvm")));
        assert!(!in_app(Path::new("/x/Contents/Helpers/notvm")));
        assert!(!in_app(Path::new("notvm")));
    }

    #[test]
    fn a_program_in_an_app_never_loads_from_homebrew() {
        let root = std::env::temp_dir().join(format!("notvm-candidates-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let app = root.join("notvm.app/Contents");
        std::fs::create_dir_all(app.join("Helpers")).unwrap();
        std::fs::create_dir_all(app.join("Frameworks")).unwrap();
        let program = app.join("Helpers/notvm");
        let homebrew = "/opt/homebrew/opt/libx/lib/libx.dylib";
        // The library is not in the app: nothing is tried, not even Homebrew's.
        assert!(candidates(Some(&program), "libx.dylib", homebrew).is_empty());
        std::fs::write(app.join("Frameworks/libx.dylib"), "").unwrap();
        let own = app.join("Frameworks/libx.dylib").to_string_lossy().into_owned();
        assert_eq!(candidates(Some(&program), "libx.dylib", homebrew), [own]);
        // A checkout, which has no Frameworks, uses Homebrew's; one that has them still prefers them.
        let checkout = root.join("target/release/notvm");
        assert_eq!(candidates(Some(&checkout), "libx.dylib", homebrew), [homebrew]);
        assert_eq!(candidates(None, "libx.dylib", homebrew), [homebrew]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_library_that_is_nowhere_is_null() {
        assert!(open("libnotthere.dylib", "/nonexistent/libnotthere.dylib").is_null());
    }
}
