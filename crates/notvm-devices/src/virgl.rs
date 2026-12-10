//! The host half of 3D acceleration: virglrenderer replays the guest's OpenGL command stream on the Mac's GPU,
//! through a core-profile CGL context.
//!
//! The library is loaded at run time, so notvm builds and runs without it (`brew install virglrenderer`); the
//! display adapter is then 2D only. Everything here must be used from the one thread that created it, because GL
//! contexts belong to a thread.
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::marker::PhantomData;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

const LIBRARY: &CStr = c"/opt/homebrew/opt/virglrenderer/lib/libvirglrenderer.1.dylib";

type CglObject = *mut c_void;

#[link(name = "OpenGL", kind = "framework")]
extern "C" {
    fn CGLChoosePixelFormat(attributes: *const c_int, format: *mut CglObject, count: *mut c_int) -> c_int;
    fn CGLCreateContext(format: CglObject, share: CglObject, context: *mut CglObject) -> c_int;
    fn CGLDestroyContext(context: CglObject) -> c_int;
    fn CGLSetCurrentContext(context: CglObject) -> c_int;
    fn CGLGetCurrentContext() -> CglObject;
    fn glFinish();
    fn glShaderSource(shader: u32, count: c_int, strings: *const *const c_char, lengths: *const c_int);
}

/// `kCGLPFAOpenGLProfile` = GL 4 core, 32-bit colour, accelerated.
const PIXEL_FORMAT: [c_int; 6] = [99, 0x4100, 8, 32, 73, 0];

#[repr(C)]
struct GlContextParam {
    version: c_int,
    shared: bool,
    major: c_int,
    minor: c_int,
}

#[repr(C)]
struct Callbacks {
    version: c_int,
    write_fence: extern "C" fn(*mut c_void, u32),
    create_gl_context: extern "C" fn(*mut c_void, c_int, *const GlContextParam) -> CglObject,
    destroy_gl_context: extern "C" fn(*mut c_void, CglObject),
    make_current: extern "C" fn(*mut c_void, c_int, CglObject) -> c_int,
    unused: [usize; 4],
}

/// `struct virgl_box`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Box3 {
    pub x: u32,
    pub y: u32,
    pub z: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
}

/// `struct virgl_renderer_resource_create_args`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ResourceArgs {
    pub handle: u32,
    pub target: u32,
    pub format: u32,
    pub bind: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub array_size: u32,
    pub last_level: u32,
    pub nr_samples: u32,
    pub flags: u32,
}

/// Which pixels of a resource a transfer moves, and how they are laid out in the buffer.
#[derive(Clone, Copy)]
pub struct Transfer {
    pub resource: u32,
    pub context: u32,
    pub level: u32,
    pub stride: u32,
    pub layer_stride: u32,
    pub area: Box3,
    pub offset: u64,
}

macro_rules! library {
    ($($name:ident: fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        struct Functions { $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)* }
        impl Functions {
            fn load(lib: *mut c_void) -> Option<Functions> {
                Some(Functions { $($name: {
                    let symbol = concat!("virgl_renderer_", stringify!($name), "\0");
                    // SAFETY: a symbol of this name in virglrenderer has this signature.
                    unsafe {
                        let p = libc::dlsym(lib, symbol.as_ptr() as *const c_char);
                        if p.is_null() { return None; }
                        std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($arg),*) $(-> $ret)?>(p)
                    }
                },)* })
            }
        }
    };
}

library! {
    init: fn(*mut c_void, c_int, *mut Callbacks) -> c_int;
    reset: fn();
    poll: fn();
    force_ctx_0: fn();
    get_cap_set: fn(u32, *mut u32, *mut u32);
    fill_caps: fn(u32, u32, *mut c_void);
    context_create: fn(u32, u32, *const c_char) -> c_int;
    context_destroy: fn(u32);
    submit_cmd: fn(*mut c_void, c_int, c_int) -> c_int;
    resource_create: fn(*mut ResourceArgs, *mut libc::iovec, u32) -> c_int;
    resource_unref: fn(u32);
    resource_attach_iov: fn(c_int, *mut libc::iovec, c_int) -> c_int;
    resource_detach_iov: fn(c_int, *mut *mut libc::iovec, *mut c_int);
    ctx_attach_resource: fn(c_int, c_int);
    ctx_detach_resource: fn(c_int, c_int);
    transfer_write_iov: fn(u32, u32, c_int, u32, u32, *mut Box3, u64, *mut libc::iovec, u32) -> c_int;
    transfer_read_iov: fn(u32, u32, u32, u32, u32, *mut Box3, u64, *mut libc::iovec, c_int) -> c_int;
    create_fence: fn(c_int, u32) -> c_int;
}

