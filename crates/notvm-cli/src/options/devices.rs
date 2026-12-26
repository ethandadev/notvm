//! The USB devices, sound and pointer.

use super::{refuse, Args};

/// Take `k` if it is one of this group's options, reading its value with `val`.
pub(super) fn take(a: &mut Args, k: &str, val: &mut dyn FnMut() -> String) -> bool {
    match k {
        "--pointer" => match val().as_str() {
            "tablet" => (a.tablet, a.touchpad) = (true, false),
            "mouse" => (a.tablet, a.touchpad) = (false, false),
            "touchpad" => (a.tablet, a.touchpad) = (false, true),
            _ => refuse(k),
        },
        "--no-usb" => a.usb = false,
        "--no-audio" => a.audio = false,
        "--microphone" => a.microphone = true,
        "--camera" => a.camera = true,
        "--fingerprint" => a.fingerprint = true,
        "--fingerprint-ctl-only" => (a.fingerprint, a.fingerprint_ctl_only) = (true, true),
        "--usb" => match val().as_str() {
            "list" => list_usb(),
            id => a.usb_devices.push(notvm_devices::libusb::parse_id(id).unwrap_or_else(|| refuse(k))),
        },
        "--usb-image" => a.usb_images.push(val()),
        "--gamepad" => a.gamepad = true,
        "--gamepad-kind" => match val().as_str() {
            "hid" => (a.gamepad, a.xinput) = (true, false),
            "xinput" => (a.gamepad, a.xinput) = (true, true),
            _ => refuse(k),
        },
        "--light-sensor" => a.light_sensor = true,
        "--fan-noise" => a.fan_noise = true,
        _ => return false,
    }
    true
}

pub(super) fn list_usb() -> ! {
    match notvm_devices::libusb::list() {
        Ok(lines) if lines.is_empty() => println!("no USB devices are plugged in"),
        Ok(lines) => lines.iter().for_each(|l| println!("{l}")),
        Err(e) => {
            eprintln!("notvm: {e}");
            std::process::exit(1);
        }
    }
    std::process::exit(0);
}
