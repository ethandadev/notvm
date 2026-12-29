//! Typing text on the virtual keyboard, which is how pasting works without any software in the guest.
//!
//! The keyboard sends keys by their place, and the guest's layout setting says what each one types, so typing a text
//! takes knowing that layout.

use notvm_core::media;

/// One key press: a USB HID usage code, with or without Shift, AltGr (the right Alt key) and Control. Only the
/// Unicode input convention ([`Typing::unicode`]) needs Control.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub usage: u8,
    pub shift: bool,
    pub altgr: bool,
    pub ctrl: bool,
}

/// A keyboard layout of the guest's, as PCs have it (a Mac's layout of the same language differs).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Layout {
    #[default]
    Us,
    Gb,
    De,
    Fr,
    FrWindows,
    Es,
    EsWindows,
    /// Japanese, the 106/109-key (JIS) layout.
    Jp,
}

/// How text is turned into key presses: the guest's layout, and whether a character it has no key for is typed by
/// the Unicode input of the guest's desktop.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Typing {
    pub layout: Layout,
    /// Type what the layout cannot as Ctrl+Shift+U, the character's code in hexadecimal and a space, which GTK and
    /// IBus (so most Linux desktops) read as that character. A convention of the guest's desktop, which a Windows
    /// guest, a console or a program that does not use them ignores or answers differently.
    pub unicode: bool,
}

/// What a key types: its usage code, and the characters alone, with Shift and with AltGr, `\0` for none. Letters are
/// apart.
type Keys = &'static [(u8, &'static str)];
/// An accent typed by a dead key, which waits for the letter to put it on: the usage code, Shift, AltGr.
type Dead = &'static [(char, u8, bool, bool)];

#[rustfmt::skip]
const US: Keys = &[
    (30, "1!"), (31, "2@"), (32, "3#"), (33, "4$"), (34, "5%"), (35, "6^"), (36, "7&"), (37, "8*"), (38, "9("),
    (39, "0)"), (45, "-_"), (46, "=+"), (47, "[{"), (48, "]}"), (49, "\\|"), (51, ";:"), (52, "'\""), (53, "`~"),
    (54, ",<"), (55, ".>"), (56, "/?"),
];
#[rustfmt::skip]
const GB: Keys = &[
    (30, "1!"), (31, "2\""), (32, "3£"), (33, "4$€"), (34, "5%"), (35, "6^"), (36, "7&"), (37, "8*"), (38, "9("),
    (39, "0)"), (45, "-_"), (46, "=+"), (47, "[{"), (48, "]}"), (49, "#~"), (51, ";:"), (52, "'@"), (53, "`¬"),
    (54, ",<"), (55, ".>"), (56, "/?"), (100, "\\|"),
];
#[rustfmt::skip]
const DE: Keys = &[
    (8, "\0\0€"), (16, "\0\0µ"), (20, "\0\0@"), (30, "1!"), (31, "2\"²"), (32, "3§³"), (33, "4$"), (34, "5%"),
    (35, "6&"), (36, "7/{"), (37, "8(["), (38, "9)]"), (39, "0=}"), (45, "ß?\\"), (47, "üÜ"), (48, "+*~"), (49, "#'"),
    (51, "öÖ"), (52, "äÄ"), (53, "\0°"), (54, ",;"), (55, ".:"), (56, "-_"), (100, "<>|"),
];
const DE_DEAD: Dead = &[('^', 53, false, false), ('´', 46, false, false), ('`', 46, true, false)];
#[rustfmt::skip]
const FR: Keys = &[
    (8, "\0\0€"), (16, ",?"), (30, "&1"), (31, "é2~"), (32, "\"3#"), (33, "'4{"), (34, "(5["), (35, "-6|"),
    (36, "è7`"), (37, "_8\\"), (38, "ç9^"), (39, "à0@"), (45, ")°]"), (46, "=+}"), (48, "$£¤"), (49, "*µ"),
    (52, "ù%"), (53, "²"), (54, ";."), (55, ":/"), (56, "!§"), (100, "<>"),
];
const FR_DEAD: Dead = &[('^', 47, false, false), ('¨', 47, true, false)];
/// Windows makes dead keys of two that Linux types at once.
const FR_WINDOWS_DEAD: Dead = &[('~', 31, false, true), ('`', 36, false, true)];
#[rustfmt::skip]
const ES: Keys = &[
    (8, "\0\0€"), (30, "1!|"), (31, "2\"@"), (32, "3·#"), (33, "4$~"), (34, "5%"), (35, "6&¬"), (36, "7/"),
    (37, "8("), (38, "9)"), (39, "0="), (45, "'?"), (46, "¡¿"), (47, "\0\0["), (48, "+*]"), (49, "çÇ}"), (51, "ñÑ"),
    (52, "\0\0{"), (53, "ºª\\"), (54, ",;"), (55, ".:"), (56, "-_"), (100, "<>"),
];
const ES_DEAD: Dead =
    &[('`', 47, false, false), ('^', 47, true, false), ('´', 52, false, false), ('¨', 52, true, false)];
