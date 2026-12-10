//! Showing pictures through Core Animation: the pixels go into an IOSurface that becomes the contents of the
//! window's layer, so the window server scales it on the GPU. Scaling and converting on the CPU took longer than a
//! frame lasts once the window filled a Retina display.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use std::ffi::c_void;
use std::ptr::null;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

type Ref = *const c_void;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    fn CFNumberCreate(allocator: Ref, kind: isize, value: *const i32) -> Ref;
    fn CFDictionaryCreate(a: Ref, keys: *const Ref, values: *const Ref, n: isize, k: Ref, v: Ref) -> Ref;
    fn CFRelease(object: Ref);
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGColorGetConstantColor(name: Ref) -> Ref;
    static kCGColorBlack: Ref;
}

#[link(name = "QuartzCore", kind = "framework")]
extern "C" {
    static kCAGravityResizeAspect: *const AnyObject;
}

#[link(name = "IOSurface", kind = "framework")]
extern "C" {
    static kIOSurfaceWidth: Ref;
    static kIOSurfaceHeight: Ref;
    static kIOSurfaceBytesPerElement: Ref;
    static kIOSurfacePixelFormat: Ref;
    fn IOSurfaceCreate(properties: Ref) -> Ref;
    fn IOSurfaceLock(surface: Ref, options: u32, seed: *mut u32) -> i32;
    fn IOSurfaceUnlock(surface: Ref, options: u32, seed: *mut u32) -> i32;
    fn IOSurfaceGetBaseAddress(surface: Ref) -> *mut u8;
    fn IOSurfaceGetBytesPerRow(surface: Ref) -> usize;
    fn IOSurfaceIsInUse(surface: Ref) -> u8;
}

const SURFACES: usize = 3;

pub struct Layer {
    layer: Retained<AnyObject>,
    surfaces: [Ref; SURFACES],
    /// The surface on screen.
    current: usize,
    width: usize,
    height: usize,
}

/// A `width`×`height` surface of 32-bit BGRA pixels.
fn surface(width: usize, height: usize) -> Option<Ref> {
    // SAFETY: Core Foundation calls with the types their documentation asks for; everything made here is released.
    unsafe {
        let number = |v: i32| CFNumberCreate(null(), 3 /* SInt32 */, &v);
        let keys = [kIOSurfaceWidth, kIOSurfaceHeight, kIOSurfaceBytesPerElement, kIOSurfacePixelFormat];
        let values = [number(width as i32), number(height as i32), number(4), number(i32::from_be_bytes(*b"BGRA"))];
        let properties = CFDictionaryCreate(
            null(),
            keys.as_ptr(),
            values.as_ptr(),
            keys.len() as isize,
            &kCFTypeDictionaryKeyCallBacks as *const c_void,
            &kCFTypeDictionaryValueCallBacks as *const c_void,
        );
        let surface = IOSurfaceCreate(properties);
        values.iter().for_each(|&v| CFRelease(v));
        CFRelease(properties);
        (!surface.is_null()).then_some(surface)
    }
}

impl Layer {
    /// Take over the drawing of `window`. Must be called on the main thread, as winit's windows are.
    pub fn new(window: &Window, width: u32, height: u32) -> Result<Layer, String> {
        let RawWindowHandle::AppKit(handle) = window.window_handle().map_err(|e| e.to_string())?.as_raw() else {
            return Err("not a macOS window".into());
        };
        let view = handle.ns_view.as_ptr() as *mut AnyObject;
        let (width, height) = (width as usize, height as usize);
        let mut surfaces = [null(); SURFACES];
        for s in &mut surfaces {
            *s = surface(width, height).ok_or("cannot create a surface")?;
        }
        // SAFETY: `view` is the window's live NSView, and the messages match AppKit's and Core Animation's methods.
        let layer = unsafe {
            let layer: Retained<AnyObject> = msg_send![class!(CALayer), new];
            let _: () = msg_send![&*layer, setContentsGravity: kCAGravityResizeAspect];
            let _: () = msg_send![&*layer, setOpaque: true];
            // The bars around a picture of another shape.
            let black = CGColorGetConstantColor(kCGColorBlack) as *const CGColor;
            let _: () = msg_send![&*layer, setBackgroundColor: black];
            // Setting the layer before asking for one makes the view show ours.
            let _: () = msg_send![view, setLayer: &*layer];
            let _: () = msg_send![view, setWantsLayer: true];
            layer
        };
        Ok(Layer { layer, surfaces, current: 0, width, height })
    }

    /// Show `pixels`, one `0x00RRGGBB` word each, row by row.
    pub fn show(&mut self, pixels: &[u32]) {
        assert_eq!(pixels.len(), self.width * self.height);
        // The window server may still be reading the last ones.
        let mut next = (self.current + 1) % SURFACES;
        // SAFETY: surfaces made in `new`.
        if unsafe { IOSurfaceIsInUse(self.surfaces[next]) } != 0 {
            next = (next + 1) % SURFACES;
        }
        let surface = self.surfaces[next];
        // SAFETY: the surface is `height` rows of at least `width` pixels, and locked while written.
        unsafe {
            IOSurfaceLock(surface, 0, std::ptr::null_mut());
            let (base, stride) = (IOSurfaceGetBaseAddress(surface), IOSurfaceGetBytesPerRow(surface));
            for (y, row) in pixels.chunks_exact(self.width).enumerate() {
                let out = std::slice::from_raw_parts_mut(base.add(y * stride) as *mut u32, self.width);
                for (out, &p) in out.iter_mut().zip(row) {
                    *out = p | 0xff00_0000;
                }
            }
            IOSurfaceUnlock(surface, 0, std::ptr::null_mut());
            let _: () = msg_send![class!(CATransaction), begin];
            let _: () = msg_send![class!(CATransaction), setDisableActions: true];
            let _: () = msg_send![&*self.layer, setContents: surface as *const AnyObject];
            let _: () = msg_send![class!(CATransaction), commit];
        }
        self.current = next;
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        // SAFETY: made in `new`, released once. The layer keeps its own reference to the one it shows.
        self.surfaces.iter().for_each(|&s| unsafe { CFRelease(s) });
    }
}

/// `CGColor`, for the type encoding of `setBackgroundColor:`.
#[repr(C)]
struct CGColor {
    _private: [u8; 0],
}

// SAFETY: this is how the runtime encodes a `CGColorRef`.
unsafe impl objc2::encode::RefEncode for CGColor {
    const ENCODING_REF: objc2::encode::Encoding =
        objc2::encode::Encoding::Pointer(&objc2::encode::Encoding::Struct("CGColor", &[]));
}
