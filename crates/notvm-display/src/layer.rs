//! Showing pictures through Core Animation: the pixels go into an IOSurface that becomes the contents of the
//! window's layer, so the window server scales it on the GPU. Scaling and converting on the CPU took longer than a
//! frame lasts once the window filled a Retina display.

use crate::immersive::{string, Point, Rect, Size};
use crate::lid::Lid;
use notvm_core::surface::Surface;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use std::ffi::c_void;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

type Ref = *const c_void;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGColorGetConstantColor(name: Ref) -> Ref;
    fn CGColorCreateGenericGray(gray: f64, alpha: f64) -> Ref;
    fn CGColorRelease(color: Ref);
    static kCGColorBlack: Ref;
}

#[link(name = "QuartzCore", kind = "framework")]
extern "C" {
    static kCAGravityResizeAspect: *const AnyObject;
}

const SURFACES: usize = 3;

pub struct Layer {
    /// The black behind everything, which is the view's own layer.
    back: Retained<AnyObject>,
    /// Where the picture is.
    layer: Retained<AnyObject>,
    /// Words over the picture.
    words: Retained<AnyObject>,
    surfaces: Vec<Surface>,
    /// The surface of ours on screen.
    current: usize,
}

impl Layer {
    /// Take over the drawing of `window`. Must be called on the main thread, as winit's windows are.
    pub fn new(window: &Window, width: u32, height: u32) -> Result<Layer, String> {
        let RawWindowHandle::AppKit(handle) = window.window_handle().map_err(|e| e.to_string())?.as_raw() else {
            return Err("not a macOS window".into());
        };
        let view = handle.ns_view.as_ptr() as *mut AnyObject;
        let surfaces = surfaces(width as usize, height as usize).ok_or("cannot create a surface")?;
        // SAFETY: `view` is the window's live NSView, and the messages match AppKit's and Core Animation's methods.
        let (back, layer, words) = unsafe {
            let back: Retained<AnyObject> = msg_send![class!(CALayer), new];
            let _: () = msg_send![&*back, setOpaque: true];
            // The bars around a picture of another shape.
            let black = CGColorGetConstantColor(kCGColorBlack) as *const CGColor;
            let _: () = msg_send![&*back, setBackgroundColor: black];
            let layer: Retained<AnyObject> = msg_send![class!(CALayer), new];
            let _: () = msg_send![&*layer, setContentsGravity: kCAGravityResizeAspect];
            let _: () = msg_send![&*layer, setOpaque: true];
            let _: () = msg_send![&*back, addSublayer: &*layer];
            let words: Retained<AnyObject> = msg_send![class!(CATextLayer), new];
            let shade = CGColorCreateGenericGray(0.0, 0.8) as *const CGColor;
            let _: () = msg_send![&*words, setBackgroundColor: shade];
            CGColorRelease(shade.cast());
            let _: () = msg_send![&*words, setCornerRadius: 10.0f64];
            let _: () = msg_send![&*words, setFontSize: 15.0f64];
            let _: () = msg_send![&*words, setWrapped: true];
            let _: () = msg_send![&*words, setAlignmentMode: &*string("center")];
            let _: () = msg_send![&*words, setHidden: true];
            let _: () = msg_send![&*back, addSublayer: &*words];
            // Setting the layer before asking for one makes the view show ours.
            let _: () = msg_send![view, setLayer: &*back];
            let _: () = msg_send![view, setWantsLayer: true];
            (back, layer, words)
        };
        let shown = Layer { back, layer, words, surfaces, current: 0 };
        shown.arrange(0.0);
        Ok(shown)
    }

    /// Fill the window with the picture, but for `top` points of black above it.
    pub fn arrange(&self, top: f64) {
        // SAFETY: live layers, and messages that match their methods.
        unsafe {
            let bounds: Rect = msg_send![&*self.back, bounds];
            let flipped: bool = msg_send![&*self.back, isGeometryFlipped];
            let below = below(bounds, top, flipped);
            let _: () = msg_send![class!(CATransaction), begin];
            let _: () = msg_send![class!(CATransaction), setDisableActions: true];
            let _: () = msg_send![&*self.layer, setFrame: below];
            let _: () = msg_send![&*self.layer, setMagnificationFilter: &*string("linear")];
            // Width and height follow the window's.
            let _: () = msg_send![&*self.layer, setAutoresizingMask: 2u32 | 16];
            let _: () = msg_send![class!(CATransaction), commit];
        }
    }

