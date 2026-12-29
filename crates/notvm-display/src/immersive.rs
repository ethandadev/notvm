//! Immersive mode's hold on the Mac: a borderless window over the whole of one display, menu bar and Dock hidden,
//! the keyboard taken before macOS can act on its shortcuts, the pointer kept on the display, and no sleeping.
//! A guest with media keys is given the Mac's volume and brightness keys too, and the dictation key, which has a
//! microphone on it, as its microphone mute.
//!
//! All of it belongs to this process, so however the process ends, the Mac is as it was.

use notvm_core::media;
use objc2::encode::{Encode, Encoding, RefEncode};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::Mutex;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub origin: Point,
    pub size: Size,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Insets {
    top: f64,
    left: f64,
    bottom: f64,
    right: f64,
}

// SAFETY: these are how the Objective-C runtime encodes the structures, whose layouts they have.
unsafe impl Encode for Point {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl Encode for Size {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl Encode for Rect {
    const ENCODING: Encoding = Encoding::Struct("CGRect", &[Point::ENCODING, Size::ENCODING]);
}
unsafe impl Encode for Insets {
    const ENCODING: Encoding =
        Encoding::Struct("NSEdgeInsets", &[f64::ENCODING, f64::ENCODING, f64::ENCODING, f64::ENCODING]);
}

type Ref = *const c_void;

/// Stands for `struct __CGEvent` where AppKit is to be handed one.
#[repr(C)]
struct CGEvent {
    _opaque: [u8; 0],
}

// SAFETY: how the Objective-C runtime encodes a pointer to it.
unsafe impl RefEncode for CGEvent {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("__CGEvent", &[]));
}
type TapCallback = extern "C" fn(Ref, u32, Ref, *mut c_void) -> Ref;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventTapCreate(tap: u32, place: u32, options: u32, mask: u64, callback: TapCallback, data: *mut c_void)
        -> Ref;
    fn CGEventTapEnable(tap: Ref, enable: bool);
    fn CGEventGetIntegerValueField(event: Ref, field: u32) -> i64;
    fn CGEventSetIntegerValueField(event: Ref, field: u32, value: i64);
    fn CGEventGetFlags(event: Ref) -> u64;
    fn CGEventGetLocation(event: Ref) -> Point;
    fn CGEventSetLocation(event: Ref, location: Point);
    fn CGEventPostToPid(pid: i32, event: Ref);
    fn CGDisplayBounds(display: u32) -> Rect;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFRunLoopCommonModes: Ref;
    static kCFBooleanTrue: Ref;
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    fn CFRunLoopGetMain() -> Ref;
    fn CFMachPortCreateRunLoopSource(allocator: Ref, port: Ref, order: isize) -> Ref;
    fn CFRunLoopAddSource(run_loop: Ref, source: Ref, mode: Ref);
    fn CFRunLoopRemoveSource(run_loop: Ref, source: Ref, mode: Ref);
    fn CFMachPortInvalidate(port: Ref);
    fn CFRelease(object: Ref);
    fn CFStringCreateWithCString(allocator: Ref, text: *const c_char, encoding: u32) -> Ref;
    fn CFDictionaryCreate(a: Ref, keys: *const Ref, values: *const Ref, n: isize, k: Ref, v: Ref) -> Ref;
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    static kAXTrustedCheckOptionPrompt: Ref;
    fn AXIsProcessTrustedWithOptions(options: Ref) -> u8;
}

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOPMAssertionCreateWithName(kind: Ref, level: u32, name: Ref, id: *mut u32) -> i32;
    fn IOPMAssertionRelease(id: u32) -> i32;
}

/// Above the menu bar (`NSStatusWindowLevel`).
const LEVEL: isize = 25;
/// Join all Spaces and stay put as they are swiped between; no part in window cycling.
const BEHAVIOR: usize = 1 << 0 | 1 << 4 | 1 << 6 | 1 << 8;
/// Hide the Dock, the menu bar and the Apple menu, and keep Command+Tab from switching away.
const PRESENTATION: usize = 1 << 1 | 1 << 3 | 1 << 4 | 1 << 5;

