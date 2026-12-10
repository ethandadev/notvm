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
}
