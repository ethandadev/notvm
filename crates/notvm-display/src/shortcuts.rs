//! The key chords that stay with the Mac in immersive mode: the ways out of a machine that has the whole keyboard.

use crate::text::chord;

/// The bit of each modifier, left and right alike. Matches the HID usages 0xe0 to 0xe7.
pub fn modifier(usage: u8) -> u8 {
    match usage {
        0xe0..=0xe7 => 1 << ((usage - 0xe0) % 4),
        _ => 0,
    }
}

/// Modifiers and one other key, held together.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chord {
    pub modifiers: u8,
    pub key: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shortcuts {
    /// Enter immersive mode, or leave it.
    pub immersive: Chord,
    pub pause: Chord,
    pub shut_down: Chord,
}

const CONTROL: u8 = 1;
const SHIFT: u8 = 2;
const OPTION: u8 = 4;
const COMMAND: u8 = 8;

/// Live Screen, in a window and in immersive mode alike. A shortcut that was set to the same keys goes before it.
pub(crate) const LIVE: Chord = Chord { modifiers: CONTROL | OPTION, key: 15 }; // L

impl Default for Shortcuts {
    fn default() -> Shortcuts {
        let held = CONTROL | OPTION;
        Shortcuts {
            immersive: Chord { modifiers: held, key: 40 }, // Return
            pause: Chord { modifiers: held, key: 19 },     // P
            shut_down: Chord { modifiers: held, key: 20 }, // Q
        }
    }
}

impl Chord {
    /// `ctrl+option+return`. Two of Control, Option and Command are asked for, so that the shortcut cannot be a key
    /// the guest's programs need.
    pub fn parse(text: &str) -> Result<Chord, String> {
        let wrong =
            || format!("\"{text}\" is not a shortcut: write two of ctrl, option and cmd and one key, as ctrl+option+p");
        let mut modifiers = 0;
        let mut key = None;
        for usage in chord(text).ok_or_else(wrong)? {
            match modifier(usage) {
                0 if key.is_none() => key = Some(usage),
                0 => return Err(wrong()),
                bit => modifiers |= bit,
            }
        }
        if (modifiers & (CONTROL | OPTION | COMMAND)).count_ones() < 2 {
            return Err(wrong());
        }
        Ok(Chord { modifiers, key: key.ok_or_else(wrong)? })
    }

    /// As the Mac writes it: ⌃⌥⇧⌘ and the key.
    pub fn symbols(self) -> String {
        let marks = [(CONTROL, '⌃'), (OPTION, '⌥'), (SHIFT, '⇧'), (COMMAND, '⌘')];
        let mut out: String = marks.iter().filter(|(bit, _)| self.modifiers & bit != 0).map(|(_, mark)| mark).collect();
        match self.key {
            4..=29 => out.push((b'A' + self.key - 4) as char),
            30..=38 => out.push((b'1' + self.key - 30) as char),
            39 => out.push('0'),
            40 => out.push('↩'),
            41 => out.push('⎋'),
            42 => out.push('⌫'),
            43 => out.push('⇥'),
            44 => out.push_str("Space"),
            58..=69 => out.push_str(&format!("F{}", self.key - 57)),
            76 => out.push('⌦'),
            79 => out.push('→'),
            80 => out.push('←'),
            81 => out.push('↓'),
            82 => out.push('↑'),
            _ => out.push_str("key"),
        }
        out
    }
}

impl Shortcuts {
    /// `immersive=ctrl+option+return,pause=…,shutdown=…`; what is left out keeps its default.
    pub fn parse(text: &str) -> Result<Shortcuts, String> {
        let mut shortcuts = Shortcuts::default();
        for part in text.split(',').filter(|p| !p.is_empty()) {
            let (name, keys) = part.split_once('=').ok_or_else(|| format!("\"{part}\" is not name=shortcut"))?;
            let slot = match name {
                "immersive" => &mut shortcuts.immersive,
                "pause" => &mut shortcuts.pause,
                "shutdown" => &mut shortcuts.shut_down,
                _ => return Err(format!("\"{name}\" is not immersive, pause or shutdown")),
            };
            *slot = Chord::parse(keys)?;
        }
        let Shortcuts { immersive, pause, shut_down } = shortcuts;
        if immersive == pause || immersive == shut_down || pause == shut_down {
            return Err("two of the shortcuts are the same".into());
        }
        Ok(shortcuts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_are_read_and_written() {
        assert_eq!(Shortcuts::parse(""), Ok(Shortcuts::default()));
        let changed = Shortcuts::parse("pause=cmd+ctrl+f5").unwrap();
        assert_eq!(changed.pause.symbols(), "⌃⌘F5");
        assert_eq!(Shortcuts::default().immersive.symbols(), "⌃⌥↩");
        for wrong in [
            "pause=p",
            "pause=shift+ctrl+p",
            "pause=ctrl+option",
            "pause=ctrl+option+a+b",
            "quit=ctrl+option+q",
            "pause=ctrl+option+q",
            "immersive",
        ] {
            assert!(Shortcuts::parse(wrong).is_err(), "{wrong}");
        }
    }
}