/// What the window was like before.
pub struct Immersive {
    window: Retained<AnyObject>,
    view: *mut AnyObject,
    frame: Rect,
    style: usize,
    level: isize,
    behavior: usize,
    presentation: usize,
    /// The display asked for by name.
    display: Option<String>,
    /// Cover the strips beside a notch too.
    fill_notch: bool,
    /// The frame, scale and notch last fitted to.
    fitted: Option<(Rect, f64, f64)>,
    /// Holds off display sleep.
    awake: Option<u32>,
    tap: Option<Tap>,
    pointer: Pointer,
}

/// Whether the Mac's pointer is hidden. macOS counts how often it was hidden and shown, so each is asked for once.
#[derive(Default)]
struct Pointer {
    hidden: bool,
}

impl Pointer {
    /// What macOS is to be asked for, if anything: `Some(true)` to hide the pointer, `Some(false)` to show it.
    fn turn(&mut self, hide: bool) -> Option<bool> {
        let turned = std::mem::replace(&mut self.hidden, hide) != hide;
        turned.then_some(hide)
    }

    fn set(&mut self, hide: bool) {
        // SAFETY: AppKit's cursor, on the main thread.
        match self.turn(hide) {
            Some(true) => unsafe { msg_send![class!(NSCursor), hide] },
            Some(false) => unsafe { msg_send![class!(NSCursor), unhide] },
            None => {}
        }
    }
}

impl Drop for Pointer {
    fn drop(&mut self) {
        self.set(false);
    }
}

/// Whether `at` is on `frame`, both counted from the bottom left of the main display, edges and all: a pointer pushed
/// against the top is a point above the last row.
fn within(at: Point, frame: Rect) -> bool {
    let (x, y) = (at.x - frame.origin.x, at.y - frame.origin.y);
    (0.0..=frame.size.width).contains(&x) && (0.0..=frame.size.height).contains(&y)
}

/// The size for the guest's screen, and the height in points of the strip beside a notch that stays black: 0 where
/// there is no notch, or where the guest is given that strip too.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub width: u32,
    pub height: u32,
    pub top: f64,
    pub scale: f64,
}

fn app() -> Retained<AnyObject> {
    // SAFETY: the shared application, on the main thread.
    unsafe { msg_send![class!(NSApplication), sharedApplication] }
}

pub(crate) fn string(text: &str) -> Retained<AnyObject> {
    let text = CString::new(text.replace('\0', "")).unwrap_or_default();
    // SAFETY: a NUL-terminated string, which is copied.
    unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
}

/// The screen called `name`, or else the one `window` is on.
fn screen_of(window: &AnyObject, name: Option<&str>) -> Option<Retained<AnyObject>> {
    // SAFETY: AppKit's screen list and a live window, on the main thread.
    unsafe {
        if let Some(name) = name {
            let screens: Retained<AnyObject> = msg_send![class!(NSScreen), screens];
            let count: usize = msg_send![&*screens, count];
            for i in 0..count {
                let screen: Retained<AnyObject> = msg_send![&*screens, objectAtIndex: i];
                let its: Retained<AnyObject> = msg_send![&*screen, localizedName];
                let utf8: *const c_char = msg_send![&*its, UTF8String];
                if !utf8.is_null() && CStr::from_ptr(utf8).to_bytes() == name.as_bytes() {
                    return Some(screen);
                }
            }
        }
        let on: Option<Retained<AnyObject>> = msg_send![window, screen];
        // A window whose display has just gone is on none.
        on.or_else(|| msg_send![class!(NSScreen), mainScreen])
    }
}