const ES_WINDOWS_DEAD: Dead = &[('~', 33, false, true)];
/// The Japanese layout of Linux. 135 is the key with the backslash and underscore, 137 the one with the yen sign: Linux
/// types a backslash on it, as it does on the other, so only the bar is taken from it here.
#[rustfmt::skip]
const JP: Keys = &[
    (30, "1!"), (31, "2\""), (32, "3#"), (33, "4$"), (34, "5%"), (35, "6&"), (36, "7'"), (37, "8("), (38, "9)"),
    (39, "0\0"), (45, "-="), (46, "^~"), (47, "@`"), (48, "[{"), (49, "]}"), (51, ";+"), (52, ":*"), (54, ",<"),
    (55, ".>"), (56, "/?"), (135, "\\_"), (137, "\0|"),
];

/// The letters each accent goes on, and what comes out.
const ACCENTS: &[(char, &str, &str)] = &[
    ('´', "aeiouAEIOU", "áéíóúÁÉÍÓÚ"),
    ('`', "aeiouAEIOU", "àèìòùÀÈÌÒÙ"),
    ('^', "aeiouAEIOU", "âêîôûÂÊÎÔÛ"),
    ('¨', "aeiouAEIOU", "äëïöüÄËÏÖÜ"),
    ('~', "anoANO", "ãñõÃÑÕ"),
];

