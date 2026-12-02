//! The alarms file: the feature's switches and the list, written whole or not at all.

use std::collections::HashSet;
use std::io::{self, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{Alarm, Days, LABEL_LIMIT, MAX_ALARMS, Time, yes};

/// The file in the app's data folder.
pub const FILE_NAME: &str = "alarms.json";

/// What the alarms file holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Store {
    /// The Alarms switch in Settings.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Whether a ring plays the system sound.
    #[serde(default = "yes")]
    pub sound: bool,
    #[serde(default)]
    pub alarms: Vec<Alarm>,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            enabled: true,
            sound: true,
            alarms: Vec::new(),
        }
    }
}

impl Store {
    /// Reads the file's text. Each alarm is read on its own, so a damaged one costs only itself;
    /// impossible times and repeated ids are dropped and the list is cut to [`MAX_ALARMS`].
    pub fn from_json(text: &str) -> Self {
        #[derive(Deserialize)]
        struct Raw {
            #[serde(default = "yes")]
            enabled: bool,
            #[serde(default = "yes")]
            sound: bool,
            #[serde(default)]
            alarms: Vec<serde_json::Value>,
        }
        let Ok(raw) = serde_json::from_str::<Raw>(text) else {
            return Self::default();
        };
        let mut ids = HashSet::new();
        let alarms = raw
            .alarms
            .into_iter()
            .filter_map(|value| serde_json::from_value::<Alarm>(value).ok())
            .filter(|alarm| Time::new(alarm.time.hour, alarm.time.minute).is_some())
            .filter(|alarm| ids.insert(alarm.id))
            .map(|mut alarm| {
                alarm.repeat.0 &= Days::EVERY_DAY.0;
                alarm.label = alarm
                    .label
                    .map(|label| label.trim().chars().take(LABEL_LIMIT).collect::<String>())
                    .filter(|label| !label.is_empty());
                alarm
            })
            .take(MAX_ALARMS)
            .collect();
        Self {
            enabled: raw.enabled,
            sound: raw.sound,
            alarms,
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("the alarms serialize")
    }

    /// Reads the file; a missing or unreadable one reads as the defaults.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .map(|text| Self::from_json(&text))
            .unwrap_or_default()
    }

    /// Replaces the file in one step, so a crash leaves the old list or the new one.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let folder = path
            .parent()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no folder"))?;
        std::fs::create_dir_all(folder)?;
        let mut temporary = tempfile::NamedTempFile::new_in(folder)?;
        temporary.write_all(self.to_json().as_bytes())?;
        temporary.persist(path)?;
        Ok(())
    }
}
