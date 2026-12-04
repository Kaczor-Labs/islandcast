// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Launcher/Model/LauncherRankingStore.swift, with its tests from
// Tests/RankingTests.swift. AGPL-3.0-or-later.
//
// Changed in the port: a `Date` is seconds since the Unix epoch, the clock is passed to each
// call, and the app writes the file, so this store only gives and takes the file's text.

//! Learns what the user opens, and by which query, as bounded on-device frecency data.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::search_text::SearchText;

/// One entry's usage: a decaying score, and the terms it was last opened by.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LauncherVisit {
    /// When the decayed score falls back to 1, so a later anchor is always the higher score.
    pub anchor: f64,
    pub opened_at: f64,
    /// Distinct and folded, most recent last, at most [`TERM_LIMIT`].
    pub search_terms: Vec<String>,
}

/// What one ranking pass reads about an entry.
#[derive(Clone, Debug, PartialEq)]
pub struct LauncherUsage {
    /// 1 for an entry never opened, or opened too long ago to count.
    pub frecency: f64,
    /// Empty unless the entry was opened recently enough for its terms to steer a query.
    pub search_terms: Vec<String>,
}

impl LauncherUsage {
    pub fn unused() -> Self {
        Self {
            frecency: 1.0,
            search_terms: Vec::new(),
        }
    }
}

/// Each visit adds 100 to a score that halves every ten days and never drops below 1.
pub const HALF_LIFE: f64 = 10.0 * 86_400.0;
pub const VISIT_WEIGHT: f64 = 100.0;
/// Past this since the last open, an entry's search terms stop steering the ranking.
pub const TERM_WINDOW: f64 = 408.0 * 3_600.0;
pub const TERM_LIMIT: usize = 3;
/// `exp` overflows an `f64` just past this.
const EXPONENT_CEILING: f64 = 709.78;
/// Caps pasted input, so one visit cannot store a paragraph as a term.
const QUERY_LIMIT: usize = 64;
/// The file the app keeps the table in.
pub const FILE_NAME: &str = "launcher-ranking.json";

fn decay() -> f64 {
    std::f64::consts::LN_2 / HALF_LIFE
}

/// The table of visits, by entry key.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RankingStore {
    visits: BTreeMap<String, LauncherVisit>,
    /// Moves with every visit or reset, so a cached result knows it is stale.
    revision: u64,
}