impl Immersive {
    /// Take over the display for `window`. `None` if it has no display or is not a window of AppKit's.
    pub fn enter(window: &Window, display: Option<&str>, fill_notch: bool) -> Option<Immersive> {
        let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else { return None };
        let view = handle.ns_view.as_ptr() as *mut AnyObject;
        // SAFETY: the window's live view, on the main thread; the messages match AppKit's methods.
        let mut held = unsafe {
            let window: Option<Retained<AnyObject>> = msg_send![view, window];
            let window = window?;
            let frame: Rect = msg_send![&*window, frame];
            let style: usize = msg_send![&*window, styleMask];
            let level: isize = msg_send![&*window, level];
            let behavior: usize = msg_send![&*window, collectionBehavior];
            let presentation: usize = msg_send![&*app(), presentationOptions];
            let display = display.map(str::to_owned);
            Immersive {
                window,
                view,
                frame,
                style,
                level,
                behavior,
                presentation,
                display,
                fill_notch,
                fitted: None,
                awake: keep_awake(),
                tap: None,
                pointer: Pointer::default(),
            }
        };
        // SAFETY: as above. A borderless window of winit's can still take the keyboard.
        unsafe {
            let _: () = msg_send![&*held.window, setStyleMask: 0usize];
            let _: () = msg_send![&*held.window, setCollectionBehavior: BEHAVIOR];
        }
        held.focus(true);
        held.tap = Tap::new(held.bounds()?);
        Some(held)
    }

    /// Give the guest the Mac's volume, brightness and dictation keys, which `wake` is called for
    /// ([`take_media`]). Without, the Mac keeps them.
    pub fn take_media_keys(&self, wake: Box<dyn Fn() + Send>) {
        if let Ok(mut held) = WAKE.lock() {
            *held = Some(wake);
        }
        MEDIA.store(true, Ordering::SeqCst);
    }

    /// Cover the display, if it or its size has changed, and say what the guest's screen should now be.
    pub fn fit(&mut self) -> Option<Fit> {
        let screen = screen_of(&self.window, self.display.as_deref())?;
        // SAFETY: a live screen and window, on the main thread.
        let (frame, scale, top) = unsafe {
            let frame: Rect = msg_send![&*screen, frame];
            let scale: f64 = msg_send![&*screen, backingScaleFactor];
            let insets: Insets = msg_send![&*screen, safeAreaInsets];
            (frame, scale, if self.fill_notch { 0.0 } else { insets.top })
        };
        if self.fitted == Some((frame, scale, top)) {
            return None;
        }
        self.fitted = Some((frame, scale, top));
        // SAFETY: as above.
        unsafe {
            let _: () = msg_send![&*self.window, setFrame: frame, display: true];
        }
        if let (Some(tap), Some(bounds)) = (&self.tap, self.bounds()) {
            tap.set_bounds(bounds);
        }
        Some(Fit {
            width: (frame.size.width * scale).round() as u32,
            height: ((frame.size.height - top) * scale).round() as u32,
            top,
            scale,
        })
    }

    /// The display's place as events count it, from the top left of the main one.
    fn bounds(&self) -> Option<Rect> {
        let screen = screen_of(&self.window, self.display.as_deref())?;
        // SAFETY: a live screen; its description is a dictionary with its display number.
        unsafe {
            let description: Retained<AnyObject> = msg_send![&*screen, deviceDescription];
            let key = string("NSScreenNumber");
            let number: Option<Retained<AnyObject>> = msg_send![&*description, objectForKey: &*key];
            let id: u32 = msg_send![&*number?, unsignedIntValue];
            Some(CGDisplayBounds(id))
        }
    }

    /// Take the screen and keyboard when the window has them, and leave macOS alone when it does not (a permission
    /// prompt, Force Quit).
    pub fn focus(&mut self, focused: bool) {
        // SAFETY: a live window and the shared application, on the main thread.
        unsafe {
            if focused {
                let _: () = msg_send![&*app(), setPresentationOptions: PRESENTATION];
                let _: () = msg_send![&*app(), activateIgnoringOtherApps: true];
                let _: () = msg_send![&*self.window, setLevel: LEVEL];
                let _: () = msg_send![&*self.window, makeKeyAndOrderFront: std::ptr::null::<AnyObject>()];
                let _: bool = msg_send![&*self.window, makeFirstResponder: self.view];
            } else {
                let _: () = msg_send![&*self.window, setLevel: self.level];
            }
        }
        if let Some(tap) = &self.tap {
            tap.enable(focused);
        }
    }

