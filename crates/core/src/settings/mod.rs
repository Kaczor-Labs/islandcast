//! The Settings window's rules: its pages, how they are grouped, how it moves between them and
//! what its search finds.
//!
//! Ported from Tinycast file by file; each file's header names its source.

pub mod anchor;
pub mod general;
pub mod navigation;
pub mod search;
pub mod tab;

/// Reads a settings file of JSON keys. Each key is read on its own, as Tinycast reads each of its
/// defaults, so a value that cannot be read costs only its own setting; text that is not a JSON
/// object reads as the defaults. `T` must take a missing key as its default.
pub fn from_json_by_key<T: serde::de::DeserializeOwned + Default>(text: &str) -> T {
    let Ok(serde_json::Value::Object(mut keys)) = serde_json::from_str(text) else {
        return T::default();
    };
    keys.retain(|key, value| {
        let one = serde_json::Map::from_iter([(key.clone(), value.clone())]);
        serde_json::from_value::<T>(one.into()).is_ok()
    });
    serde_json::from_value(keys.into()).unwrap_or_default()
}

/// Checks a settings or launcher ranking file against the format its store reads. A file that is
/// not JSON, such as the Script Commands folder's path, holds plain text and always passes.
pub fn valid_json_file(file: &str, bytes: &[u8]) -> bool {
    use crate::{
        archives, bluetooth, dictation, hyper_key,
        launcher::{ranking, stored},
    };

    if !file.ends_with(".json") {
        return true;
    }
    if bytes.iter().find(|byte| !byte.is_ascii_whitespace()) != Some(&b'{') {
        return false;
    }
    match file {
        stored::FILE_NAME => serde_json::from_slice::<stored::Stored>(bytes).is_ok(),
        hyper_key::PREFERENCES_FILE_NAME => {
            serde_json::from_slice::<hyper_key::Preferences>(bytes).is_ok()
        }
        archives::SETTINGS_FILE_NAME => serde_json::from_slice::<archives::Settings>(bytes).is_ok(),
        bluetooth::SETTINGS_FILE_NAME => {
            serde_json::from_slice::<bluetooth::Settings>(bytes).is_ok()
        }
        dictation::PREFERENCES_FILE => {
            serde_json::from_slice::<dictation::Preferences>(bytes).is_ok()
        }
        ranking::FILE_NAME => serde_json::from_slice::<
            std::collections::BTreeMap<String, ranking::LauncherVisit>,
        >(bytes)
        .is_ok(),
        _ => serde_json::from_slice::<serde_json::Value>(bytes).is_ok(),
    }
}

/// The window's opening size and its resize floor in AppKit points, Tinycast's
/// `Theme.Size.settingsWindow`.
pub const WINDOW_WIDTH: f64 = 900.0;
pub const WINDOW_HEIGHT: f64 = 700.0;
/// The sidebar's fixed width, `Theme.Size.settingsSidebar`.
pub const SIDEBAR_WIDTH: f64 = 232.0;

#[cfg(test)]
mod tests {
    use super::valid_json_file;
    use crate::{bluetooth, dictation};

    #[test]
    fn a_dictation_file_is_checked_against_its_fields() {
        let file = dictation::PREFERENCES_FILE;
        assert!(valid_json_file(
            file,
            br#"{"enabled": true, "mode": "hold"}"#
        ));
        assert!(!valid_json_file(file, br#"{"enabled": "yes"}"#));
    }

    #[test]
    fn a_bluetooth_settings_file_is_checked_against_its_fields() {
        let file = bluetooth::SETTINGS_FILE_NAME;
        assert!(valid_json_file(
            file,
            br#"{"bluetooth_battery_notice_threshold": 20}"#
        ));
        assert!(!valid_json_file(
            file,
            br#"{"bluetooth_battery_notice_threshold": "low"}"#
        ));
    }
}
