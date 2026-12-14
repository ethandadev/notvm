//! An IOSurface: a picture in memory that the GPU, this process and the window server all see, so that a frame can
//! go from the guest's drawing to the screen without being copied by the CPU.

use std::ffi::c_void;
use std::ptr::null;
use std::sync::atomic::{AtomicU64, Ordering};

type Ref = *const c_void;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    fn CFNumberCreate(allocator: Ref, kind: isize, value: *const i32) -> Ref;
    fn CFDictionaryCreate(a: Ref, keys: *const Ref, values: *const Ref, n: isize, k: Ref, v: Ref) -> Ref;
    fn CFRelease(object: Ref);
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

/// A `width`×`height` picture of 32-bit BGRA pixels.
pub struct Surface {
    raw: Ref,
    serial: u64,
    pub width: usize,
    pub height: usize,
}

// SAFETY: IOSurfaces may be used from any thread; access to the pixels goes through the surface's own lock.
unsafe impl Send for Surface {}
// SAFETY: as above.
unsafe impl Sync for Surface {}

impl Surface {
    pub fn new(width: usize, height: usize) -> Option<Surface> {
        // SAFETY: Core Foundation calls with the types their documentation asks for; what is made here is released.
        let raw = unsafe {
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
            let raw = IOSurfaceCreate(properties);
            values.iter().for_each(|&v| CFRelease(v));
            CFRelease(properties);
            raw
        };
        static MADE: AtomicU64 = AtomicU64::new(0);
        let serial = MADE.fetch_add(1, Ordering::Relaxed);
        (!raw.is_null()).then_some(Surface { raw, serial, width, height })
    }

    /// The `IOSurfaceRef`, for the frameworks that take one.
    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn raw(&self) -> *const c_void {
        self.raw
    }

    /// Tells this surface from every other there has been. Its address does not: a new surface may well be where a
    /// freed one was.
    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// Whether someone (the window server) is still reading it.
    pub fn in_use(&self) -> bool {
        // SAFETY: a surface made in `new`.
        unsafe { IOSurfaceIsInUse(self.raw) != 0 }
    }

    /// Work on the pixels: the slice is `height` rows, each `stride` words long, of which the first `width` count.
    pub fn with_pixels<T>(&self, work: impl FnOnce(&mut [u32], usize) -> T) -> T {
        // SAFETY: while locked, the surface's memory is `height` rows of the stride it reports.
        unsafe {
            IOSurfaceLock(self.raw, 0, std::ptr::null_mut());
            let stride = IOSurfaceGetBytesPerRow(self.raw) / 4;
            let base = IOSurfaceGetBaseAddress(self.raw) as *mut u32;
            let result = work(std::slice::from_raw_parts_mut(base, stride * self.height), stride);
            IOSurfaceUnlock(self.raw, 0, std::ptr::null_mut());
            result
        }
    }

    /// Fill it with `pixels`, `0x00RRGGBB` words row by row, as an opaque picture.
    pub fn fill(&self, pixels: &[u32]) {
        assert_eq!(pixels.len(), self.width * self.height);
        self.with_pixels(|out, stride| {
            for (out, row) in out.chunks_mut(stride).zip(pixels.chunks_exact(self.width)) {
                out.iter_mut().zip(row).for_each(|(out, &p)| *out = p | 0xff00_0000);
            }
        });
    }

    /// The picture as `0x00RRGGBB` words, row by row.
    pub fn read_into(&self, pixels: &mut [u32]) {
        assert_eq!(pixels.len(), self.width * self.height);
        self.with_pixels(|from, stride| {
            for (row, from) in pixels.chunks_exact_mut(self.width).zip(from.chunks(stride)) {
                row.iter_mut().zip(from).for_each(|(out, &p)| *out = p & 0x00ff_ffff);
            }
        });
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: made in `new`, released once. Whoever else shows it holds a reference of their own.
        unsafe { CFRelease(self.raw) }
    }
}