/// Directives virglrenderer emits for features that are part of core OpenGL 4.1, which Apple's compiler rejects
/// because it does not also list them as extensions.
const CORE_EXTENSIONS: [&str; 1] = ["#extension GL_ARB_fragment_coord_conventions"];

/// Adjust a virglrenderer shader to what Apple's compiler accepts.
fn for_apple(source: &str) -> String {
    source
        .split_inclusive('\n')
        .filter(|l| !CORE_EXTENSIONS.iter().any(|e| l.starts_with(e)))
        // The library's copy shaders ask for GLSL 1.30; macOS core contexts start at 1.40, which runs them as is.
        .map(|l| if l.trim_end() == "#version 130" { "#version 140\n" } else { l })
        .collect()
}

/// Stands in for `glShaderSource` as virglrenderer calls it.
unsafe extern "C" fn shader_source(shader: u32, count: c_int, strings: *const *const c_char, lengths: *const c_int) {
    let mut source = Vec::new();
    for i in 0..count.max(0) as usize {
        // SAFETY: the arguments follow glShaderSource's contract.
        unsafe {
            let p = *strings.add(i);
            let n = if lengths.is_null() { -1 } else { *lengths.add(i) };
            match usize::try_from(n) {
                Ok(n) => source.extend_from_slice(std::slice::from_raw_parts(p as *const u8, n)),
                Err(_) => source.extend_from_slice(CStr::from_ptr(p).to_bytes()),
            }
        }
    }
    let source = for_apple(&String::from_utf8_lossy(&source));
    let (pointer, length) = (source.as_ptr() as *const c_char, source.len() as c_int);
    // SAFETY: one string with its length.
    unsafe { glShaderSource(shader, 1, &pointer, &length) }
}

/// The library's own messages, which say why a command was refused. Capped: a guest can provoke them at will.
extern "C" fn log(level: c_int, message: *const c_char, _: *mut c_void) {
    static LINES: AtomicU32 = AtomicU32::new(0);
    // 2 = warning, 3 = error.
    if level >= 2 && LINES.fetch_add(1, Ordering::Relaxed) < 40 {
        // SAFETY: a NUL-terminated string valid for the call.
        for line in unsafe { CStr::from_ptr(message) }.to_string_lossy().lines() {
            eprintln!("[notvm] virglrenderer: {line}");
        }
    }
}

/// The newest fence the renderer has reported as finished.
static FENCE_DONE: AtomicU32 = AtomicU32::new(0);

extern "C" fn write_fence(_: *mut c_void, fence: u32) {
    FENCE_DONE.store(fence, Ordering::SeqCst);
}

extern "C" fn create_gl_context(cookie: *mut c_void, _: c_int, param: *const GlContextParam) -> CglObject {
    let mut context = std::ptr::null_mut();
    // SAFETY: `cookie` is the pixel format given to `init`, `param` is valid for the call.
    unsafe {
        let share = if (*param).shared { CGLGetCurrentContext() } else { std::ptr::null_mut() };
        if CGLCreateContext(cookie, share, &mut context) != 0 {
            return std::ptr::null_mut();
        }
    }
    context
}

extern "C" fn destroy_gl_context(_: *mut c_void, context: CglObject) {
    // SAFETY: a context this module created.
    unsafe { CGLDestroyContext(context) };
}

extern "C" fn make_current(_: *mut c_void, _: c_int, context: CglObject) -> c_int {
    // SAFETY: as above.
    unsafe { -CGLSetCurrentContext(context) }
}

static mut CALLBACKS: Callbacks =
    Callbacks { version: 1, write_fence, create_gl_context, destroy_gl_context, make_current, unused: [0; 4] };

