//! The host half of 3D acceleration: virglrenderer replays the guest's OpenGL command stream on the Mac's GPU,
//! through a core-profile CGL context.
//!
//! The library is loaded at run time, so notvm builds and runs without it (`brew install virglrenderer`); the
//! display adapter is then 2D only. Everything here must be used from the one thread that created it, because GL
//! contexts belong to a thread.
use crate::shared_memory::SharedMemory;
use notvm_core::surface::Surface;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::marker::PhantomData;
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const LIBRARY: (&str, &str) =
    ("libvirglrenderer.1.dylib", "/opt/homebrew/opt/virglrenderer/lib/libvirglrenderer.1.dylib");

/// `virgl_renderer_init` flags for Vulkan: the Venus protocol, in a separate renderer process.
const USE_VENUS: c_int = 1 << 6;
const USE_RENDER_SERVER: c_int = 1 << 9;
/// The capability set, and kind of context, that carries Vulkan.
pub const CAPSET_VENUS: u32 = 4;

type CglObject = *mut c_void;
type Sync = *mut c_void;

/// `virgl_renderer_resource_info.flags`: row 0 is the top of the picture.
const Y_0_TOP: u32 = 1;
const GL_TEXTURE_2D: u32 = 0x0DE1;
const GL_TEXTURE_RECTANGLE: u32 = 0x84F5;
const GL_RGBA: u32 = 0x1908;
const GL_BGRA: u32 = 0x80E1;
const GL_UNSIGNED_INT_8_8_8_8_REV: u32 = 0x8367;
const GL_READ_FRAMEBUFFER: u32 = 0x8CA8;
const GL_DRAW_FRAMEBUFFER: u32 = 0x8CA9;
const GL_COLOR_ATTACHMENT0: u32 = 0x8CE0;
const GL_COLOR_BUFFER_BIT: u32 = 0x4000;
const GL_NEAREST: u32 = 0x2600;
const GL_SYNC_GPU_COMMANDS_COMPLETE: u32 = 0x9117;
const GL_TIMEOUT_EXPIRED: u32 = 0x911B;

#[link(name = "OpenGL", kind = "framework")]
extern "C" {
    fn CGLChoosePixelFormat(attributes: *const c_int, format: *mut CglObject, count: *mut c_int) -> c_int;
    fn CGLCreateContext(format: CglObject, share: CglObject, context: *mut CglObject) -> c_int;
    fn CGLDestroyContext(context: CglObject) -> c_int;
    fn CGLSetCurrentContext(context: CglObject) -> c_int;
    fn CGLGetCurrentContext() -> CglObject;
    fn glFlush();
    fn glGetError() -> u32;
    fn glFenceSync(condition: u32, flags: u32) -> Sync;
    fn glWaitSync(sync: Sync, flags: u32, timeout: u64);
    fn glClientWaitSync(sync: Sync, flags: u32, timeout: u64) -> u32;
    fn glDeleteSync(sync: Sync);
    fn glGenTextures(n: c_int, names: *mut u32);
    fn glDeleteTextures(n: c_int, names: *const u32);
    fn glBindTexture(target: u32, texture: u32);
    fn glGenFramebuffers(n: c_int, names: *mut u32);
    fn glBindFramebuffer(target: u32, framebuffer: u32);
    fn glFramebufferTexture2D(target: u32, attachment: u32, texture_target: u32, texture: u32, level: c_int);
    fn glBlitFramebuffer(
        x0: c_int,
        y0: c_int,
        x1: c_int,
        y1: c_int,
        to_x0: c_int,
        to_y0: c_int,
        to_x1: c_int,
        to_y1: c_int,
        mask: u32,
        filter: u32,
    );
    fn glColorMask(red: u8, green: u8, blue: u8, alpha: u8);
    fn glClearColor(red: f32, green: f32, blue: f32, alpha: f32);
    fn glClear(mask: u32);
    fn CGLTexImageIOSurface2D(
        context: CglObject,
        target: u32,
        internal: u32,
        width: c_int,
        height: c_int,
        format: u32,
        kind: u32,
        surface: *const c_void,
        plane: u32,
    ) -> c_int;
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
    get_drm_fd: usize,
    write_context_fence: extern "C" fn(*mut c_void, u32, u32, u64),
    get_server_fd: usize,
    get_egl_display: usize,
}

