//! Live Screen: the picture in a window is held still, and its text, links and objects can be taken from it.
//!
//! The machine goes on running; only what its window shows is held. macOS's own view for this (VisionKit's) is made by
//! a small library in Swift, `libNotvmLive.dylib` (app/Sources/NotvmLive), which is loaded when a picture is first
//! frozen, so that a machine whose picture never is has nothing of it. The view lies over the window's own, takes the
//! whole keyboard and pointer, and tells us when it is done and which link was clicked.

use crate::input::Input;
use crate::view::{Area, Zoom};
use crate::App;
use std::ffi::{c_char, c_void, CStr};
use std::ptr::NonNull;
use std::sync::{Mutex, OnceLock};
use winit::event::WindowEvent;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{CursorGrabMode, Window};

/// What the library is called, in an app and in a checkout.
pub const LIBRARY: &str = "libNotvmLive.dylib";

type Loader = Box<dyn Fn() -> *mut c_void + Send + Sync>;
type Opener = Box<dyn Fn(&str) + Send + Sync>;
static LOADER: OnceLock<Loader> = OnceLock::new();
static OPENER: OnceLock<Opener> = OnceLock::new();

/// Have the library opened with `load`, which gives what `dlopen` does. Called when it is first needed.
pub fn load_with(load: impl Fn() -> *mut c_void + Send + Sync + 'static) {
    let _ = LOADER.set(Box::new(load));
}

/// Have the links that are clicked in a frozen picture opened with `open`.
pub fn open_links_with(open: impl Fn(&str) + Send + Sync + 'static) {
    let _ = OPENER.set(Box::new(open));
}

/// Whether this machine has a window whose picture can be held. Loads nothing, so it does not know the Mac's part.
pub fn has_window() -> bool {
    LOADER.get().is_some()
}

const DONE: i32 = 1;
const LINK: i32 = 2;

type Tell = extern "C" fn(*mut c_void, i32, *const c_char);
type Begin = unsafe extern "C" fn(
    *mut c_void,
    *const u32,
    isize,
    isize,
    f64,
    f64,
    f64,
    f64,
    bool,
    *mut c_void,
    Tell,
) -> *mut c_void;

/// The library's functions, as `app/Sources/NotvmLive/Interface.swift` has them.
struct Library {
    begin: Begin,
    place: unsafe extern "C" fn(*mut c_void, f64, f64, f64, f64),
    focus: unsafe extern "C" fn(*mut c_void),
    end: unsafe extern "C" fn(*mut c_void),
}

extern "C" {
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
}

impl Library {
    /// The library, which is loaded the first time.
    fn get() -> Option<&'static Library> {
        static LIBRARY: OnceLock<Option<Library>> = OnceLock::new();
        LIBRARY.get_or_init(|| Library::of(LOADER.get()?())).as_ref()
    }

    fn of(library: *mut c_void) -> Option<Library> {
        if library.is_null() {
            return None;
        }
        let find = |name: &CStr| {
            // SAFETY: a library that is open, and a null-terminated name.
            NonNull::new(unsafe { dlsym(library, name.as_ptr()) })
        };
        // SAFETY: the functions of these names have these shapes: the library is built with this program.
        unsafe {
            Some(Library {
                begin: std::mem::transmute::<NonNull<c_void>, Begin>(find(c"notvm_live_begin")?),
                place: std::mem::transmute::<NonNull<c_void>, unsafe extern "C" fn(*mut c_void, f64, f64, f64, f64)>(
                    find(c"notvm_live_place")?,
                ),
                focus: std::mem::transmute::<NonNull<c_void>, unsafe extern "C" fn(*mut c_void)>(find(
                    c"notvm_live_focus",
                )?),
                end: std::mem::transmute::<NonNull<c_void>, unsafe extern "C" fn(*mut c_void)>(find(
                    c"notvm_live_end",
                )?),
            })
        }
    }
}

/// Set by the library, on the main thread and in the middle of handling an event, for the window to look at when the
/// event is over.
#[derive(Default)]
struct Told(Mutex<bool>);

extern "C" fn told(context: *mut c_void, what: i32, text: *const c_char) {
    match what {
        // SAFETY: the `Told` that the picture was begun with, which outlives it.
        DONE => *unsafe { &*(context as *const Told) }.0.lock().unwrap() = true,
        LINK if !text.is_null() => {
            // SAFETY: a null-terminated text, valid during the call.
            let link = unsafe { CStr::from_ptr(text) }.to_string_lossy();
            if let Some(open) = OPENER.get() {
                open(&link);
            }
        }
        _ => {}
    }
}

