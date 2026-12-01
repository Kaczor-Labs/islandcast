use std::error::Error;
use std::fmt;
use std::fs;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};

use super::Switch;

/// The independent controls under Display & Sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    DisplayBrightness,
    ExtraDimming,
    StopMusicOpening,
    VolumeInIsland,
}

impl Toggle {
    const ALL: [Self; 4] = [
        Self::DisplayBrightness,
        Self::ExtraDimming,
        Self::StopMusicOpening,
        Self::VolumeInIsland,
    ];

    /// Returns the Settings label.
    pub fn label(self) -> &'static str {
        match self {
            Self::DisplayBrightness => "Display Brightness",
            Self::ExtraDimming => "Extra dimming",
            Self::StopMusicOpening => "Stop Apple Music opening on media keys",
            Self::VolumeInIsland => "Volume in Island",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::DisplayBrightness => "displayBrightness",
            Self::ExtraDimming => "extraDimming",
            Self::StopMusicOpening => "musicBlockAppleMusic",
            Self::VolumeInIsland => "volumeLevels",
        }
    }

    /// Searches labels and related terms in Settings order.
    pub fn search(query: &str) -> impl Iterator<Item = Self> {
        let query = query.trim().to_lowercase();
        Self::ALL.into_iter().filter(move |toggle| {
            let terms = match toggle {
                Self::DisplayBrightness => "display screen brightness",
                Self::ExtraDimming => "screen shade dimming",
                Self::StopMusicOpening => "sound play pause media keys",
                Self::VolumeInIsland => "sound volume mute level",
            };
            query
                .split_whitespace()
                .all(|word| terms.contains(word) || toggle.label().to_lowercase().contains(word))
        })
    }
}

/// Failures opening or updating the settings database.
#[derive(Debug)]
pub enum PreferencesError {
    Directory(std::io::Error),
    Database(rusqlite::Error),
}

impl fmt::Display for PreferencesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Directory(error) => {
                write!(f, "Opening display and sound settings directory: {error}")
            }
            Self::Database(error) => write!(f, "Accessing display and sound settings: {error}"),
        }
    }
}

impl Error for PreferencesError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Directory(error) => Some(error),
            Self::Database(error) => Some(error),
        }
    }
}

impl From<rusqlite::Error> for PreferencesError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error)
    }
}

/// The SQLite store for Display & Sound settings.
#[derive(Debug)]
pub struct Preferences(Connection);

impl Preferences {
    /// Opens or creates the feature database in the supplied directory.
    ///
    /// # Errors
    ///
    /// Returns an error if the directory, database, or settings table cannot be created or opened.
    pub fn open(directory: &Path) -> Result<Self, PreferencesError> {
        fs::create_dir_all(directory).map_err(PreferencesError::Directory)?;
        Self::initialize(Connection::open(directory.join("display-sound.sqlite3"))?)
    }

    fn initialize(connection: Connection) -> Result<Self, PreferencesError> {
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS toggles (
                key TEXT PRIMARY KEY NOT NULL,
                enabled INTEGER NOT NULL CHECK (enabled IN (0, 1))
            );
            CREATE TABLE IF NOT EXISTS monitor_speakers (
                uuid TEXT PRIMARY KEY NOT NULL,
                volume REAL NOT NULL CHECK (volume BETWEEN 0 AND 1),
                muted INTEGER NOT NULL CHECK (muted IN (0, 1))
            );",
        )?;
        Ok(Self(connection))
    }

    /// Loads a setting, defaulting to on when it has no stored value.
    ///
    /// # Errors
    ///
    /// Propagates an error reading the SQLite database.
    pub fn read(&self, toggle: Toggle) -> Result<Switch, PreferencesError> {
        let enabled = self
            .0
            .query_row(
                "SELECT enabled FROM toggles WHERE key = ?1",
                [toggle.key()],
                |row| row.get::<_, bool>(0),
            )
            .optional()?;
        Ok(if enabled.unwrap_or(true) {
            Switch::On
        } else {
            Switch::Off
        })
    }

    /// Persists one setting without altering the others, including a hidden Extra dimming setting.
    ///
    /// # Errors
    ///
    /// Propagates an error writing to the SQLite database.
    pub fn write(&self, toggle: Toggle, setting: Switch) -> Result<(), PreferencesError> {
        self.0.execute(
            "INSERT INTO toggles (key, enabled) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET enabled = excluded.enabled",
            params![toggle.key(), setting.enabled()],
        )?;
        Ok(())
    }
}

impl Preferences {
    /// Loads remembered monitor speaker levels by display UUID.
    pub fn speaker_levels(
        &self,
    ) -> Result<std::collections::BTreeMap<String, super::SpeakerLevel>, PreferencesError> {
        let mut query = self
            .0
            .prepare("SELECT uuid, volume, muted FROM monitor_speakers")?;
        let rows = query.query_map([], |row| {
            let volume = row.get::<_, f32>(1)?;
            Ok((
                row.get::<_, String>(0)?,
                super::Fraction::new(volume),
                row.get::<_, bool>(2)?,
            ))
        })?;
        let mut levels = std::collections::BTreeMap::new();
        for row in rows {
            let (uuid, volume, muted) = row?;
            if let Some(volume) = volume {
                levels.insert(uuid, super::SpeakerLevel { volume, muted });
            }
        }
        Ok(levels)
    }

    /// Persists an applied DDC volume change for the monitor's next reconnection.
    pub fn write_speaker(&self, change: &super::SpeakerChange) -> Result<(), PreferencesError> {
        self.0.execute(
            "INSERT INTO monitor_speakers (uuid, volume, muted) VALUES (?1, ?2, ?3)
             ON CONFLICT(uuid) DO UPDATE SET volume = excluded.volume, muted = excluded.muted",
            params![change.uuid, change.level.volume.get(), change.level.muted],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_levels_are_saved_independently_of_settings() {
        let preferences = Preferences::initialize(Connection::open_in_memory().unwrap()).unwrap();
        let change = super::super::SpeakerChange {
            uuid: "MONITOR".to_owned(),
            level: super::super::SpeakerLevel {
                volume: super::super::Fraction::HALF,
                muted: true,
            },
        };
        preferences.write_speaker(&change).unwrap();
        preferences
            .write(Toggle::VolumeInIsland, Switch::Off)
            .unwrap();
        assert_eq!(
            preferences.speaker_levels().unwrap().get(&change.uuid),
            Some(&change.level)
        );
    }

    #[test]
    fn settings_default_on_and_extra_dimming_is_independent() -> Result<(), PreferencesError> {
        let settings = Preferences::initialize(Connection::open_in_memory()?)?;
        for toggle in Toggle::ALL {
            assert_eq!(settings.read(toggle)?, Switch::On);
        }
        settings.write(Toggle::ExtraDimming, Switch::Off)?;
        settings.write(Toggle::DisplayBrightness, Switch::Off)?;
        settings.write(Toggle::DisplayBrightness, Switch::On)?;
        assert_eq!(settings.read(Toggle::ExtraDimming)?, Switch::Off);
        assert_eq!(settings.read(Toggle::VolumeInIsland)?, Switch::On);
        assert_eq!(
            Toggle::search(" MEDIA keys ").collect::<Vec<_>>(),
            [Toggle::StopMusicOpening]
        );
        Ok(())
    }
}
