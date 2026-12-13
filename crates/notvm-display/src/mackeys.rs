//! Keys that winit does not name by their place on the keyboard.
//!
//! On ISO (European) keyboards macOS has two codes the other way round from their places, and winit calls both
//! `Backquote`: 0x0a is the key left of 1, and 0x32, which elsewhere is that key, is the one left of Z. The keys that
//! only Japanese keyboards have it does not name at all.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use winit::keyboard::{KeyCode, NativeKeyCode, PhysicalKey};

#[link(name = "Carbon", kind = "framework")]
extern "C" {
    fn LMGetKbdType() -> u8;
    fn KBGetLayoutType(keyboard: i16) -> u32;
}

const ISO: u32 = u32::from_be_bytes(*b"ISO ");
/// The code of the key left of Z on an ISO keyboard, and of the one left of 1 on others.
const GRAVE: u16 = 0x32;

/// The key `physical` stands for, asked while its event is being handled.
pub fn key_code(physical: PhysicalKey) -> Option<KeyCode> {
    // Only the key winit merges with another needs to be looked at further.
    let merged = physical == PhysicalKey::Code(KeyCode::Backquote) && iso();
    place(physical, merged.then(current_code).flatten())
}

/// `on_iso` is macOS's code for the key, if the keyboard is an ISO one and winit's name does not settle it.
fn place(physical: PhysicalKey, on_iso: Option<u16>) -> Option<KeyCode> {
    match physical {
        PhysicalKey::Code(KeyCode::Backquote) if on_iso == Some(GRAVE) => Some(KeyCode::IntlBackslash),
        PhysicalKey::Code(code) => Some(code),
        PhysicalKey::Unidentified(NativeKeyCode::MacOS(code)) => match code {
            0x5e => Some(KeyCode::IntlRo),
            0x5f => Some(KeyCode::NumpadComma),
            0x66 => Some(KeyCode::Lang2), // Eisu
            0x68 => Some(KeyCode::Lang1), // Kana
            _ => None,
        },
        PhysicalKey::Unidentified(_) => None,
    }
}

/// Whether the keyboard last used is an ISO one.
fn iso() -> bool {
    // SAFETY: two calls of Carbon's that take and return numbers.
    unsafe { KBGetLayoutType(i16::from(LMGetKbdType())) == ISO }
}

/// macOS's code for the key of the event the application is handling, if that is a key going down or up.
fn current_code() -> Option<u16> {
    const KEY_DOWN: usize = 10;
    const KEY_UP: usize = 11;
    // SAFETY: the shared application and its current event, on the main thread; only a key event is asked its code.
    unsafe {
        let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
        let event: Option<Retained<AnyObject>> = msg_send![&*app, currentEvent];
        let event = event?;
        let kind: usize = msg_send![&*event, r#type];
        matches!(kind, KEY_DOWN | KEY_UP).then(|| msg_send![&*event, keyCode])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_told_by_their_place() {
        let grave = PhysicalKey::Code(KeyCode::Backquote);
        assert_eq!(place(grave, Some(GRAVE)), Some(KeyCode::IntlBackslash));
        assert_eq!(place(grave, Some(0x0a)), Some(KeyCode::Backquote));
        assert_eq!(place(grave, None), Some(KeyCode::Backquote));
        let unnamed = |code| PhysicalKey::Unidentified(NativeKeyCode::MacOS(code));
        assert_eq!(place(unnamed(0x5e), None), Some(KeyCode::IntlRo));
        assert_eq!(place(unnamed(0x34), None), None);
    }
}