/// A picture that is held, in the window of the monitor `number`.
pub(crate) struct Frozen {
    pub number: usize,
    library: &'static Library,
    view: NonNull<c_void>,
    told: Box<Told>,
}

impl Frozen {
    /// Hold `pixels`, `size` of them, over `window`, which shows them in `area` (in points). Says why if it cannot.
    pub fn begin(
        number: usize,
        window: &Window,
        pixels: &[u32],
        size: (u32, u32),
        area: Area,
        held: bool,
    ) -> Result<Frozen, &'static str> {
        let Ok(RawWindowHandle::AppKit(handle)) = window.window_handle().map(|h| h.as_raw()) else {
            return Err("This window cannot be frozen");
        };
        assert!(pixels.len() >= size.0 as usize * size.1 as usize);
        let library = Library::get().ok_or("Live Screen is not in this copy of notvm")?;
        let told = Box::<Told>::default();
        // SAFETY: the window's live view, on the main thread; as many pixels as the size says, which are copied; and a
        // context that is kept until the view is ended.
        let view = unsafe {
            (library.begin)(
                handle.ns_view.as_ptr(),
                pixels.as_ptr(),
                size.0 as isize,
                size.1 as isize,
                area.x,
                area.y,
                area.width,
                area.height,
                held,
                (&raw const *told).cast_mut().cast(),
                self::told,
            )
        };
        let view = NonNull::new(view).ok_or("Live Screen is not available on this Mac")?;
        Ok(Frozen { number, library, view, told })
    }

    /// Whether it is to go: it was let go of, or ended with a key or a click.
    pub fn done(&self) -> bool {
        *self.told.0.lock().unwrap()
    }

    pub fn place(&self, area: Area) {
        // SAFETY: the live view, on the main thread.
        unsafe { (self.library.place)(self.view.as_ptr(), area.x, area.y, area.width, area.height) };
    }

    /// Have the keyboard again, after the window's own view was given it.
    pub fn focus(&self) {
        // SAFETY: as above.
        unsafe { (self.library.focus)(self.view.as_ptr()) };
    }
}

impl Drop for Frozen {
    fn drop(&mut self) {
        // SAFETY: as above. It is not used, nor does it tell anything, after this.
        unsafe { (self.library.end)(self.view.as_ptr()) };
    }
}

/// Where the pixels of a picture of `picture` show, in points, when its layer is given `area` in the window's pixels.
/// Fitted, that is the middle of the area, as wide or as high as it.
pub(crate) fn exactly(area: Area, picture: (u32, u32), zoom: Zoom, scale: f64) -> Area {
    let mut on = area;
    if zoom == Zoom::Fit && picture.0 > 0 && picture.1 > 0 {
        let (width, height) = (f64::from(picture.0), f64::from(picture.1));
        let factor = (area.width / width).min(area.height / height);
        on.width = width * factor;
        on.height = height * factor;
        on.x += (area.width - on.width) / 2.0;
        on.y += (area.height - on.height) / 2.0;
    }
    Area { x: on.x / scale, y: on.y / scale, width: on.width / scale, height: on.height / scale }
}

/// Whether `event` is one that would reach the machine, which none does while a picture is held. The view over the
/// picture has the keys and clicks already; this is for what the window's own view hears all the same.
pub(crate) fn withheld(event: &WindowEvent) -> bool {
    matches!(
        event,
        WindowEvent::KeyboardInput { .. }
            | WindowEvent::Ime(_)
            | WindowEvent::MouseInput { .. }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::PinchGesture { .. }
            | WindowEvent::CursorMoved { .. }
    )
}

impl<I: Input> App<I> {
    /// Hold the picture of the window in front, or let the one that is held go. `held` says that the shortcut is down.
    pub(crate) fn freeze(&mut self, held: bool) {
        if self.frozen.is_some() {
            return self.thaw();
        }
        let number = self.current;
        // Nothing stays pressed in the guest, and a captured pointer is free.
        self.input.release_all();
        let (fit, immersed) = (self.fit_of(number), self.immersed(number));
        let screen = &mut self.screens[number];
        screen.hold();
        let begun = match (&screen.window, screen.exact_area(fit, immersed)) {
            (Some((window, _)), Some(area)) => {
                Frozen::begin(number, window, screen.on_show(), screen.picture, area, held)
            }
            _ => return,
        };
        match begun {
            Ok(frozen) => {
                self.frozen = Some(frozen);
                self.update_capture();
            }
            Err(why) => {
                self.screens[number].let_go();
                self.give_back();
                self.hint(number, format!("{why}."));
            }
        }
    }