/// `struct virgl_renderer_resource_create_blob_args`.
#[repr(C)]
pub struct BlobArgs {
    pub handle: u32,
    pub context: u32,
    pub memory: u32,
    pub flags: u32,
    pub id: u64,
    pub size: u64,
    pub iov: *const libc::iovec,
    pub count: u32,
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

/// `struct virgl_renderer_resource_info`.
#[repr(C)]
#[derive(Default)]
struct ResourceInfo {
    handle: u32,
    format: u32,
    width: u32,
    height: u32,
    depth: u32,
    flags: u32,
    tex_id: u32,
    stride: u32,
    drm_fourcc: c_int,
    fd: c_int,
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
    resource_get_info: fn(c_int, *mut ResourceInfo) -> c_int;
    context_create_with_flags: fn(u32, u32, u32, *const c_char) -> c_int;
    context_create_fence: fn(u32, u32, u32, u64) -> c_int;
    resource_create_blob: fn(*const BlobArgs) -> c_int;
    resource_get_map_info: fn(u32, *mut u32) -> c_int;
    resource_export_blob: fn(u32, *mut u32, *mut c_int) -> c_int;
}

/// `virgl_renderer_set_fence_fd`: where the renderer process writes when a fence is passed.
type SetFenceFd = unsafe extern "C" fn(c_int);

/// `virgl_renderer_resource_set_pages`: a resource's memory, and what to call when the library is done with it.
type SetPages = unsafe extern "C" fn(u32, *const c_void, u64, extern "C" fn(*mut c_void), *mut c_void) -> c_int;

extern "C" fn release_pages(memory: *mut c_void) {
    // SAFETY: the reference `set_pages` handed over, given back once.
    drop(unsafe { Arc::from_raw(memory.cast::<SharedMemory>()) });
}

/// Directives virglrenderer emits for features that are part of core OpenGL 4.1, which Apple's compiler rejects
/// because it does not also list them as extensions.
const CORE_EXTENSIONS: [&str; 2] =
    ["#extension GL_ARB_fragment_coord_conventions", "#extension GL_ARB_uniform_buffer_object"];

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

/// The most drawings whose end is waited for at once. More than a guest that asks for fences has commands in its queues,
/// so only one that never asks, and would have a fence kept here for each command, gets this far.
const MOST_PENDING: usize = 1024;

/// The most bytes a pixel, or a block of a compressed format, takes.
const WIDEST_PIXEL: usize = 16;

/// The largest buffer made to hold a level of a resource.
const MOST_CONTENTS: usize = 1 << 31;

/// The newest fence the renderer has reported as finished.
static FENCE_DONE: AtomicU32 = AtomicU32::new(0);

extern "C" fn write_fence(_: *mut c_void, fence: u32) {
    FENCE_DONE.store(fence, Ordering::SeqCst);
}

/// The context every other one shares its objects with, so that frames can be copied out of any of them.
static ROOT: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

/// The most OpenGL contexts all of a guest's programs may have at once, and the most one of them may. Each is a context
/// of the Mac's, whose GPU gives out only so many: a guest that made them without end took the GPU from every program
/// on the Mac, which 2,000 did not. A program of the guest's has one for itself and one for each it makes, so a desktop
/// of a hundred programs has 200 and more. Firefox makes one for each WebGL canvas, up to 300 for one site, all in one
/// program, and a GTK program one for each window and menu. A program is not told when it is refused one: it shows
/// nothing, so this is far more than any is known to need.
static MOST_CONTEXTS: AtomicUsize = AtomicUsize::new(768);
static MOST_CONTEXTS_ONE: AtomicUsize = AtomicUsize::new(512);

/// The most programs of a guest's that may use Vulkan at once. The renderer process bounds what each may make.
const MOST_VULKAN: usize = 128;

/// The OpenGL contexts there are, and which of the guest's contexts each was made for.
static CONTEXTS: Mutex<Vec<(usize, u32)>> = Mutex::new(Vec::new());

/// Which of the guest's contexts the renderer is working for. 0 is the renderer's own.
static WORKING_FOR: AtomicU32 = AtomicU32::new(0);

/// `scanout` is -1 for the context the renderer blits with. That one is its own, whoever's commands it is first needed
/// for, and it ends the process if it is refused.
extern "C" fn create_gl_context(cookie: *mut c_void, scanout: c_int, _: *const GlContextParam) -> CglObject {
    let owner = if scanout < 0 { 0 } else { WORKING_FOR.load(Ordering::SeqCst) };
    let mut contexts = CONTEXTS.lock().unwrap();
    let own = contexts.iter().filter(|(_, of)| *of == owner).count();
    if owner != 0
        && (contexts.len() >= MOST_CONTEXTS.load(Ordering::SeqCst) || own >= MOST_CONTEXTS_ONE.load(Ordering::SeqCst))
    {
        return std::ptr::null_mut();
    }
    let mut context = std::ptr::null_mut();
    // SAFETY: `cookie` is the pixel format given to `init`.
    if unsafe { CGLCreateContext(cookie, ROOT.load(Ordering::SeqCst), &mut context) } != 0 {
        return std::ptr::null_mut();
    }
    contexts.push((context as usize, owner));
    context
}

extern "C" fn destroy_gl_context(_: *mut c_void, context: CglObject) {
    CONTEXTS.lock().unwrap().retain(|&(one, _)| one != context as usize);
    // SAFETY: a context this module created.
    unsafe { CGLDestroyContext(context) };
}

/// The fence after the guest's drawing submitted last, if it may not have finished. Only the thread that runs the
/// renderer touches it.
static LATEST: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

/// Forget `sync`, which is about to be deleted.
fn forget_latest(sync: Sync) {
    let _ = LATEST.compare_exchange(sync, std::ptr::null_mut(), Ordering::SeqCst, Ordering::SeqCst);
}

extern "C" fn make_current(_: *mut c_void, _: c_int, context: CglObject) -> c_int {
    // SAFETY: as above.
    let result = unsafe { -CGLSetCurrentContext(context) };
    let latest = LATEST.load(Ordering::SeqCst);
    // The library lets go of the current context with a null one (`vrend_renderer_fini`), and there is nothing to wait
    // in then: a GL call with no current context is not allowed.
    if result == 0 && !context.is_null() && !latest.is_null() {
        // One context does not see another's unfinished work: the GPU, not we, waits for it before this one's.
        // SAFETY: a fence made by us on a context that shares with this one (every context the library is given is
        // made by `create_gl_context` in the share group of `ROOT`), and not yet deleted (`forget_latest`).
        unsafe { glWaitSync(latest, 0, u64::MAX) };
    }
    result
}

/// Fences of Vulkan contexts the renderer has reported as finished: context, timeline, fence.
static CONTEXT_FENCES: Mutex<Vec<(u32, u32, u64)>> = Mutex::new(Vec::new());

extern "C" fn write_context_fence(_: *mut c_void, context: u32, timeline: u32, fence: u64) {
    if let Ok(mut done) = CONTEXT_FENCES.lock() {
        done.push((context, timeline, fence));
    }
}

static mut CALLBACKS: Callbacks = Callbacks {
    version: 3,
    write_fence,
    create_gl_context,
    destroy_gl_context,
    make_current,
    get_drm_fd: 0,
    write_context_fence,
    get_server_fd: 0,
    get_egl_display: 0,
};

/// Forget the errors pending on the current OpenGL context.
fn clear_gl_errors() {
    // SAFETY: reads and clears the current context's error flags, which is always allowed.
    for _ in 0..16 {
        if unsafe { glGetError() } == 0 {
            break;
        }
    }
}

static RENDERER_NAME: OnceLock<String> = OnceLock::new();

/// The name the guest is told its graphics renderer has (`GL_RENDERER` of the virgl driver says `virgl (<name>)`),
/// in place of the host GPU's: "Apple M3 Max" is a Mac's, and so is Vulkan's vendor ID 0x106b, which `pci_id`
/// (`vendor:device`, hexadecimal) replaces. Set once, before the guest asks.
pub fn set_renderer_name(name: &str, pci_id: &str) {
    let _ = RENDERER_NAME.set(name.to_string());
    // Venus runs in the render server, which reads the name of the Vulkan device from here when it describes it.
    std::env::set_var("NOTVM_VENUS_DEVICE_NAME", name);
    std::env::set_var("NOTVM_VENUS_PCI_ID", pci_id);
}

/// Where `renderer` is in `struct virgl_caps_v2` (virglrenderer 1.3: `offsetof(struct virgl_caps_v2, renderer)`), a
/// 64-byte field.
const RENDERER_OFFSET: usize = 696;

/// Overwrite the renderer string of a virgl2 capability set. A set too short to hold the field is left alone.
fn rename_renderer(caps: &mut [u8], name: &str) {
    let Some(field) = caps.get_mut(RENDERER_OFFSET..RENDERER_OFFSET + 64) else { return };
    field.fill(0);
    let n = name.len().min(63);
    field[..n].copy_from_slice(&name.as_bytes()[..n]);
}

pub struct Virgl {
    f: Functions,
    /// Only in the build of the library from this repository, which can draw from mapped memory.
    set_pages: Option<SetPages>,
    /// Likewise only there.
    set_fence_fd: Option<SetFenceFd>,
    fence: u32,
    /// The guest memory list of each attached resource. The library keeps a pointer to it, so it lives here and is
    /// only dropped after the library has let go.
    attached: HashMap<u32, Vec<libc::iovec>>,
    thread_bound: PhantomData<*const ()>,
    /// Fences after drawing and copying the GPU may not have finished, oldest first.
    pending: VecDeque<Sync>,
    /// How many fences have ever been made, and how many of them are known to have been passed.
    issued: u64,
    passed: u64,
    presenter: Presenter,
    /// Whether Vulkan was asked for and started, and the contexts that speak it.
    vulkan: bool,
    venus: HashSet<u32>,
}

/// The most surfaces to keep a texture for; a screen uses four at a time.
const MOST_FRAMES: usize = 8;

/// A context of our own, in the same share group as the renderer's, for copying frames into IOSurfaces without
/// disturbing the state the renderer keeps.
struct Presenter {
    context: CglObject,
    read: u32,
    draw: u32,
    /// A texture for each surface frames have gone into, by the surface's serial number, and the size of it. A
    /// texture keeps its surface alive, so the ones for a size no longer in use are dropped.
    textures: HashMap<u64, (u32, (c_int, c_int))>,
}

impl Virgl {
    /// Load and start the renderer on the calling thread. `None` if it is not installed or cannot start.
    pub fn new() -> Option<Virgl> {
        static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        // SAFETY: loading a library and creating a GL context; the library keeps global state, so only once.
        unsafe {
            // Vulkan needs a renderer built with our patches, and somewhere for it to send GPU memory.
            let vulkan = std::env::var_os("NOTVM_MEMORY_PORT").is_some();
            // The environment picks the library only for a checkout: an app loads the one it carries.
            let lib = match std::env::var("NOTVM_VIRGL_LIBRARY") {
                Ok(path) if crate::dylib::override_allowed() => crate::dylib::open(&path, &path),
                _ => crate::dylib::open(LIBRARY.0, LIBRARY.1),
            };
            if lib.is_null() || STARTED.swap(true, Ordering::SeqCst) {
                return None;
            }
            let f = Functions::load(lib)?;
            crate::renderer_crash::watch_this_thread();
            let set_log = libc::dlsym(lib, c"virgl_set_log_callback".as_ptr());
            if !set_log.is_null() {
                type SetLog =
                    unsafe extern "C" fn(extern "C" fn(c_int, *const c_char, *mut c_void), *mut c_void, *mut c_void);
                std::mem::transmute::<*mut c_void, SetLog>(set_log)(log, std::ptr::null_mut(), std::ptr::null_mut());
            }
            let set_pages = libc::dlsym(lib, c"virgl_renderer_resource_set_pages".as_ptr());
            let set_pages = (!set_pages.is_null()).then(|| std::mem::transmute::<*mut c_void, SetPages>(set_pages));
            let set_fence_fd = libc::dlsym(lib, c"virgl_renderer_set_fence_fd".as_ptr());
            let set_fence_fd =
                (!set_fence_fd.is_null()).then(|| std::mem::transmute::<*mut c_void, SetFenceFd>(set_fence_fd));
            // virglrenderer calls OpenGL through libepoxy's function pointers, so one of them can be replaced.
            let hook = libc::dlsym(lib, c"epoxy_glShaderSource".as_ptr()) as *mut usize;
            if !hook.is_null() {
                hook.write(shader_source as *const () as usize);
            }
            let (mut format, mut context, mut count) = (std::ptr::null_mut(), std::ptr::null_mut(), 0);
            if CGLChoosePixelFormat(PIXEL_FORMAT.as_ptr(), &mut format, &mut count) != 0
                || CGLCreateContext(format, std::ptr::null_mut(), &mut context) != 0
                || CGLSetCurrentContext(context) != 0
                || {
                    ROOT.store(context, Ordering::SeqCst);
                    false
                }
                || (f.init)(
                    format,
                    if vulkan { USE_VENUS | USE_RENDER_SERVER } else { 0 },
                    std::ptr::addr_of_mut!(CALLBACKS),
                ) != 0
            {
                return None;
            }
            let mut presenter = std::ptr::null_mut();
            if CGLCreateContext(format, context, &mut presenter) != 0 {
                return None;
            }
            let presenter = Presenter { context: presenter, read: 0, draw: 0, textures: HashMap::new() };
            let pending = VecDeque::new();
            let attached = HashMap::new();
            let thread_bound = PhantomData;
            let venus = HashSet::new();
            let mut gl = Virgl {
                f,
                set_pages,
                set_fence_fd,
                fence: 0,
                attached,
                thread_bound,
                pending,
                issued: 0,
                passed: 0,
                presenter,
                vulkan,
                venus,
            };
            gl.vulkan = vulkan && !gl.caps(CAPSET_VENUS).1.is_empty();
            if gl.vulkan {
                crate::renderer_crash::watch_server();
            }
            Some(gl)
        }
    }