pub struct Virgl {
    f: Functions,
    fence: u32,
    /// The guest memory list of each attached resource. The library keeps a pointer to it, so it lives here and is
    /// only dropped after the library has let go.
    attached: HashMap<u32, Vec<libc::iovec>>,
    thread_bound: PhantomData<*const ()>,
}

impl Virgl {
    /// Load and start the renderer on the calling thread. `None` if it is not installed or cannot start.
    pub fn new() -> Option<Virgl> {
        static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        // SAFETY: loading a library and creating a GL context; the library keeps global state, so only once.
        unsafe {
            let lib = libc::dlopen(LIBRARY.as_ptr(), libc::RTLD_NOW);
            if lib.is_null() || STARTED.swap(true, Ordering::SeqCst) {
                return None;
            }
            let f = Functions::load(lib)?;
            let set_log = libc::dlsym(lib, c"virgl_set_log_callback".as_ptr());
            if !set_log.is_null() {
                type SetLog =
                    unsafe extern "C" fn(extern "C" fn(c_int, *const c_char, *mut c_void), *mut c_void, *mut c_void);
                std::mem::transmute::<*mut c_void, SetLog>(set_log)(log, std::ptr::null_mut(), std::ptr::null_mut());
            }
            // virglrenderer calls OpenGL through libepoxy's function pointers, so one of them can be replaced.
            let hook = libc::dlsym(lib, c"epoxy_glShaderSource".as_ptr()) as *mut usize;
            if !hook.is_null() {
                hook.write(shader_source as *const () as usize);
            }
            let (mut format, mut context, mut count) = (std::ptr::null_mut(), std::ptr::null_mut(), 0);
            if CGLChoosePixelFormat(PIXEL_FORMAT.as_ptr(), &mut format, &mut count) != 0
                || CGLCreateContext(format, std::ptr::null_mut(), &mut context) != 0
                || CGLSetCurrentContext(context) != 0
                || (f.init)(format, 0, std::ptr::addr_of_mut!(CALLBACKS)) != 0
            {
                return None;
            }
            Some(Virgl { f, fence: 0, attached: HashMap::new(), thread_bound: PhantomData })
        }
    }

    pub fn reset(&mut self) {
        // SAFETY (here and below): called on the renderer's thread with arguments it validates.
        unsafe { (self.f.reset)() }
        self.attached.clear();
    }

    /// Version and contents of capability set `set` (1 = virgl, 2 = virgl2).
    pub fn caps(&mut self, set: u32) -> (u32, Vec<u8>) {
        let (mut version, mut size) = (0, 0);
        unsafe { (self.f.get_cap_set)(set, &mut version, &mut size) };
        let mut data = vec![0u8; size as usize];
        if size > 0 {
            unsafe { (self.f.fill_caps)(set, version, data.as_mut_ptr() as *mut c_void) };
        }
        (version, data)
    }

    pub fn context_create(&mut self, id: u32, name: &[u8]) -> bool {
        unsafe { (self.f.context_create)(id, name.len() as u32, name.as_ptr() as *const c_char) == 0 }
    }

    pub fn context_destroy(&mut self, id: u32) {
        unsafe { (self.f.context_destroy)(id) }
    }

    pub fn submit(&mut self, context: u32, commands: &mut [u32]) -> bool {
        let n = commands.len() as c_int;
        unsafe {
            let ok = (self.f.submit_cmd)(commands.as_mut_ptr() as *mut c_void, context as c_int, n) == 0;
            // The guest's context is still current. Wait for its drawing: the picture is read back, and fences are
            // made, on another context, which does not otherwise see unfinished work.
            glFinish();
            ok
        }
    }

    pub fn resource_create(&mut self, mut args: ResourceArgs) -> bool {
        unsafe { (self.f.resource_create)(&mut args, std::ptr::null_mut(), 0) == 0 }
    }

    pub fn resource_unref(&mut self, id: u32) {
        self.detach(id);
        unsafe { (self.f.resource_unref)(id) }
    }

    /// Whether guest memory is attached to the resource.
    pub fn is_attached(&self, id: u32) -> bool {
        self.attached.contains_key(&id)
    }

