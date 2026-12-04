// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Launcher/Model/LauncherOrder.swift. AGPL-3.0-or-later.
//
// Changed in the port: `localizedStandardCompare` has no Rust counterpart, so `collate` compares
// the folded names with digit runs read as numbers. The sort is a merge sort of our own, since
// the rule chain is not a total order and the standard sort may panic on one.

//! The launcher's two orderings, kept pure so a test ranks the shipped code.

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::collections::HashSet;

use super::naming::SearchProfile;
use super::ranking::LauncherUsage;
use super::search_text::{Outcome, SearchSensitivity, SearchText, match_in};
use crate::fuzzy;

/// Folded once per pass, in both forms the fields compare against.
#[derive(Clone, Debug)]
pub struct Query {
    /// Titles, subtitles, keywords and search terms compare against the Latin reading.
    pub latin: SearchText,
    /// Alternate titles and aliases compare against the text as typed.
    pub typed: SearchText,
    pub term: String,
}

impl Query {
    /// Longer pasted text is cut here, since ranking cost grows with the query.
    pub const MAX_LENGTH: usize = 256;

    pub fn new(raw: &str) -> Self {
        let trimmed = raw.trim();
        let trimmed = trimmed
            .char_indices()
            .nth(Self::MAX_LENGTH)
            .map_or(trimmed, |(end, _)| trimmed[..end].trim_end());
        let typed = SearchText::folded(trimmed);
        Self {
            latin: SearchText::transliterated(trimmed),
            term: typed.string(),
            typed,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.typed.is_empty()
    }
}

/// A query read as the name of a category of entries.
#[derive(Clone, Debug)]
pub struct CategoryQuery {
    pub name: String,
    query: fuzzy::Query,
}

impl CategoryQuery {
    const PREFIX_LENGTH: usize = 3;

    pub fn new(raw: &str) -> Self {
        let name = fuzzy::normalized(&raw.split_whitespace().collect::<Vec<_>>().join(" "));
        let query = fuzzy::Query::new(&name);
        Self { name, query }
    }

    pub fn matches(&self, candidate: &fuzzy::Candidate) -> bool {
        if self.query.is_empty() {
            return false;
        }
        let Some(hit) = fuzzy::matching(&self.query, candidate) else {
            return false;
        };
        match hit.tier {
            fuzzy::Tier::Exact => true,
            fuzzy::Tier::Prefix | fuzzy::Tier::WordStart => hit.query_length >= Self::PREFIX_LENGTH,
            fuzzy::Tier::Substring | fuzzy::Tier::Subsequence => false,
        }
    }
}

/// What ranks an entry besides how the query fits its names.
#[derive(Clone, Debug)]
pub struct Signals {
    pub alias: Option<SearchText>,
    pub usage: LauncherUsage,
    /// Which kind wins a full tie; higher first.
    pub priority: i32,
    pub title: String,
    /// Queries this entry wins until the user opens a rival more.
    pub boosted_terms: HashSet<String>,
}

/// The matches for a query, best first, at most `limit` of them.
pub fn ranked<Item: Copy, Profile: Borrow<SearchProfile>>(
    items: &[Item],
    query: &Query,
    sensitivity: SearchSensitivity,
    limit: usize,
    profile: impl Fn(Item) -> Profile,
    signals: impl Fn(Item) -> Signals,
) -> Vec<Item> {
    if query.is_empty() {
        return Vec::new();
    }
    let scored: Vec<(Item, Candidate)> = items
        .iter()
        .enumerate()
        .filter_map(|(position, &item)| {
            let signals = signals(item);
            let facts = Facts::new(profile(item).borrow(), &signals, query, sensitivity)?;
            Some((
                item,
                Candidate {
                    facts: Some(facts),
                    signals,
                    position,
                },
            ))
        })
        .collect();
    let length = query.latin.units().len();
    let mut sorted = sorted_by(scored, |a, b| orders(&a.1, &b.1, length));
    sorted.truncate(limit);
    sorted.into_iter().map(|(item, _)| item).collect()
}

/// The empty list: most frecent first, then aliased entries, then by kind and name.
pub fn by_usage<Item: Copy>(items: &[Item], signals: impl Fn(Item) -> Signals) -> Vec<Item> {
    let candidates = items
        .iter()
        .enumerate()
        .map(|(position, &item)| {
            (
                item,
                Candidate {
                    facts: None,
                    signals: signals(item),
                    position,
                },
            )
        })
        .collect();
    sorted_by(candidates, |a, b| {
        let order = tiebreak(&a.1, &b.1);
        if order == 0 {
            a.1.position < b.1.position
        } else {
            order < 0
        }
    })
    .into_iter()
    .map(|(item, _)| item)
    .collect()
}

/// A stable merge sort that tolerates a comparator that is not a total order.
fn sorted_by<T>(mut items: Vec<T>, before: impl Fn(&T, &T) -> bool + Copy) -> Vec<T> {
    if items.len() < 2 {
        return items;
    }
    let right = sorted_by(items.split_off(items.len() / 2), before);
    let left = sorted_by(items, before);
    let mut merged = Vec::with_capacity(left.len() + right.len());
    let (mut left, mut right) = (left.into_iter().peekable(), right.into_iter().peekable());
    loop {
        match (left.peek(), right.peek()) {
            (Some(a), Some(b)) => {
                let take_right = before(b, a);
                merged.extend(if take_right {
                    right.next()
                } else {
                    left.next()
                });
            }
            (Some(_), None) => merged.extend(left.next()),
            (None, Some(_)) => merged.extend(right.next()),
            (None, None) => return merged,
        }
    }
}

// One entry's match

struct Candidate {
    facts: Option<Facts>,
    signals: Signals,
    position: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AliasHit {
    None,
    Prefix,
    Exact,
}

/// How a past search term relates to the query; the length is the stored term's.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TermHit {
    None,
    Exact,
    Prefix,
    Overbounds(usize),
}

impl TermHit {
    fn strength(self) -> i32 {
        match self {
            Self::None => 0,
            Self::Overbounds(_) => 1,
            Self::Prefix => 2,
            Self::Exact => 3,
        }
    }