    /// Hide the Mac's pointer where the guest draws its own: `wanted`, while one of the machine's windows has the keyboard
    /// and the pointer is on this one. To be asked for again and again, as the pointer moves to another display and back.
    ///
    /// Outside immersive mode the window library does this with an empty pointer for the area of the window. macOS was
    /// seen to show the arrow all the same over a window that has taken over the display.
    pub fn hide_pointer(&mut self, wanted: bool) {
        // SAFETY: AppKit's pointer, the shared application and a live window, on the main thread.
        // Whether a window has the keyboard is asked rather than remembered: macOS may refuse to give it. Another
        // monitor's window may have it, as the pointer goes from one to the other without a click.
        let (at, frame, key): (Point, Rect, *mut AnyObject) = unsafe {
            (msg_send![class!(NSEvent), mouseLocation], msg_send![&*self.window, frame], msg_send![&*app(), keyWindow])
        };
        self.pointer.set(wanted && !key.is_null() && within(at, frame));
    }

    /// Try again for the keyboard, which may have been allowed since.
    pub fn retry_keyboard(&mut self) {
        if self.tap.is_none() {
            self.tap = self.bounds().and_then(Tap::new);
        }
    }

    /// Whether macOS let us take the keyboard.
    pub fn has_keyboard(&self) -> bool {
        self.tap.is_some()
    }

    /// Put the window, the Dock and the menu bar back.
    pub fn exit(mut self) {
        self.tap = None;
        self.pointer.set(false);
        MEDIA.store(false, Ordering::SeqCst);
        take_media();
        // SAFETY: a live window and the shared application, on the main thread.
        unsafe {
            let _: () = msg_send![&*app(), setPresentationOptions: self.presentation];
            let _: () = msg_send![&*self.window, setLevel: self.level];
            let _: () = msg_send![&*self.window, setCollectionBehavior: self.behavior];
            let _: () = msg_send![&*self.window, setStyleMask: self.style];
            let _: () = msg_send![&*self.window, setFrame: self.frame, display: true];
            let _: () = msg_send![&*self.window, makeKeyAndOrderFront: std::ptr::null::<AnyObject>()];
            let _: bool = msg_send![&*self.window, makeFirstResponder: self.view];
        }
        if let Some(id) = self.awake.take() {
            // SAFETY: an assertion of ours.
            unsafe { IOPMAssertionRelease(id) };
        }
    }
}

fn cf_string(text: &CStr) -> Ref {
    const UTF8: u32 = 0x0800_0100;
    // SAFETY: a NUL-terminated string, which is copied.
    unsafe { CFStringCreateWithCString(std::ptr::null(), text.as_ptr(), UTF8) }
}

/// Keep the display on and the Mac from sleeping while idle.
fn keep_awake() -> Option<u32> {
    let kind = cf_string(c"PreventUserIdleDisplaySleep");
    let name = cf_string(c"notvm is in immersive mode");
    let mut id = 0;
    // SAFETY: two strings of ours, released afterwards.
    unsafe {
        let made = IOPMAssertionCreateWithName(kind, 255, name, &mut id) == 0;
        CFRelease(kind);
        CFRelease(name);
        made.then_some(id)
    }
}

/// Ask macOS, once a run, to let the person allow this program under Accessibility.
fn ask_for_accessibility() {
    static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if ASKED.swap(true, Ordering::SeqCst) {
        return;
    }
    // SAFETY: a dictionary of one constant key and value, released afterwards.
    unsafe {
        let (keys, values) = ([kAXTrustedCheckOptionPrompt], [kCFBooleanTrue]);
        let options = CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            1,
            std::ptr::addr_of!(kCFTypeDictionaryKeyCallBacks),
            std::ptr::addr_of!(kCFTypeDictionaryValueCallBacks),
        );
        AXIsProcessTrustedWithOptions(options);
        CFRelease(options);
    }
}

