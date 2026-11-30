//! What Islandcast remembers between launches. Stored as one JSON file.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The stored state every feature reads. A missing or damaged file reads as the defaults.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// Entry ids pinned to the top of the launcher, in the order they are shown.
    pub favorites: Vec<String>,
    /// How often and how recently each entry was opened, by entry id.
    pub usage: BTreeMap<String, Usage>,
}

/// One entry's history, the input to Suggestions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub count: u32,
    /// Seconds since the Unix epoch.
    pub last_used: u64,
}

impl Preferences {
    /// Reads the stored file's contents. Anything unreadable gives the defaults.
    pub fn from_json(text: &str) -> Self {
        serde_json::from_str(text).unwrap_or_default()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("preferences hold only strings and numbers")
    }

    pub fn is_favorite(&self, id: &str) -> bool {
        self.favorites.iter().any(|favorite| favorite == id)
    }

    /// Pins `id` at the top, or unpins it.
    pub fn toggle_favorite(&mut self, id: &str) {
        if self.is_favorite(id) {
            self.favorites.retain(|favorite| favorite != id);
        } else {
            self.favorites.insert(0, id.to_owned());
        }
    }

    /// Swaps a favourite with its neighbour `step` places away. The ends stay where they are.
    pub fn move_favorite(&mut self, id: &str, step: isize) {
        let Some(from) = self.favorites.iter().position(|favorite| favorite == id) else {
            return;
        };
        if let Some(to) = from.checked_add_signed(step)
            && to < self.favorites.len()
        {
            self.favorites.swap(from, to);
        }
    }

    /// Counts one opening of `id` at `now`, in seconds since the Unix epoch.
    pub fn record_use(&mut self, id: &str, now: u64) {
        let usage = self.usage.entry(id.to_owned()).or_default();
        usage.count = usage.count.saturating_add(1);
        usage.last_used = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_state_survives_a_round_trip_and_damage_reads_as_defaults() {
        let mut preferences = Preferences::default();
        preferences.toggle_favorite("b");
        preferences.toggle_favorite("a");
        preferences.record_use("a", 10);
        preferences.record_use("a", 20);
        assert_eq!(Preferences::from_json(&preferences.to_json()), preferences);
        assert_eq!(
            preferences.usage["a"],
            Usage {
                count: 2,
                last_used: 20
            }
        );

        assert_eq!(Preferences::from_json("{"), Preferences::default());
        assert_eq!(
            Preferences::from_json(r#"{"later":1}"#),
            Preferences::default()
        );
    }

    #[test]
    fn favourites_pin_at_the_top_and_move_within_their_ends() {
        let mut preferences = Preferences::default();
        for id in ["c", "b", "a"] {
            preferences.toggle_favorite(id);
        }
        assert_eq!(preferences.favorites, ["a", "b", "c"]);
        preferences.move_favorite("a", -1);
        preferences.move_favorite("c", 1);
        assert_eq!(preferences.favorites, ["a", "b", "c"]);
        preferences.move_favorite("a", 1);
        assert_eq!(preferences.favorites, ["b", "a", "c"]);
        preferences.toggle_favorite("a");
        assert_eq!(preferences.favorites, ["b", "c"]);
    }
}