    /// A stored term this long or longer is specific enough to reorder a longer query.
    fn is_long_overbounds(self) -> bool {
        matches!(self, Self::Overbounds(length) if length >= OVERBOUNDS_FLOOR)
    }
}

/// Built only for an entry that matches.
struct Facts {
    alias: AliasHit,
    is_boosted: bool,
    title_exact: bool,
    /// The best of the title and alternate titles; an exact hit is `i64::MAX`.
    title: i64,
    title_prefix: bool,
    subtitle_exact: bool,
    subtitle: i64,
    term: TermHit,
}

impl Facts {
    fn new(
        profile: &SearchProfile,
        signals: &Signals,
        query: &Query,
        sensitivity: SearchSensitivity,
    ) -> Option<Self> {
        let latin_length = query.latin.units().len();
        let typed_length = query.typed.units().len();
        let alias = signals
            .alias
            .as_ref()
            .map_or(AliasHit::None, |alias| alias_hit(alias, &query.typed));
        let title_match = match_in(&query.latin, &profile.title);
        let mut alternate_titles: Vec<&SearchText> = profile.alternate_titles.iter().collect();
        if alias == AliasHit::None
            && let Some(text) = &signals.alias
        {
            alternate_titles.push(text);
        }
        let alternates: Vec<Option<Outcome>> = alternate_titles
            .iter()
            .map(|title| match_in(&query.typed, title))
            .collect();
        let subtitle_match = profile
            .subtitle
            .as_ref()
            .and_then(|subtitle| match_in(&query.latin, subtitle));

        let passes = |outcome: Option<Outcome>, length: usize| {
            outcome.is_some_and(|outcome| sensitivity.accepts(outcome, length))
        };
        let is_matching = alias != AliasHit::None
            || passes(title_match, latin_length)
            || alternates
                .iter()
                .any(|&outcome| passes(outcome, typed_length))
            || passes(subtitle_match, latin_length)
            || profile
                .keywords
                .iter()
                .any(|keyword| passes(match_in(&query.latin, keyword), latin_length));
        if !is_matching {
            return None;
        }

        Some(Self {
            alias,
            is_boosted: signals.boosted_terms.contains(&query.term),
            title_exact: title_match == Some(Outcome::Exact)
                || alternates.contains(&Some(Outcome::Exact)),
            title: alternates
                .iter()
                .fold(value(title_match), |best, &outcome| {
                    best.max(value(outcome))
                }),
            title_prefix: profile.title.units().starts_with(query.latin.units())
                || alternate_titles
                    .iter()
                    .any(|title| title.units().starts_with(query.typed.units())),
            subtitle_exact: subtitle_match == Some(Outcome::Exact),
            subtitle: value(subtitle_match),
            term: term_hit(&signals.usage.search_terms, query.latin.units()),
        })
    }
}

/// A miss sorts below every alignment.
fn value(outcome: Option<Outcome>) -> i64 {
    outcome.map_or(i64::MIN, Outcome::value)
}

/// A prefix hit must leave some of the alias still untyped.
fn alias_hit(alias: &SearchText, query: &SearchText) -> AliasHit {
    let (a, q) = (alias.units(), query.units());
    if a.len() > q.len() {
        if a.starts_with(q) {
            AliasHit::Prefix
        } else {
            AliasHit::None
        }
    } else if a == q {
        AliasHit::Exact
    } else {
        AliasHit::None
    }
}

/// Newest term first: an exact one wins outright, then the newest prefix.
fn term_hit(terms: &[String], query: &[u16]) -> TermHit {
    let mut best = TermHit::None;
    for term in terms.iter().rev() {
        let stored: Vec<u16> = term.encode_utf16().collect();
        if stored.is_empty() {
            continue;
        }
        match stored.len().cmp(&query.len()) {
            Ordering::Greater => {
                if stored.starts_with(query) && best != TermHit::Prefix {
                    best = TermHit::Prefix;
                }
            }
            Ordering::Equal => {
                if stored == query {
                    return TermHit::Exact;
                }
            }
            Ordering::Less => {
                if !query.starts_with(&stored) || query.len() - stored.len() > OVERBOUNDS_REACH {
                    continue;
                }
                match best {
                    TermHit::None => best = TermHit::Overbounds(stored.len()),
                    TermHit::Overbounds(length) if stored.len() > length => {
                        best = TermHit::Overbounds(stored.len());
                    }
                    _ => {}
                }
            }
        }
    }
    best
}

/// How many characters a query may run past a stored term and still be read as it.
const OVERBOUNDS_REACH: usize = 3;
const OVERBOUNDS_FLOOR: usize = 3;

// The comparator

fn orders(a: &Candidate, b: &Candidate, length: usize) -> bool {
    let order = compare(a, b, length);
    if order == 0 {
        a.position < b.position
    } else {
        order < 0
    }
}

/// Negative puts `a` first; the first rule that separates the two decides.
fn compare(a: &Candidate, b: &Candidate, length: usize) -> i32 {
    let (Some(x), Some(y)) = (&a.facts, &b.facts) else {
        return tiebreak(a, b);
    };
    let first_of = |left: bool| if left { -1 } else { 1 };
    if x.alias != y.alias && (x.alias == AliasHit::Exact || y.alias == AliasHit::Exact) {
        return first_of(x.alias == AliasHit::Exact);
    }
    if x.is_boosted != y.is_boosted {
        let (boosted, other) = if x.is_boosted { (a, b) } else { (b, a) };
        let used = other.signals.usage.frecency;
        if !(used > 1.0 && used > boosted.signals.usage.frecency) {
            return first_of(x.is_boosted);
        }
    }
    if length > 3 && (x.title_exact || y.title_exact) {
        if !(x.title_exact && y.title_exact) {
            return first_of(x.title_exact);
        }
        return first(&[term_strength(x.term, y.term), frecency(a, b)])
            .unwrap_or_else(|| tiebreak(a, b));
    }
    let (x_exact, y_exact) = (x.term == TermHit::Exact, y.term == TermHit::Exact);
    if x_exact || y_exact {
        if !(x_exact && y_exact) {
            return first_of(x_exact);
        }
        return first(&[frecency(a, b)]).unwrap_or_else(|| tiebreak(a, b));
    }
    if x.subtitle_exact || y.subtitle_exact {
        if !(x.subtitle_exact && y.subtitle_exact) {
            return first_of(x.subtitle_exact);
        }
        return first(&[frecency(a, b), descending(x.title, y.title)])
            .unwrap_or_else(|| tiebreak(a, b));
    }
    if (x.alias == AliasHit::Prefix) != (y.alias == AliasHit::Prefix) {
        return first_of(x.alias == AliasHit::Prefix);
    }
    let (x_prefix, y_prefix) = (x.term == TermHit::Prefix, y.term == TermHit::Prefix);
    if x_prefix != y_prefix {
        return first_of(x_prefix);
    }
    if x.term != TermHit::None && y.term != TermHit::None {
        if x_prefix
            && y_prefix
            && let Some(order) = first(&[frecency(a, b)])
        {
            return order;
        }
        if let (TermHit::Overbounds(left), TermHit::Overbounds(right)) = (x.term, y.term)
            && left != right
            && (left >= OVERBOUNDS_FLOOR || right >= OVERBOUNDS_FLOOR)
        {
            return descending(left, right);
        }
        if x.term.is_long_overbounds() != y.term.is_long_overbounds() {
            return first_of(x.term.is_long_overbounds());
        }
    }
    if x.term.is_long_overbounds() && y.term == TermHit::None {
        return -1;
    }
    if y.term.is_long_overbounds() && x.term == TermHit::None {
        return 1;
    }
    first(&[
        descending(x.title.max(x.subtitle), y.title.max(y.subtitle)),
        frecency(a, b),
        descending(x.title, y.title),
        descending(x.title_prefix, y.title_prefix),
        descending(a.signals.priority, b.signals.priority),
    ])
    .unwrap_or_else(|| collate(a, b))
}

/// What decides two entries the query cannot tell apart.
fn tiebreak(a: &Candidate, b: &Candidate) -> i32 {
    let aliased = descending(a.signals.alias.is_some(), b.signals.alias.is_some());
    first(&[
        frecency(a, b),
        aliased,
        descending(a.signals.priority, b.signals.priority),
    ])
    .unwrap_or_else(|| collate(a, b))
}

fn term_strength(x: TermHit, y: TermHit) -> i32 {
    if x.strength() != y.strength() {
        return descending(x.strength(), y.strength());
    }
    if let (TermHit::Overbounds(left), TermHit::Overbounds(right)) = (x, y) {
        return descending(left, right);
    }
    0
}

fn frecency(a: &Candidate, b: &Candidate) -> i32 {
    descending(a.signals.usage.frecency, b.signals.usage.frecency)
}

fn collate(a: &Candidate, b: &Candidate) -> i32 {
    match standard_compare(&a.signals.title, &b.signals.title) {
        Ordering::Less => -1,
        Ordering::Greater => 1,
        Ordering::Equal => 0,
    }
}

/// Numeric and case-blind: `Item 2` before `Item 10`.
pub fn standard_compare(left: &str, right: &str) -> Ordering {
    let (left, right) = (fuzzy::normalized(left), fuzzy::normalized(right));
    let (mut a, mut b) = (left.chars().peekable(), right.chars().peekable());
    loop {
        let (Some(&x), Some(&y)) = (a.peek(), b.peek()) else {
            return a.peek().is_some().cmp(&b.peek().is_some());
        };
        let order = if x.is_ascii_digit() && y.is_ascii_digit() {
            let (x, y) = (digit_run(&mut a), digit_run(&mut b));
            x.len().cmp(&y.len()).then(x.cmp(&y))
        } else {
            a.next();
            b.next();
            x.cmp(&y)
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

/// The digits ahead without their leading zeros, so the longer run is the larger number.
fn digit_run(characters: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut digits = String::new();
    while let Some(digit) = characters.next_if(char::is_ascii_digit) {
        if digit != '0' || !digits.is_empty() {
            digits.push(digit);
        }
    }
    digits
}

fn descending<Value: PartialOrd>(left: Value, right: Value) -> i32 {
    if left == right {
        0
    } else if left > right {
        -1
    } else {
        1
    }
}

fn first(orders: &[i32]) -> Option<i32> {
    orders.iter().copied().find(|&order| order != 0)
}
