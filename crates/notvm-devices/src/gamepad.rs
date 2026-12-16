//! The Mac's game controller, read through Apple's GameController framework, for the guest's USB gamepad.
//!
//! The framework hears of controllers on the main thread's run loop, which a machine with a window has and one without
//! does not, and it gives input only while this program is the one in front.
use crate::xhci::usb::{pad, PadState};
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[link(name = "GameController", kind = "framework")]
extern "C" {}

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

/// What the first controller with two sticks holds, if one is connected.
fn read() -> Option<Raw> {
    autoreleasepool(|_| {
        // SAFETY: the class and properties are GameController's, asked for as declared there.
        unsafe {
            let all: Retained<AnyObject> = msg_send![class!(GCController), controllers];
            let count: usize = msg_send![&*all, count];
            let gamepad = (0..count).find_map(|i| {
                let controller: Retained<AnyObject> = msg_send![&*all, objectAtIndex: i];
                get!(controller, extendedGamepad)
            })?;
            Some(elements(&gamepad))
        }
    })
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
/// controller is touched.
pub fn watch(focused: Arc<AtomicBool>, send: impl Fn(PadState) + Send + 'static) {
    std::thread::spawn(move || {
        let mut last = PadState::default();
        loop {
            let found = read();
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
            }
        });
        // Whatever is plugged in, or nothing.
        let _ = read();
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
}