    /// Put the picture at this place, in points from the window's top left corner.
    pub fn frame(&self, x: f64, y: f64, width: f64, height: f64) {
        // SAFETY: as above.
        unsafe {
            let bounds: Rect = msg_send![&*self.back, bounds];
            let flipped: bool = msg_send![&*self.back, isGeometryFlipped];
            let y = if flipped { y } else { bounds.size.height - y - height };
            let rect = Rect { origin: Point { x, y }, size: Size { width, height } };
            let _: () = msg_send![class!(CATransaction), begin];
            let _: () = msg_send![class!(CATransaction), setDisableActions: true];
            let _: () = msg_send![&*self.layer, setFrame: rect];
            // It is placed anew at each change of the window.
            let _: () = msg_send![&*self.layer, setAutoresizingMask: 0u32];
            // Pixels twice the size stay square.
            let _: () = msg_send![&*self.layer, setMagnificationFilter: &*string("nearest")];
            let _: () = msg_send![class!(CATransaction), commit];
        }
    }

    /// Show what is in the window as a lid that far shut, its hinge along the window's lower edge, or upright again.
    pub fn pose(&self, lid: Option<Lid>) {
        pose(&self.back, &self.layer, lid);
    }

    /// Write `text` over the lower middle of the window, or take what is there away.
    pub fn say(&self, text: Option<&str>, scale: f64) {
        // SAFETY: as above.
        unsafe {
            let _: () = msg_send![class!(CATransaction), begin];
            let _: () = msg_send![class!(CATransaction), setDisableActions: true];
            let _: () = msg_send![&*self.words, setHidden: text.is_none()];
            if let Some(text) = text {
                let bounds: Rect = msg_send![&*self.back, bounds];
                let width = 560.0f64.min(bounds.size.width - 20.0).max(0.0);
                let lines = text.lines().count() as f64;
                let size = Size { width, height: lines * 19.0 + 12.0 };
                let flipped: bool = msg_send![&*self.back, isGeometryFlipped];
                // Its lower edge is 12% of the way up the window.
                let up = bounds.size.height * 0.12;
                let y = if flipped { bounds.size.height - up - size.height } else { up };
                let origin = Point { x: (bounds.size.width - width) / 2.0, y };
                let _: () = msg_send![&*self.words, setContentsScale: scale];
                let _: () = msg_send![&*self.words, setFrame: Rect { origin, size }];
                // Stays centred and as far above the bottom as the window changes size: the sides give, and the margin
                // towards the top, whichever that is in this layer's count.
                let towards_top: u32 = if flipped { 8 } else { 32 };
                let _: () = msg_send![&*self.words, setAutoresizingMask: 1u32 | 4 | towards_top];
                let _: () = msg_send![&*self.words, setString: &*string(text)];
            }
            let _: () = msg_send![class!(CATransaction), commit];
        }
    }

    /// Show `pixels`, one `0x00RRGGBB` word each, row by row, `width` to a row.
    pub fn show(&mut self, pixels: &[u32], width: u32, height: u32) {
        let (width, height) = (width as usize, height as usize);
        if (self.surfaces[0].width(), self.surfaces[0].height()) != (width, height) {
            // A picture that cannot be had is left out; the window keeps the last one.
            let Some(new) = surfaces(width, height) else { return };
            self.surfaces = new;
        }
        // The window server may still be reading the last ones.
        let mut next = (self.current + 1) % SURFACES;
        if self.surfaces[next].in_use() {
            next = (next + 1) % SURFACES;
        }
        self.surfaces[next].fill(pixels);
        self.set_contents(self.surfaces[next].raw());
        self.current = next;
    }

    /// Show a frame as it is.
    pub fn show_surface(&mut self, surface: &Surface) {
        self.set_contents(surface.raw());
    }

    fn set_contents(&self, surface: Ref) {
        // SAFETY: a live IOSurface, which a layer takes as its contents.
        unsafe {
            let _: () = msg_send![class!(CATransaction), begin];
            let _: () = msg_send![class!(CATransaction), setDisableActions: true];
            let _: () = msg_send![&*self.layer, setContents: surface as *const AnyObject];
            let _: () = msg_send![class!(CATransaction), commit];
        }
    }
}

/// Have `window` hear of the pointer over it while another window of ours has the keyboard: AppKit otherwise tells
/// only that one of the pointer's moves, and this is how the guest's pointer goes from one monitor's window into the
/// next without a click.
pub fn follow_pointer(window: &Window) {
    // `NSTrackingMouseMoved`, `NSTrackingActiveInActiveApp` and `NSTrackingInVisibleRect`, which follows the view's
    // size.
    const OPTIONS: usize = 0x02 | 0x40 | 0x200;
    let Ok(RawWindowHandle::AppKit(handle)) = window.window_handle().map(|h| h.as_raw()) else { return };
    let view = handle.ns_view.as_ptr() as *mut AnyObject;
    let rect = Rect { origin: Point { x: 0.0, y: 0.0 }, size: Size { width: 0.0, height: 0.0 } };
    // SAFETY: a tracking area owned by the window's live view, which has `mouseMoved:` and keeps the area as long as
    // it lives.
    unsafe {
        let area: Allocated<AnyObject> = msg_send![class!(NSTrackingArea), alloc];
        let none: *const AnyObject = std::ptr::null();
        let area: Retained<AnyObject> =
            msg_send![area, initWithRect: rect, options: OPTIONS, owner: view, userInfo: none];
        let _: () = msg_send![view, addTrackingArea: &*area];
    }
}