impl Layout {
    const NAMES: &'static [(&'static str, Layout)] = &[
        ("us", Layout::Us),
        ("gb", Layout::Gb),
        ("de", Layout::De),
        ("fr", Layout::Fr),
        ("fr-windows", Layout::FrWindows),
        ("es", Layout::Es),
        ("es-windows", Layout::EsWindows),
        ("jp", Layout::Jp),
    ];

    pub fn parse(name: &str) -> Result<Layout, String> {
        Layout::NAMES.iter().find(|(known, _)| *known == name).map(|&(_, layout)| layout).ok_or_else(|| {
            let known: Vec<&str> = Layout::NAMES.iter().map(|&(name, _)| name).collect();
            format!("\"{name}\" is not a layout notvm can type on: {}", known.join(", "))
        })
    }

    pub fn name(self) -> &'static str {
        Layout::NAMES.iter().find(|&&(_, layout)| layout == self).map_or("", |&(name, _)| name)
    }

    fn keys(self) -> Keys {
        match self {
            Layout::Us => US,
            Layout::Gb => GB,
            Layout::De => DE,
            Layout::Fr | Layout::FrWindows => FR,
            Layout::Es | Layout::EsWindows => ES,
            Layout::Jp => JP,
        }
    }

    fn dead(self) -> impl Iterator<Item = &'static (char, u8, bool, bool)> {
        let (dead, more): (Dead, Dead) = match self {
            Layout::Us | Layout::Gb | Layout::Jp => (&[], &[]),
            Layout::De => (DE_DEAD, &[]),
            Layout::Fr => (FR_DEAD, &[]),
            Layout::FrWindows => (FR_DEAD, FR_WINDOWS_DEAD),
            Layout::Es => (ES_DEAD, &[]),
            Layout::EsWindows => (ES_DEAD, ES_WINDOWS_DEAD),
        };
        dead.iter().chain(more)
    }

    /// The key a letter without accents is on.
    fn letter(self, c: char) -> Option<Stroke> {
        if !c.is_ascii_alphabetic() {
            return None;
        }
        let as_us = match (self, c.to_ascii_lowercase()) {
            (Layout::De, 'y') => 'z',
            (Layout::De, 'z') => 'y',
            (Layout::Fr | Layout::FrWindows, 'a') => 'q',
            (Layout::Fr | Layout::FrWindows, 'q') => 'a',
            (Layout::Fr | Layout::FrWindows, 'z') => 'w',
            (Layout::Fr | Layout::FrWindows, 'w') => 'z',
            // Where US keyboards have the semicolon.
            (Layout::Fr | Layout::FrWindows, 'm') => return Some(stroke(51, c.is_ascii_uppercase(), false)),
            (_, c) => c,
        };
        Some(stroke(4 + (as_us as u8 - b'a'), c.is_ascii_uppercase(), false))
    }

    /// The one key press that types `c`, if one does.
    fn direct(self, c: char) -> Option<Stroke> {
        match c {
            '\0' => None,
            '\n' => Some(stroke(40, false, false)),
            '\t' => Some(stroke(43, false, false)),
            ' ' => Some(stroke(44, false, false)),
            _ => self.letter(c).or_else(|| {
                self.keys().iter().find_map(|&(usage, types)| {
                    let at = types.chars().position(|k| k == c)?;
                    Some(stroke(usage, at == 1, at == 2))
                })
            }),
        }
    }

    /// Add to `strokes` what types `c`. False if nothing does.
    fn put(self, c: char, unicode: bool, strokes: &mut Vec<Stroke>) -> bool {
        // An accent that waits for a letter is typed by giving it a space instead. Linux answers the space after ´
        // and ¨ with a quote mark, so those two are left out.
        if let Some(&(_, usage, shift, altgr)) = self.dead().find(|d| d.0 == c && !matches!(c, '´' | '¨')) {
            strokes.extend([stroke(usage, shift, altgr), stroke(44, false, false)]);
        } else if let Some(key) = self.direct(c) {
            strokes.push(key);
        } else {
            let composed = self.dead().find_map(|&(accent, usage, shift, altgr)| {
                let (_, plain, accented) = ACCENTS.iter().find(|(a, ..)| *a == accent)?;
                let letter = plain.chars().zip(accented.chars()).find(|&(_, with)| with == c)?.0;
                Some([stroke(usage, shift, altgr), self.direct(letter)?])
            });
            let Some(composed) = composed else { return unicode && self.unicode(c, strokes) };
            strokes.extend(composed);
        }
        true
    }

    /// Add to `strokes` what has the guest's desktop type `c` from its code: Ctrl+Shift+U, the hexadecimal digits
    /// and a space. False, and nothing added, if `c` is a control character or a key is missing.
    fn unicode(self, c: char, strokes: &mut Vec<Stroke>) -> bool {
        let Some(u) = self.letter('u') else { return false };
        if c.is_control() {
            return false;
        }
        let digits: Option<Vec<Stroke>> = format!("{:x}", c as u32).chars().map(|d| self.direct(d)).collect();
        let Some(digits) = digits else { return false };
        strokes.push(Stroke { shift: true, ctrl: true, ..u });
        if digits.iter().any(|d| d.shift) {
            // The digits are on the shifted keys (AZERTY). GTK takes what has been typed for the code when Shift is
            // let go, so Shift stays down for all of it, and its release, not a space, ends it.
            strokes.extend(digits.into_iter().map(|d| Stroke { shift: true, ..d }));
            strokes.push(LET_GO);
        } else {
            strokes.extend(digits);
            strokes.push(stroke(44, false, false));
        }
        true
    }

    /// The key presses that type `text` on this layout, and how many characters it has no keys for.
    pub fn keystrokes(self, text: &str) -> (Vec<Stroke>, usize) {
        Typing { layout: self, unicode: false }.keystrokes(text)
    }

    /// The keys of a chord written as `ctrl+alt+delete`, `super`, `f2` or `shift+tab`, as HID usage codes in the
    /// order they go down. None if a name in it is not that of a key.
    pub fn chord(self, text: &str) -> Option<Vec<u8>> {
        text.split('+').map(|name| self.key(&name.trim().to_ascii_lowercase())).collect()
    }
}