const KEY_DOWN: u32 = 10;
const KEY_UP: u32 = 11;
const FLAGS_CHANGED: u32 = 12;
/// Moved, and dragged with each button.
const MOVES: [u32; 4] = [5, 6, 7, 27];
const DISABLED_BY_TIMEOUT: u32 = 0xffff_fffe;
const DISABLED_BY_INPUT: u32 = 0xffff_ffff;
/// `NSEventTypeSystemDefined`, which is what the keys above the digits are when they are not F keys.
const SYSTEM_DEFINED: u32 = 14;
/// The subtype of those that are keys (`NX_SUBTYPE_AUX_CONTROL_BUTTONS`).
const AUX_KEYS: i16 = 8;
const KEYCODE_FIELD: u32 = 9;
const USER_DATA_FIELD: u32 = 42;
/// Marks an event as one we have passed on ourselves.
const OURS: i64 = 0x006e_6f74_766d;
const ESCAPE_KEY: i64 = 53;
const OPTION_AND_COMMAND: u64 = 1 << 19 | 1 << 20;

static PORT: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static BOUNDS: Mutex<Option<Rect>> = Mutex::new(None);
/// Whether the guest is to have the Mac's media keys, and what was pressed and not yet taken.
static MEDIA: AtomicBool = AtomicBool::new(false);
static PRESSED: Mutex<Vec<(u8, bool)>> = Mutex::new(Vec::new());
/// Wakes the window's loop to take them.
type Wake = Box<dyn Fn() + Send>;
static WAKE: Mutex<Option<Wake>> = Mutex::new(None);

/// A key of the system-defined kind, from the event's first number: its `NX_KEYTYPE` in the upper half, and in the
/// lower whether it went down (0x0a) or up (0x0b) and, in the last bit, whether it is repeating. None for keys the
/// guest is not given (the playback keys, the keyboard's light). A repeat counts as a press, so that the Mac does not
/// get it either: the keyboard drops a press of a key that is down, and the guest makes its own repeats.
fn media_key(data: isize) -> Option<(u8, bool)> {
    let usage = match data >> 16 & 0xffff {
        0 => media::VOLUME_UP,
        1 => media::VOLUME_DOWN,
        7 => media::MUTE,
        2 => media::BRIGHTNESS_UP,
        3 => media::BRIGHTNESS_DOWN,
        _ => return None,
    };
    let down = match data >> 8 & 0xff {
        0x0a => true,
        0x0b => false,
        _ => return None,
    };
    Some((usage, down))
}

/// The same for the keys macOS reports as ordinary ones: brightness on some keyboards, and dictation.
fn media_code(code: i64) -> Option<u8> {
    match code {
        144 => Some(media::BRIGHTNESS_UP),
        145 => Some(media::BRIGHTNESS_DOWN),
        176 => Some(media::MIC_MUTE),
        _ => None,
    }
}

/// Keep a media key for the window's loop.
fn press(key: (u8, bool)) {
    if let Ok(mut pressed) = PRESSED.lock() {
        pressed.push(key);
    }
    if let Some(wake) = WAKE.lock().ok().as_deref().and_then(Option::as_ref) {
        wake();
    }
}

/// The media keys pressed and released since the last call.
pub fn take_media() -> Vec<(u8, bool)> {
    PRESSED.lock().map(|mut pressed| std::mem::take(&mut *pressed)).unwrap_or_default()
}

/// Those of `pressed` the guest is to have: none goes down while its picture is frozen, as with the other keys.
pub fn for_guest(pressed: Vec<(u8, bool)>, frozen: bool) -> impl Iterator<Item = (u8, bool)> {
    pressed.into_iter().filter(move |&(_, down)| !(frozen && down))
}

/// What a system-defined event says, if it is one of the media keys.
///
/// # Safety
/// `event` is a live `CGEvent`, on the main thread.
unsafe fn system_key(event: Ref) -> Option<(u8, bool)> {
    let event: Option<Retained<AnyObject>> = msg_send![class!(NSEvent), eventWithCGEvent: event.cast::<CGEvent>()];
    let event = event?;
    let subtype: i16 = msg_send![&*event, subtype];
    if subtype != AUX_KEYS {
        return None;
    }
    let data: isize = msg_send![&*event, data1];
    media_key(data)
}

/// An event tap, ahead of macOS's own shortcuts.
struct Tap {
    port: Ref,
    source: Ref,
}

