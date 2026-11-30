// Ported from Tinycast, Tinycast/Features/Emoji/Service/EmojiIndex.swift and Tinycast/Features/Launcher/Model/SearchRelevance.swift, ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::cmp::Reverse;
use std::collections::HashMap;

use caseless::Caseless;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::{decompose_compatible, is_combining_mark};
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};
use unicode_script::{Script, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;

use super::{Entry, Usage};

const LEADING_WORD: i64 = 95_000;
const KEYWORD_PENALTY: i64 = 500;
const NAME_WORDS: i64 = 60_000;
const MIXED_WORDS: i64 = 50_000;
const USAGE_LIMIT: i64 = 100;

#[derive(Debug)]
pub(super) struct SearchText {
    name: Candidate,
    keywords: Candidate,
    phrases: Vec<Candidate>,
}

impl SearchText {
    pub(super) fn new(name: &str, keywords: &str) -> Self {
        Self {
            name: Candidate::new(name),
            keywords: Candidate::new(keywords),
            phrases: keywords
                .split(',')
                .filter(|phrase| !phrase.is_empty())
                .map(Candidate::new)
                .collect(),
        }
    }

    fn score(&self, query: &Query<'_>, terms: &[&str]) -> Option<i64> {
        let mut name_only = true;
        for term in terms {
            if contains_word_start(&self.name.text, term) {
                continue;
            }
            if term.contains(',') || !contains_word_start(&self.keywords.text, term) {
                return None;
            }
            name_only = false;
        }

        let name_match = self.name.matches(query);
        if matches!(name_match, Some(Match::Exact)) {
            return Some(Match::Exact.score());
        }

        let mut best = name_match.map(Match::score);
        if let Some(Match::Prefix(length)) = name_match
            && self
                .name
                .text
                .strip_prefix(query.text)
                .and_then(|suffix| suffix.chars().next())
                .is_some_and(|next| !next.is_alphanumeric())
        {
            best = Some(LEADING_WORD - length);
        }
        if !terms.is_empty() {
            let ordered = match name_match {
                Some(Match::Subsequence(spread)) => spread,
                _ => 0,
            };
            let scattered = if name_only { NAME_WORDS } else { MIXED_WORDS };
            best = best.max(Some(scattered + ordered));
        }
        if self.phrases.is_empty() || self.keywords.matches(query).is_none() {
            return best;
        }
        for phrase in &self.phrases {
            if let Some(matched) = phrase.matches(query) {
                best = best.max(Some(matched.score().min(LEADING_WORD) - KEYWORD_PENALTY));
                if matches!(matched, Match::Exact) {
                    break;
                }
            }
        }
        best
    }
}

pub(super) fn normalize_query(raw: &str) -> String {
    let folded = fold(raw);
    let trimmed = folded.trim();
    let unwrapped = trimmed
        .strip_prefix(':')
        .and_then(|inner| inner.strip_suffix(':'))
        .filter(|inner| !inner.is_empty())
        .unwrap_or(trimmed);
    unwrapped.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn rank<'a>(
    text: &str,
    candidates: &[SearchText],
    entries: &'a [Entry],
    usage: &[Usage],
    limit: usize,
) -> Vec<&'a Entry> {
    if text.is_empty() || limit == 0 {
        return Vec::new();
    }
    let matcher = Query {
        text,
        graphemes: text.graphemes(true).collect(),
    };
    let mut terms: Vec<_> = text.split_whitespace().collect();
    if terms.len() == 1 {
        terms.clear();
    }

    let mut frequent: Vec<_> = usage.iter().collect();
    frequent.sort_by_key(|used| Reverse((used.count, used.last_used)));
    let mut bonuses = HashMap::new();
    for (bonus, used) in (1..=USAGE_LIMIT).rev().zip(frequent) {
        bonuses.entry(used.glyph.as_str()).or_insert(bonus);
    }

    let mut scores: Vec<_> = candidates
        .iter()
        .zip(entries)
        .filter_map(|(candidate, entry)| {
            let score = candidate.score(&matcher, &terms)?;
            let bonus = bonuses.get(entry.glyph()).copied().unwrap_or_default();
            Some((score + bonus, entry))
        })
        .collect();
    scores.sort_by_key(|(score, _)| Reverse(*score));
    scores
        .into_iter()
        .take(limit)
        .map(|(_, entry)| entry)
        .collect()
}

