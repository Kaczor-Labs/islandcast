//! What the launcher remembers between runs, as the app writes it to disk. The keys are the
//! ones Tinycast keeps in its defaults, so the two read the same way.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};

use super::DEFAULT_SHORTCUT;
use super::aliases::Aliases;
use super::app_hotkeys::AppHotkeys;
use super::compact_bar::CompactBar;
use super::favorites::Favorites;
use super::palette::Palette;
use super::search_scopes;
use super::search_text::SearchSensitivity;
use super::visibility::Visibility;
use crate::chord::Chord;
use crate::settings::general::Preferences;

pub const FILE_NAME: &str = "settings.json";

/// The stored settings. A missing key reads as its default, so an older file still loads.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Stored {
    pub favorite_apps: Vec<String>,
    pub hidden_launcher_items: Vec<String>,
    pub hidden_launcher_kinds: Vec<String>,
    pub launcher_aliases: BTreeMap<String, String>,
    pub compact_mode: Option<bool>,
    /// The compact bar's command ids. A missing or invalid list means the default one, and
    /// costs no other setting.
    #[serde(deserialize_with = "list_or_none")]
    pub compact_bar_commands: Option<Vec<String>>,
    pub launcher_shows_suggestions: Option<bool>,
    /// Where applications are looked for. A missing key means the default places.
    pub launcher_search_scopes: Option<Vec<String>>,
    pub root_search_sensitivity: Option<String>,
    /// The chord that summons the launcher. A missing key means the default one.
    #[serde(rename = "hotkey.togglePalette")]
    pub launcher_shortcut: Option<StoredShortcut>,
    /// The hot key each application was given, by bundle identifier.
    #[serde(rename = "hotkey.app")]
    pub application_hotkeys: BTreeMap<String, Chord>,
    pub file_search: crate::file_search::Preferences,
    pub file_search_shortcut: Option<Chord>,
    #[serde(flatten)]
    pub preferences: Preferences,
}

/// Reads a value that is not a list of strings as none.
fn list_or_none<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<String>>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).ok())
}

/// A recorded shortcut, or the record that the user removed it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredShortcut {
    pub chord: Option<Chord>,
}

