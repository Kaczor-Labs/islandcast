// Ported from Tinycast v0.17.0 (c2690533874e22df6bef89e8288b2e4e246bc258), AGPL-3.0-or-later.
// Tinycast/Features/FileSearch/Model/FileSearchQuery.swift and Service/FileIndex.swift.

use std::borrow::Cow;
use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, HashSet};
use std::path::{Path, PathBuf};

use caseless::Caseless;
use percent_encoding::percent_decode_str;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
use unicode_segmentation::UnicodeSegmentation;

use super::Hit;

const RESULT_LIMIT: usize = 200;
const RECENT_LIMIT: usize = 20;
const LAUNCHER_LIMIT: usize = 5;
const LAUNCHER_MINIMUM: usize = 3;
const PRIOR_WEIGHT: i32 = 1_500;
const NON_ASCII: u64 = 1 << 40;

#[derive(Clone, Debug)]
pub struct Query {
    terms: Vec<Vec<u8>>,
    whole: Vec<u8>,
    mask: u64,
    term_masks: Vec<u64>,
    pub location: Option<String>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NameMatch {
    pub score: Option<i32>,
    pub folder_score: Option<i32>,
    pub held: u8,
    pub word_starts: u8,
}

impl Query {
    pub fn prepare(query: &str) -> Option<Self> {
        let query = query.trim();
        let location = location(query);
        let terms: Vec<_> = query
            .strip_prefix("~/")
            .unwrap_or(query)
            .split(|ch: char| ch.is_whitespace() || ch == '/')
            .filter(|term| !term.is_empty() && query != "~")
            .map(|term| fold(term).to_ascii_lowercase().into_bytes())
            .filter(|term| !term.is_empty())
            .collect();
        if terms.is_empty() && location.is_none() {
            return None;
        }
        let whole = terms.join(&b' ');
        let term_masks: Vec<_> = terms.iter().map(|term| character_mask(term)).collect();
        let mask = term_masks.iter().fold(0, |mask, term| mask | term);
        Some(Self {
            terms,
            whole,
            mask,
            term_masks,
            location,
        })
    }

    pub fn has_terms(&self) -> bool {
        !self.terms.is_empty()
    }

    pub fn folder_mask(&self) -> u8 {
        if (2..=8).contains(&self.terms.len()) {
            (u16::pow(2, self.terms.len() as u32) - 1) as u8
        } else {
            0
        }
    }

    /// Matches a distinct name once. Prior and ancestor terms are applied per indexed entry.
    pub fn name_match(&self, name: &str) -> NameMatch {
        self.name_match_with_mask(name, name_mask(name))
    }

    pub fn name_match_with_mask(&self, name: &str, mask: u64) -> NameMatch {
        let folder_terms = self.folder_mask() != 0;
        if !self.has_terms()
            || (!folder_terms && mask & self.mask != self.mask)
            || (folder_terms && !self.term_masks.iter().any(|term| mask & term == *term))
        {
            return NameMatch::default();
        }
        let name = fold(name);
        let bytes = name.as_bytes();
        let mut found = NameMatch::default();
        let mut first_at = None;
        let mut matched = 0;
        for (index, term) in self.terms.iter().enumerate() {
            if mask & self.term_masks[index] != self.term_masks[index] {
                continue;
            }
            let Some(at) = find(term, bytes) else {
                if !folder_terms {
                    return found;
                }
                continue;
            };
            matched += 1;
            if index == 0 {
                first_at = Some(at);
            }
            if folder_terms {
                found.held |= 1 << index;
                if found.folder_score.is_none() {
                    found.folder_score = Some(
                        base_score(term, bytes, at)
                            + if bytes.len() == term.len() { 4_000 } else { 0 },
                    );
                }
                if bytes
                    .windows(term.len())
                    .enumerate()
                    .skip(at)
                    .any(|(at, part)| boundary(bytes, at) && part.eq_ignore_ascii_case(term))
                {
                    found.word_starts |= 1 << index;
                }
            }
        }
        if matched == self.terms.len()
            && let Some(at) = first_at
        {
            let whole_at = if matched == 1 {
                Some(at)
            } else {
                find(&self.whole, bytes)
            };
            let bonus = match whole_at {
                Some(0) if self.whole.len() == bytes.len() => 4_000,
                Some(_) if matched > 1 => 1_500,
                _ => 0,
            };
            found.score = Some(base_score(&self.terms[0], bytes, at) + bonus);
        }
        found
    }
}

/// Precomputed bits reject names missing a character before scanning their spelling.
pub fn name_mask(name: &str) -> u64 {
    let raw = character_mask(name.as_bytes());
    if raw & NON_ASCII == 0 {
        raw
    } else {
        raw | character_mask(fold(name).as_bytes())
    }
}

fn character_mask(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |mask, byte| {
        mask | match byte {
            b'a'..=b'z' => 1 << (byte - b'a'),
            b'A'..=b'Z' => 1 << (byte - b'A'),
            b'0'..=b'9' => 1 << (26 + byte - b'0'),
            b'.' => 1 << 36,
            b'_' => 1 << 37,
            b'-' => 1 << 38,
            b' ' => 1 << 39,
            0x80..=0xff => NON_ASCII,
            _ => 0,
        }
    })
}