    pub fn reset(&mut self) {
        self.wait();
        // SAFETY (here and below): called on the renderer's thread with arguments it validates.
        unsafe { (self.f.reset)() }
        clear_gl_errors();
        self.attached.clear();
        self.venus.clear();
    }

    /// Version and contents of capability set `set` (1 = virgl, 2 = virgl2). The renderer's name in set 2 is the one
    /// given to [`set_renderer_name`], if any, not the Mac's.
    pub fn caps(&mut self, set: u32) -> (u32, Vec<u8>) {
        let (mut version, mut size) = (0, 0);
        unsafe { (self.f.get_cap_set)(set, &mut version, &mut size) };
        let mut data = vec![0u8; size as usize];
        if size > 0 {
            unsafe { (self.f.fill_caps)(set, version, data.as_mut_ptr() as *mut c_void) };
        }
        clear_gl_errors();
        if set == 2 {
            if let Some(name) = RENDERER_NAME.get() {
                rename_renderer(&mut data, name);
            }
        }
        (version, data)
    }

    /// Whether guests can be offered Vulkan.
    pub fn has_vulkan(&self) -> bool {
        self.vulkan
    }

    pub fn is_vulkan(&self, context: u32) -> bool {
        self.venus.contains(&context)
    }

    pub fn vulkan_context_create(&mut self, id: u32, name: &[u8]) -> bool {
        // SAFETY: a name of the length given.
        let ok = self.vulkan
            && self.venus.len() < MOST_VULKAN
            && unsafe {
                (self.f.context_create_with_flags)(id, CAPSET_VENUS, name.len() as u32, name.as_ptr().cast()) == 0
            };
        if ok {
            self.venus.insert(id);
        }
        ok
    }

