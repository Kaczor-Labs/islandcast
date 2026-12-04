// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Launcher/Model/SearchRelevance.swift (`FuzzyMatch`). AGPL-3.0-or-later.
//
// Changed in the port: Foundation's `folding(options:locale:)` has no Rust counterpart, so
// `normalized` applies the same three options itself: marks are stripped from Latin, Greek and
// Cyrillic and kept on every other script. `SearchAlias`, `SearchFields` and `SearchRelevance` rank
// menu items and windows, which Islandcast does not search, and are not ported.

//! The fold every search shares, and the tier a query hits one name at.

use caseless::Caseless;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::{decompose_compatible, is_combining_mark};
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};
use unicode_script::{Script, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;

/// How a query hits a candidate, strongest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Exact,
    Prefix,
    WordStart,
    Substring,
    Subsequence,
}

/// One hit, with the geometry a caller ranks by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    pub tier: Tier,
    /// Characters into the candidate the hit begins; 0 for both anchored tiers.
    pub offset: usize,
    pub query_length: usize,
    pub candidate_length: usize,
    /// The subsequence walk's raw bonus total, and 0 for every literal tier.
    pub spread: i64,
}

impl Match {
    /// One ordering for a caller ranking a single field, with no role to weigh.
    pub fn score(&self) -> i64 {
        let length = i64::try_from(self.candidate_length).unwrap_or(i64::MAX);
        match self.tier {
            Tier::Exact => 100_000,
            Tier::Prefix => 90_000 - length,
            Tier::WordStart => 80_000 - length,
            Tier::Substring => 70_000 - length,
            Tier::Subsequence => self.spread,
        }
    }
}

/// A query folded once, so ranking doesn't re-fold it for every candidate field.
#[derive(Clone, Debug)]
pub struct Query {
    text: String,
    /// Split once too: the subsequence pass compares one character at a time.
    characters: Vec<Box<str>>,
}

impl Query {
    pub fn new(raw: &str) -> Self {
        Self::folded(normalized(raw))
    }

    /// For text that already went through [`normalized`].
    pub fn folded(text: String) -> Self {
        let characters = text.graphemes(true).map(Box::from).collect();
        Self { text, characters }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

/// A candidate folded once, for an index that matches the same text against every query.
#[derive(Clone, Debug)]
pub struct Candidate {
    text: String,
    length: usize,
}

impl Candidate {
    pub fn new(raw: &str) -> Self {
        let text = normalized(raw);
        let length = text.graphemes(true).count();
        Self { text, length }
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

/// The tier a query hits a candidate at.
pub fn matching(query: &Query, candidate: &Candidate) -> Option<Match> {
    let q = query.text.as_str();
    let c = candidate.text.as_str();
    let hit = |tier, offset, spread| Match {
        tier,
        offset,
        query_length: query.characters.len(),
        candidate_length: candidate.length,
        spread,
    };
    if q.is_empty() || c == q {
        return Some(hit(Tier::Exact, 0, 0));
    }
    if c.starts_with(q) {
        return Some(hit(Tier::Prefix, 0, 0));
    }
    if let Some(index) = c.find(q) {
        let tier = if is_word_start(c, index) {
            Tier::WordStart
        } else {
            Tier::Substring
        };
        return Some(hit(tier, c[..index].graphemes(true).count(), 0));
    }
    let spread = subsequence_score(&query.characters, c)?;
    Some(hit(Tier::Subsequence, 0, spread))
}

/// Score-only form, for callers that rank one field and don't band by match strength.
pub fn score(query: &Query, candidate: &str) -> Option<i64> {
    matching(query, &Candidate::new(candidate)).map(|hit| hit.score())
}

/// The one fold every search shares: matching, learned-ranking keys and dedup all call it.
/// Case-, diacritic- and width-insensitive, and locale-independent: a Turkish fold maps "I" to
/// "ı" and orphans every stored key.
pub fn normalized(value: &str) -> String {
    if !value.chars().any(|scalar| u32::from(scalar) >= 0xAD) {
        return value.to_lowercase();
    }
    // Composed first, so a Korean or Vietnamese IME's decomposed input folds like typed text.
    let mut narrow = String::with_capacity(value.len());
    for scalar in value.nfc() {
        if scalar.general_category() == GeneralCategory::Format {
            continue;
        }
        match scalar {
            '\u{ff01}'..='\u{ff9d}' | '\u{ffa0}'..='\u{ffef}' => {
                decompose_compatible(scalar, |part| narrow.push(part));
            }
            _ => narrow.push(scalar),
        }
    }
    fold(&narrow)
}

/// The case and diacritic part of [`normalized`], for text that is already composed and narrow.
pub fn fold(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    for character in text.graphemes(true) {
        // Foundation's diacritic fold keeps marks that carry meaning in every other script.
        let strips_marks = character.chars().next().is_some_and(|first| {
            matches!(
                first.script(),
                Script::Latin | Script::Greek | Script::Cyrillic
            )
        });
        if strips_marks {
            folded.extend(
                character
                    .nfd()
                    .filter(|&part| !is_combining_mark(part))
                    .default_case_fold(),
            );
        } else {
            folded.extend(character.chars().default_case_fold());
        }
    }
    folded.nfc().collect()
}

/// Whether `text` begins a word at byte `index`: at the start, or after a non-alphanumeric.
pub fn is_word_start(text: &str, index: usize) -> bool {
    text[..index]
        .graphemes(true)
        .next_back()
        .is_none_or(|previous| !is_word_character(previous))
}

fn is_word_character(character: &str) -> bool {
    character.chars().next().is_some_and(char::is_alphanumeric)
}

fn subsequence_score(q: &[Box<str>], c: &str) -> Option<i64> {
    let mut qi = 0;
    let mut score = 0;
    let mut run = 0;
    let mut matched_at: Option<usize> = None;
    let mut previous: Option<&str> = None;
    for (ci, ch) in c.graphemes(true).enumerate() {
        if qi < q.len() && ch == &*q[qi] {
            let mut bonus = 1;
            if ci > 0 && matched_at == Some(ci - 1) {
                run += 1;
                bonus += run * 3;
            } else {
                run = 0;
            }
            if ci == 0 {
                bonus += 12;
            } else if previous.is_some_and(|previous| !is_word_character(previous)) {
                bonus += 8;
            }
            score += bonus;
            matched_at = Some(ci);
            qi += 1;
            if qi == q.len() {
                break;
            }
        }
        previous = Some(ch);
    }
    (qi == q.len()).then_some(score)
}

/// What a contiguous run from index 0 would score, so `spread` normalizes to a fraction.
pub fn reference_spread(query_length: i64) -> i64 {
    if query_length <= 0 {
        return 1;
    }
    13 + (query_length - 1) + 3 * query_length * (query_length - 1) / 2
}