impl Stored {
    /// Reads a settings file; text that is not one reads as the defaults, and a value that
    /// cannot be read costs only its own setting.
    pub fn from_json(text: &str) -> Self {
        crate::settings::from_json_by_key(text)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// The chord that summons the launcher: the stored one, or the default when none was ever
    /// stored. A stored chord the recorder would refuse reads as none.
    pub fn shortcut(&self) -> Option<Chord> {
        match self.launcher_shortcut {
            Some(stored) => stored.chord.filter(|chord| chord.is_valid()),
            None => Some(DEFAULT_SHORTCUT),
        }
    }

    pub fn of(palette: &Palette, shortcut: Option<Chord>) -> Self {
        Self {
            launcher_shortcut: Some(StoredShortcut { chord: shortcut }),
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
            application_hotkeys: palette.app_hotkeys.all().clone(),
            compact_mode: Some(palette.compact_mode()),
            compact_bar_commands: Some(palette.compact_bar().ids()),
            launcher_shows_suggestions: Some(palette.shows_suggestions),
            launcher_search_scopes: Some(palette.search_scopes.clone()),
            root_search_sensitivity: Some(palette.sensitivity.id().to_owned()),
            preferences: palette.preferences.clone(),
            file_search: palette.file_preferences.clone(),
            file_search_shortcut: palette.file_shortcut,
        }
    }

    pub fn apply(self, palette: &mut Palette) {
        palette.favorites = Favorites::new(self.favorite_apps);
        palette.visibility =
            Visibility::new(self.hidden_launcher_items, self.hidden_launcher_kinds);
        palette.aliases = Aliases::new(self.launcher_aliases);
        palette.app_hotkeys = AppHotkeys::new(self.application_hotkeys);
        palette.set_compact_mode(self.compact_mode.unwrap_or(true));
        palette.set_compact_bar(
            self.compact_bar_commands
                .as_deref()
                .and_then(CompactBar::from_ids)
                .unwrap_or_default(),
        );
        palette.shows_suggestions = self.launcher_shows_suggestions.unwrap_or(true);
        palette.search_scopes = self
            .launcher_search_scopes
            .unwrap_or_else(search_scopes::defaults);
        palette.sensitivity = self
            .root_search_sensitivity
            .as_deref()
            .and_then(SearchSensitivity::from_id)
            .unwrap_or_default();
        palette.preferences = self.preferences;
        palette.file_preferences = self.file_search;
        palette.file_shortcut = self.file_search_shortcut.filter(|chord| chord.is_valid());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launcher::index::Index;

    #[test]
    fn one_damaged_key_keeps_the_rest() {
        let text = r#"{
            "favoriteApps": ["com.example.notes"],
            "launcherAliases": {"n": "com.example.notes"},
            "hotkey.app": {"com.example.mail": "not a chord"},
            "launcherSearchScopes": ["~/Applications", 7]
        }"#;
        let stored = Stored::from_json(text);
        assert_eq!(stored.favorite_apps, ["com.example.notes"]);
        assert_eq!(stored.launcher_aliases.len(), 1);
        assert!(stored.application_hotkeys.is_empty());
        assert_eq!(stored.launcher_search_scopes, None);
    }

    #[test]
    fn settings_survive_a_round_trip_and_a_bad_file_reads_as_defaults() {
        let mut palette = Palette::new(Index::new(Vec::new(), Vec::new()));
        palette.favorites.toggle("com.example.notes");
        palette
            .visibility
            .set_item_visible(false, "com.example.mail");
        palette.aliases.set_alias("n", "com.example.notes");
        palette
            .app_hotkeys
            .set("com.example.notes", Some(DEFAULT_SHORTCUT));
        palette.set_compact_mode(false);
        palette.shows_suggestions = false;
        palette.search_scopes = vec!["~/Applications".to_owned()];
        palette.sensitivity = SearchSensitivity::High;
        let chord = Chord {
            key_code: 40,
            ..DEFAULT_SHORTCUT
        };
        let json = Stored::of(&palette, Some(chord)).to_json();
        assert!(json.contains("\"favoriteApps\""));
        assert!(json.contains("\"hotkey.app\""));
        assert!(json.contains("\"rootSearchSensitivity\": \"high\""));

        let mut restored = Palette::new(Index::new(Vec::new(), Vec::new()));
        let stored = Stored::from_json(&json);
        assert_eq!(stored.shortcut(), Some(chord));
        stored.apply(&mut restored);
        assert_eq!(
            Stored::of(&restored, Some(chord)),
            Stored::of(&palette, Some(chord))
        );

        let mut fresh = Palette::new(Index::new(Vec::new(), Vec::new()));
        Stored::from_json("not json").apply(&mut fresh);
        assert!(fresh.compact_mode());
        assert!(fresh.shows_suggestions);
        assert_eq!(fresh.search_scopes, search_scopes::DEFAULTS);
        assert_eq!(fresh.sensitivity, SearchSensitivity::Medium);
    }

    #[test]
    fn suggestions_default_on_when_missing_and_honor_saved_values() {
        let mut palette = Palette::new(Index::default());
        for (json, expected) in [
            (r#"{"launcherShowsSuggestions":false}"#, false),
            ("{}", true),
            (r#"{"launcherShowsSuggestions":true}"#, true),
        ] {
            palette.shows_suggestions = !expected;
            Stored::from_json(json).apply(&mut palette);
            assert_eq!(palette.shows_suggestions, expected, "settings {json}");
        }
    }

    #[test]
    fn window_mode_and_compact_shortcuts_survive_a_restart() {
        use crate::launcher::command::Command;
        use crate::launcher::compact_bar::Edit;

        let mut palette = Palette::new(Index::default());
        palette.set_compact_mode(false);
        palette.edit_compact_bar(Edit::Remove(Command::SearchFiles));
        palette.edit_compact_bar(Edit::MoveUp(Command::SearchEmoji));
        let json = Stored::of(&palette, None).to_json();
        assert!(json.contains("\"compactMode\": false"));
        assert!(json.contains("\"compactBarCommands\""));

        let mut restored = Palette::new(Index::default());
        Stored::from_json(&json).apply(&mut restored);
        assert!(!restored.compact_mode());
        assert_eq!(
            restored.compact_bar().commands(),
            [
                Command::SearchEmoji,
                Command::ClipboardHistory,
                Command::SearchQuicklinks,
            ]
        );

        for json in ["{}", r#"{"compactBarCommands":["unknown"]}"#] {
            Stored::from_json(json).apply(&mut restored);
            assert!(restored.compact_mode(), "settings {json}");
            assert_eq!(
                *restored.compact_bar(),
                CompactBar::default(),
                "settings {json}"
            );
        }
        Stored::from_json(r#"{"compactBarCommands":[]}"#).apply(&mut restored);
        assert!(restored.compact_bar().commands().is_empty());
    }

    #[test]
    fn a_bad_shortcut_list_keeps_the_other_launcher_settings() {
        let mut palette = Palette::new(Index::default());
        for json in [
            r#"{"compactMode":false,"launcherShowsSuggestions":false,"compactBarCommands":false}"#,
            r#"{"compactMode":false,"launcherShowsSuggestions":false,"compactBarCommands":[1,2]}"#,
        ] {
            Stored::from_json(json).apply(&mut palette);
            assert!(!palette.compact_mode(), "settings {json}");
            assert!(!palette.shows_suggestions, "settings {json}");
            assert_eq!(
                *palette.compact_bar(),
                CompactBar::default(),
                "settings {json}"
            );
        }
    }

    #[test]
    fn app_wide_preferences_survive_saves_with_the_launcher() {
        use crate::settings::general::{CalcNumberStyle, EscapeKeyBehavior, PopToRootTimeout};

        let mut palette = Palette::new(Index::default());
        let preferences = Preferences {
            pop_to_root_timeout: PopToRootTimeout::AfterFifteen,
            escape_key_behavior: EscapeKeyBehavior::CloseAndPopToRoot,
            calc_number_style: CalcNumberStyle::English,
            animations_enabled: false,
            island_shows_in_captures: false,
        };
        palette.preferences = preferences.clone();
        let json = Stored::of(&palette, Some(DEFAULT_SHORTCUT)).to_json();
        assert!(json.contains("\"popToRootTimeout\": 15"));
        assert!(json.contains("\"calculatorNumberStyle\": \"english\""));
        let mut restored = Palette::new(Index::default());
        Stored::from_json(&json).apply(&mut restored);
        assert_eq!(restored.preferences, preferences);
        Stored::from_json(r#"{"launcherShowsSuggestions":false}"#).apply(&mut restored);
        assert_eq!(restored.preferences, Preferences::default());
        assert!(!restored.shows_suggestions);
    }

    #[test]
    fn an_invalid_pop_to_root_timeout_preserves_other_settings() {
        let json = r#"{
            "popToRootTimeout": -1,
            "favoriteApps": ["com.example.notes"],
            "hotkey.togglePalette": {"chord": null},
            "animationsEnabled": false
        }"#;
        let stored = Stored::from_json(json);
        assert_eq!(
            stored.preferences.pop_to_root_timeout.duration().as_secs(),
            0
        );
        assert_eq!(stored.favorite_apps, ["com.example.notes"]);
        assert_eq!(stored.shortcut(), None);
        assert!(!stored.preferences.animations_enabled);
    }

    #[test]
    fn a_bad_value_costs_only_its_own_setting() {
        let json = r#"{
            "favoriteApps": ["com.example.notes"],
            "launcherAliases": {"n": "com.example.notes"},
            "hotkey.togglePalette": {"chord": null},
            "compactMode": "yes",
            "launcherShowsSuggestions": false,
            "fileSearch": {"enabled": true, "scopes": "~"},
            "fileSearchShortcut": 7,
            "hotkey.app": {"com.example.notes": "bad"},
            "animationsEnabled": "no",
            "islandShowsInCaptures": false,
            "calculatorNumberStyle": "english"
        }"#;
        let stored = Stored::from_json(json);
        assert_eq!(stored.favorite_apps, ["com.example.notes"]);
        assert_eq!(stored.launcher_aliases.len(), 1);
        assert_eq!(stored.shortcut(), None);
        assert_eq!(stored.compact_mode, None);
        assert_eq!(stored.launcher_shows_suggestions, Some(false));
        assert_eq!(
            stored.file_search,
            crate::file_search::Preferences::default()
        );
        assert_eq!(stored.file_search_shortcut, None);
        assert!(stored.application_hotkeys.is_empty());
        assert!(stored.preferences.animations_enabled);
        assert!(!stored.preferences.island_shows_in_captures);
        assert_eq!(
            stored.preferences.calc_number_style,
            crate::settings::general::CalcNumberStyle::English
        );
    }

    #[test]
    fn the_shortcut_is_the_default_until_one_is_stored_and_none_once_removed() {
        assert_eq!(Stored::from_json("{}").shortcut(), Some(DEFAULT_SHORTCUT));
        let palette = Palette::new(Index::new(Vec::new(), Vec::new()));
        let removed = Stored::of(&palette, None).to_json();
        assert_eq!(Stored::from_json(&removed).shortcut(), None);
        // A bare letter is not a shortcut the recorder would take.
        let bare = r#"{"hotkey.togglePalette":{"chord":{"key_code":0,"modifiers":{"command":false,"option":false,"control":false,"shift":true,"function":false}}}}"#;
        assert_eq!(Stored::from_json(bare).shortcut(), None);
    }
}