    /// Ask to be told, through `finished_fences`, when a Vulkan context's timeline reaches this point.
    pub fn context_fence(&mut self, context: u32, timeline: u32, fence: u64) -> bool {
        unsafe { (self.f.context_create_fence)(context, 0, timeline, fence) == 0 }
    }

    /// Have the renderer process write to `fd` whenever a fence of a Vulkan context made from now on is passed. False
    /// if this library cannot, or there is no Vulkan.
    ///
    /// # Safety
    /// `fd` must stay open as long as contexts are made.
    pub unsafe fn tell_of_fences(&mut self, fd: c_int) -> bool {
        let Some(set) = self.set_fence_fd.filter(|_| self.vulkan) else { return false };
        // SAFETY: a number is kept, and a copy of the descriptor sent along with each new context.
        unsafe { set(fd) };
        true
    }

    /// The context fences that have been passed since the last call.
    pub fn finished_fences(&mut self) -> Vec<(u32, u32, u64)> {
        unsafe { (self.f.poll)() };
        CONTEXT_FENCES.lock().map_or_else(|_| Vec::new(), |mut done| std::mem::take(&mut *done))
    }

    /// Make a blob resource: memory the guest can reach directly.
    ///
    /// # Safety
    /// As `attach`, for `iov`.
    pub unsafe fn blob_create(&mut self, mut args: BlobArgs, iov: Vec<libc::iovec>) -> bool {
        args.iov = if iov.is_empty() { std::ptr::null() } else { iov.as_ptr() };
        args.count = iov.len() as u32;
        // SAFETY: the entries outlive the resource: the vector's buffer is kept in `attached`.
        let ok = unsafe { (self.f.resource_create_blob)(&args) == 0 };
        if ok && !iov.is_empty() {
            self.attached.insert(args.handle, iov);
        }
        ok
    }

    /// How the guest should cache a blob's memory.
    pub fn map_info(&mut self, id: u32) -> Option<u32> {
        let mut info = 0;
        (unsafe { (self.f.resource_get_map_info)(id, &mut info) } == 0).then_some(info)
    }

    /// Let pictures in blob `id` be drawn from `memory`, which is where its contents are. An OpenGL program in the
    /// guest, the desktop's compositor above all, can then show what a Vulkan one drew without a copy in the guest.
    pub fn set_pages(&mut self, id: u32, memory: &Arc<SharedMemory>) {
        let Some(set_pages) = self.set_pages else { return };
        let held = Arc::into_raw(memory.clone());
        // SAFETY: the pages live as long as the reference handed over with them.
        let failed = unsafe {
            let pages = memory.pointer().cast_const().cast();
            set_pages(id, pages, memory.size() as u64, release_pages, held.cast_mut().cast()) != 0
        };
        if failed {
            release_pages(held.cast_mut().cast());
        }
    }

    /// The shared memory file behind a blob, if it has one.
    pub fn blob_file(&mut self, id: u32) -> Option<std::fs::File> {
        const SHARED_MEMORY: u32 = 3;
        let (mut kind, mut fd) = (0, -1);
        // SAFETY: the library fills both; the descriptor it returns is ours.
        unsafe {
            if (self.f.resource_export_blob)(id, &mut kind, &mut fd) != 0 || fd < 0 {
                return None;
            }
            let file = <std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fd);
            (kind == SHARED_MEMORY).then_some(file)
        }
    }

    pub fn context_create(&mut self, id: u32, name: &[u8]) -> bool {
        // Apple's OpenGL raises errors the renderer's own setup does not look for. The library blames a context's
        // first commands for whatever it finds pending, and then refuses all of them (the guest's drawing is gone for
        // good). What the renderer's own calls left pending is gone from the context it uses before the new one
        // starts, and what making the new one raised is pending in the new one, which is current when this returns.
        clear_gl_errors();
        // SAFETY: a name of the length given.
        WORKING_FOR.store(id, Ordering::SeqCst);
        let made = unsafe { (self.f.context_create)(id, name.len() as u32, name.as_ptr() as *const c_char) == 0 };
        WORKING_FOR.store(0, Ordering::SeqCst);
        clear_gl_errors();
        // Making a context leaves it current without the library noting that: it goes on believing the one used last
        // is, and that one's next commands would run in the new one. There the first drawing finds nothing to draw
        // into, and the error ends the context for good: the guest's screen never changes again. Going to the
        // library's own context makes the next one that is asked for be switched to.
        // SAFETY: on the renderer's thread, between commands.
        unsafe { (self.f.force_ctx_0)() };
        made
    }

    pub fn context_destroy(&mut self, id: u32) {
        self.wait();
        self.venus.remove(&id);
        unsafe { (self.f.context_destroy)(id) }
    }

    pub fn submit(&mut self, context: u32, commands: &mut [u32]) -> bool {
        let n = commands.len() as c_int;
        // Vulkan is drawn by the renderer process; there is no GL work of ours to mark.
        if self.venus.contains(&context) {
            return unsafe { (self.f.submit_cmd)(commands.as_mut_ptr() as *mut c_void, context as c_int, n) == 0 };
        }
        // One context does not see another's unfinished work: `make_current` has the GPU wait for it.
        // What an earlier call of ours left pending (resource creation, transfers, copies) is not the guest's doing.
        clear_gl_errors();
        WORKING_FOR.store(context, Ordering::SeqCst);
        unsafe {
            let ok = (self.f.submit_cmd)(commands.as_mut_ptr() as *mut c_void, context as c_int, n) == 0;
            WORKING_FOR.store(0, Ordering::SeqCst);
            // The guest's context is still current. Mark the end of this drawing instead of waiting for it: only
            // those who need to see it do.
            let sync = glFenceSync(GL_SYNC_GPU_COMMANDS_COMPLETE, 0);
            self.pending.push_back(sync);
            LATEST.store(sync, Ordering::SeqCst);
            self.issued += 1;
            glFlush();
            if self.pending.len() > MOST_PENDING {
                self.forget_oldest();
            }
            ok
        }
    }

    /// Wait for the oldest drawing, two seconds at the most, and stop keeping its fence.
    fn forget_oldest(&mut self) {
        let Some(sync) = self.pending.pop_front() else { return };
        self.passed += 1;
        // SAFETY: a fence made and flushed by us.
        unsafe {
            glClientWaitSync(sync, 0, 2_000_000_000);
            forget_latest(sync);
            glDeleteSync(sync);
        }
    }

