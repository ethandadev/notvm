//! The screen, the window, and how the Mac's keyboard reaches the guest.

use super::{refuse, Args};
use notvm_core::fb::MAX_SIZE;

/// Take `k` if it is one of this group's options, reading its value with `val`.
pub(super) fn take(a: &mut Args, k: &str, val: &mut dyn FnMut() -> String) -> bool {
    match k {
        "--gpu" => a.gpu = true,
        "--monitors" => {
            a.monitors = val().parse().ok().filter(|n| (1..=4).contains(n)).unwrap_or_else(|| {
                eprintln!("notvm: --monitors needs a number from 1 to 4");
                std::process::exit(2);
            })
        }
        "--no-usb-display" => a.no_usb_display = true,
        "--dpi" => {
            a.dpi = Some(val().parse().unwrap_or_else(|_| {
                eprintln!("notvm: --dpi needs a number");
                std::process::exit(2);
            }))
        }
        "--refresh" => {
            a.refresh = Some(val().parse().ok().filter(|hz| (50..=120).contains(hz)).unwrap_or_else(|| {
                eprintln!("notvm: --refresh needs a rate from 50 to 120");
                std::process::exit(2);
            }))
        }
        "--screen" => {
            let v = val();
            let size = v.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
            a.screen = Some(
                size.filter(|&(w, h)| (320..=MAX_SIZE.0).contains(&w) && (200..=MAX_SIZE.1).contains(&h))
                    .unwrap_or_else(|| refuse(k)),
            );
        }
        "--screenshot" => a.screenshot = Some(val()),
        "--window" => a.window = true,
        "--title" => a.title = val(),
        "--fullscreen" => a.fullscreen = true,
        "--immersive" => a.immersive = true,
        "--immersive-display" => a.immersive_display = Some(val()),
        "--fill-notch" => a.fill_notch = true,
        "--command-as-control" => a.command_key = notvm_display::CommandKey::Control,
        "--command-key" => a.command_key = notvm_display::CommandKey::parse(&val()).unwrap_or_else(|| refuse(k)),
        "--shortcuts" => {
            a.shortcuts = notvm_display::Shortcuts::parse(&val()).unwrap_or_else(|e| {
                eprintln!("notvm: {e}");
                std::process::exit(2)
            });
        }
        "--guest-layout" => {
            a.guest_layout = notvm_display::Layout::parse(&val()).unwrap_or_else(|e| {
                eprintln!("notvm: {e}");
                std::process::exit(2)
            });
        }
        "--unicode-input" => match val().as_str() {
            "ctrl-shift-u" => a.unicode_input = true,
            "off" => a.unicode_input = false,
            _ => refuse(k),
        },
        "--keys-by-character" => a.keys_by_character = true,
        _ => return false,
    }
    true
}
