// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later):
// Tinycast/Features/HotKeys/Model/HotKeySpelling.swift.

use std::collections::{BTreeMap, HashMap};

use crate::chord::{Chord, Modifiers};

use super::PhysicalKey;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ModifierName {
    Control,
    Option,
    Shift,
    Command,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Binding {
    Combo(Chord),
    DoubleTap(ModifierName),
    Modifier(PhysicalKey),
    DoubleModifier(PhysicalKey),
    Globe,
    DoubleGlobe,
}

/// Spells bindings using the base characters of the provided keyboard layout.
#[derive(Debug)]
pub struct Spelling {
    hyper: Option<Modifiers>,
    characters: HashMap<u16, String>,
    codes: HashMap<String, u16>,
}

impl Spelling {
    pub fn new(characters: BTreeMap<u16, String>, hyper: Option<Modifiers>) -> Self {
        let mut spelling = Self {
            hyper,
            characters: HashMap::new(),
            codes: HashMap::new(),
        };
        for (code, character) in characters {
            let name = character.to_lowercase();
            if !NAMED_KEYS.iter().any(|(key, _)| *key == code)
                && !name.is_empty()
                && name
                    .chars()
                    .all(|c| c > ' ' && c != '\u{7f}' && !c.is_whitespace())
                && !spelling.codes.contains_key(&name)
            {
                spelling.codes.insert(name.clone(), code);
                spelling.characters.insert(code, name);
            }
        }
        spelling
    }

    pub fn text(&self, binding: Binding) -> String {
        match binding {
            Binding::Combo(chord) => self.combo_text(chord),
            Binding::Globe => "globe".into(),
            Binding::DoubleGlobe => "double-tap globe".into(),
            Binding::DoubleTap(modifier) => format!("double-tap {}", modifier.text()),
            Binding::Modifier(key) => modifier_text(key).into(),
            Binding::DoubleModifier(key) => format!("double-tap {}", modifier_text(key)),
        }
    }

    pub fn binding(&self, text: &str) -> Option<Binding> {
        let text = text.trim().to_lowercase();
        if text == "globe" {
            return Some(Binding::Globe);
        }
        if let Some(key) = modifier_key(&text) {
            return Some(Binding::Modifier(key));
        }
        if let Some(text) = text.strip_prefix("double-tap ") {
            return match text {
                "globe" => Some(Binding::DoubleGlobe),
                _ => modifier_key(text)
                    .map(Binding::DoubleModifier)
                    .or_else(|| ModifierName::parse(text).map(Binding::DoubleTap)),
            };
        }
        let mut tokens: Vec<_> = text.split('+').map(str::trim).collect();
        if tokens.len() > 2 && tokens.ends_with(&["", ""]) {
            tokens.truncate(tokens.len() - 2);
            tokens.push("+");
        }
        let key = tokens.pop()?;
        let key_code = NAMED_KEYS
            .iter()
            .find(|(_, name)| *name == key)
            .map(|(code, _)| *code)
            .or_else(|| self.codes.get(key).copied())
            .or_else(|| {
                key.strip_prefix("key-")?
                    .parse::<u16>()
                    .ok()
                    .filter(|code| *code < 128)
            })?;
        let mut mods = Modifiers::default();
        for token in tokens {
            match token {
                "fn" => mods.function = true,
                "hyper" => {
                    let hyper = self.hyper?;
                    mods.command |= hyper.command;
                    mods.control |= hyper.control;
                    mods.option |= hyper.option;
                    mods.shift |= hyper.shift;
                    mods.function |= hyper.function;
                }
                _ => match ModifierName::parse(token)? {
                    ModifierName::Control => mods.control = true,
                    ModifierName::Option => mods.option = true,
                    ModifierName::Shift => mods.shift = true,
                    ModifierName::Command => mods.command = true,
                },
            }
        }
        let chord = Chord {
            key_code,
            modifiers: mods,
        };
        chord.is_valid().then_some(Binding::Combo(chord))
    }

    fn combo_text(&self, chord: Chord) -> String {
        let mut flags = chord.modifiers.carbon();
        let mut words = Vec::new();
        if let Some(hyper) = self
            .hyper
            .map(Modifiers::carbon)
            .filter(|mask| flags & mask == *mask)
        {
            words.push("hyper");
            flags &= !hyper;
        }
        for (bit, word) in [
            (17, "fn"),
            (12, "ctrl"),
            (11, "option"),
            (9, "shift"),
            (8, "cmd"),
        ] {
            if flags & (1 << bit) != 0 {
                words.push(word);
            }
        }
        let raw;
        let key = NAMED_KEYS
            .iter()
            .find(|(code, _)| *code == chord.key_code)
            .map(|(_, name)| *name)
            .or_else(|| self.characters.get(&chord.key_code).map(String::as_str));
        words.push(match key {
            Some(name) => name,
            None => {
                raw = format!("key-{}", chord.key_code);
                &raw
            }
        });
        words.join("+")
    }
}

impl ModifierName {
    fn text(self) -> &'static str {
        match self {
            Self::Control => "ctrl",
            Self::Option => "option",
            Self::Shift => "shift",
            Self::Command => "cmd",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "ctrl" | "control" => Self::Control,
            "option" | "opt" | "alt" => Self::Option,
            "shift" => Self::Shift,
            "cmd" | "command" => Self::Command,
            _ => return None,
        })
    }
}

