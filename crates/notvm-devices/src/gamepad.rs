//! The Mac's game controller, read through Apple's GameController framework, for the guest's USB gamepad, and the
//! second kind of pad a guest can be shown: an XInput one, as an Xbox 360's wired controller, which also rumbles.
//!
//! The framework hears of controllers on the main thread's run loop, which a machine with a window has and one without
//! does not, and it gives input only while this program is the one in front.
use crate::xhci::usb::{pad, PadState};
use objc2::rc::{autoreleasepool, Allocated, Retained};
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[link(name = "GameController", kind = "framework")]
extern "C" {}

/// An XInput pad's device descriptor, as an Xbox 360 wired controller (045e:028e) gives it, but for the size of the
/// control endpoint: 64 bytes, not 8, because our port is high speed and the real pad is full speed. Windows' own
/// XInput driver and Linux's `xpad` know the pad by these numbers and by its interface's class.
pub const XINPUT_DEVICE_DESC: [u8; 18] =
    [18, 1, 0x00, 0x02, 0xff, 0xff, 0xff, 64, 0x5e, 0x04, 0x8e, 0x02, 0x14, 0x01, 1, 2, 3, 1];

/// Its configuration: the controller's first interface alone (vendor class, subclass 0x5d, protocol 1), with the
/// vendor's descriptor and an interrupt endpoint each way. The real pad's headset and security interfaces are left out.
pub const XINPUT_CONFIG_DESC: [u8; 49] = [
    9, 2, 49, 0, 1, 1, 0, 0xa0, 250, // configuration
    9, 4, 0, 0, 2, 0xff, 0x5d, 0x01, 0, // interface
    17, 0x21, 0x00, 0x01, 0x01, 0x25, 0x81, 0x14, 0, 0, 0, 0, 0x13, 0x01, 0x08, 0, 0, // the vendor's
    7, 5, 0x81, 0x03, 32, 0, 4, // IN: what is held
    7, 5, 0x01, 0x03, 32, 0, 8, // OUT: rumble and the ring of lights
];

pub const XINPUT_REPORT: usize = 20;

/// What an XInput pad sends: its own order of buttons, the triggers, then the sticks with up positive.
pub fn xinput_report(held: &PadState) -> [u8; XINPUT_REPORT] {
    let mut report = [0; XINPUT_REPORT];
    report[1] = XINPUT_REPORT as u8;
    let mut buttons = 0u16;
    for (ours, theirs) in [(pad::UP, 0), (pad::DOWN, 1), (pad::LEFT, 2), (pad::RIGHT, 3)] {
        buttons |= u16::from(held.dpad & ours != 0) << theirs;
    }
    for (ours, theirs) in [
        (pad::START, 4),
        (pad::BACK, 5),
        (pad::L3, 6),
        (pad::R3, 7),
        (pad::LB, 8),
        (pad::RB, 9),
        (pad::GUIDE, 10),
        (pad::A, 12),
        (pad::B, 13),
        (pad::X, 14),
        (pad::Y, 15),
    ] {
        buttons |= u16::from(held.buttons & ours != 0) << theirs;
    }
    report[2..4].copy_from_slice(&buttons.to_le_bytes());
    report[4..6].copy_from_slice(&[held.triggers.0, held.triggers.1]);
    let axes = [held.left.0, held.left.1.saturating_neg(), held.right.0, held.right.1.saturating_neg()];
    for (at, axis) in axes.into_iter().enumerate() {
        report[6 + 2 * at..8 + 2 * at].copy_from_slice(&axis.to_le_bytes());
    }
    report
}

/// The motors a message to an XInput pad asks for (the large, slow one and the small, fast one), if it is about
/// rumble and not, say, the ring of lights.
pub fn xinput_rumble(message: &[u8]) -> Option<(u8, u8)> {
    match message {
        [0x00, 0x08, _, large, small, ..] => Some((*large, *small)),
        _ => None,
    }
}

/// What the guest last asked the motors to do, the large one in the high byte.
static RUMBLE: AtomicU16 = AtomicU16::new(0);

/// The guest asks its pad to rumble, or with two noughts to stop. [`watch`] passes it on to the Mac's controller.
pub fn rumble(large: u8, small: u8) {
    RUMBLE.store(u16::from_be_bytes([large, small]), Ordering::Relaxed);
}

#[cfg(test)]
pub(crate) fn rumbling() -> u16 {
    RUMBLE.load(Ordering::Relaxed)
}

/// The one strength a controller is driven with: the stronger of the two motors, from 0 to 1.
fn intensity(motors: u16) -> f32 {
    let [large, small] = motors.to_be_bytes();
    f32::from(large.max(small)) / 255.0
}