/// A stroke that presses nothing and lets go of Shift, AltGr and Control, if they are down.
const LET_GO: Stroke = Stroke { usage: 0, shift: false, altgr: false, ctrl: false };

/// The keys to press and release for `strokes`, as (usage code, down), one list for each stroke. A modifier a stroke
/// shares with the one before stays down, as a typist's finger would.
pub fn key_events(strokes: &[Stroke]) -> Vec<Vec<(u8, bool)>> {
    type Wants = fn(&Stroke) -> bool;
    const MODIFIERS: [(u8, Wants); 3] = [(0xe0, |s| s.ctrl), (0xe1, |s| s.shift), (0xe6, |s| s.altgr)];
    let mut down = [false; 3];
    let mut all = Vec::new();
    let mut set = |events: &mut Vec<(u8, bool)>, wanted: &dyn Fn(usize) -> bool, releasing: bool| {
        for (i, &(usage, _)) in MODIFIERS.iter().enumerate() {
            if down[i] && !wanted(i) && releasing {
                events.push((usage, false));
                down[i] = false;
            } else if !down[i] && wanted(i) && !releasing {
                events.push((usage, true));
                down[i] = true;
            }
        }
    };
    for stroke in strokes {
        let mut events = Vec::new();
        let wanted = |i: usize| MODIFIERS[i].1(stroke);
        set(&mut events, &wanted, true);
        set(&mut events, &wanted, false);
        if stroke.usage != 0 {
            events.extend([(stroke.usage, true), (stroke.usage, false)]);
        }
        all.push(events);
    }
    // Nothing is left down.
    let mut end = Vec::new();
    set(&mut end, &|_| false, true);
    if !end.is_empty() {
        all.push(end);
    }
    all
}

fn stroke(usage: u8, shift: bool, altgr: bool) -> Stroke {
    Stroke { usage, shift, altgr, ctrl: false }
}

impl Typing {
    /// The key presses that type `text`, and how many characters nothing types.
    pub fn keystrokes(self, text: &str) -> (Vec<Stroke>, usize) {
        let mut strokes = Vec::new();
        let skipped = text.chars().filter(|&c| c != '\r' && !self.layout.put(c, self.unicode, &mut strokes)).count();
        (strokes, skipped)
    }

    /// [`Layout::chord`] of the layout.
    pub fn chord(self, text: &str) -> Option<Vec<u8>> {
        self.layout.chord(text)
    }
}

/// [`Layout::keystrokes`] on a US layout.
pub fn keystrokes(text: &str) -> (Vec<Stroke>, usize) {
    Layout::Us.keystrokes(text)
}

/// [`Layout::chord`] on a US layout, which is also how the host's shortcuts are written.
pub fn chord(text: &str) -> Option<Vec<u8>> {
    Layout::Us.chord(text)
}