fn modifier_text(key: PhysicalKey) -> &'static str {
    match key {
        PhysicalKey::LeftControl => "left ctrl",
        PhysicalKey::RightControl => "right ctrl",
        PhysicalKey::LeftOption => "left option",
        PhysicalKey::RightOption => "right option",
        PhysicalKey::LeftShift => "left shift",
        PhysicalKey::RightShift => "right shift",
        PhysicalKey::LeftCommand => "left cmd",
        PhysicalKey::RightCommand => "right cmd",
        PhysicalKey::CapsLock | PhysicalKey::None => "",
    }
}

fn modifier_key(text: &str) -> Option<PhysicalKey> {
    let (side, name) = text.split_once(' ')?;
    let name = ModifierName::parse(name.trim_start())?.text();
    let canonical = format!("{side} {name}");
    PhysicalKey::ALL
        .into_iter()
        .find(|key| modifier_text(*key) == canonical)
}

const NAMED_KEYS: &[(u16, &str)] = &[
    (49, "space"),
    (36, "return"),
    (76, "enter"),
    (48, "tab"),
    (51, "delete"),
    (117, "forward-delete"),
    (53, "escape"),
    (123, "left"),
    (124, "right"),
    (126, "up"),
    (125, "down"),
    (115, "home"),
    (119, "end"),
    (116, "page-up"),
    (121, "page-down"),
    (114, "help"),
    (122, "f1"),
    (120, "f2"),
    (99, "f3"),
    (118, "f4"),
    (96, "f5"),
    (97, "f6"),
    (98, "f7"),
    (100, "f8"),
    (101, "f9"),
    (109, "f10"),
    (103, "f11"),
    (111, "f12"),
    (105, "f13"),
    (107, "f14"),
    (113, "f15"),
    (106, "f16"),
    (64, "f17"),
    (79, "f18"),
    (80, "f19"),
    (90, "f20"),
    (82, "keypad-0"),
    (83, "keypad-1"),
    (84, "keypad-2"),
    (85, "keypad-3"),
    (86, "keypad-4"),
    (87, "keypad-5"),
    (88, "keypad-6"),
    (89, "keypad-7"),
    (91, "keypad-8"),
    (92, "keypad-9"),
    (65, "keypad-decimal"),
    (69, "keypad-plus"),
    (78, "keypad-minus"),
    (67, "keypad-multiply"),
    (75, "keypad-divide"),
    (81, "keypad-equals"),
    (71, "keypad-clear"),
];