    pub fn resource_create(&mut self, mut args: ResourceArgs) -> bool {
        clear_gl_errors();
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
        self.wait();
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
        self.wait();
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

    /// Whether any context speaks Vulkan.
    pub fn vulkan_in_use(&self) -> bool {
        !self.venus.is_empty()
    }

    /// The contents of one layer of a level of a resource, in the renderer's own tight layout. `size` is the
    /// level's width, height and number of layers. `None` if it cannot be read.
    pub fn read_layer(&mut self, id: u32, level: u32, layer: u32, size: (u32, u32, u32)) -> Option<Vec<u8>> {
        // The library takes what the format needs, which for no format is more than this; some formats it can only
        // read a whole level of at once.
        let bytes = (size.0 as usize).checked_mul(size.1 as usize)?.checked_mul(size.2 as usize * WIDEST_PIXEL)?;
        if bytes > MOST_CONTENTS {
            return None;
        }
        let mut buffer = vec![0; bytes];
        let mut iov = libc::iovec { iov_base: buffer.as_mut_ptr() as *mut c_void, iov_len: bytes };
        let mut area = Box3 { x: 0, y: 0, z: layer, width: size.0, height: size.1, depth: 1 };
        self.wait();
        // SAFETY: one buffer of the length given, which the library checks the transfer against.
        let done = unsafe {
            (self.f.force_ctx_0)();
            (self.f.transfer_read_iov)(id, 0, level, 0, 0, &mut area, 0, &mut iov, 1) == 0
        };
        done.then_some(buffer)
    }

    /// Put back what `read_layer` returned, of which trailing zeros may have been left off.
    pub fn write_layer(&mut self, id: u32, level: u32, layer: u32, size: (u32, u32, u32), contents: &[u8]) -> bool {
        let bytes = (size.0 as usize).saturating_mul(size.1 as usize).saturating_mul(size.2 as usize * WIDEST_PIXEL);
        if bytes > MOST_CONTENTS || contents.len() > bytes {
            return false;
        }
        let mut buffer = contents.to_vec();
        buffer.resize(bytes, 0);
        let mut iov = libc::iovec { iov_base: buffer.as_mut_ptr() as *mut c_void, iov_len: bytes };
        let mut area = Box3 { x: 0, y: 0, z: layer, width: size.0, height: size.1, depth: 1 };
        self.wait();
        // SAFETY: as above.
        unsafe {
            (self.f.force_ctx_0)();
            (self.f.transfer_write_iov)(id, 0, level as c_int, 0, 0, &mut area, 0, &mut iov, 1) == 0
        }
    }

    /// A mark after everything submitted and copied so far, for `reached`.
    pub fn mark(&self) -> u64 {
        self.issued
    }

    /// Whether the GPU has finished everything up to `mark`. Does not wait.
    pub fn reached(&mut self, mark: u64) -> bool {
        while self.passed < mark {
            let Some(&sync) = self.pending.front() else { break };
            // SAFETY: a fence made and flushed by us.
            unsafe {
                if glClientWaitSync(sync, 0, 0) == GL_TIMEOUT_EXPIRED {
                    return false;
                }
                forget_latest(sync);
                glDeleteSync(sync);
            }
            self.pending.pop_front();
            self.passed += 1;
        }
        true
    }

    /// Wait for up to `limit` for the oldest drawing that has not finished, and return as soon as it has. Returns at
    /// once if there is none. Unlike sleeping and looking again, the thread wakes when the GPU does.
    pub fn wait_for_gpu(&mut self, limit: Duration) {
        let Some(&sync) = self.pending.front() else { return };
        // SAFETY: a fence made and flushed by us.
        unsafe { glClientWaitSync(sync, 0, limit.as_nanos() as u64) };
    }

    /// Wait for the drawing that has been submitted.
    fn wait(&mut self) {
        self.passed = self.issued;
        for sync in self.pending.drain(..) {
            // SAFETY: a fence made in `submit`, flushed there. Two seconds at the most.
            unsafe {
                glClientWaitSync(sync, 0, 2_000_000_000);
                forget_latest(sync);
                glDeleteSync(sync);
            }
        }
    }

    /// Copy the part of `resource` that starts at (`x`, `y`) and is as large as `surface` into it, on the GPU. The
    /// surface is complete once the `mark` made after this has been reached.
    pub fn present(&mut self, resource: u32, x: u32, y: u32, surface: &Surface) -> bool {
        let mut info = ResourceInfo::default();
        // SAFETY: the library fills the structure, whose layout is its own.
        if unsafe { (self.f.resource_get_info)(resource as c_int, &mut info) } != 0 || info.tex_id == 0 {
            return false;
        }
        let (width, height) = (surface.width as c_int, surface.height as c_int);
        let (x, y) = (x as c_int, y as c_int);
        let p = &mut self.presenter;
        // SAFETY: only our context's own state is touched, and the renderer's context is made current again.
        unsafe {
            let theirs = CGLGetCurrentContext();
            if CGLSetCurrentContext(p.context) != 0 {
                return false;
            }
            if p.read == 0 {
                glGenFramebuffers(1, &mut p.read);
                glGenFramebuffers(1, &mut p.draw);
            }
            // The GPU, not we, waits for the drawing to reach this context.
            self.pending.iter().for_each(|&sync| glWaitSync(sync, 0, u64::MAX));
            // Surfaces of another size are from before the screen changed, and will not come again. The count is a
            // bound for surfaces replaced at the same size.
            let full = p.textures.len() >= MOST_FRAMES && !p.textures.contains_key(&surface.serial());
            p.textures.retain(|_, &mut (texture, size)| {
                let keep = size == (width, height) && !full;
                if !keep {
                    glDeleteTextures(1, &texture);
                }
                keep
            });
            let (texture, _) = *p.textures.entry(surface.serial()).or_insert_with(|| {
                let mut texture = 0;
                glGenTextures(1, &mut texture);
                glBindTexture(GL_TEXTURE_RECTANGLE, texture);
                CGLTexImageIOSurface2D(
                    p.context,
                    GL_TEXTURE_RECTANGLE,
                    GL_RGBA,
                    width,
                    height,
                    GL_BGRA,
                    GL_UNSIGNED_INT_8_8_8_8_REV,
                    surface.raw(),
                    0,
                );
                (texture, (width, height))
            });
            glBindFramebuffer(GL_READ_FRAMEBUFFER, p.read);
            glFramebufferTexture2D(GL_READ_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, info.tex_id, 0);
            glBindFramebuffer(GL_DRAW_FRAMEBUFFER, p.draw);
            glFramebufferTexture2D(GL_DRAW_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_RECTANGLE, texture, 0);
            // A resource whose first row is the top of the picture is kept with that row last in the texture.
            let (first, last) = if info.flags & Y_0_TOP != 0 {
                (info.height as c_int - y, info.height as c_int - y - height)
            } else {
                (y, y + height)
            };
            glBlitFramebuffer(x, first, x + width, last, 0, 0, width, height, GL_COLOR_BUFFER_BIT, GL_NEAREST);
            // The picture is opaque whatever the guest left in the fourth channel.
            glColorMask(0, 0, 0, 1);
            glClearColor(0.0, 0.0, 0.0, 1.0);
            glClear(GL_COLOR_BUFFER_BIT);
            glColorMask(1, 1, 1, 1);
            self.pending.push_back(glFenceSync(GL_SYNC_GPU_COMMANDS_COMPLETE, 0));
            self.issued += 1;
            glFlush();
            CGLSetCurrentContext(theirs);
        }
        true
    }

    /// Wait until everything submitted so far has been carried out by the GPU.
    pub fn finish(&mut self) {
        self.wait();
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
    #[test]
    fn the_renderer_name_replaces_the_hosts_in_a_virgl2_capability_set() {
        let mut caps = vec![0xAAu8; 1408];
        caps[RENDERER_OFFSET..RENDERER_OFFSET + 12].copy_from_slice(b"Apple M3 Max");
        caps[RENDERER_OFFSET + 12..RENDERER_OFFSET + 64].fill(0);
        rename_renderer(&mut caps, "Adreno X1-85");
        assert_eq!(&caps[RENDERER_OFFSET..RENDERER_OFFSET + 13], b"Adreno X1-85\0");
        assert_eq!(caps[RENDERER_OFFSET - 1], 0xAA);
        assert_eq!(caps[RENDERER_OFFSET + 64], 0xAA);
        rename_renderer(&mut caps[..100], "x"); // too short: nothing happens, nothing panics
    }

    use super::*;

    // It opens contexts on the Mac's GPU, so nobody is to run it by accident with all the others.
    #[test]
    #[ignore = "uses the GPU: run it by name, with --ignored"]
    fn a_resource_can_be_released_while_memory_is_attached() {
        // Skipped where virglrenderer or a GPU is not available.
        let Some(mut gl) = Virgl::new() else { return };

        // Apple's OpenGL raises errors in calls of ours and the renderer's that nobody looks at (a copy, the
        // capability sets). The library would blame the next command a context gets for whatever is pending and
        // then refuse every command of that context for good, which left the guest's screen black.
        assert!(gl.context_create(1, b"test"));

        // The commands after a new context is made go to their own context. The library makes the new one current
        // without noting it, so a submit of the context used last would otherwise draw in the new one, and the
        // first drawing to hit the wrong framebuffer is an error that ends that context for good.
        assert!(gl.submit(1, &mut [0]));
        // SAFETY: only reads which context is current.
        let own = unsafe { CGLGetCurrentContext() };
        assert!(gl.context_create(2, b"newer"));
        assert!(gl.submit(1, &mut [0]));
        // SAFETY: as above.
        assert_eq!(unsafe { CGLGetCurrentContext() }, own, "commands of one context ran in another's");
        gl.context_destroy(2);
        // SAFETY: an invalid target, which only sets the error flag.
        unsafe { glBindTexture(0xffff, 0) };
        // A command buffer of one NOP (command 0, no arguments).
        assert!(gl.submit(1, &mut [0]), "an error pending from before was blamed on the guest's command");
        // SAFETY: as above.
        unsafe { glBindTexture(0xffff, 0) };
        assert!(gl.resource_create(ResourceArgs {
            handle: 9,
            target: 0,
            bind: 1 << 4,
            width: 64,
            height: 1,
            depth: 1,
            array_size: 1,
            ..ResourceArgs::default()
        }));
        assert!(gl.submit(1, &mut [0]), "an error pending from a resource was blamed on the guest's command");
        gl.resource_unref(9);
        gl.context_destroy(1);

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

        // A frame reaches a surface with its rows in the order of the guest's memory, whichever way up the
        // resource says it is.
        let mut guest: Vec<u32> = (0..64 * 32).map(|i| 0x0010_0000 | (i / 64) << 8 | (i % 64)).collect();
        for (handle, flags) in [(2, 1), (3, 0)] {
            let target = ResourceArgs {
                handle,
                target: 2,
                format: 1,
                bind: 2,
                width: 64,
                height: 32,
                depth: 1,
                array_size: 1,
                flags,
                ..ResourceArgs::default()
            };
            assert!(gl.resource_create(target));
            let iov = vec![libc::iovec { iov_base: guest.as_mut_ptr() as *mut c_void, iov_len: guest.len() * 4 }];
            // SAFETY: `guest` outlives the resource.
            assert!(unsafe { gl.attach(handle, iov) });
            let area = Box3 { x: 0, y: 0, z: 0, width: 64, height: 32, depth: 1 };
            let all = Transfer { resource: handle, context: 0, level: 0, stride: 0, layer_stride: 0, area, offset: 0 };
            assert!(gl.upload(all));
            let surface = Surface::new(48, 16).unwrap();
            assert!(gl.present(handle, 8, 4, &surface));
            let copied = gl.mark();
            gl.finish();
            assert!(gl.reached(copied));
            let mut shown = vec![0; 48 * 16];
            surface.read_into(&mut shown);
            let wanted: Vec<u32> = (4..20).flat_map(|y| (8..56).map(move |x| 0x0010_0000 | y << 8 | x)).collect();
            assert_eq!(shown, wanted, "resource flags {flags}");
            gl.resource_unref(handle);
        }

        // The fences of a guest that never asks whether its drawing is done do not pile up.
        assert!(gl.context_create(5, b"unfenced"));
        for _ in 0..MOST_PENDING + 200 {
            assert!(gl.submit(5, &mut [0]));
        }
        assert_eq!(gl.pending.len(), MOST_PENDING);
        let mark = gl.mark();
        gl.finish();
        assert!(gl.reached(mark));
        gl.context_destroy(5);

        // What only our own build of the renderer refuses; another may crash.
        if std::env::var_os("NOTVM_VIRGL_LIBRARY").is_some() {
            draws_with_an_attribute_outside_its_buffer(&mut gl);
            contexts_are_bounded(&mut gl);
            a_blit_works_when_a_guest_has_all_its_contexts(&mut gl);
            a_refused_context_leaves_the_others_alone(&mut gl);
            every_context_is_given_back(&mut gl);
        }

        // Frames made after others were freed, as when the screen changes size, get the picture too. One of them
        // may well be where an old one was.
        let target = ResourceArgs {
            handle: 4,
            target: 2,
            format: 1,
            bind: 2,
            width: 64,
            height: 32,
            depth: 1,
            array_size: 1,
            flags: 1,
            ..ResourceArgs::default()
        };
        assert!(gl.resource_create(target));
        let iov = vec![libc::iovec { iov_base: guest.as_mut_ptr() as *mut c_void, iov_len: guest.len() * 4 }];
        // SAFETY: `guest` outlives the resource.
        assert!(unsafe { gl.attach(4, iov) });
        let area = Box3 { x: 0, y: 0, z: 0, width: 64, height: 32, depth: 1 };
        assert!(gl.upload(Transfer { resource: 4, context: 0, level: 0, stride: 0, layer_stride: 0, area, offset: 0 }));
        let mut black = 0;
        for turn in 0..200 {
            let (width, height) = if turn % 2 == 0 { (48, 16) } else { (32, 24) };
            let surface = Surface::new(width, height).unwrap();
            assert!(gl.present(4, 0, 0, &surface));
            gl.finish();
            let mut shown = vec![0; width * height];
            surface.read_into(&mut shown);
            let last = shown[width * height - 1];
            black += usize::from(last != (0x0010_0000 | (height as u32 - 1) << 8 | (width as u32 - 1)));
        }
        gl.resource_unref(4);
        assert_eq!(black, 0, "frames that did not get the picture");
    }

    /// The command that makes shader `handle` of `kind` (0 vertex, 1 fragment) from its text.
    fn shader(handle: u32, kind: u32, text: &str) -> Vec<u32> {
        let mut bytes = text.as_bytes().to_vec();
        bytes.resize((bytes.len() + 1).next_multiple_of(4), 0);
        let words = bytes.chunks(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]));
        let mut command = vec![1 | 4 << 8 | (5 + bytes.len() as u32 / 4) << 16, handle, kind, text.len() as u32 + 1];
        command.extend([300, 0]);
        command.extend(words);
        command
    }

