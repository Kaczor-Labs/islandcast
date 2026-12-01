// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Launcher/Model/LauncherMatch.swift. AGPL-3.0-or-later.

//! A name folded for search, and the best alignment of a query over it.

use super::romanization;
use crate::fuzzy;

/// Folded once per index change, never per keystroke.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct SearchText {
    /// UTF-16, because the scorer walks it by index on every keystroke.
    units: Vec<u16>,
    /// Word starts no separator marks, such as a capital after a lowercase letter.
    humps: Vec<usize>,
}

impl SearchText {
    /// A name read the way another script is typed: `微信` as `wei xin`.
    pub fn transliterated(raw: &str) -> Self {
        match romanization::latin(raw) {
            Some(latin) => Self::from_units(latin.encode_utf16().collect(), Vec::new()),
            None => Self::folded(raw),
        }
    }

    /// A name compared against the query as typed.
    pub fn folded(raw: &str) -> Self {
        Self::from_units(fuzzy::normalized(raw).encode_utf16().collect(), humps(raw))
    }

    pub fn from_units(units: Vec<u16>, humps: Vec<usize>) -> Self {
        Self { units, humps }
    }

    pub fn units(&self) -> &[u16] {
        &self.units
    }

    pub fn humps(&self) -> &[usize] {
        &self.humps
    }

    pub fn is_empty(&self) -> bool {
        self.units.is_empty()
    }

    pub fn string(&self) -> String {
        String::from_utf16_lossy(&self.units)
    }

    /// Two texts as one phrase, so `brew search` reaches `Search` under `Brew`.
    pub fn joined(&self, other: &Self) -> Self {
        let mut units = self.units.clone();
        units.push(SPACE);
        units.extend_from_slice(&other.units);
        let shift = self.units.len() + 1;
        let humps = self
            .humps
            .iter()
            .copied()
            .chain(other.humps.iter().map(|hump| hump + shift))
            .collect();
        Self { units, humps }
    }
}

/// ASCII only: its fold keeps every index, where a non-ASCII fold can shift them.
fn humps(raw: &str) -> Vec<usize> {
    let mut humps = Vec::new();
    let (mut before_previous, mut previous) = (0u8, 0u8);
    for (offset, byte) in raw.bytes().enumerate() {
        if byte >= 0x80 {
            return Vec::new();
        }
        if (previous.is_ascii_lowercase() && byte.is_ascii_uppercase())
            || (previous.is_ascii_digit() && byte.is_ascii_alphabetic())
        {
            humps.push(offset);
        } else if before_previous.is_ascii_uppercase()
            && previous.is_ascii_uppercase()
            && byte.is_ascii_lowercase()
        {
            // The capital before this lowercase letter ends an acronym and starts a word.
            humps.push(offset - 1);
        }
        (before_previous, previous) = (previous, byte);
    }
    humps
}

/// How a query fits a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Exact,
    /// `skipped` counts query separators with nothing to land on.
    Scored {
        score: i64,
        skipped: usize,
    },
}

impl Outcome {
    pub fn value(self) -> i64 {
        match self {
            Self::Exact => i64::MAX,
            Self::Scored { score, .. } => score,
        }
    }
}

pub(super) const SPACE: u16 = 0x20;

/// Below this many letters the pre-check costs more than the alignment it would skip.
const PRECHECK_THRESHOLD: usize = 2;

/// The best alignment of a query over a text, where a word start outscores any other letter.
pub fn match_in(query: &SearchText, target: &SearchText) -> Option<Outcome> {
    let q = query.units();
    let t = target.units();
    if q.is_empty() {
        return None;
    }
    if q == t {
        return Some(Outcome::Exact);
    }
    let letters = q.iter().filter(|&&unit| !is_separator(unit)).count();
    if letters > t.len() {
        return None;
    }
    if letters > PRECHECK_THRESHOLD && !is_rough_subsequence(q, t) {
        return None;
    }
    align(q, t, target.humps(), letters)
}

