//! The fingers on the Mac's trackpad, as the window's view is given them.
//!
//! winit has no raw touches on macOS (only the gestures AppKit has already made of them), so the view is asked for them
//! the way Mac applications get them: it accepts indirect touches (`allowedTouchTypes`), and AppKit then sends it
//! `touchesBeganWithEvent:` and its kin, where `touchesMatchingPhase:inView:` says which fingers are down and
//! `normalizedPosition` where. winit's view class does not answer those messages, so they are added to it. What they
//! say is kept for the window's loop to take, which they wake.

use crate::input::Touch;
use objc2::encode::{Encode, Encoding};
use objc2::ffi::class_addMethod;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{msg_send, sel};
use std::sync::Mutex;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

#[repr(C)]
#[derive(Clone, Copy)]
struct Pair(f64, f64);

// SAFETY: how the Objective-C runtime encodes NSPoint and NSSize (two doubles).
unsafe impl Encode for Pair {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}

/// Indirect touches, which are a trackpad's, in `NSTouchTypeMask`.
const INDIRECT: usize = 1 << 1;
/// `NSTouchPhaseBegan | Moved | Stationary`: the fingers that are down.
const TOUCHING: usize = 7;

/// The fingers last seen, and the shape of the trackpad.
pub struct Fingers {
    pub touches: Vec<Touch>,
    pub aspect: f64,
}

static LATEST: Mutex<Option<Fingers>> = Mutex::new(None);
#[allow(clippy::type_complexity)]
static WAKE: Mutex<Option<Box<dyn Fn() + Send>>> = Mutex::new(None);

/// What was last seen of the fingers, if it has changed since it was last taken.
pub fn take() -> Option<Fingers> {
    LATEST.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Have `window`'s view be given the fingers on the trackpad, and `wake` called whenever there are new ones. Must be
/// called on the main thread. Says why not, if the view cannot be.
pub fn install(window: &Window, wake: impl Fn() + Send + 'static) -> Result<(), String> {
    let RawWindowHandle::AppKit(handle) = window.window_handle().map_err(|e| e.to_string())?.as_raw() else {
        return Err("not a macOS window".into());
    };
    let view = handle.ns_view.as_ptr() as *mut AnyObject;
    *WAKE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(wake));
    // SAFETY: `view` is the window's live NSView.
    unsafe {
        add_methods((*view).class() as *const _ as *mut _);
        let _: () = msg_send![view, setAllowedTouchTypes: INDIRECT];
    }
    Ok(())
}

/// Teach `class` the messages AppKit sends a view that is given touches.
///
/// # Safety
/// `class` is a live class, whose instances are NSViews or answer as they do.
unsafe fn add_methods(class: *mut AnyClass) {
    for name in [
        sel!(touchesBeganWithEvent:),
        sel!(touchesMovedWithEvent:),
        sel!(touchesEndedWithEvent:),
        sel!(touchesCancelledWithEvent:),
    ] {
        let imp: unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) = changed;
        // Already there from an earlier window, or the class has its own: either way, it is not added twice.
        // SAFETY: `changed` takes the view, the selector and an NSEvent, as the type string says.
        let _ = unsafe {
            class_addMethod(
                class,
                name,
                std::mem::transmute::<unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject), Imp>(imp),
                c"v@:@".as_ptr(),
            )
        };
    }
}