/// What a controller's elements say: sticks -1 to 1 with *up* positive, as the framework has it, triggers 0 to 1.
#[derive(Clone, Copy, Default)]
struct Raw {
    buttons: u16,
    dpad: u8,
    left: (f32, f32),
    right: (f32, f32),
    triggers: (f32, f32),
}

/// How far a trigger is pulled before it counts as a button.
const PULLED: f32 = 0.5;

fn state(raw: Raw) -> PadState {
    let axis = |v: f32| (v.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16;
    let trigger = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let mut buttons = raw.buttons;
    for (pulled, bit) in [(raw.triggers.0, pad::LT), (raw.triggers.1, pad::RT)] {
        if pulled > PULLED {
            buttons |= bit;
        }
    }
    PadState {
        buttons,
        dpad: raw.dpad,
        left: (axis(raw.left.0), axis(-raw.left.1)),
        right: (axis(raw.right.0), axis(-raw.right.1)),
        triggers: (trigger(raw.triggers.0), trigger(raw.triggers.1)),
    }
}

/// An object the property gives, which may be none.
macro_rules! get {
    ($of:expr, $name:ident) => {{
        let value: Option<Retained<AnyObject>> = msg_send![&*$of, $name];
        value
    }};
}

fn pressed(button: Option<Retained<AnyObject>>) -> bool {
    button.is_some_and(|b| {
        // SAFETY: a GCControllerButtonInput.
        let down: Bool = unsafe { msg_send![&*b, isPressed] };
        down.as_bool()
    })
}

fn value(input: Option<Retained<AnyObject>>) -> f32 {
    // SAFETY: a GCControllerButtonInput or GCControllerAxisInput, both of which have `value`.
    input.map_or(0.0, |i| unsafe { msg_send![&*i, value] })
}

#[link(name = "CoreHaptics", kind = "framework")]
extern "C" {
    static CHHapticEventTypeHapticContinuous: &'static AnyObject;
    static CHHapticEventParameterIDHapticIntensity: &'static AnyObject;
}

#[link(name = "GameController", kind = "framework")]
extern "C" {
    static GCHapticsLocalityDefault: &'static AnyObject;
}

/// How long one request to rumble lasts, in seconds, if the guest never says to stop.
const LONGEST: f64 = 30.0;

/// The motors of a controller, running. Stopped when dropped.
struct Motors {
    engine: Retained<AnyObject>,
    player: Retained<AnyObject>,
}

impl Motors {
    /// Start the controller's motors at this strength; nothing if it has none or the framework refuses.
    fn start(controller: &AnyObject, strength: f32) -> Option<Motors> {
        let none = std::ptr::null_mut::<*mut AnyObject>();
        autoreleasepool(|_| {
            // SAFETY: GameController's and CoreHaptics' classes and methods, with the types they declare. The objects
            // made with `alloc` and `init` are owned by the `Retained` that takes them.
            unsafe {
                let haptics = get!(controller, haptics)?;
                let engine: Option<Retained<AnyObject>> =
                    msg_send![&*haptics, createEngineWithLocality: GCHapticsLocalityDefault];
                let engine = engine?;
                let started: Bool = msg_send![&*engine, startAndReturnError: none];
                if !started.as_bool() {
                    return None;
                }
                let parameter: Allocated<AnyObject> = msg_send![class!(CHHapticEventParameter), alloc];
                let parameter: Option<Retained<AnyObject>> = msg_send![
                    parameter,
                    initWithParameterID: CHHapticEventParameterIDHapticIntensity,
                    value: strength
                ];
                let parameters: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*parameter?];
                let event: Allocated<AnyObject> = msg_send![class!(CHHapticEvent), alloc];
                let event: Option<Retained<AnyObject>> = msg_send![
                    event,
                    initWithEventType: CHHapticEventTypeHapticContinuous,
                    parameters: &*parameters,
                    relativeTime: 0.0f64,
                    duration: LONGEST
                ];
                let events: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*event?];
                let empty: Retained<AnyObject> = msg_send![class!(NSArray), array];
                let pattern: Allocated<AnyObject> = msg_send![class!(CHHapticPattern), alloc];
                let pattern: Option<Retained<AnyObject>> =
                    msg_send![pattern, initWithEvents: &*events, parameters: &*empty, error: none];
                let player: Option<Retained<AnyObject>> =
                    msg_send![&*engine, createPlayerWithPattern: &*pattern?, error: none];
                let player = player?;
                let playing: Bool = msg_send![&*player, startAtTime: 0.0f64, error: none];
                playing.as_bool().then_some(Motors { engine, player })
            }
        })
    }
}

impl Drop for Motors {
    fn drop(&mut self) {
        let none = std::ptr::null_mut::<*mut AnyObject>();
        // SAFETY: a CHHapticPatternPlayer and its CHHapticEngine.
        unsafe {
            let _: Bool = msg_send![&*self.player, stopAtTime: 0.0f64, error: none];
            let _: () =
                msg_send![&*self.engine, stopWithCompletionHandler: std::ptr::null::<block2::Block<dyn Fn()>>()];
        }
    }
}