#[derive(Debug)]
struct Candidate {
    text: String,
    length: i64,
}

impl Candidate {
    fn new(raw: &str) -> Self {
        let text = fold(raw);
        let length = i64::try_from(text.graphemes(true).count()).unwrap_or(i64::MAX);
        Self { text, length }
    }

    fn matches(&self, query: &Query<'_>) -> Option<Match> {
        if self.text == query.text {
            return Some(Match::Exact);
        }
        if self.text.starts_with(query.text) {
            return Some(Match::Prefix(self.length));
        }
        if let Some(offset) = self.text.find(query.text) {
            return Some(if is_word_start(&self.text, offset) {
                Match::WordStart(self.length)
            } else {
                Match::Substring(self.length)
            });
        }
        subsequence_score(&query.graphemes, &self.text).map(Match::Subsequence)
    }
}

struct Query<'a> {
    text: &'a str,
    graphemes: Vec<&'a str>,
}

#[derive(Clone, Copy)]
enum Match {
    Exact,
    Prefix(i64),
    WordStart(i64),
    Substring(i64),
    Subsequence(i64),
}

impl Match {
    fn score(self) -> i64 {
        match self {
            Self::Exact => 100_000,
            Self::Prefix(length) => 90_000 - length,
            Self::WordStart(length) => 80_000 - length,
            Self::Substring(length) => 70_000 - length,
            Self::Subsequence(spread) => spread,
        }
    }
}

fn contains_word_start(text: &str, term: &str) -> bool {
    text.match_indices(term)
        .any(|(offset, _)| is_word_start(text, offset))
}

fn is_word_start(text: &str, offset: usize) -> bool {
    text[..offset]
        .graphemes(true)
        .next_back()
        .is_none_or(|previous| !is_word_character(previous))
}

fn is_word_character(grapheme: &str) -> bool {
    grapheme.chars().next().is_some_and(char::is_alphanumeric)
}

fn subsequence_score(query: &[&str], text: &str) -> Option<i64> {
    let mut next = query.iter();
    let mut wanted = next.next()?;
    let mut score = 0;
    let mut run = 0;
    let mut matched_previous = false;
    let mut previous = None;
    for character in text.graphemes(true) {
        let matched = character == *wanted;
        if matched {
            run = if matched_previous { run + 1 } else { 0 };
            score += 1 + run * 3;
            score += match previous {
                None => 12,
                Some(previous) if !is_word_character(previous) => 8,
                _ => 0,
            };
            let Some(following) = next.next() else {
                return Some(score);
            };
            wanted = following;
        }
        matched_previous = matched;
        previous = Some(character);
    }
    None
}

fn fold(value: &str) -> String {
    if value.is_ascii() {
        return value.to_ascii_lowercase();
    }
    let mut width_folded = String::new();
    for character in value.nfc() {
        if character.general_category() == GeneralCategory::Format {
            continue;
        }
        match character {
            '\u{ff01}'..='\u{ff9d}' | '\u{ffa0}'..='\u{ffef}' => {
                decompose_compatible(character, |part| width_folded.push(part));
            }
            _ => width_folded.push(character),
        }
    }
    let mut folded = String::new();
    for grapheme in width_folded.graphemes(true) {
        // Foundation's diacritic fold keeps marks meaningful to the other supported scripts.
        let strip_marks = grapheme.chars().next().is_some_and(|first| {
            matches!(
                first.script(),
                Script::Latin | Script::Greek | Script::Cyrillic
            )
        });
        if strip_marks {
            folded.extend(
                grapheme
                    .nfd()
                    .filter(|&part| !is_combining_mark(part))
                    .default_case_fold(),
            );
        } else {
            folded.extend(grapheme.chars().default_case_fold());
        }
    }
    folded.nfc().collect()
}