/// Where the pointer may be: anywhere on the display, down to its very last pixel on every side, so that a guest
/// can be pushed against its screen edges. Only the four corner pixels, where macOS acts on a hot corner, are
/// stepped one pixel along the edge (up or down, never inward from the side), which keeps the pointer on the edge.
fn confine(at: Point, bounds: Rect) -> Point {
    let within = |v: f64, from: f64, length: f64| v.clamp(from, from + (length - 1.0).max(0.0));
    let (left, top) = (bounds.origin.x, bounds.origin.y);
    let (right, bottom) = (left + (bounds.size.width - 1.0).max(0.0), top + (bounds.size.height - 1.0).max(0.0));
    let (x, mut y) = (within(at.x, left, bounds.size.width), within(at.y, top, bounds.size.height));
    if x == left || x == right {
        if y == top {
            y = (top + 1.0).min(bottom);
        } else if y == bottom {
            y = (bottom - 1.0).max(top);
        }
    }
    Point { x, y }
}

extern "C" fn tapped(_: Ref, kind: u32, event: Ref, _: *mut c_void) -> Ref {
    // SAFETY (here and below): the event the tap was called with, valid during the call.
    match kind {
        DISABLED_BY_TIMEOUT | DISABLED_BY_INPUT => {
            let port = PORT.load(Ordering::SeqCst);
            if !port.is_null() {
                unsafe { CGEventTapEnable(port, true) };
            }
            // Other keys that came up meanwhile were told to the window. These it is told by the tap alone, so the guest
            // would hold one down until it is pressed again.
            if MEDIA.load(Ordering::SeqCst) {
                (media::VOLUME_UP..=media::MIC_MUTE).for_each(|usage| press((usage, false)));
            }
        }
        KEY_DOWN | KEY_UP | FLAGS_CHANGED => unsafe {
            if CGEventGetIntegerValueField(event, USER_DATA_FIELD) == OURS {
                return event;
            }
            // Force Quit stays with the Mac: the way out if this program itself hangs.
            if CGEventGetIntegerValueField(event, KEYCODE_FIELD) == ESCAPE_KEY
                && CGEventGetFlags(event) & OPTION_AND_COMMAND == OPTION_AND_COMMAND
            {
                return event;
            }
            let code = CGEventGetIntegerValueField(event, KEYCODE_FIELD);
            if let Some(usage) = media_code(code).filter(|_| kind != FLAGS_CHANGED && MEDIA.load(Ordering::SeqCst)) {
                press((usage, kind == KEY_DOWN));
                return std::ptr::null();
            }
            // Straight to our own queue, past everything that would act on it first.
            CGEventSetIntegerValueField(event, USER_DATA_FIELD, OURS);
            CGEventPostToPid(std::process::id() as i32, event);
            return std::ptr::null();
        },
        SYSTEM_DEFINED if MEDIA.load(Ordering::SeqCst) => {
            if let Some(key) = unsafe { system_key(event) } {
                press(key);
                return std::ptr::null();
            }
        }
        kind if MOVES.contains(&kind) => {
            if let Some(bounds) = BOUNDS.lock().ok().and_then(|b| *b) {
                unsafe {
                    let at = CGEventGetLocation(event);
                    let kept = confine(at, bounds);
                    if kept != at {
                        // Moving the event moves the pointer; warping as well makes macOS drop the mouse's
                        // events for a moment, which froze the pointer against an edge.
                        CGEventSetLocation(event, kept);
                    }
                }
            }
        }
        _ => {}
    }
    event
}