fn fold(value: &str) -> Cow<'_, str> {
    if value.is_ascii() {
        return Cow::Borrowed(value);
    }
    Cow::Owned(
        value
            .chars()
            .default_case_fold()
            .nfd()
            .filter(|ch| !is_combining_mark(*ch))
            .collect(),
    )
}

fn location(query: &str) -> Option<String> {
    if query.starts_with('/') || query == "~" || query.starts_with("~/") {
        return Some(query.to_owned());
    }
    let (scheme, mut path) = query.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("file") || path.contains(['?', '#']) {
        return None;
    }
    if let Some(authority) = path.strip_prefix("//") {
        let (host, tail) = authority.split_at(authority.find('/')?);
        if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
            return None;
        }
        path = tail;
    }
    if !path.starts_with('/') || path.starts_with("//") || path.to_ascii_lowercase().contains("%2f")
    {
        return None;
    }
    percent_decode_str(path)
        .decode_utf8()
        .ok()
        .map(Cow::into_owned)
}

fn find(term: &[u8], name: &[u8]) -> Option<usize> {
    name.windows(term.len())
        .position(|bytes| bytes.eq_ignore_ascii_case(term))
}

fn alphanumeric(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || !byte.is_ascii()
}

fn boundary(bytes: &[u8], at: usize) -> bool {
    at == 0
        || !alphanumeric(bytes[at - 1])
        || (bytes[at - 1].is_ascii_lowercase() && bytes[at].is_ascii_uppercase())
}

fn base_score(term: &[u8], bytes: &[u8], at: usize) -> i32 {
    let start = if at == 0 {
        2_000
    } else if boundary(bytes, at) {
        1_000
    } else {
        0
    };
    let end = if bytes
        .get(at + term.len())
        .is_none_or(|byte| !alphanumeric(*byte))
    {
        500
    } else {
        0
    };
    start + end - 4 * i32::try_from(bytes.len()).unwrap_or(i32::MAX / 4)
}

/// Indexed files only answer after three characters, except the root and home paths.
pub fn answers_launcher(query: &str) -> bool {
    let query = query.trim();
    query.graphemes(true).take(LAUNCHER_MINIMUM).count() == LAUNCHER_MINIMUM
        || Query::prepare(query).is_some_and(|query| !query.has_terms() && query.location.is_some())
}

/// File favorites answer by name even when indexed results are disabled.
pub fn launcher_results(
    query: &str,
    favorites: impl IntoIterator<Item = Hit>,
    indexed: &[Hit],
) -> Vec<Hit> {
    let Some(prepared) = Query::prepare(query) else {
        return Vec::new();
    };
    if !prepared.has_terms() {
        return indexed.iter().take(LAUNCHER_LIMIT).cloned().collect();
    }
    let mut seen = HashSet::new();
    favorites
        .into_iter()
        .filter(|hit| prepared.name_match(&hit.name).score.is_some())
        .chain(indexed.iter().filter(|_| answers_launcher(query)).cloned())
        .filter(|hit| seen.insert(hit.path.clone()))
        .take(LAUNCHER_LIMIT)
        .collect()
}

#[derive(Debug, Eq, PartialEq)]
struct Candidate {
    score: i64,
    path: PathBuf,
    path_length: usize,
    directory: bool,
}

impl Ord for Candidate {
    fn cmp(&self, other: &Self) -> Ordering {
        self.score
            .cmp(&other.score)
            .then_with(|| other.path_length.cmp(&self.path_length))
            .then_with(|| other.path.cmp(&self.path))
            .then_with(|| self.directory.cmp(&other.directory))
    }
}

impl PartialOrd for Candidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Keeps only the best rows. Full name matches always come before ancestor matches.
#[derive(Debug, Default)]
pub struct Ranking {
    named: BinaryHeap<Reverse<Candidate>>,
    folders: BinaryHeap<Reverse<Candidate>>,
}

impl Ranking {
    pub fn name(
        &mut self,
        score: i32,
        prior: i32,
        directory: bool,
        path: impl FnOnce() -> PathBuf,
    ) {
        Self::push(
            &mut self.named,
            RESULT_LIMIT,
            (score + prior * PRIOR_WEIGHT).into(),
            directory,
            path,
        );
    }