    /// Every OpenGL context the guest makes is one of the Mac's, which has only so many for all its programs.
    fn contexts_are_bounded(gl: &mut Virgl) {
        const CREATE_SUB_CTX: u32 = 29 | 1 << 16;
        let there = || CONTEXTS.lock().unwrap().len();
        let before = there();
        let usual = (MOST_CONTEXTS.swap(before + 5, Ordering::SeqCst), MOST_CONTEXTS_ONE.swap(3, Ordering::SeqCst));
        // One program: its own, two more, and no fourth.
        assert!(gl.context_create(30, b"many"));
        assert!(gl.submit(30, &mut [CREATE_SUB_CTX, 1, CREATE_SUB_CTX, 2]));
        assert!(!gl.submit(30, &mut [CREATE_SUB_CTX, 3]));
        assert_eq!(there(), before + 3);
        // All of them: two more programs, and no third.
        assert!(gl.context_create(31, b"a") && gl.context_create(32, b"b"));
        assert!(!gl.context_create(33, b"c"));
        assert!(!gl.submit(31, &mut [CREATE_SUB_CTX, 1]));
        assert_eq!(there(), before + 5);
        // What is given back can be had again, and the others were not disturbed.
        assert!(gl.submit(32, &mut [0]));
        gl.context_destroy(30);
        assert!(gl.context_create(33, b"c"));
        assert!(gl.submit(33, &mut [CREATE_SUB_CTX, 1]));
        (31..34).for_each(|id| gl.context_destroy(id));
        assert_eq!(there(), before);
        MOST_CONTEXTS.store(usual.0, Ordering::SeqCst);
        MOST_CONTEXTS_ONE.store(usual.1, Ordering::SeqCst);
    }