/// The first controller with two sticks, and its `GCExtendedGamepad`.
fn first() -> Option<(Retained<AnyObject>, Retained<AnyObject>)> {
    autoreleasepool(|_| {
        // SAFETY: the class and properties are GameController's, asked for as declared there.
        unsafe {
            let all: Retained<AnyObject> = msg_send![class!(GCController), controllers];
            let count: usize = msg_send![&*all, count];
            (0..count).find_map(|i| {
                let controller: Retained<AnyObject> = msg_send![&*all, objectAtIndex: i];
                let gamepad = get!(controller, extendedGamepad)?;
                Some((controller, gamepad))
            })
        }
    })
}

/// What the first controller holds, if one is connected.
fn read(found: Option<&(Retained<AnyObject>, Retained<AnyObject>)>) -> Option<Raw> {
    // SAFETY: `first` gives a GCExtendedGamepad.
    autoreleasepool(|_| found.map(|(_, gamepad)| unsafe { elements(gamepad) }))
}

/// What a `GCExtendedGamepad` says is held.
///
/// # Safety
/// `gamepad` must be one.
unsafe fn elements(gamepad: &AnyObject) -> Raw {
    let mut raw = Raw::default();
    for (button, bit) in [
        (get!(gamepad, buttonA), pad::A),
        (get!(gamepad, buttonB), pad::B),
        (get!(gamepad, buttonX), pad::X),
        (get!(gamepad, buttonY), pad::Y),
        (get!(gamepad, leftShoulder), pad::LB),
        (get!(gamepad, rightShoulder), pad::RB),
        (get!(gamepad, buttonOptions), pad::BACK),
        (get!(gamepad, buttonMenu), pad::START),
        (get!(gamepad, buttonHome), pad::GUIDE),
        (get!(gamepad, leftThumbstickButton), pad::L3),
        (get!(gamepad, rightThumbstickButton), pad::R3),
    ] {
        if pressed(button) {
            raw.buttons |= bit;
        }
    }
    if let Some(dpad) = get!(gamepad, dpad) {
        for (button, bit) in [
            (get!(dpad, up), pad::UP),
            (get!(dpad, right), pad::RIGHT),
            (get!(dpad, down), pad::DOWN),
            (get!(dpad, left), pad::LEFT),
        ] {
            if pressed(button) {
                raw.dpad |= bit;
            }
        }
    }
    let stick = |stick: Option<Retained<AnyObject>>| match stick {
        Some(s) => (value(get!(s, xAxis)), value(get!(s, yAxis))),
        None => (0.0, 0.0),
    };
    raw.left = stick(get!(gamepad, leftThumbstick));
    raw.right = stick(get!(gamepad, rightThumbstick));
    raw.triggers = (value(get!(gamepad, leftTrigger)), value(get!(gamepad, rightTrigger)));
    raw
}