    /// Show the machine as it is again, and give it the keyboard and the pointer back.
    pub(crate) fn thaw(&mut self) {
        let Some(frozen) = self.frozen.take() else { return };
        self.screens[frozen.number].let_go();
        drop(frozen);
        self.give_back();
    }

    fn give_back(&mut self) {
        // The pointer was elsewhere meanwhile: that is no motion over the picture, which might take the mouse.
        self.hovered = None;
        if self.immersive.is_some() {
            self.input.set_immersive(self.current == 0);
        }
        self.update_capture();
    }

    /// Follow what the window's own view and the user did to the picture that is held: the view underneath was given
    /// the keyboard, another of the machine's windows was gone to, or the picture was let go of.
    pub(crate) fn tend_frozen(&mut self) {
        if self.frozen.as_ref().is_some_and(|frozen| frozen.done() || frozen.number != self.current) {
            self.thaw();
        }
    }

    /// The Mac's pointer is needed on a picture that is held.
    pub(crate) fn show_pointer(&self) {
        for (number, screen) in self.screens.iter().enumerate() {
            let Some((window, _)) = &screen.window else { continue };
            if number == self.current {
                let _ = window.set_cursor_grab(CursorGrabMode::None);
            }
            window.set_cursor_visible(true);
            window.set_title(&crate::screen::title(&self.title, number));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Area = Area { x: 0.0, y: 0.0, width: 2000.0, height: 1000.0 };

    #[test]
    fn a_fitted_picture_is_where_its_layer_puts_it() {
        // Of the window's shape, all of it; narrower, in the middle; and in points, half as many on a Retina display.
        assert_eq!(exactly(WINDOW, (2000, 1000), Zoom::Fit, 1.0), WINDOW);
        let middle = exactly(WINDOW, (800, 800), Zoom::Fit, 2.0);
        assert_eq!(middle, Area { x: 250.0, y: 0.0, width: 500.0, height: 500.0 });
        // Below the strip beside a notch.
        let under = Area { y: 76.0, height: 924.0, ..WINDOW };
        assert_eq!(exactly(under, (2000, 924), Zoom::Fit, 2.0).y, 38.0);
    }

    #[test]
    fn a_picture_at_its_own_size_keeps_the_place_it_was_given() {
        // Cut off at the edges, which begin outside the window.
        let cut = Area { x: -600.0, y: -300.0, width: 3200.0, height: 1600.0 };
        let on = exactly(cut, (1600, 800), Zoom::Double, 2.0);
        assert_eq!(on, Area { x: -300.0, y: -150.0, width: 1600.0, height: 800.0 });
    }

    #[test]
    fn a_library_that_is_not_there_is_none() {
        assert!(Library::of(std::ptr::null_mut()).is_none());
    }

    #[test]
    fn what_the_library_tells_is_seen_afterwards() {
        let context = Box::<Told>::default();
        let pointer = (&raw const *context).cast_mut().cast();
        told(pointer, 7, std::ptr::null());
        told(pointer, LINK, std::ptr::null());
        assert!(!*context.0.lock().unwrap());
        told(pointer, DONE, std::ptr::null());
        assert!(*context.0.lock().unwrap());
    }

    #[test]
    fn keys_clicks_and_the_pointer_are_withheld_and_the_window_is_not() {
        let device_id = winit::event::DeviceId::dummy();
        let state = winit::event::ElementState::Pressed;
        let position = (1.0, 1.0).into();
        for event in [
            WindowEvent::MouseInput { device_id, state, button: winit::event::MouseButton::Left },
            WindowEvent::CursorMoved { device_id, position },
            WindowEvent::Ime(winit::event::Ime::Commit("a".into())),
            WindowEvent::PinchGesture { device_id, delta: 0.1, phase: winit::event::TouchPhase::Moved },
        ] {
            assert!(withheld(&event), "{event:?}");
        }
        for event in [WindowEvent::Focused(true), WindowEvent::CloseRequested, WindowEvent::Resized((9, 9).into())] {
            assert!(!withheld(&event), "{event:?}");
        }
    }
}