    /// One that is not counted out again when its program ends would leave a guest without 3D after a day of use. Every
    /// way out is taken many times more often than the bound has room for, with no more than six contexts at once.
    fn every_context_is_given_back(gl: &mut Virgl) {
        const CREATE_SUB_CTX: u32 = 29 | 1 << 16;
        const DESTROY_SUB_CTX: u32 = 30 | 1 << 16;
        gl.reset();
        let there = || CONTEXTS.lock().unwrap().len();
        let before = there();
        let usual = (MOST_CONTEXTS.swap(before + 6, Ordering::SeqCst), MOST_CONTEXTS_ONE.swap(4, Ordering::SeqCst));
        for round in 0..100 {
            // A program that ends, or crashes, with contexts of its own.
            assert!(gl.context_create(60, b"ends"), "round {round}");
            assert!(gl.submit(60, &mut [CREATE_SUB_CTX, 1, CREATE_SUB_CTX, 2, CREATE_SUB_CTX, 3]));
            // One asked for again is the one there is.
            assert!(gl.submit(60, &mut [CREATE_SUB_CTX, 3]) && gl.context_create(60, b"again"));
            assert_eq!(there(), before + 4);
            // One given back twice, one that never was, the program's first, which stays, and another program's.
            assert!(gl.context_create(61, b"other") && gl.submit(61, &mut [CREATE_SUB_CTX, 9]));
            assert!(gl.submit(60, &mut [DESTROY_SUB_CTX, 2, DESTROY_SUB_CTX, 2, DESTROY_SUB_CTX, 77]));
            assert!(gl.submit(60, &mut [DESTROY_SUB_CTX, 0, DESTROY_SUB_CTX, 9]));
            assert_eq!(there(), before + 5);
            // A program over its bound, and one the renderer gave up on after a command that makes no sense.
            assert!(gl.submit(60, &mut [CREATE_SUB_CTX, 2]) && !gl.submit(60, &mut [CREATE_SUB_CTX, 4]));
            assert!(!gl.context_create(62, b"no room"));
            assert!(!gl.submit(60, &mut [28]));
            gl.context_destroy(60);
            gl.context_destroy(60);
            gl.context_destroy(62);
            assert_eq!(there(), before + 2);
            // The guest starts again, or loads its driver again, with programs running.
            if round % 2 == 0 {
                gl.reset();
            } else {
                gl.context_destroy(61);
            }
            assert_eq!(there(), before, "round {round}");
        }
        MOST_CONTEXTS.store(usual.0, Ordering::SeqCst);
        MOST_CONTEXTS_ONE.store(usual.1, Ordering::SeqCst);
        // And with the bounds a guest has.
        for _ in 0..1000 {
            assert!(gl.context_create(63, b"day") && gl.submit(63, &mut [CREATE_SUB_CTX, 1]));
            gl.context_destroy(63);
        }
        assert_eq!(there(), before);
    }