/// Give `send` what the Mac's controller holds, whenever that changes, until the process ends. While `focused` is off,
/// or with no controller, nothing is held. Only changes are sent, so that what `notvm ctl` puts there stays until the
/// controller is touched. The controller rumbles as the guest last asked, under the same condition.
pub fn watch(focused: Arc<AtomicBool>, send: impl Fn(PadState) + Send + 'static) {
    std::thread::spawn(move || {
        let mut last = PadState::default();
        let (mut motors, mut running) = (None, 0);
        loop {
            let controller = first();
            let found = read(controller.as_ref());
            let wanted = match &controller {
                Some(_) if focused.load(Ordering::Relaxed) => RUMBLE.load(Ordering::Relaxed),
                _ => 0,
            };
            if wanted != running {
                // One player for one strength: the old one is stopped before the next starts.
                drop(motors.take());
                if let (Some((controller, _)), true) = (&controller, wanted != 0) {
                    motors = Motors::start(controller, intensity(wanted));
                }
                running = wanted;
            }
            let now = match found {
                Some(raw) if focused.load(Ordering::Relaxed) => state(raw),
                _ => PadState::default(),
            };
            if now != last {
                send(now);
                last = now;
            }
            // Often enough for a game, and hardly at all while there is nothing to read.
            std::thread::sleep(Duration::from_millis(if found.is_some() { 8 } else { 1000 }));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Against the framework's own classes: a controller made in software, which needs no hardware.
    #[test]
    fn a_controller_is_read_as_the_framework_has_it() {
        autoreleasepool(|_| {
            // SAFETY: GameController's methods, with the types it declares for them.
            unsafe {
                let made: Retained<AnyObject> = msg_send![class!(GCController), controllerWithExtendedGamepad];
                let gamepad = get!(made, extendedGamepad).expect("an extended gamepad");
                assert_eq!(state(elements(&gamepad)), PadState::default());
                for name in [get!(gamepad, buttonA), get!(gamepad, rightShoulder), get!(gamepad, leftTrigger)] {
                    let _: () = msg_send![&*name.expect("a button"), setValue: 1.0f32];
                }
                let stick = get!(gamepad, leftThumbstick).expect("a stick");
                let _: () = msg_send![&*stick, setValueForXAxis: 1.0f32, yAxis: 0.0f32];
                let dpad = get!(gamepad, dpad).expect("a direction pad");
                let _: () = msg_send![&*dpad, setValueForXAxis: 0.0f32, yAxis: 1.0f32];
                let held = state(elements(&gamepad));
                assert_eq!(held.buttons, pad::A | pad::RB | pad::LT);
                assert_eq!(held.dpad, pad::UP);
                assert_eq!((held.left, held.triggers), ((32767, 0), (255, 0)));
                // One made in software has no motors, which is no fault.
                assert!(Motors::start(&made, 1.0).is_none());
            }
        });
        // Whatever is plugged in, or nothing.
        let _ = read(first().as_ref());
    }

    #[test]
    fn a_controllers_values_become_a_report() {
        assert_eq!(state(Raw::default()), PadState::default());
        let got = state(Raw {
            buttons: pad::A,
            dpad: pad::LEFT,
            left: (1.0, 1.0),
            right: (-1.0, -0.5),
            triggers: (1.0, 0.25),
        });
        assert_eq!(got.buttons, pad::A | pad::LT);
        assert_eq!(got.dpad, pad::LEFT);
        // Up on the controller is up in the guest, which counts downwards.
        assert_eq!(got.left, (32767, -32767));
        assert_eq!(got.right, (-32767, 16384));
        assert_eq!(got.triggers, (255, 64));
        // Out of range, as a worn stick can be.
        assert_eq!(state(Raw { left: (2.0, -3.0), ..Raw::default() }).left, (32767, 32767));
    }

    /// The descriptors of a wired Xbox 360 controller as `lsusb -v` prints them, the first interface's part.
    #[test]
    fn the_xinput_descriptors_are_an_xbox_360_pads() {
        let d = XINPUT_DEVICE_DESC;
        assert_eq!(usize::from(d[0]), d.len());
        assert_eq!((u16::from_le_bytes([d[8], d[9]]), u16::from_le_bytes([d[10], d[11]])), (0x045e, 0x028e));
        assert_eq!(d[4..7], [0xff, 0xff, 0xff]);
        assert_eq!(d[7], 64, "what USB 2.0 asks of a high-speed device");
        let c = XINPUT_CONFIG_DESC;
        assert_eq!(usize::from(u16::from_le_bytes([c[2], c[3]])), c.len());
        // Every descriptor's length leads to the next, and ends where the whole does.
        let (mut at, mut kinds) = (0, Vec::new());
        while at < c.len() {
            kinds.push(c[at + 1]);
            at += usize::from(c[at]);
        }
        assert_eq!((at, kinds), (c.len(), vec![2, 4, 0x21, 5, 5]));
        assert_eq!(c[14..17], [0xff, 0x5d, 0x01], "what XInput and xpad match");
    }

    #[test]
    fn an_xinput_report_has_its_own_order_and_up_positive() {
        let neutral = xinput_report(&PadState::default());
        assert_eq!(neutral[..4], [0, 20, 0, 0]);
        assert_eq!(neutral[4..], [0; 16]);
        let held = PadState {
            buttons: pad::A | pad::Y | pad::START,
            dpad: pad::UP | pad::RIGHT,
            left: (100, -32767),
            right: (-1, i16::MIN),
            triggers: (7, 255),
        };
        let r = xinput_report(&held);
        assert_eq!(u16::from_le_bytes([r[2], r[3]]), 1 << 0 | 1 << 3 | 1 << 4 | 1 << 12 | 1 << 15);
        assert_eq!(r[4..6], [7, 255]);
        let axis = |at: usize| i16::from_le_bytes([r[at], r[at + 1]]);
        assert_eq!([axis(6), axis(8), axis(10), axis(12)], [100, 32767, -1, 32767]);
    }

    /// The messages Linux's `xpad` sends for rumble and for the ring of lights.
    #[test]
    fn only_a_rumble_message_moves_the_motors() {
        assert_eq!(xinput_rumble(&[0, 8, 0, 0xc0, 0x40, 0, 0, 0]), Some((0xc0, 0x40)));
        assert_eq!(xinput_rumble(&[1, 3, 2]), None);
        assert_eq!(xinput_rumble(&[0, 8]), None);
        assert_eq!(intensity(0), 0.0);
        assert_eq!(intensity(0x00ff), 1.0);
        assert_eq!(intensity(0x8033), f32::from(0x80u8) / 255.0);
    }
}