    pub fn folder(
        &mut self,
        score: i32,
        prior: i32,
        directory: bool,
        path: impl FnOnce() -> PathBuf,
    ) {
        Self::push(
            &mut self.folders,
            RESULT_LIMIT,
            (score + prior * PRIOR_WEIGHT).into(),
            directory,
            path,
        );
    }

    pub fn recent(&mut self, modified: u32, path: impl FnOnce() -> PathBuf) {
        Self::push(&mut self.named, RECENT_LIMIT, modified.into(), false, path);
    }

    pub fn has_room_for_folders(&self) -> bool {
        self.named.len() < RESULT_LIMIT
    }

    fn push(
        heap: &mut BinaryHeap<Reverse<Candidate>>,
        limit: usize,
        score: i64,
        directory: bool,
        path: impl FnOnce() -> PathBuf,
    ) {
        if heap.len() == limit && heap.peek().is_some_and(|lowest| lowest.0.score > score) {
            return;
        }
        let path = path();
        let path_length = path.to_str().map_or_else(
            || path.as_os_str().as_encoded_bytes().len(),
            |path| {
                if path.is_ascii() {
                    path.len()
                } else {
                    path.graphemes(true).count()
                }
            },
        );
        let candidate = Reverse(Candidate {
            score,
            path,
            path_length,
            directory,
        });
        if heap.len() < limit {
            heap.push(candidate);
        } else if let Some(mut lowest) = heap.peek_mut()
            && candidate < *lowest
        {
            *lowest = candidate;
        }
    }

    pub fn finish(self, home: &Path, location: Option<Hit>) -> Vec<Hit> {
        let location_path = location.as_ref().map(|hit| hit.path.as_path());
        let mut hits: Vec<_> = self
            .named
            .into_sorted_vec()
            .into_iter()
            .chain(self.folders.into_sorted_vec())
            .filter(|item| Some(item.0.path.as_path()) != location_path)
            .take(RESULT_LIMIT - usize::from(location.is_some()))
            .map(|Reverse(item)| Hit::new(item.path, item.directory, home))
            .collect();
        if let Some(location) = location {
            hits.insert(0, location);
        }
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(query: &str, name: &str) -> Option<i32> {
        Query::prepare(query).unwrap().name_match(name).score
    }

    #[test]
    fn name_scores_match_the_source_weights_and_diacritics() {
        assert_eq!(score("resume", "Résumé"), Some(6_476));
        assert!(score("report", "report.pdf") > score("report", "reporting.pdf"));
        assert!(score("note", "dailyNote.md") > score("note", "dailynote.md"));
        assert!(score("work plan", "work plan.md") > score("work plan", "work on plan.md"));
        assert!(score("work missing", "work plan.md").is_none());
    }

    #[test]
    fn path_queries_accept_local_urls_and_preserve_the_typed_path() {
        assert_eq!(
            location("FILE://LOCALHOST/Users/Test/My%20Notes/").as_deref(),
            Some("/Users/Test/My Notes/")
        );
        assert_eq!(location("/tmp/../tmp/x").as_deref(), Some("/tmp/../tmp/x"));
        for invalid in [
            "file://other/a",
            "file:////host/a",
            "file:///tmp/a%2Fb",
            "file:///tmp/a?x",
            "file:///tmp/a#b",
            "~report",
        ] {
            assert_eq!(location(invalid), None, "{invalid}");
        }
        assert!(!Query::prepare("~/").unwrap().has_terms());
        assert!(answers_launcher("/"));
        assert!(!answers_launcher("ab"));
    }

    #[test]
    fn ancestor_terms_must_begin_words_and_the_file_must_hold_a_term() {
        let query = Query::prepare("claude surge skill").unwrap();
        assert_eq!(query.folder_mask(), 0b111);
        assert_eq!(query.name_match(".claude").word_starts, 0b001);
        assert_eq!(query.name_match("SurgeNotes").word_starts, 0b010);
        assert_eq!(query.name_match("wsurge").word_starts, 0);
        let file = query.name_match("SKILL.md");
        assert_eq!(file.held, 0b100);
        assert!(file.folder_score.is_some());
        assert_eq!(file.score, None);
    }

    #[test]
    fn names_lead_ancestor_matches_and_shorter_paths_break_ties() {
        let mut ranking = Ranking::default();
        ranking.name(0, 1, false, || "/far/report".into());
        ranking.name(0, 1, false, || "/report".into());
        ranking.folder(99_999, 2, false, || "/folder/report".into());
        let hits = ranking.finish(Path::new("/home"), None);
        assert_eq!(
            hits.iter()
                .map(|hit| hit.path.as_path())
                .collect::<Vec<_>>(),
            [
                Path::new("/report"),
                Path::new("/far/report"),
                Path::new("/folder/report")
            ]
        );
    }
}
