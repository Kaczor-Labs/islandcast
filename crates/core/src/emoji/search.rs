// Ported from Tinycast, Tinycast/Features/Emoji/Service/EmojiIndex.swift, ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.
// The matcher it ranks with is the shared port in `crate::fuzzy`.

use std::cmp::Reverse;
use std::collections::HashMap;

use super::{Entry, Usage};
use crate::fuzzy::{self, Candidate, Query, Tier};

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

    fn score(&self, query: &Query, terms: &[&str]) -> Option<i64> {
        let mut name_only = true;
        for term in terms {
            if contains_word_start(self.name.text(), term) {
                continue;
            }
            if term.contains(',') || !contains_word_start(self.keywords.text(), term) {
                return None;
            }
            name_only = false;
        }

        let name_match = fuzzy::matching(query, &self.name);
        if let Some(hit) = name_match
            && hit.tier == Tier::Exact
        {
            return Some(hit.score());
        }

        let mut best = name_match.map(|hit| hit.score());
        if let Some(hit) = name_match
            && hit.tier == Tier::Prefix
            && self
                .name
                .text()
                .strip_prefix(query.text())
                .and_then(|suffix| suffix.chars().next())
                .is_some_and(|next| !next.is_alphanumeric())
        {
            best = Some(LEADING_WORD - i64::try_from(hit.candidate_length).unwrap_or(i64::MAX));
        }
        if !terms.is_empty() {
            let ordered = match name_match {
                Some(hit) if hit.tier == Tier::Subsequence => hit.spread,
                _ => 0,
            };
            let scattered = if name_only { NAME_WORDS } else { MIXED_WORDS };
            best = best.max(Some(scattered + ordered));
        }
        if self.phrases.is_empty() || fuzzy::matching(query, &self.keywords).is_none() {
            return best;
        }
        for phrase in &self.phrases {
            if let Some(matched) = fuzzy::matching(query, phrase) {
                best = best.max(Some(matched.score().min(LEADING_WORD) - KEYWORD_PENALTY));
                if matched.tier == Tier::Exact {
                    break;
                }
            }
        }
        best
    }
}

pub(super) fn normalize_query(raw: &str) -> String {
    let folded = fuzzy::normalized(raw);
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
    let matcher = Query::folded(text.to_owned());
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

fn contains_word_start(text: &str, term: &str) -> bool {
    text.match_indices(term)
        .any(|(offset, _)| fuzzy::is_word_start(text, offset))
}
