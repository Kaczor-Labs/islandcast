// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/HotKeys/Service/KeyShortcut.swift and the key-down rules of a recorder field
// in Tinycast/Features/HotKeys/Service/ShortcutCaptureSession.swift. AGPL-3.0-or-later.
//
// Changed in the port: the modifiers are named fields instead of Carbon bits, and `carbon`
// gives the bits. A key's letter comes from the ANSI layout table instead of the current
// keyboard layout, so the rules stay free of macOS. The Hyper glyph is not ported.

//! A key held with modifiers: what a shortcut recorder captures and a hot key registers.

use serde::{Deserialize, Serialize};

/// Physical modifiers in a recorded chord.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct Modifiers {
    pub command: bool,
    pub option: bool,
    pub control: bool,
    pub shift: bool,
    pub function: bool,
}

impl Modifiers {
    fn commanding(self) -> bool {
        self.command || self.option || self.control || self.function
    }

    /// Carbon's modifier bits, the form `RegisterEventHotKey` takes.
    pub fn carbon(self) -> u32 {
        const COMMAND: u32 = 1 << 8;
        const SHIFT: u32 = 1 << 9;
        const OPTION: u32 = 1 << 11;
        const CONTROL: u32 = 1 << 12;
        const FUNCTION: u32 = 1 << 17;
        [
            (self.command, COMMAND),
            (self.shift, SHIFT),
            (self.option, OPTION),
            (self.control, CONTROL),
            (self.function, FUNCTION),
        ]
        .into_iter()
        .filter(|(held, _)| *held)
        .fold(0, |bits, (_, bit)| bits | bit)
    }

    /// Modifier symbols in the fixed 🌐⌃⌥⇧⌘ order.
    fn symbols(self) -> Vec<String> {
        [
            (self.function, GLOBE_GLYPH),
            (self.control, "⌃"),
            (self.option, "⌥"),
            (self.shift, "⇧"),
            (self.command, "⌘"),
        ]
        .into_iter()
        .filter(|(held, _)| *held)
        .map(|(_, symbol)| symbol.to_owned())
        .collect()
    }
}

/// The globe key, in its text presentation.
pub const GLOBE_GLYPH: &str = "🌐\u{FE0E}";

const RETURN: u16 = 36;
const TAB: u16 = 48;
const SPACE: u16 = 49;
const DELETE: u16 = 51;
const ESCAPE: u16 = 53;
const FORWARD_DELETE: u16 = 117;

/// macOS virtual key codes for F1 through F20.
const FUNCTION_KEYS: [u16; 20] = [
    122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79, 80, 90,
];

/// A physical macOS key code and its normalized modifier flags.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct Chord {
    pub key_code: u16,
    pub modifiers: Modifiers,
}

impl Chord {
    /// Returns whether the key is bindable under the recorder's chord rules: one of ⌘⌥⌃🌐 is
    /// required, bar function keys.
    pub fn is_valid(self) -> bool {
        self.modifiers.commanding() || FUNCTION_KEYS.contains(&self.key_code)
    }

    /// One string per keycap in the order 🌐⌃⌥⇧⌘, with the key last.
    pub fn keycaps(self) -> Vec<String> {
        let mut caps = self.modifiers.symbols();
        caps.push(self.key_glyph());
        caps
    }

    /// A fixed table for keys with no character, else the key's letter.
    fn key_glyph(self) -> String {
        let special = match self.key_code {
            RETURN => "↵",
            76 => "⌤",
            TAB => "⇥",
            SPACE => "Space",
            DELETE => "⌫",
            FORWARD_DELETE => "⌦",
            ESCAPE => "esc",
            123 => "←",
            124 => "→",
            126 => "↑",
            125 => "↓",
            115 => "↖",
            119 => "↘",
            116 => "⇞",
            121 => "⇟",
            114 => "?\u{20DD}",
            _ => "",
        };
        if !special.is_empty() {
            return special.to_owned();
        }
        if let Some(number) = FUNCTION_KEYS.iter().position(|&code| code == self.key_code) {
            return format!("F{}", number + 1);
        }
        ansi_character(self.key_code).map_or_else(|| "?".to_owned(), |key| key.to_uppercase())
    }
}

