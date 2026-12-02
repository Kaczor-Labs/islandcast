// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Settings/AppSettings.swift, AppSettingsKey.swift and EscapeKeyBehavior.swift,
// and Tinycast/Features/Calculator/Model/CalcNumberFormat.swift. AGPL-3.0-or-later.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// How long a closed launcher keeps its search before it returns to the root.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PopToRootTimeout {
    #[default]
    Immediately,
    AfterFive,
    AfterFifteen,
    AfterThirty,
    AfterSixty,
    AfterNinety,
}

impl PopToRootTimeout {
    pub const ALL: [Self; 6] = [
        Self::Immediately,
        Self::AfterFive,
        Self::AfterFifteen,
        Self::AfterThirty,
        Self::AfterSixty,
        Self::AfterNinety,
    ];

    pub fn duration(self) -> Duration {
        Duration::from_secs(match self {
            Self::Immediately => 0,
            Self::AfterFive => 5,
            Self::AfterFifteen => 15,
            Self::AfterThirty => 30,
            Self::AfterSixty => 60,
            Self::AfterNinety => 90,
        })
    }

    pub fn title(self) -> String {
        match self {
            Self::Immediately => "Immediately".to_owned(),
            delay => format!("After {} seconds", delay.duration().as_secs()),
        }
    }
}

impl Serialize for PopToRootTimeout {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u64(self.duration().as_secs())
    }
}

impl<'de> Deserialize<'de> for PopToRootTimeout {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(value
            .as_u64()
            .and_then(|seconds| {
                Self::ALL
                    .into_iter()
                    .find(|timeout| timeout.duration().as_secs() == seconds)
            })
            .unwrap_or_default())
    }
}

/// What Escape does after menus and typed text have been cleared.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EscapeKeyBehavior {
    #[default]
    NavigateBackOrClose,
    CloseAndPopToRoot,
}

impl EscapeKeyBehavior {
    pub const ALL: [Self; 2] = [Self::NavigateBackOrClose, Self::CloseAndPopToRoot];

    pub fn title(self) -> &'static str {
        match self {
            Self::NavigateBackOrClose => "Navigate back or close window",
            Self::CloseAndPopToRoot => "Close window and pop to root",
        }
    }
}

/// Whether calculations use the system region's separators or English ones.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CalcNumberStyle {
    #[default]
    System,
    English,
}

impl CalcNumberStyle {
    pub const ALL: [Self; 2] = [Self::System, Self::English];

    pub fn title(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::English => "English",
        }
    }
}

/// The app-wide values stored alongside the launcher's settings. macOS owns the login item.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Preferences {
    pub pop_to_root_timeout: PopToRootTimeout,
    #[serde(deserialize_with = "or_default")]
    pub escape_key_behavior: EscapeKeyBehavior,
    #[serde(rename = "calculatorNumberStyle", deserialize_with = "or_default")]
    pub calc_number_style: CalcNumberStyle,
    pub animations_enabled: bool,
    pub island_shows_in_captures: bool,
    #[serde(deserialize_with = "or_default")]
    pub island_appearance: crate::island::Appearance,
    #[serde(deserialize_with = "or_default")]
    pub system_notices: crate::system_notices::Settings,
    /// The System page and the closed pill's warning; off until the user turns it on.
    pub system_monitor_enabled: bool,
    /// Shows the playing track on the closed island and offers the Now Playing page.
    pub music_player_enabled: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            pop_to_root_timeout: PopToRootTimeout::default(),
            escape_key_behavior: EscapeKeyBehavior::default(),
            calc_number_style: CalcNumberStyle::default(),
            animations_enabled: true,
            island_shows_in_captures: true,
            island_appearance: crate::island::Appearance::default(),
            system_notices: crate::system_notices::Settings::default(),
            system_monitor_enabled: false,
            music_player_enabled: false,
        }
    }
}

pub(crate) fn or_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(T::deserialize(value).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_monitor_is_off_until_turned_on() {
        let absent: Preferences = serde_json::from_str("{}").unwrap();
        assert!(!absent.system_monitor_enabled);
        let on: Preferences = serde_json::from_str(r#"{"systemMonitorEnabled":true}"#).unwrap();
        assert!(on.system_monitor_enabled);
    }

    #[test]
    fn absent_and_unknown_settings_keep_the_defaults() {
        let absent: Preferences = serde_json::from_str("{}").unwrap();
        assert_eq!(absent, Preferences::default());
        assert!(!absent.music_player_enabled, "the music player starts off");
        let newer: Preferences = serde_json::from_str(
            r#"{"popToRootTimeout":10,"calculatorNumberStyle":"future","escapeKeyBehavior":"future","animationsEnabled":false,"islandAppearance":"future"}"#,
        )
        .unwrap();
        assert_eq!(
            newer,
            Preferences {
                animations_enabled: false,
                ..absent
            }
        );
        let wide: Preferences =
            serde_json::from_str(r#"{"islandAppearance":{"size":"wide","newKey":1}}"#).unwrap();
        assert_eq!(wide.island_appearance.size, crate::island::PillSize::Wide);
        assert_eq!(
            wide.island_appearance.displays,
            crate::island::DisplayPolicy::ExternalOnly
        );
    }
}