impl Tap {
    fn new(bounds: Rect) -> Option<Tap> {
        const SESSION: u32 = 1;
        const HEAD: u32 = 0;
        const ACTIVE: u32 = 0;
        let mask =
            [KEY_DOWN, KEY_UP, FLAGS_CHANGED, SYSTEM_DEFINED].iter().chain(&MOVES).fold(0u64, |m, &kind| m | 1 << kind);
        // SAFETY: a callback of the right shape that keeps no state of its caller's.
        let port = unsafe { CGEventTapCreate(SESSION, HEAD, ACTIVE, mask, tapped, std::ptr::null_mut()) };
        if port.is_null() {
            ask_for_accessibility();
            return None;
        }
        PORT.store(port.cast_mut(), Ordering::SeqCst);
        if let Ok(mut b) = BOUNDS.lock() {
            *b = Some(bounds);
        }
        // SAFETY: the port just made, on the main run loop, which winit runs.
        let source = unsafe {
            let source = CFMachPortCreateRunLoopSource(std::ptr::null(), port, 0);
            CFRunLoopAddSource(CFRunLoopGetMain(), source, kCFRunLoopCommonModes);
            source
        };
        Some(Tap { port, source })
    }

    fn set_bounds(&self, bounds: Rect) {
        if let Ok(mut b) = BOUNDS.lock() {
            *b = Some(bounds);
        }
    }