impl Layout {
    fn key(self, name: &str) -> Option<u8> {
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
            ("volumeup", media::VOLUME_UP),
            ("volumedown", media::VOLUME_DOWN),
            ("volumemute", media::MUTE),
            ("brightnessup", media::BRIGHTNESS_UP),
            ("brightnessdown", media::BRIGHTNESS_DOWN),
            ("micmute", media::MIC_MUTE),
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
            (Some(c), None) => match self.keystrokes(&c.to_string()).0[..] {
                [only] => Some(only.usage),
                _ => None,
            },
            _ => None,
        }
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
        assert_eq!(strokes, expect.map(|(usage, shift)| stroke(usage, shift, false)));
        assert_eq!(skipped, 0);
    }

    #[test]
    fn counts_what_cannot_be_typed() {
        assert_eq!(keystrokes("a\u{e9}\u{201c}\0").1, 3);
    }

    /// The strokes of `text`, as usage codes marked `^` for Shift and `*` for AltGr.
    fn typed(layout: Layout, text: &str) -> String {
        let (strokes, skipped) = layout.keystrokes(text);
        assert_eq!(skipped, 0, "{text} on {}", layout.name());
        let mark =
            |s: &Stroke| format!("{}{}{}", if s.shift { "^" } else { "" }, if s.altgr { "*" } else { "" }, s.usage);
        strokes.iter().map(mark).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn each_layout_types_by_its_own_keys() {
        assert_eq!(typed(Layout::Gb, "@\"#\\£"), "^52 ^31 49 100 ^32");
        assert_eq!(typed(Layout::De, "yz@{/-ß"), "29 28 *20 *36 ^36 56 45");
        assert_eq!(typed(Layout::Fr, "aqzwm1.,"), "20 4 26 29 51 ^30 ^54 16");
        assert_eq!(typed(Layout::Es, "ñ@'\\"), "51 *31 45 *53");
    }

    #[test]
    fn dead_keys_are_given_a_space_or_a_letter() {
        assert_eq!(typed(Layout::De, "^`é"), "53 44 ^46 44 46 8");
        assert_eq!(typed(Layout::Es, "áÜ^"), "52 4 ^52 ^24 ^47 44");
        assert_eq!(typed(Layout::Fr, "~`ê"), "*31 *36 47 8");
        assert_eq!(typed(Layout::FrWindows, "~`ñ"), "*31 44 *36 44 *31 17");
        assert_eq!(typed(Layout::Es, "~"), "*33");
        assert_eq!(typed(Layout::EsWindows, "~"), "*33 44");
    }

    /// Whatever the guest's layout, a shell can be typed at.
    #[test]
    fn every_layout_types_all_of_ascii() {
        let ascii: String = (' '..='~').chain(['\n', '\t']).collect();
        for &(name, layout) in Layout::NAMES {
            assert_eq!(layout.keystrokes(&ascii).1, 0, "{name}");
            // And no key is asked to type two things.
            let mut used = Vec::new();
            for &(usage, types) in layout.keys() {
                for (at, c) in types.chars().enumerate().filter(|&(_, c)| c != '\0') {
                    let stroke = stroke(usage, at == 1, at == 2);
                    assert!(!used.contains(&stroke), "{c} on {name}");
                    assert_eq!(layout.direct(c), Some(stroke), "{c} on {name}");
                    used.push(stroke);
                }
            }
        }
    }

    #[test]
    fn the_japanese_layout_has_its_own_symbols() {
        // Shift+2 is the quote, @ and the circumflex are plain keys, the backslash is on the Ro key.
        assert_eq!(typed(Layout::Jp, "\"@^~:*"), "^31 47 46 ^46 52 ^52");
        assert_eq!(typed(Layout::Jp, "\\_|"), "135 ^135 ^137");
        assert_eq!(typed(Layout::Jp, "()=+"), "^37 ^38 ^45 ^51");
    }

    /// The strokes of `text`, with Unicode input, as usage codes marked `^` for Shift, `*` for AltGr and `!` for
    /// Control.
    fn unicode(layout: Layout, text: &str) -> (String, usize) {
        let (strokes, skipped) = Typing { layout, unicode: true }.keystrokes(text);
        let mark = |s: &Stroke| {
            format!(
                "{}{}{}{}",
                if s.ctrl { "!" } else { "" },
                if s.shift { "^" } else { "" },
                if s.altgr { "*" } else { "" },
                s.usage
            )
        };
        (strokes.iter().map(mark).collect::<Vec<_>>().join(" "), skipped)
    }

    #[test]
    fn keys_are_pressed_with_the_modifiers_they_share_held() {
        let events = |text: &str| key_events(&Layout::Us.keystrokes(text).0).concat();
        // A capital letter and a symbol of the same key: Shift, the key, the key, Shift.
        assert_eq!(events("A"), [(0xe1, true), (4, true), (4, false), (0xe1, false)]);
        assert_eq!(events("AB"), [(0xe1, true), (4, true), (4, false), (5, true), (5, false), (0xe1, false)]);
        assert_eq!(events("aB"), [(4, true), (4, false), (0xe1, true), (5, true), (5, false), (0xe1, false)]);
        // Always one list for each stroke, and Shift is let go in the one after the last if need be.
        assert_eq!(key_events(&Layout::Us.keystrokes("AB").0).len(), 3);
        assert_eq!(key_events(&Layout::Us.keystrokes("ab").0).len(), 2);
    }

    #[test]
    fn a_unicode_code_is_typed_with_shift_held_where_the_digits_need_it() {
        // AZERTY: Ctrl+Shift+U, Shift stays down for 4, 1, 6 and its release ends it.
        let strokes = Typing { layout: Layout::Fr, unicode: true }.keystrokes("\u{416}\u{416}").0;
        let down: Vec<String> = key_events(&strokes)
            .concat()
            .iter()
            .map(|&(usage, down)| format!("{usage}{}", if down { "v" } else { "^" }))
            .collect();
        let once = "224v 225v 24v 24^ 224^ 33v 33^ 30v 30^ 35v 35^ 225^";
        assert_eq!(down.join(" "), format!("{once} {once}"));
    }

    #[test]
    fn what_the_layout_lacks_is_typed_by_its_code() {
        // U+20AC on a US layout: u, then 2, 0, a, c (hex), then Space.
        assert_eq!(unicode(Layout::Us, "\u{20ac}"), ("!^24 31 39 4 6 44".to_string(), 0));
        // An emoji, five digits (1f600).
        assert_eq!(unicode(Layout::Us, "\u{1f600}"), ("!^24 30 9 35 39 39 44".to_string(), 0));
        // On AZERTY the digits are the shifted keys, and the letters of the code are where they are.
        assert_eq!(unicode(Layout::Fr, "\u{4e2d}"), ("!^24 ^33 ^8 ^31 ^7 0".to_string(), 0));
        // Plain text, and what the layout does type, stays as it was.
        assert_eq!(unicode(Layout::De, "a\u{fc}"), ("4 47".to_string(), 0));
        // A control character and the NUL have no code to type.
        assert_eq!(unicode(Layout::Us, "\u{7}\0").1, 2);
        // The convention is off unless asked for.
        assert_eq!(Layout::Us.keystrokes("\u{20ac}").1, 1);
        assert_eq!(Layout::Jp.keystrokes("\u{3042}").1, 1);
    }

    #[test]
    fn a_whole_text_mixes_keys_and_codes() {
        let (typed, skipped) = unicode(Layout::Us, "a\u{e9}b");
        assert_eq!(skipped, 0);
        assert_eq!(typed, "4 !^24 8 38 44 5");
    }

    #[test]
    fn layouts_are_named() {
        assert_eq!(Layout::parse("es-windows").map(Layout::name), Ok("es-windows"));
        assert!(Layout::parse("dvorak").unwrap_err().contains("fr-windows"));
        assert_eq!(Layout::Fr.chord("ctrl+a"), Some(vec![0xe0, 20]));
        assert_eq!(Layout::De.chord("ctrl+z"), Some(vec![0xe0, 28]));
        assert_eq!(Layout::De.chord("^"), None);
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
