// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Launcher/Model/ScriptRomanization.swift. AGPL-3.0-or-later.
//
// Changed in the port: the source calls ICU through `String.applyingTransform`. This crate
// builds without macOS, so the app installs that call once with `set_transform`; until it
// does, Han, kana, Hangul and other scripts read as typed and only Cyrillic romanizes.

//! What a name in another script gets typed as, routed per script.

use std::sync::OnceLock;

use crate::fuzzy;

/// The scripts worth their own rule; everything else ICU's generic transform handles well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Script {
    Han,
    Japanese,
    Hangul,
    Cyrillic,
    Other,
}

/// The two ICU transforms the readings need.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transform {
    MandarinToLatin,
    ToLatin,
}

/// Applies an ICU transform, or gives `None` when ICU cannot.
pub type TransformFn = fn(&str, Transform) -> Option<String>;

static TRANSFORM: OnceLock<TransformFn> = OnceLock::new();

/// Installs the system's ICU transforms. The first call wins.
pub fn set_transform(transform: TransformFn) {
    // A second call would change how stored terms read, so it is ignored.
    let _ = TRANSFORM.set(transform);
}

/// Words one space apart, folded; `None` when the name is Latin already.
pub fn latin(name: &str) -> Option<String> {
    let reading = match script(name)? {
        Script::Han => transform(name, Transform::MandarinToLatin),
        // Only the kana romanize: ICU would read the kanji as Mandarin, which is a wrong word.
        Script::Japanese => transform(&dropping(name, HAN_RANGES), Transform::ToLatin),
        Script::Hangul | Script::Other => transform(name, Transform::ToLatin),
        Script::Cyrillic => Some(cyrillic_reading(name)),
    }?;
    let spaced = reading.split_whitespace().collect::<Vec<_>>().join(" ");
    let folded = fuzzy::normalized(&spaced);
    (!folded.is_empty() && folded != fuzzy::normalized(name)).then_some(folded)
}

/// The first script with a rule of its own, kana before Han so a Japanese title routes right.
pub fn script(name: &str) -> Option<Script> {
    let (mut han, mut hangul, mut cyrillic, mut other) = (false, false, false, false);
    for scalar in name.chars() {
        if contains(KANA_RANGES, scalar) {
            return Some(Script::Japanese);
        }
        if contains(HAN_RANGES, scalar) {
            han = true;
        } else if contains(HANGUL_RANGES, scalar) {
            hangul = true;
        } else if contains(CYRILLIC_RANGES, scalar) {
            cyrillic = true;
        } else if u32::from(scalar) > 0x24F && scalar.is_alphabetic() {
            other = true;
        }
    }
    if han {
        Some(Script::Han)
    } else if hangul {
        Some(Script::Hangul)
    } else if cyrillic {
        Some(Script::Cyrillic)
    } else {
        other.then_some(Script::Other)
    }
}

/// ICU's Cyrillic is scientific: `Яндекс` becomes `Ândeks`, never the `yandex` users type.
fn cyrillic_reading(name: &str) -> String {
    let mut result = String::new();
    for character in name.to_lowercase().chars() {
        if let Some(latin) = cyrillic_latin(character) {
            result.push_str(latin);
        } else if character.is_alphabetic() || character.is_numeric() {
            result.push(character);
        } else {
            result.push(' ');
        }
    }
    result
}

fn cyrillic_latin(character: char) -> Option<&'static str> {
    Some(match character {
        'а' => "a",
        'б' => "b",
        'в' => "v",
        'г' | 'ґ' => "g",
        'д' => "d",
        'е' | 'э' => "e",
        'ё' => "yo",
        'є' => "ye",
        'ж' => "zh",
        'з' => "z",
        'и' | 'і' => "i",
        'ї' => "yi",
        'й' | 'ы' => "y",
        'к' => "k",
        'л' => "l",
        'м' => "m",
        'н' => "n",
        'о' => "o",
        'п' => "p",
        'р' => "r",
        'с' => "s",
        'т' => "t",
        'у' | 'ў' => "u",
        'ф' => "f",
        'х' => "kh",
        'ц' => "ts",
        'ч' => "ch",
        'ш' => "sh",
        'щ' => "shch",
        'ъ' | 'ь' => "",
        'ю' => "yu",
        'я' => "ya",
        _ => return None,
    })
}

fn transform(value: &str, transform: Transform) -> Option<String> {
    let apply = TRANSFORM.get()?;
    apply(value, transform).map(|reading| fuzzy::normalized(&reading))
}

fn dropping(value: &str, ranges: &[(u32, u32)]) -> String {
    value
        .chars()
        .filter(|&scalar| !contains(ranges, scalar))
        .collect()
}

fn contains(ranges: &[(u32, u32)], scalar: char) -> bool {
    let value = u32::from(scalar);
    ranges
        .iter()
        .any(|&(first, last)| (first..=last).contains(&value))
}

const HAN_RANGES: &[(u32, u32)] = &[(0x3400, 0x4DBF), (0x4E00, 0x9FFF), (0xF900, 0xFAFF)];
const KANA_RANGES: &[(u32, u32)] = &[(0x3040, 0x309F), (0x30A0, 0x30FF), (0x31F0, 0x31FF)];
const HANGUL_RANGES: &[(u32, u32)] = &[
    (0x1100, 0x11FF),
    (0x3130, 0x318F),
    (0xA960, 0xA97F),
    (0xAC00, 0xD7AF),
];
const CYRILLIC_RANGES: &[(u32, u32)] = &[(0x0400, 0x052F)];
