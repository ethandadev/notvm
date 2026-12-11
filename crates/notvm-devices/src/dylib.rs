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
    fn a_library_that_is_nowhere_is_null() {
        assert!(open("libnotthere.dylib", "/nonexistent/libnotthere.dylib").is_null());
    }
}