/// [`Layer::pose`] for the view's layer `back` and the picture's `layer`.
fn pose(back: &AnyObject, layer: &AnyObject, lid: Option<Lid>) {
    // SAFETY: live layers, and messages that match their methods.
    unsafe {
        let bounds: Rect = msg_send![back, bounds];
        let anchor: Point = msg_send![back, anchorPoint];
        let flipped: bool = msg_send![back, isGeometryFlipped];
        let transform = lid.map_or(Transform::IDENTITY, |lid| {
            // From the anchor, about which a layer transforms what is in it.
            let centre = bounds.size.width * (0.5 - anchor.x);
            let low = if flipped { 1.0 } else { 0.0 };
            let hinge = bounds.size.height * (low - anchor.y);
            Transform(lid.transform(centre, hinge, bounds.size.height, if flipped { -1.0 } else { 1.0 }))
        });
        let light = lid.map_or(1.0, Lid::brightness) as f32;
        let _: () = msg_send![class!(CATransaction), begin];
        let _: () = msg_send![class!(CATransaction), setDisableActions: true];
        let _: () = msg_send![back, setSublayerTransform: transform];
        let _: () = msg_send![layer, setOpacity: light];
        let _: () = msg_send![class!(CATransaction), commit];
    }
}

/// `bounds` but for `top` points at its top. A layer counts from the bottom, unless its geometry is flipped, which
/// AppKit does to the layer of a view that counts from the top, as winit's does.
fn below(bounds: Rect, top: f64, flipped: bool) -> Rect {
    let size = Size { height: (bounds.size.height - top).max(0.0), ..bounds.size };
    let y = if flipped { bounds.origin.y + top } else { bounds.origin.y };
    Rect { origin: Point { y, ..bounds.origin }, size }
}

fn surfaces(width: usize, height: usize) -> Option<Vec<Surface>> {
    (0..SURFACES).map(|_| Surface::new(width, height)).collect()
}

/// `CATransform3D`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Transform([f64; 16]);

impl Transform {
    #[rustfmt::skip]
    const IDENTITY: Transform = Transform([
        1.0, 0.0, 0.0, 0.0,  0.0, 1.0, 0.0, 0.0,  0.0, 0.0, 1.0, 0.0,  0.0, 0.0, 0.0, 1.0,
    ]);
}

// SAFETY: sixteen doubles in a row, which is how the runtime encodes the structure.
unsafe impl objc2::encode::Encode for Transform {
    const ENCODING: objc2::encode::Encoding =
        objc2::encode::Encoding::Struct("CATransform3D", &[const { objc2::encode::Encoding::Double }; 16]);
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Against Core Animation itself, which also checks in a debug build that the messages' types are its own.
    #[test]
    fn a_shut_lid_is_set_on_the_layers_and_taken_off_again() {
        use crate::lid::Move;
        // SAFETY: new layers of our own, and messages that match their methods.
        let (back, layer) = unsafe {
            let back: Retained<AnyObject> = msg_send![class!(CALayer), new];
            let bounds = Rect { origin: Point { x: 0.0, y: 0.0 }, size: Size { width: 800.0, height: 600.0 } };
            let _: () = msg_send![&*back, setFrame: bounds];
            let layer: Retained<AnyObject> = msg_send![class!(CALayer), new];
            (back, layer)
        };
        let seen = || {
            // SAFETY: as above.
            let (transform, opacity): (Transform, f32) =
                unsafe { (msg_send![&*back, sublayerTransform], msg_send![&*layer, opacity]) };
            (transform.0, opacity)
        };
        let lid = Lid::at(Move::Close, Duration::from_millis(200), false).unwrap();
        pose(&back, &layer, Some(lid));
        let (transform, opacity) = seen();
        assert!(transform[7] != 0.0 && opacity < 1.0, "{transform:?} {opacity}");
        pose(&back, &layer, None);
        assert_eq!(seen(), (Transform::IDENTITY.0, 1.0));
    }

    #[test]
    fn the_strip_left_black_is_the_top_one_either_way_up() {
        let bounds = Rect { origin: Point { x: 0.0, y: 0.0 }, size: Size { width: 2056.0, height: 1329.0 } };
        // Counting from the top, the picture starts under the strip. Counting from the bottom, it starts at the bottom.
        let flipped = below(bounds, 38.0, true);
        assert_eq!((flipped.origin.y, flipped.size.height), (38.0, 1291.0));
        let plain = below(bounds, 38.0, false);
        assert_eq!((plain.origin.y, plain.size.height), (0.0, 1291.0));
    }
}