pub fn is_separator(unit: u16) -> bool {
    matches!(
        unit,
        0x09 | 0x0A | 0x20 | 0x28 | 0x29 | 0x2D | 0x2E | 0x2F | 0x5B | 0x5D
    )
}

/// A query separator may skip ahead, so this only rules out a letter the text lacks.
fn is_rough_subsequence(q: &[u16], t: &[u16]) -> bool {
    let mut position = 0;
    for &unit in q {
        if is_separator(unit) {
            if position < t.len() && is_separator(t[position]) {
                position += 1;
            }
            continue;
        }
        let Some(found) = t[position..].iter().position(|&other| other == unit) else {
            return false;
        };
        position += found + 1;
    }
    true
}

/// One row per query character; a running maximum keeps a row linear in the text.
fn align(q: &[u16], t: &[u16], humps: &[usize], letters: usize) -> Option<Outcome> {
    const MISS: i64 = i64::MIN;
    let width = t.len();
    let mut previous = vec![MISS; width];
    let mut current = vec![MISS; width];
    // The first column the last kept row matched at; the next row starts after it.
    let mut anchor: Option<usize> = None;
    let (mut row_start, mut row_end) = (0, 0);
    let mut matched = 0;
    let mut skipped = 0;

    for &unit in q {
        let unit_is_separator = is_separator(unit);
        let lower = anchor.map_or(0, |anchor| anchor + 1);
        // Matched separators count against letters still owed, so the bound can pass the end.
        let upper = width.min((width + 1 + matched).saturating_sub(letters));
        let mut first = None;
        let mut gap_best = MISS;
        for column in lower..upper {
            if let Some(anchor) = anchor
                && column >= anchor + 2
            {
                gap_best = gap_best.max(previous[column - 2]);
            }
            let candidate = t[column];
            let same = candidate == unit;
            let both_separators = !same && unit_is_separator && is_separator(candidate);
            if !same && !both_separators {
                current[column] = MISS;
                continue;
            }
            let points = if both_separators {
                1
            } else if anchor.is_none() && column == 0 {
                4
            } else {
                word_points(t, column, humps)
            };
            current[column] = if anchor.is_none() {
                points
            } else {
                let mut best = MISS;
                let adjacent = previous[column - 1];
                if adjacent != MISS {
                    best = adjacent + points;
                }
                if gap_best != MISS {
                    best = best.max(gap_best + points - 1);
                }
                best
            };
            first.get_or_insert(column);
        }
        if let Some(first) = first {
            anchor = Some(first);
            matched += 1;
            row_start = lower;
            row_end = upper;
            std::mem::swap(&mut previous, &mut current);
        } else if unit_is_separator {
            skipped += 1;
        } else {
            return None;
        }
    }
    anchor?;
    let best = previous[row_start..row_end]
        .iter()
        .copied()
        .max()
        .unwrap_or(MISS);
    (best != MISS).then_some(Outcome::Scored {
        score: best,
        skipped,
    })
}

fn word_points(t: &[u16], column: usize, humps: &[usize]) -> i64 {
    let starts_word =
        (is_separator(t[column - 1]) && !is_separator(t[column])) || humps.contains(&column);
    if starts_word { 3 } else { 2 }
}

/// How loose a fuzzy hit may be and still show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SearchSensitivity {
    Low,
    #[default]
    Medium,
    High,
}

impl SearchSensitivity {
    pub const ALL: [Self; 3] = [Self::Low, Self::Medium, Self::High];

    /// The value stored in settings.
    pub fn id(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|sensitivity| sensitivity.id() == id)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
        }
    }

    /// `query_length` is in the units the outcome was scored against.
    pub fn accepts(self, outcome: Outcome, query_length: usize) -> bool {
        let Outcome::Scored { score, skipped } = outcome else {
            return true;
        };
        let length = i64::try_from(query_length).unwrap_or(i64::MAX)
            - i64::try_from(skipped).unwrap_or(i64::MAX);
        match self {
            Self::Low => true,
            Self::Medium => 2 * score >= 3 * (length - 2) + 8,
            Self::High => score > 2 * length,
        }
    }
}
