//! What the launcher remembers between runs, as the app writes it to disk. The keys are the
//! ones Tinycast keeps in its defaults, so the two read the same way.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::aliases::Aliases;
use super::favorites::Favorites;
use super::palette::Palette;
use super::search_text::SearchSensitivity;
use super::visibility::Visibility;

pub const FILE_NAME: &str = "settings.json";

/// The stored settings. A missing key reads as its default, so an older file still loads.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Stored {
    pub favorite_apps: Vec<String>,
    pub hidden_launcher_items: Vec<String>,
    pub hidden_launcher_kinds: Vec<String>,
    pub launcher_aliases: BTreeMap<String, String>,
    pub launcher_shows_suggestions: Option<bool>,
    pub root_search_sensitivity: Option<String>,
}

impl Stored {
    /// Reads a settings file; text that is not one reads as the defaults.
    pub fn from_json(text: &str) -> Self {
        serde_json::from_str(text).unwrap_or_default()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn of(palette: &Palette) -> Self {
        Self {
            favorite_apps: palette.favorites.keys().to_vec(),
            hidden_launcher_items: palette
                .visibility
                .hidden_item_keys()
                .iter()
                .cloned()
                .collect(),
            hidden_launcher_kinds: palette
                .visibility
                .disabled_kinds()
                .iter()
                .cloned()
                .collect(),
            launcher_aliases: palette.aliases.all().clone(),
            launcher_shows_suggestions: Some(palette.shows_suggestions),
            root_search_sensitivity: Some(palette.sensitivity.id().to_owned()),
        }
    }

    pub fn apply(self, palette: &mut Palette) {
        palette.favorites = Favorites::new(self.favorite_apps);
        palette.visibility =
            Visibility::new(self.hidden_launcher_items, self.hidden_launcher_kinds);
        palette.aliases = Aliases::new(self.launcher_aliases);
        palette.shows_suggestions = self.launcher_shows_suggestions.unwrap_or(true);
        palette.sensitivity = self
            .root_search_sensitivity
            .as_deref()
            .and_then(SearchSensitivity::from_id)
            .unwrap_or_default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launcher::index::Index;

    #[test]
    fn settings_survive_a_round_trip_and_a_bad_file_reads_as_defaults() {
        let mut palette = Palette::new(Index::new(Vec::new(), Vec::new()));
        palette.favorites.toggle("com.example.notes");
        palette
            .visibility
            .set_item_visible(false, "com.example.mail");
        palette.aliases.set_alias("n", "com.example.notes");
        palette.shows_suggestions = false;
        palette.sensitivity = SearchSensitivity::High;
        let json = Stored::of(&palette).to_json();
        assert!(json.contains("\"favoriteApps\""));
        assert!(json.contains("\"rootSearchSensitivity\": \"high\""));

        let mut restored = Palette::new(Index::new(Vec::new(), Vec::new()));
        Stored::from_json(&json).apply(&mut restored);
        assert_eq!(Stored::of(&restored), Stored::of(&palette));

        let mut fresh = Palette::new(Index::new(Vec::new(), Vec::new()));
        Stored::from_json("not json").apply(&mut fresh);
        assert!(fresh.shows_suggestions);
        assert_eq!(fresh.sensitivity, SearchSensitivity::Medium);
    }
}