/// A touch event: which fingers are down now.
unsafe extern "C-unwind" fn changed(view: *mut AnyObject, _: Sel, event: *mut AnyObject) {
    // SAFETY: the view and the event AppKit is calling with, and properties of the touches they hold.
    let (touches, aspect) = unsafe {
        let down: Retained<AnyObject> = msg_send![event, touchesMatchingPhase: TOUCHING, inView: view];
        let all: Retained<AnyObject> = msg_send![&*down, allObjects];
        let count: usize = msg_send![&*all, count];
        let mut touches = Vec::with_capacity(count);
        let mut aspect = 0.0;
        for i in 0..count {
            let touch: Retained<AnyObject> = msg_send![&*all, objectAtIndex: i];
            let resting: bool = msg_send![&*touch, isResting];
            if resting {
                continue;
            }
            let identity: Retained<AnyObject> = msg_send![&*touch, identity];
            let key: usize = msg_send![&*identity, hash];
            let at: Pair = msg_send![&*touch, normalizedPosition];
            let size: Pair = msg_send![&*touch, deviceSize];
            if size.1 > 0.0 {
                aspect = size.0 / size.1;
            }
            // The Mac counts up from the bottom.
            touches.push(Touch { key: key as u64, x: at.0, y: 1.0 - at.1 });
        }
        (touches, aspect)
    };
    *LATEST.lock().unwrap_or_else(|e| e.into_inner()) = Some(Fingers { touches, aspect });
    if let Some(wake) = &*WAKE.lock().unwrap_or_else(|e| e.into_inner()) {
        wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::rc::Retained;
    use objc2::runtime::{Bool, NSObject};
    use objc2::{class, define_class, AllocAnyThread, DefinedClass};

    define_class!(
        // SAFETY: NSObject asks nothing of its subclasses, and this one has no `Drop`.
        #[unsafe(super(NSObject))]
        #[name = "NotvmFakeTouch"]
        #[ivars = (f64, f64, bool)]
        struct FakeTouch;

        impl FakeTouch {
            #[unsafe(method(isResting))]
            fn resting(&self) -> Bool {
                Bool::new(self.ivars().2)
            }
            #[unsafe(method(identity))]
            fn identity(&self) -> *mut AnyObject {
                self as *const Self as *mut AnyObject
            }
            #[unsafe(method(normalizedPosition))]
            fn position(&self) -> Pair {
                Pair(self.ivars().0, self.ivars().1)
            }
            #[unsafe(method(deviceSize))]
            fn size(&self) -> Pair {
                Pair(16.0, 10.0)
            }
        }
    );

    define_class!(
        // SAFETY: as above.
        #[unsafe(super(NSObject))]
        #[name = "NotvmFakeEvent"]
        #[ivars = ()]
        struct FakeEvent;

        impl FakeEvent {
            #[unsafe(method(touchesMatchingPhase:inView:))]
            fn touches(&self, phase: usize, _view: *mut AnyObject) -> *mut AnyObject {
                assert_eq!(phase, TOUCHING);
                let touch = |x, y, resting| -> Retained<FakeTouch> {
                    let it = FakeTouch::alloc().set_ivars((x, y, resting));
                    // SAFETY: NSObject's own initialiser.
                    unsafe { objc2::msg_send![super(it), init] }
                };
                let touches = [touch(0.25, 0.75, false), touch(1.0, 0.0, false), touch(0.5, 0.5, true)];
                let pointers: Vec<*const FakeTouch> = touches.iter().map(|t| &**t as *const FakeTouch).collect();
                // SAFETY: Foundation's own constructors, handed live objects (which the array retains).
                unsafe {
                    let array: Retained<AnyObject> =
                        msg_send![class!(NSArray), arrayWithObjects: pointers.as_ptr(), count: pointers.len()];
                    let set: Retained<AnyObject> = msg_send![class!(NSSet), setWithArray: &*array];
                    Retained::autorelease_return(set)
                }
            }
        }
    );

    define_class!(
        // SAFETY: as above.
        #[unsafe(super(NSObject))]
        #[name = "NotvmFakeView"]
        #[ivars = ()]
        struct FakeView;
    );

    #[test]
    fn a_view_taught_the_touch_messages_hands_on_the_fingers_that_are_down() {
        // SAFETY: a class made here, and objects of the classes above, with the messages they answer.
        unsafe {
            add_methods(<FakeView as objc2::ClassType>::class() as *const AnyClass as *mut AnyClass);
            let view: Retained<FakeView> = msg_send![super(FakeView::alloc().set_ivars(())), init];
            let event: Retained<FakeEvent> = msg_send![super(FakeEvent::alloc().set_ivars(())), init];
            assert!(take().is_none());
            let _: () = msg_send![&*view, touchesBeganWithEvent: &*event];
        }
        let mut fingers = take().expect("the view said what it was given");
        // A set has no order.
        fingers.touches.sort_by(|a, b| a.x.total_cmp(&b.x));
        // The resting one is left out; the Mac counts up from the bottom.
        assert_eq!(fingers.touches.len(), 2);
        assert_eq!((fingers.touches[0].x, fingers.touches[0].y), (0.25, 0.25));
        assert_eq!((fingers.touches[1].x, fingers.touches[1].y), (1.0, 1.0));
        assert_ne!(fingers.touches[0].key, fingers.touches[1].key);
        assert_eq!(fingers.aspect, 1.6);
        assert!(take().is_none(), "taken once");
    }
}