    fn enable(&self, on: bool) {
        // SAFETY: our own tap.
        unsafe { CGEventTapEnable(self.port, on) };
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        PORT.store(std::ptr::null_mut(), Ordering::SeqCst);
        // SAFETY: our own tap and its source, taken off the run loop before they are released.
        unsafe {
            CGEventTapEnable(self.port, false);
            CFRunLoopRemoveSource(CFRunLoopGetMain(), self.source, kCFRunLoopCommonModes);
            CFMachPortInvalidate(self.port);
            CFRelease(self.source);
            CFRelease(self.port);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_media_key_stays_down_when_macos_stops_the_tap() {
        let stopped = || {
            for kind in [DISABLED_BY_TIMEOUT, DISABLED_BY_INPUT] {
                tapped(std::ptr::null(), kind, std::ptr::null(), std::ptr::null_mut());
            }
            take_media()
        };
        assert!(stopped().is_empty(), "the Mac has these keys");
        MEDIA.store(true, Ordering::SeqCst);
        let told = stopped();
        MEDIA.store(false, Ordering::SeqCst);
        assert_eq!(told.len(), 12);
        assert!((0xe8..=0xed).all(|usage| told.contains(&(usage, false))) && told.iter().all(|key| !key.1));
    }

    #[test]
    fn the_macs_pointer_is_hidden_and_shown_once_each() {
        let mut pointer = Pointer::default();
        let asked: Vec<_> = [false, true, true, true, false, false, true].map(|hide| pointer.turn(hide)).into();
        assert_eq!(asked, [None, Some(true), None, None, Some(false), None, Some(true)]);
        // Nothing is left to be shown when it is dropped, which would ask AppKit.
        pointer.turn(false);
    }

    #[test]
    fn the_pointer_is_on_the_window_to_its_very_edges_and_not_on_the_display_beside_it() {
        let frame = Rect { origin: Point { x: 0.0, y: 0.0 }, size: Size { width: 2056.0, height: 1329.0 } };
        for (x, y) in [(1000.0, 600.0), (0.0, 0.0), (2055.9, 1329.0), (0.0, 1329.0)] {
            assert!(within(Point { x, y }, frame), "{x} {y}");
        }
        for (x, y) in [(-1.0, 600.0), (2057.0, 600.0), (1000.0, -1.0), (1000.0, 1330.0)] {
            assert!(!within(Point { x, y }, frame), "{x} {y}");
        }
    }

    #[test]
    fn the_macs_media_keys_are_told_apart() {
        let event = |code: isize, state: isize| code << 16 | state << 8;
        assert_eq!(media_key(event(0, 0x0a)), Some((media::VOLUME_UP, true)));
        assert_eq!(media_key(event(1, 0x0b)), Some((media::VOLUME_DOWN, false)));
        assert_eq!(media_key(event(7, 0x0a)), Some((media::MUTE, true)));
        assert_eq!(media_key(event(3, 0x0a)), Some((media::BRIGHTNESS_DOWN, true)));
        assert_eq!(media_key(event(0, 0x0a) | 1), Some((media::VOLUME_UP, true)), "a repeat stays from the Mac");
        assert_eq!(media_key(event(16, 0x0a)), None, "play and pause stay with the Mac");
        assert_eq!(
            (media_code(176), media_code(144), media_code(0)),
            (Some(media::MIC_MUTE), Some(media::BRIGHTNESS_UP), None)
        );
    }

    #[test]
    fn no_media_key_goes_down_in_a_guest_whose_picture_is_frozen() {
        let pressed = || vec![(media::MUTE, true), (media::MUTE, false)];
        assert_eq!(for_guest(pressed(), false).collect::<Vec<_>>(), pressed());
        assert_eq!(for_guest(pressed(), true).collect::<Vec<_>>(), [(media::MUTE, false)]);
    }

    /// An event as the tap is handed one, made by AppKit, so that the messages are checked against its methods.
    #[test]
    fn a_media_key_is_read_from_an_event() {
        let data: isize = 2 << 16 | 0x0a << 8;
        // SAFETY: AppKit makes an event of its own kind, which lives while it is read.
        let read = unsafe {
            let made: Option<Retained<AnyObject>> = msg_send![
                class!(NSEvent),
                otherEventWithType: SYSTEM_DEFINED as usize,
                location: Point::default(),
                modifierFlags: 0usize,
                timestamp: 0f64,
                windowNumber: 0isize,
                context: std::ptr::null::<AnyObject>(),
                subtype: AUX_KEYS,
                data1: data,
                data2: -1isize
            ];
            let made = made.expect("an event");
            let under: *const CGEvent = msg_send![&*made, CGEvent];
            system_key(under.cast())
        };
        assert_eq!(read, Some((media::BRIGHTNESS_UP, true)));
    }

    #[test]
    fn the_pointer_stays_on_the_display_up_to_its_last_pixel() {
        let bounds = Rect { origin: Point { x: -1920.0, y: 0.0 }, size: Size { width: 1920.0, height: 1080.0 } };
        let at = |x, y| confine(Point { x, y }, bounds);
        assert!(at(-1000.0, 500.0) == Point { x: -1000.0, y: 500.0 });
        // The very edges are reachable.
        assert!(at(-1920.0, 500.0) == Point { x: -1920.0, y: 500.0 });
        assert!(at(-1.0, 1079.0 - 5.0) == Point { x: -1.0, y: 1074.0 });
        assert!(at(-1000.0, 0.0) == Point { x: -1000.0, y: 0.0 });
        assert!(at(-1000.0, 1079.0) == Point { x: -1000.0, y: 1079.0 });
        // Beyond them it stops at the last pixel.
        assert!(at(50.0, 500.0) == Point { x: -1.0, y: 500.0 });
        assert!(at(-9999.0, 500.0) == Point { x: -1920.0, y: 500.0 });
        assert!(at(-1000.0, -3.0) == Point { x: -1000.0, y: 0.0 });
        assert!(at(-1000.0, 9999.0) == Point { x: -1000.0, y: 1079.0 });
    }

    #[test]
    fn the_corner_pixels_are_left_for_macos_hot_corners_but_the_edge_stays() {
        let bounds = Rect { origin: Point { x: 0.0, y: 0.0 }, size: Size { width: 1920.0, height: 1080.0 } };
        let at = |x, y| confine(Point { x, y }, bounds);
        assert!(at(0.0, 0.0) == Point { x: 0.0, y: 1.0 });
        assert!(at(-50.0, -50.0) == Point { x: 0.0, y: 1.0 });
        assert!(at(1919.0, 0.0) == Point { x: 1919.0, y: 1.0 });
        assert!(at(0.0, 1079.0) == Point { x: 0.0, y: 1078.0 });
        assert!(at(5000.0, 5000.0) == Point { x: 1919.0, y: 1078.0 });
        // Next to a corner is not the corner.
        assert!(at(1.0, 0.0) == Point { x: 1.0, y: 0.0 });
        // Too small a display never leaves it.
        let tiny = Rect { origin: Point { x: 0.0, y: 0.0 }, size: Size { width: 1.0, height: 1.0 } };
        assert!(confine(Point { x: 9.0, y: 9.0 }, tiny) == Point { x: 0.0, y: 0.0 });
    }
}
