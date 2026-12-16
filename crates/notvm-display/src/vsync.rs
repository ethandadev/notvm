//! The screen's refreshes, from a display link of the window's view (`CADisplayLink`, macOS 14 and later), which
//! follows the window from screen to screen.
//!
//! The link only says when the refreshes are; the window's own timer wakes it for a picture that is waiting, so a
//! link that stops (the window covered or minimised) loses nothing. It runs only while pictures are being shown,
//! rather than wake an idle Mac 120 times a second.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{class, define_class, msg_send, sel, AllocAnyThread, DefinedClass};
use std::cell::Cell;
use std::time::{Duration, Instant};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

/// How long after the last picture the link is left running.
const LINGER: Duration = Duration::from_millis(500);

#[link(name = "QuartzCore", kind = "framework")]
extern "C" {
    /// The clock a display link's timestamps are on, in seconds.
    fn CACurrentMediaTime() -> f64;
}

#[link(name = "Foundation", kind = "framework")]
extern "C" {
    static NSRunLoopCommonModes: *const AnyObject;
}

/// A refresh: when it was, on the link's clock, and how long to the next.
#[derive(Clone, Copy)]
struct Tick {
    at: f64,
    period: f64,
}

define_class!(
    // SAFETY: NSObject asks nothing of its subclasses, and this one has no `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "NotvmTicks"]
    #[ivars = Cell<Option<Tick>>]
    struct Ticks;

    impl Ticks {
        #[unsafe(method(tick:))]
        fn tick(&self, link: &AnyObject) {
            // SAFETY: the link that is calling, and properties of its own.
            let (at, next): (f64, f64) = unsafe { (msg_send![link, timestamp], msg_send![link, targetTimestamp]) };
            self.ivars().set(Some(Tick { at, period: next - at }));
        }
    }
);

pub struct Vsync {
    link: Retained<AnyObject>,
    ticks: Retained<Ticks>,
    /// When a picture was last shown, while the link runs.
    busy: Option<Instant>,
}

impl Vsync {
    /// Follow the screen that `window` is on. Must be called on the main thread.
    pub fn new(window: &Window) -> Option<Vsync> {
        let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else { return None };
        Vsync::of(handle.ns_view.as_ptr() as *mut AnyObject, |view, ticks| {
            // SAFETY: a live view, and a target that has the method named. Asked first: it came with macOS 14.
            unsafe {
                let can: bool = msg_send![view, respondsToSelector: sel!(displayLinkWithTarget:selector:)];
                can.then(|| msg_send![view, displayLinkWithTarget: ticks, selector: sel!(tick:)]).flatten()
            }
        })
    }

    /// The link `make` gets from `source`, running on the current thread's run loop.
    fn of(
        source: *mut AnyObject,
        make: impl FnOnce(&AnyObject, &Ticks) -> Option<Retained<AnyObject>>,
    ) -> Option<Vsync> {
        // SAFETY: a live object of AppKit's, or null.
        let source = unsafe { source.as_ref() }?;
        let ticks = Ticks::alloc().set_ivars(Cell::new(None));
        // SAFETY: NSObject's initialiser.
        let ticks: Retained<Ticks> = unsafe { msg_send![super(ticks), init] };
        let link = make(source, &ticks)?;
        // SAFETY: the current run loop, and a link not yet on one.
        unsafe {
            let run_loop: Retained<AnyObject> = msg_send![class!(NSRunLoop), currentRunLoop];
            let _: () = msg_send![&*link, addToRunLoop: &*run_loop, forMode: NSRunLoopCommonModes];
        }
        Some(Vsync { link, ticks, busy: Some(Instant::now()) })
    }

    /// A picture was shown: the refreshes are wanted.
    pub fn shown(&mut self, now: Instant) {
        if self.busy.is_none() {
            self.set_paused(false);
        }
        self.busy = Some(now);
    }

    /// The newest refresh heard of since the last time of asking, and the time to the one after it.
    pub fn poll(&mut self, now: Instant) -> Option<(Instant, Duration)> {
        if self.busy.is_some_and(|shown| now.saturating_duration_since(shown) >= LINGER) {
            self.busy = None;
            self.set_paused(true);
        }
        let tick = self.ticks.ivars().take()?;
        // SAFETY: reads a clock.
        let media = unsafe { CACurrentMediaTime() };
        read(tick, Instant::now(), media)
    }

    fn set_paused(&self, paused: bool) {
        // SAFETY: our own link.
        unsafe {
            let _: () = msg_send![&*self.link, setPaused: paused];
        }
    }
}

impl Drop for Vsync {
    fn drop(&mut self) {
        // SAFETY: our own link, which lets go of its target and run loop.
        unsafe {
            let _: () = msg_send![&*self.link, invalidate];
        }
    }
}

/// A tick in the terms of [`Instant`], given what both clocks read now. `None` for one that makes no sense.
fn read(tick: Tick, now: Instant, media: f64) -> Option<(Instant, Duration)> {
    // A refresh a second long or more is no screen's.
    let period = Duration::try_from_secs_f64(tick.period).ok().filter(|p| !p.is_zero() && p.as_secs() == 0)?;
    let ago = media - tick.at;
    let apart = Duration::try_from_secs_f64(ago.abs()).ok()?;
    let at = if ago < 0.0 { now.checked_add(apart)? } else { now.checked_sub(apart)? };
    Some((at, period))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tick_is_put_on_our_clock() {
        let now = Instant::now() + Duration::from_secs(10);
        let ms = Duration::from_millis;
        let (at, period) = read(Tick { at: 99.5, period: 0.008 }, now, 100.0).unwrap();
        assert_eq!((now - at, period), (ms(500), ms(8)));
        let (at, _) = read(Tick { at: 100.25, period: 0.008 }, now, 100.0).unwrap();
        assert_eq!(at - now, ms(250));
    }

    #[test]
    fn a_tick_that_makes_no_sense_is_dropped() {
        let now = Instant::now() + Duration::from_secs(10);
        for period in [0.0, -0.01, 1.0, f64::NAN, f64::INFINITY] {
            assert!(read(Tick { at: 1.0, period }, now, 1.0).is_none(), "{period}");
        }
        assert!(read(Tick { at: f64::NAN, period: 0.008 }, now, 1.0).is_none());
    }

    /// Hears a real link, from the main screen rather than a window, so that nothing appears.
    #[test]
    #[ignore = "needs a screen that is on"]
    fn a_link_of_the_main_screen_tells_of_its_refreshes() {
        #[link(name = "AppKit", kind = "framework")]
        extern "C" {}
        // SAFETY: the main screen, which answers these; a test thread has a run loop of its own to turn.
        unsafe {
            let screen: *mut AnyObject = msg_send![class!(NSScreen), mainScreen];
            let mut vsync = Vsync::of(
                screen,
                |screen, ticks| msg_send![screen, displayLinkWithTarget: ticks, selector: sel!(tick:)],
            )
            .expect("a link");
            let run_loop: Retained<AnyObject> = msg_send![class!(NSRunLoop), currentRunLoop];
            let until: Retained<AnyObject> = msg_send![class!(NSDate), dateWithTimeIntervalSinceNow: 0.3f64];
            let _: () = msg_send![&*run_loop, runUntilDate: &*until];
            let now = Instant::now();
            let (at, period) = vsync.poll(now).expect("a tick");
            println!("period {period:?}, {:?} ago", now.saturating_duration_since(at));
            assert!(period < Duration::from_millis(50));
            assert!(now.saturating_duration_since(at) < Duration::from_millis(100));
        }
    }
}