impl RankingStore {
    /// Reads the stored file's text. Anything unreadable gives an empty table.
    pub fn from_json(text: &str, now: f64) -> Self {
        let stored = serde_json::from_str(text).unwrap_or_default();
        Self {
            visits: live(stored, now),
            revision: 0,
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(&self.visits).expect("a visit holds only numbers and strings")
    }

    pub fn visits(&self) -> &BTreeMap<String, LauncherVisit> {
        &self.visits
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_empty(&self) -> bool {
        self.visits.is_empty()
    }

    /// `query` is `None` when the text was no search for the entry, like a category word.
    pub fn visit(&mut self, item_key: &str, query: Option<&str>, now: f64) {
        if item_key.is_empty() {
            return;
        }
        let previous = self.visits.get(item_key);
        let score = previous.map_or(1.0, |visit| frecency(visit.anchor, now));
        let mut terms = previous.map_or_else(Vec::new, |visit| visit.search_terms.clone());
        if let Some(term) = query.map(normalize)
            && !term.is_empty()
            && term.chars().count() <= QUERY_LIMIT
        {
            terms.retain(|stored| *stored != term);
            terms.push(term);
            let surplus = terms.len().saturating_sub(TERM_LIMIT);
            terms.drain(..surplus);
        }
        self.visits.insert(
            item_key.to_owned(),
            LauncherVisit {
                anchor: anchor(score, now),
                opened_at: now,
                search_terms: terms,
            },
        );
        self.revision = self.revision.wrapping_add(1);
    }

    /// Everything one ranking pass reads, with the clock read once for the whole pass.
    pub fn usage(&self, item_key: &str, now: f64) -> LauncherUsage {
        usage(self.visits.get(item_key), now)
    }

    pub fn has_ranking(&self, item_key: &str) -> bool {
        self.visits.contains_key(item_key)
    }

    pub fn reset(&mut self, item_key: &str) {
        if self.visits.remove(item_key).is_some() {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub fn reset_all(&mut self) {
        if !self.visits.is_empty() {
            self.visits.clear();
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Replaces the table wholesale from a backup, dropping what a load would.
    pub fn replace(&mut self, imported: BTreeMap<String, LauncherVisit>, now: f64) {
        self.visits = live(imported, now);
        self.revision = self.revision.wrapping_add(1);
    }
}

/// The form a query is matched in, so a term is stored as the ranking will compare it.
pub fn normalize(query: &str) -> String {
    SearchText::transliterated(query.trim()).string()
}

pub fn frecency(anchor: f64, at: f64) -> f64 {
    let exponent = decay() * (anchor - at);
    exponent.min(EXPONENT_CEILING).exp().max(1.0)
}

/// The anchor that puts the score at `score + VISIT_WEIGHT` right now.
pub fn anchor(score: f64, at: f64) -> f64 {
    at + (score + VISIT_WEIGHT).ln() / decay()
}

pub fn usage(visit: Option<&LauncherVisit>, at: f64) -> LauncherUsage {
    let Some(visit) = visit else {
        return LauncherUsage::unused();
    };
    let frecency = frecency(visit.anchor, at);
    let recent = frecency > 1.0 && at - visit.opened_at < TERM_WINDOW;
    LauncherUsage {
        frecency,
        search_terms: if recent {
            visit.search_terms.clone()
        } else {
            Vec::new()
        },
    }
}

/// A passed anchor scores 1 with its terms gated off, which is exactly an entry never opened.
fn live(mut table: BTreeMap<String, LauncherVisit>, at: f64) -> BTreeMap<String, LauncherVisit> {
    table.retain(|key, visit| !key.is_empty() && visit.anchor > at);
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: f64 = 86_400.0;

    fn near(value: f64, expected: f64) -> bool {
        (value - expected).abs() < 0.001
    }

    #[test]
    fn the_query_fold() {
        assert_eq!(normalize(" wha \n"), "wha");
        assert_eq!(normalize("WhA"), "wha");
        assert_eq!(normalize("Café"), "cafe");
        // Matching folds width, so learning must too, or an IME's picks land in an unread bucket.
        assert_eq!(normalize("ｃａｆｅ"), "cafe");
        assert_eq!(normalize("I"), "i");
    }

    #[test]
    fn frecency_decays_and_floors() {
        let mut clock = 2_000_000_000.0;
        let mut store = RankingStore::default();
        let safari = "com.apple.Safari";
        assert_eq!(store.usage(safari, clock), LauncherUsage::unused());
        assert!(store.is_empty());
        store.visit(safari, Some("saf"), clock);
        assert!(near(store.usage(safari, clock).frecency, 101.0));
        assert!(store.has_ranking(safari) && !store.is_empty());
        clock += 10.0 * DAY;
        assert!(near(store.usage(safari, clock).frecency, 50.5));
        store.visit(safari, None, clock);
        assert!(near(store.usage(safari, clock).frecency, 150.5));
        clock += 200.0 * DAY;
        assert_eq!(store.usage(safari, clock).frecency, 1.0);

        for offset in [0.0, 3.0, 30.0] {
            let visit = |days: f64| LauncherVisit {
                anchor: clock + days * DAY,
                opened_at: clock,
                search_terms: Vec::new(),
            };
            let at = clock + offset * DAY;
            let early = usage(Some(&visit(5.0)), at).frecency;
            let late = usage(Some(&visit(6.0)), at).frecency;
            assert!(
                if offset < 5.0 {
                    late > early
                } else {
                    early == late
                },
                "a later anchor stays ahead until both floor"
            );
        }
    }

    #[test]
    fn search_terms_and_persistence() {
        let mut clock = 2_000_000_000.0;
        let mut store = RankingStore::default();
        let safari = "com.apple.Safari";
        store.visit(safari, Some("saf"), clock);
        clock += 210.0 * DAY;

        let slack = "com.tinyspeck.slackmacgap";
        let terms = |store: &RankingStore, clock: f64| store.usage(slack, clock).search_terms;
        store.visit(slack, Some(" Sa "), clock);
        assert_eq!(terms(&store, clock), ["sa"]);
        for term in ["sl", "slack", "sa", "s"] {
            store.visit(slack, Some(term), clock);
        }
        assert_eq!(terms(&store, clock), ["slack", "sa", "s"]);
        store.visit(slack, Some(""), clock);
        store.visit(slack, Some(&"x".repeat(65)), clock);
        assert_eq!(terms(&store, clock), ["slack", "sa", "s"]);
        clock += 18.0 * DAY;
        assert!(terms(&store, clock).is_empty());
        assert!(store.usage(slack, clock).frecency > 1.0);
        store.visit(slack, Some("sl"), clock);
        assert_eq!(terms(&store, clock), ["sa", "s", "sl"]);

        let reloaded = RankingStore::from_json(&store.to_json(), clock);
        assert_eq!(reloaded.visits().get(slack), store.visits().get(slack));
        assert!(
            !reloaded.has_ranking(safari),
            "a floored entry is pruned on load"
        );
        assert!(reloaded.has_ranking(slack));
        assert!(RankingStore::from_json("{", clock).is_empty());

        let revision = store.revision();
        store.reset(slack);
        assert!(!store.has_ranking(slack));
        assert_ne!(store.revision(), revision);
        let unchanged = store.revision();
        store.reset("missing");
        assert_eq!(store.revision(), unchanged);
        store.visit("a", None, clock);
        store.visit("b", None, clock);
        store.reset_all();
        assert!(store.is_empty());

        let visit = |anchor: f64, opened_at: f64, terms: &[&str]| LauncherVisit {
            anchor,
            opened_at,
            search_terms: terms.iter().map(|&term| term.to_owned()).collect(),
        };
        store.replace(
            BTreeMap::from([
                ("kept".to_owned(), visit(clock + DAY, clock, &["k"])),
                (
                    "stale".to_owned(),
                    visit(clock - DAY, clock - 90.0 * DAY, &[]),
                ),
                (String::new(), visit(clock + DAY, clock, &[])),
            ]),
            clock,
        );
        assert_eq!(store.visits().keys().collect::<Vec<_>>(), ["kept"]);
    }
}