    /// Give a resource its guest memory.
    ///
    /// # Safety
    /// Every entry of `iov` must point at memory that stays mapped until `detach`, `resource_unref` or `reset`.
    pub unsafe fn attach(&mut self, id: u32, mut iov: Vec<libc::iovec>) -> bool {
        self.detach(id);
        // SAFETY: the vector's buffer does not move when the vector is moved into `attached`.
        let ok = unsafe { (self.f.resource_attach_iov)(id as c_int, iov.as_mut_ptr(), iov.len() as c_int) == 0 };
        if ok {
            self.attached.insert(id, iov);
        }
        ok
    }

    pub fn detach(&mut self, id: u32) {
        let (mut iov, mut n) = (std::ptr::null_mut(), 0);
        // The library reads the guest memory while detaching, so the list is dropped afterwards.
        unsafe { (self.f.resource_detach_iov)(id as c_int, &mut iov, &mut n) }
        self.attached.remove(&id);
    }

    pub fn context_attach(&mut self, context: u32, resource: u32) {
        unsafe { (self.f.ctx_attach_resource)(context as c_int, resource as c_int) }
    }

    pub fn context_detach(&mut self, context: u32, resource: u32) {
        unsafe { (self.f.ctx_detach_resource)(context as c_int, resource as c_int) }
    }

    /// Attached guest memory -> resource.
    pub fn upload(&mut self, t: Transfer) -> bool {
        let mut area = t.area;
        unsafe {
            (self.f.force_ctx_0)();
            (self.f.transfer_write_iov)(
                t.resource,
                t.context,
                t.level as c_int,
                t.stride,
                t.layer_stride,
                &mut area,
                t.offset,
                std::ptr::null_mut(),
                0,
            ) == 0
        }
    }

    /// Resource -> attached guest memory, or `into` if given.
    pub fn download(&mut self, t: Transfer, into: Option<&mut [u32]>) -> bool {
        let mut area = t.area;
        let mut own;
        let (iov, n) = match into {
            Some(buffer) => {
                own = libc::iovec { iov_base: buffer.as_mut_ptr() as *mut c_void, iov_len: size_of_val(buffer) };
                (&mut own as *mut libc::iovec, 1)
            }
            None => (std::ptr::null_mut(), 0),
        };
        unsafe {
            (self.f.force_ctx_0)();
            (self.f.transfer_read_iov)(
                t.resource,
                t.context,
                t.level,
                t.stride,
                t.layer_stride,
                &mut area,
                t.offset,
                iov,
                n,
            ) == 0
        }
    }

    /// Wait until everything submitted so far has been carried out by the GPU.
    pub fn finish(&mut self) {
        self.fence = self.fence.wrapping_add(1);
        unsafe {
            (self.f.force_ctx_0)();
            if (self.f.create_fence)(self.fence as c_int, 0) != 0 {
                return;
            }
        }
        let start = Instant::now();
        while FENCE_DONE.load(Ordering::SeqCst) != self.fence && start.elapsed() < Duration::from_secs(2) {
            unsafe { (self.f.poll)() };
            std::thread::yield_now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resource_can_be_released_while_memory_is_attached() {
        // Skipped where virglrenderer or a GPU is not available.
        let Some(mut gl) = Virgl::new() else { return };
        let mut memory = vec![0u8; 4096];
        let buffer = ResourceArgs {
            handle: 1,
            bind: 1 << 4,
            width: 4096,
            height: 1,
            depth: 1,
            array_size: 1,
            ..ResourceArgs::default()
        };
        for _ in 0..3 {
            assert!(gl.resource_create(buffer));
            let iov = vec![libc::iovec { iov_base: memory.as_mut_ptr() as *mut c_void, iov_len: memory.len() }];
            // SAFETY: `memory` outlives the resource.
            assert!(unsafe { gl.attach(1, iov) });
            gl.resource_unref(1);
            assert!(!gl.is_attached(1));
        }
    }

    #[test]
    fn shaders_are_adjusted_for_apple() {
        let shader = "#version 130\n#extension GL_ARB_fragment_coord_conventions : require\n#extension GL_ARB_other : require\nvoid main(){}\n";
        assert_eq!(for_apple(shader), "#version 140\n#extension GL_ARB_other : require\nvoid main(){}\n");
        assert_eq!(for_apple("#version 410\n"), "#version 410\n");
    }
}
