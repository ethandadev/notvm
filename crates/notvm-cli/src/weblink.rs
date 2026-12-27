//! A link that was clicked in the frozen picture of a machine's screen (`notvm_display::live`), opened in the Mac's
//! browser.
//!
//! The machine's process may not start another program, and what it asks for may be a guest's that got out of its
//! machine. So the supervisor, which is outside the sandbox, takes nothing but a plain web address, and opens it only
//! once the person at the Mac was shown where it leads, by the system and not by that process, and said yes.

use std::ffi::{c_void, CString};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

/// What a line from the machine's process that asks for a link starts with.
pub const LINK: &str = "link ";

/// The longest address that is taken.
const LONGEST: usize = 2048;
/// The most of an address that the question shows.
const SHOWN: usize = 300;
/// How long the question stays, in seconds.
const WAIT: f64 = 60.0;

type Ref = *const c_void;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringCreateWithCString(allocator: Ref, text: *const std::ffi::c_char, encoding: u32) -> Ref;
    fn CFRelease(object: Ref);
    fn CFUserNotificationDisplayAlert(
        timeout: f64,
        flags: usize,
        icon: Ref,
        sound: Ref,
        localization: Ref,
        header: Ref,
        message: Ref,
        default: Ref,
        alternate: Ref,
        other: Ref,
        response: *mut usize,
    ) -> i32;
}

/// The host of `link`, if it is a web address that can be shown as it is: http or https, in plain letters, and with
/// no name before the host that could pass for one.
fn host(link: &str) -> Option<&str> {
    if link.len() > LONGEST || !link.bytes().all(|b| b.is_ascii_graphic()) {
        return None;
    }
    let (scheme, rest) = link.split_once("://")?;
    if !["http", "https"].iter().any(|known| scheme.eq_ignore_ascii_case(known)) {
        return None;
    }
    let host = rest.split(['/', '?', '#']).next()?;
    let plain = host.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b));
    (plain && host.bytes().any(|b| b.is_ascii_alphanumeric()) && !host.starts_with(['.', ':', '-'])).then_some(host)
}

/// What is asked about `link`, which the screen of the machine called `name` shows: the heading and the text.
fn question(link: &str, host: &str, name: &str) -> (String, String) {
    let shown = if link.len() > SHOWN { format!("{}…", &link[..SHOWN]) } else { link.to_string() };
    let name: String = name.chars().filter(|c| !c.is_control()).take(60).collect();
    (format!("Open “{host}” in your browser?"), format!("A link on the screen of “{name}” leads to:\n{shown}"))
}

/// Ask whether to open `link`, and open it if so. One question at a time: what is asked meanwhile is left out.
pub fn ask(link: &str, name: &str) {
    static ASKING: AtomicBool = AtomicBool::new(false);
    let Some(host) = host(link) else { return };
    if ASKING.swap(true, Ordering::SeqCst) {
        return;
    }
    let (heading, text) = question(link, host, name);
    let link = link.to_string();
    std::thread::spawn(move || {
        if confirmed(&heading, &text) {
            // It starts with http, so it is no option of `open`'s, and no file.
            if let Err(e) = Command::new("/usr/bin/open").arg(&link).status() {
                eprintln!("notvm: cannot open a link: {e}");
            }
        }
        // Not at once again, whoever asks.
        std::thread::sleep(std::time::Duration::from_secs(1));
        ASKING.store(false, Ordering::SeqCst);
    });
}

/// The system's own alert, with Open and Cancel. True for Open.
fn confirmed(heading: &str, text: &str) -> bool {
    const UTF8: u32 = 0x0800_0100;
    const NOTE: usize = 1;
    const DEFAULT: usize = 0;
    // The two lowest bits say which button it was.
    const BUTTONS: usize = 3;
    let words = [heading, text, "Open", "Cancel"].map(|text| {
        let text = CString::new(text).unwrap_or_default();
        // SAFETY: a null-terminated text, which is copied.
        unsafe { CFStringCreateWithCString(std::ptr::null(), text.as_ptr(), UTF8) }
    });
    let none = std::ptr::null();
    let mut response = BUTTONS;
    // SAFETY: four strings of ours, or null, released afterwards, and room for the answer.
    unsafe {
        let [heading, text, open, cancel] = words;
        let shown = CFUserNotificationDisplayAlert(
            WAIT,
            NOTE,
            none,
            none,
            none,
            heading,
            text,
            open,
            cancel,
            none,
            &mut response,
        );
        words.into_iter().filter(|word| !word.is_null()).for_each(|word| CFRelease(word));
        shown == 0 && response & BUTTONS == DEFAULT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_web_address_is_asked_about() {
        assert_eq!(host("https://www.debian.org/releases/trixie/"), Some("www.debian.org"));
        assert_eq!(host("HTTP://192.168.1.4:8080?a=b"), Some("192.168.1.4:8080"));
        for wrong in [
            "",
            "file:///etc/passwd",
            "x-apple.systempreferences:com.apple.preference.security",
            "javascript:alert(1)",
            "https://",
            "https:///path",
            "https://:80/",
            "https://apple.com@evil.example/",
            "https://аpple.com/",
            "https://a.example/ b",
            "https://a.example/\u{202e}",
            "-a Calculator",
            "ssh://a.example",
        ] {
            assert_eq!(host(wrong), None, "{wrong}");
        }
        assert_eq!(host(&format!("https://a.example/{}", "a".repeat(LONGEST))), None);
    }

    #[test]
    fn the_question_names_the_host_and_the_machine() {
        let link = format!("https://a.example/{}", "b".repeat(1000));
        let (heading, text) = question(&link, "a.example", "Debian\n13");
        assert_eq!(heading, "Open “a.example” in your browser?");
        assert!(text.contains("“Debian13”") && text.ends_with('…') && text.len() < 400, "{text}");
    }
}
