// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Launcher/Model/EntryNaming.swift. AGPL-3.0-or-later.

//! The one place an entry's searchable names are decided, for every kind alike.

use std::collections::HashSet;

use super::search_text::SearchText;
use crate::fuzzy;

/// Every name an entry carries before folding.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Sources {
    pub name: String,
    /// Ranked like the title: a translation, a renamed file.
    pub alternate_titles: Vec<String>,
    /// What the entry comes from, shown beside it.
    pub subtitle: Option<String>,
    /// Found by, never ranked by: a declared name.
    pub keywords: Vec<String>,
}

/// Built by [`profile`] alone.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct SearchProfile {
    pub title: SearchText,
    pub alternate_titles: Vec<SearchText>,
    pub subtitle: Option<SearchText>,
    /// Match to appear, never to rank.
    pub keywords: Vec<SearchText>,
}

pub fn profile(sources: &Sources) -> SearchProfile {
    let title = SearchText::transliterated(&sources.name);
    // Folded, never transliterated: these compare against the query as typed.
    let alternate_titles = usable(&sources.alternate_titles, &[sources.name.as_str()])
        .into_iter()
        .map(SearchText::folded)
        .collect();
    let subtitle = sources
        .subtitle
        .as_deref()
        .map(SearchText::transliterated)
        .filter(|subtitle| !subtitle.is_empty() && subtitle.units() != title.units());
    let mut rejected = vec![sources.name.as_str()];
    rejected.extend(sources.alternate_titles.iter().map(String::as_str));
    let mut keywords: Vec<SearchText> = usable(&sources.keywords, &rejected)
        .into_iter()
        .map(SearchText::transliterated)
        .collect();
    if let Some(subtitle) = &subtitle {
        keywords.push(title.joined(subtitle));
        keywords.push(subtitle.joined(&title));
    }
    SearchProfile {
        title,
        alternate_titles,
        subtitle,
        keywords,
    }
}

pub fn stripping_app_extension(name: &str) -> &str {
    name.strip_suffix(".app").unwrap_or(name)
}

/// Info.plist lists repeat the name and ship `ALTERNATE_NAME_1` placeholders.
pub fn usable<'raw>(raw: &'raw [String], existing: &[&str]) -> Vec<&'raw str> {
    let mut seen: HashSet<String> = existing
        .iter()
        .map(|name| fuzzy::normalized(stripping_app_extension(name)))
        .collect();
    raw.iter()
        .filter_map(|candidate| {
            let name = candidate.trim();
            if name.is_empty() || is_placeholder(name) {
                return None;
            }
            let key = fuzzy::normalized(stripping_app_extension(name));
            (!key.is_empty() && seen.insert(key)).then_some(name)
        })
        .collect()
}

/// A lone SCREAMING_SNAKE token is an untranslated placeholder, and several ship.
fn is_placeholder(name: &str) -> bool {
    name.contains('_')
        && !name
            .chars()
            .any(|character| character.is_lowercase() || character.is_whitespace())
}
