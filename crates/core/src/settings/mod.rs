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

/// The window's opening size and its resize floor in AppKit points, Tinycast's
/// `Theme.Size.settingsWindow`.
pub const WINDOW_WIDTH: f64 = 900.0;
pub const WINDOW_HEIGHT: f64 = 700.0;
/// The sidebar's fixed width, `Theme.Size.settingsSidebar`.
pub const SIDEBAR_WIDTH: f64 = 232.0;