    /// The guest is not told that a context was refused, and goes on sending commands for it.
    fn a_refused_context_leaves_the_others_alone(gl: &mut Virgl) {
        const CREATE_SUB_CTX: u32 = 29 | 1 << 16;
        const SET_SUB_CTX: u32 = 28 | 1 << 16;
        let usual = MOST_CONTEXTS_ONE.swap(2, Ordering::SeqCst);
        let size = (8, 8, 1);
        let picture = ResourceArgs { target: 2, format: 1, bind: 2, width: 8, height: 8, ..ResourceArgs::default() };
        assert!(gl.resource_create(ResourceArgs { handle: 50, depth: 1, array_size: 1, ..picture }));
        assert!(gl.context_create(50, b"refused"));
        gl.context_attach(50, 50);
        // A program's own context draws into the picture, black.
        let clear = |red: f32| [7 | 8 << 16, 4, red.to_bits(), 0, 0, 0, 0, 0, 0];
        let into = [1 | 8 << 8 | 5 << 16, 4, 50, 1, 0, 0, 5 | 3 << 16, 1, 0, 4];
        assert!(gl.submit(50, &mut [&[CREATE_SUB_CTX, 1, SET_SUB_CTX, 1][..], &into, &clear(0.0)].concat()));
        let black = gl.read_layer(50, 0, 0, size).unwrap();
        // Another of its contexts is refused, and what that one clears is not the picture of the first.
        assert!(!gl.submit(50, &mut [&[CREATE_SUB_CTX, 2, SET_SUB_CTX, 2][..], &clear(1.0)].concat()));
        assert!(!gl.submit(50, &mut [&[SET_SUB_CTX, 2][..], &clear(1.0)].concat()));
        assert!(gl.read_layer(50, 0, 0, size).unwrap() == black);
        // The first goes on as before.
        assert!(gl.submit(50, &mut [&[SET_SUB_CTX, 1][..], &clear(1.0)].concat()));
        assert!(gl.read_layer(50, 0, 0, size).unwrap() != black);
        gl.context_destroy(50);
        gl.resource_unref(50);
        MOST_CONTEXTS_ONE.store(usual, Ordering::SeqCst);
    }

    /// The renderer draws the copies OpenGL has no call for in a context of its own, made for the first of them. It ends
    /// the process when it does not get one.
    fn a_blit_works_when_a_guest_has_all_its_contexts(gl: &mut Virgl) {
        const CREATE_SUB_CTX: u32 = 29 | 1 << 16;
        gl.reset();
        let there = || CONTEXTS.lock().unwrap().len();
        let before = there();
        let usual = (MOST_CONTEXTS.swap(before + 2, Ordering::SeqCst), MOST_CONTEXTS_ONE.swap(2, Ordering::SeqCst));
        assert!(gl.context_create(40, b"full"));
        assert!(gl.submit(40, &mut [CREATE_SUB_CTX, 1]));
        let volume = ResourceArgs { target: 3, format: 1, bind: 10, width: 8, height: 8, ..ResourceArgs::default() };
        for handle in [40, 41] {
            assert!(gl.resource_create(ResourceArgs { handle, depth: 4, array_size: 1, ..volume }));
            gl.context_attach(40, handle);
        }
        // Four layers into two.
        let mut blit = [16 | 21 << 16, 0xf, 0, 0, 40, 0, 1, 0, 0, 0, 8, 8, 2, 41, 0, 1, 0, 0, 0, 8, 8, 4];
        assert!(gl.submit(40, &mut blit));
        assert_eq!(there(), before + 3);
        // It is not the program's: another with the same number can have as many as any.
        gl.context_destroy(40);
        assert_eq!(there(), before + 1);
        MOST_CONTEXTS.store(before + 3, Ordering::SeqCst);
        assert!(gl.context_create(40, b"next"));
        assert!(gl.submit(40, &mut [CREATE_SUB_CTX, 1]));
        gl.context_destroy(40);
        [40, 41].iter().for_each(|&handle| gl.resource_unref(handle));
        MOST_CONTEXTS.store(usual.0, Ordering::SeqCst);
        MOST_CONTEXTS_ONE.store(usual.1, Ordering::SeqCst);
    }

    /// An attribute without a stride is read by the renderer itself, which crashed when the guest's buffer ended
    /// before it.
    fn draws_with_an_attribute_outside_its_buffer(gl: &mut Virgl) {
        const FLOATS: u32 = 31;
        const INTEGERS: u32 = 229;
        for (context, format) in [(20, FLOATS), (21, INTEGERS)] {
            assert!(gl.context_create(context, b"strideless"));
            let args = ResourceArgs { height: 1, depth: 1, array_size: 1, ..ResourceArgs::default() };
            assert!(gl.resource_create(ResourceArgs {
                handle: 20,
                target: 2,
                format: 1,
                bind: 2,
                width: 64,
                height: 64,
                ..args
            }));
            assert!(gl.resource_create(ResourceArgs { handle: 21, format: 64, bind: 16, width: 64, ..args }));
            gl.context_attach(context, 20);
            gl.context_attach(context, 21);
            let bits = |v: f32| v.to_bits();
            let mut setup = [
                shader(1, 0, "VERT\nDCL IN[0]\nDCL OUT[0], POSITION\n  0: MOV OUT[0], IN[0]\n  1: END\n"),
                shader(
                    2,
                    1,
                    "FRAG\nDCL OUT[0], COLOR\nIMM[0] FLT32 { 1.0, 1.0, 1.0, 1.0}\n  0: MOV OUT[0], IMM[0]\n  1: END\n",
                ),
                vec![31 | 2 << 16, 1, 0, 31 | 2 << 16, 2, 1],
                // One attribute, from the start of a vertex of buffer 0.
                vec![1 | 5 << 8 | 5 << 16, 3, 0, 0, 0, format, 2 | 5 << 8 | 1 << 16, 3],
                // The picture to draw into.
                vec![1 | 8 << 8 | 5 << 16, 4, 20, 1, 0, 0, 5 | 3 << 16, 1, 0, 4],
                // A stride of 0, and an offset past the 64 bytes the buffer has.
                vec![6 | 3 << 16, 0, 4096, 21],
                vec![4 | 7 << 16, 0, bits(32.0), bits(32.0), bits(0.5), bits(32.0), bits(32.0), bits(0.5)],
            ]
            .concat();
            assert!(gl.submit(context, &mut setup));
            // Whether the context lives on is OpenGL's affair; this process does.
            gl.submit(context, &mut [8 | 12 << 16, 0, 3, 4, 0, 1, 0, 0, 0, 0, 0, 3, 0]);
            gl.finish();
            gl.context_destroy(context);
            gl.resource_unref(20);
            gl.resource_unref(21);
        }
    }

    #[test]
    fn shaders_are_adjusted_for_apple() {
        let shader = "#version 130\n#extension GL_ARB_fragment_coord_conventions : require\n#extension GL_ARB_other : require\nvoid main(){}\n";
        assert_eq!(for_apple(shader), "#version 140\n#extension GL_ARB_other : require\nvoid main(){}\n");
        assert_eq!(for_apple("#version 410\n"), "#version 410\n");
        // Uniform blocks are core from GLSL 1.40, which is where a 1.30 shader is moved to.
        let blocks = "#version 130\n#extension GL_ARB_uniform_buffer_object : require\nvoid main(){}\n";
        assert_eq!(for_apple(blocks), "#version 140\nvoid main(){}\n");
    }
}
