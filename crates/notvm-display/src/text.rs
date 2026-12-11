//! Typing text on the virtual keyboard, which is how pasting works without any software in the guest.

/// One key press: a USB HID usage code, with or without Shift.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub usage: u8,
    pub shift: bool,
}

/// The key presses that type `text` on a US keyboard layout, and how many characters have no key.
pub fn keystrokes(text: &str) -> (Vec<Stroke>, usize) {
    let mut strokes = Vec::new();
    let mut skipped = 0;
    for c in text.chars().filter(|&c| c != '\r') {
        match stroke(c) {
            Some(s) => strokes.push(s),
            None => skipped += 1,
        }
    }
    (strokes, skipped)
}

fn stroke(c: char) -> Option<Stroke> {
    // Characters on consecutive usage codes, as (unshifted, shifted).
    const KEYS: &[(u8, &str, &str)] = &[
        (4, "abcdefghijklmnopqrstuvwxyz", "ABCDEFGHIJKLMNOPQRSTUVWXYZ"),
        (30, "1234567890", "!@#$%^&*()"),
        (40, "\n", ""),
        (43, "\t -=[]\\", "\0\0_+{}|"),
        (51, ";'`,./", ":\"~<>?"),
    ];
    if c == '\0' {
        return None;
    }
    KEYS.iter().find_map(|&(first, plain, shifted)| {
        let at =
            |keys: &str, shift| keys.chars().position(|k| k == c).map(|i| Stroke { usage: first + i as u8, shift });
        at(plain, false).or_else(|| at(shifted, true))
    })
}

/// The keys of a chord written as `ctrl+alt+delete`, `super`, `f2` or `shift+tab`, as HID usage codes in the order
/// they go down. None if a name in it is not that of a key.
pub fn chord(text: &str) -> Option<Vec<u8>> {
    text.split('+').map(|name| key(&name.trim().to_ascii_lowercase())).collect()
}

fn key(name: &str) -> Option<u8> {
    const NAMED: &[(&str, u8)] = &[
        ("ctrl", 0xe0),
        ("control", 0xe0),
        ("shift", 0xe1),
        ("alt", 0xe2),
        ("option", 0xe2),
        ("super", 0xe3),
        ("win", 0xe3),
        ("cmd", 0xe3),
        ("enter", 40),
        ("return", 40),
        ("esc", 41),
        ("escape", 41),
        ("backspace", 42),
        ("tab", 43),
        ("space", 44),
        ("printscreen", 70),
        ("insert", 73),
        ("home", 74),
        ("pageup", 75),
        ("delete", 76),
        ("end", 77),
        ("pagedown", 78),
        ("right", 79),
        ("left", 80),
        ("down", 81),
        ("up", 82),
    ];
    if let Some(&(_, usage)) = NAMED.iter().find(|(known, _)| *known == name) {
        return Some(usage);
    }
    if let Some(number) = name.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
        return (1..=12).contains(&number).then(|| 57 + number);
    }
    // A single character, on the key that types it.
    let mut characters = name.chars();
    match (characters.next(), characters.next()) {
        (Some(c), None) => keystrokes(&c.to_string()).0.first().map(|s| s.usage),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_a_shell_command() {
        let (strokes, skipped) = keystrokes("cp /A | b_c~\r\n\t");
        let expect = [
            (6, false),
            (19, false),
            (44, false),
            (56, false),
            (4, true),
            (44, false),
            (49, true),
            (44, false),
            (5, false),
            (45, true),
            (6, false),
            (53, true),
            (40, false),
            (43, false),
        ];
        assert_eq!(strokes, expect.map(|(usage, shift)| Stroke { usage, shift }));
        assert_eq!(skipped, 0);
    }

    #[test]
    fn counts_what_cannot_be_typed() {
        assert_eq!(keystrokes("a\u{e9}\u{201c}\0").1, 3);
    }

    #[test]
    fn chords_are_read_by_name() {
        assert_eq!(chord("ctrl+alt+delete"), Some(vec![0xe0, 0xe2, 76]));
        assert_eq!(chord("Super"), Some(vec![0xe3]));
        assert_eq!(chord("f2"), Some(vec![59]));
        assert_eq!(chord("shift+a"), Some(vec![0xe1, 4]));
        assert_eq!(chord("f"), Some(vec![9]));
        assert_eq!(chord("f13"), None);
        assert_eq!(chord("hyper+a"), None);
        assert_eq!(chord(""), None);
    }
}