/// The character an ANSI keyboard prints for a key with no modifier held.
fn ansi_character(key_code: u16) -> Option<&'static str> {
    const KEYS: [&str; 51] = [
        "a", "s", "d", "f", "h", "g", "z", "x", "c", "v", "§", "b", "q", "w", "e", "r", "y", "t",
        "1", "2", "3", "4", "6", "5", "=", "9", "7", "-", "8", "0", "]", "o", "u", "[", "i", "p",
        "", "l", "j", "'", "k", ";", "\\", ",", "/", "n", "m", ".", "", "", "`",
    ];
    // The number pad's printing keys, past the end of the main table.
    const PAD: [(u16, &str); 16] = [
        (65, "."),
        (67, "*"),
        (69, "+"),
        (75, "/"),
        (78, "-"),
        (81, "="),
        (82, "0"),
        (83, "1"),
        (84, "2"),
        (85, "3"),
        (86, "4"),
        (87, "5"),
        (88, "6"),
        (89, "7"),
        (91, "8"),
        (92, "9"),
    ];
    KEYS.get(usize::from(key_code))
        .copied()
        .or_else(|| {
            PAD.iter()
                .find_map(|&(code, key)| (code == key_code).then_some(key))
        })
        .filter(|key| !key.is_empty())
}

/// What a recorder does with a key pressed while it is recording.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Capture {
    /// Not a shortcut; the recorder keeps waiting and the key goes nowhere.
    Ignore,
    /// Bare Escape: stop recording and keep the binding.
    Cancel,
    /// Bare Delete or Forward Delete: remove the binding and stop recording.
    Clear,
    Bind(Chord),
}

/// Applies the recorder's Escape, Delete and ordinary chord rules to a key-down.
pub fn capture(chord: Chord) -> Capture {
    if chord.modifiers == Modifiers::default() {
        match chord.key_code {
            ESCAPE => return Capture::Cancel,
            DELETE | FORWARD_DELETE => return Capture::Clear,
            _ => {}
        }
    }
    if chord.is_valid() {
        Capture::Bind(chord)
    } else {
        Capture::Ignore
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HYPER: Modifiers = Modifiers {
        command: true,
        option: true,
        control: true,
        shift: true,
        function: false,
    };

    fn chord(key_code: u16, modifiers: Modifiers) -> Chord {
        Chord {
            key_code,
            modifiers,
        }
    }

    #[test]
    fn keycaps_read_in_the_fixed_modifier_order_with_the_key_last() {
        assert_eq!(chord(SPACE, HYPER).keycaps(), ["⌃", "⌥", "⇧", "⌘", "Space"]);
        let command = Modifiers {
            command: true,
            ..Modifiers::default()
        };
        assert_eq!(chord(40, command).keycaps(), ["⌘", "K"]);
        assert_eq!(chord(43, command).keycaps(), ["⌘", ","]);
        assert_eq!(chord(97, Modifiers::default()).keycaps(), ["F6"]);
        assert_eq!(chord(127, command).keycaps(), ["⌘", "?"]);
    }

    #[test]
    fn number_pad_keys_read_as_the_characters_an_ansi_layout_prints() {
        let command = Modifiers {
            command: true,
            ..Modifiers::default()
        };
        let caps = |key_code| chord(key_code, command).keycaps().pop().unwrap();
        let pad = [
            (65, "."),
            (67, "*"),
            (69, "+"),
            (75, "/"),
            (78, "-"),
            (81, "="),
            (82, "0"),
            (83, "1"),
            (84, "2"),
            (85, "3"),
            (86, "4"),
            (87, "5"),
            (88, "6"),
            (89, "7"),
            (91, "8"),
            (92, "9"),
        ];
        for (key_code, glyph) in pad {
            assert_eq!(caps(key_code), glyph, "key code {key_code}");
        }
    }

    #[test]
    fn a_chord_needs_a_commanding_modifier_unless_it_is_a_function_key() {
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        assert!(!chord(0, shift).is_valid());
        assert!(!chord(0, Modifiers::default()).is_valid());
        assert!(chord(122, Modifiers::default()).is_valid());
        assert!(chord(0, HYPER).is_valid());
    }

    #[test]
    fn a_recorder_cancels_on_escape_clears_on_delete_and_binds_a_valid_chord() {
        let bare = Modifiers::default();
        assert_eq!(capture(chord(ESCAPE, bare)), Capture::Cancel);
        assert_eq!(capture(chord(DELETE, bare)), Capture::Clear);
        assert_eq!(capture(chord(FORWARD_DELETE, bare)), Capture::Clear);
        assert_eq!(capture(chord(0, bare)), Capture::Ignore);
        assert_eq!(
            capture(chord(ESCAPE, HYPER)),
            Capture::Bind(chord(ESCAPE, HYPER))
        );
    }

    #[test]
    fn carbon_bits_match_the_system_values() {
        assert_eq!(HYPER.carbon(), (1 << 8) | (1 << 9) | (1 << 11) | (1 << 12));
        assert_eq!(Modifiers::default().carbon(), 0);
    }
}
