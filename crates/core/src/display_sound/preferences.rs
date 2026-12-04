use std::error::Error;
use std::fmt;
use std::fs;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};

use super::{LastPlayer, Switch, Toggle};
use crate::chord::{Chord, Modifiers};
use crate::launcher::system_action::SystemAction;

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
pub struct Preferences(pub(crate) Connection);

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
        crate::cache::limit_page_cache(&connection, crate::cache::SMALL_STORE_KIB)?;
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS toggles (
                key TEXT PRIMARY KEY NOT NULL,
                enabled INTEGER NOT NULL CHECK (enabled IN (0, 1))
            );
            CREATE TABLE IF NOT EXISTS playback (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                last_player TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS monitor_speakers (
                uuid TEXT PRIMARY KEY NOT NULL,
                volume REAL NOT NULL CHECK (volume BETWEEN 0 AND 1),
                muted INTEGER NOT NULL CHECK (muted IN (0, 1))
            );
            CREATE TABLE IF NOT EXISTS action_shortcuts (
                action TEXT PRIMARY KEY NOT NULL,
                key_code INTEGER NOT NULL,
                modifiers INTEGER NOT NULL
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

    /// Persists one setting without altering the others, including hidden settings.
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
    /// Loads the last player that announced playback, if one has been recorded.
    ///
    /// # Errors
    ///
    /// Propagates an error reading the SQLite database.
    pub fn last_player(&self) -> Result<Option<LastPlayer>, PreferencesError> {
        let bundle = self
            .0
            .query_row("SELECT last_player FROM playback WHERE id = 1", [], |row| {
                row.get::<_, String>(0)
            })
            .optional()?;
        Ok(bundle.as_deref().and_then(LastPlayer::from_bundle_id))
    }

    /// Saves the player that most recently announced playback across app restarts.
    ///
    /// # Errors
    ///
    /// Propagates an error writing to the SQLite database.
    pub fn write_last_player(&self, player: LastPlayer) -> Result<(), PreferencesError> {
        self.0.execute(
            "INSERT INTO playback (id, last_player) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET last_player = excluded.last_player
             WHERE last_player != excluded.last_player",
            [player.bundle_id()],
        )?;
        Ok(())
    }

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

impl Preferences {
    /// Reads the shortcut for a launcher action by its stable ID.
    pub fn read_shortcut(&self, action: SystemAction) -> Result<Option<Chord>, PreferencesError> {
        self.0
            .query_row(
                "SELECT key_code, modifiers FROM action_shortcuts WHERE action = ?1",
                [action.id()],
                |row| {
                    let key_code = row.get(0)?;
                    let flags: u32 = row.get(1)?;
                    Ok(Chord {
                        key_code,
                        modifiers: Modifiers {
                            command: flags & (1 << 8) != 0,
                            shift: flags & (1 << 9) != 0,
                            option: flags & (1 << 11) != 0,
                            control: flags & (1 << 12) != 0,
                            function: flags & (1 << 17) != 0,
                        },
                    })
                },
            )
            .optional()
            .map_err(PreferencesError::from)
    }

    /// Saves or clears the shortcut for one launcher action.
    pub fn write_shortcut(
        &self,
        action: SystemAction,
        chord: Option<Chord>,
    ) -> Result<(), PreferencesError> {
        if let Some(chord) = chord {
            self.0.execute(
                "INSERT INTO action_shortcuts (action, key_code, modifiers) VALUES (?1, ?2, ?3)
                 ON CONFLICT(action) DO UPDATE SET key_code = excluded.key_code, modifiers = excluded.modifiers",
                params![action.id(), chord.key_code, chord.modifiers.carbon()],
            )?;
        } else {
            self.0.execute(
                "DELETE FROM action_shortcuts WHERE action = ?1",
                [action.id()],
            )?;
        }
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
    fn launcher_shortcuts_are_saved_and_cleared_by_action() -> Result<(), PreferencesError> {
        let prefs = Preferences::initialize(Connection::open_in_memory()?)?;
        let action = SystemAction::VolumeUp;
        let chord = crate::launcher::DEFAULT_SHORTCUT;
        prefs.write_shortcut(action, Some(chord))?;
        assert_eq!(prefs.read_shortcut(action)?, Some(chord));
        assert_eq!(prefs.read_shortcut(SystemAction::VolumeDown)?, None);
        prefs.write_shortcut(action, None)?;
        assert_eq!(prefs.read_shortcut(action)?, None);
        Ok(())
    }

    #[test]
    fn last_player_persists_across_reopening_and_resume_has_its_own_setting()
    -> Result<(), PreferencesError> {
        let directory = tempfile::tempdir().map_err(PreferencesError::Directory)?;
        let prefs = Preferences::open(directory.path())?;
        assert_eq!(prefs.last_player()?, None);
        prefs.write(Toggle::ResumeLastPlayer, Switch::Off)?;
        prefs.write(Toggle::StopMusicOpening, Switch::Off)?;
        prefs.write_last_player(LastPlayer::Spotify)?;
        drop(prefs);

        let prefs = Preferences::open(directory.path())?;
        assert_eq!(prefs.last_player()?, Some(LastPlayer::Spotify));
        prefs.write(Toggle::StopMusicOpening, Switch::On)?;
        assert_eq!(prefs.read(Toggle::ResumeLastPlayer)?, Switch::Off);
        prefs.write_last_player(LastPlayer::AppleMusic)?;
        assert_eq!(prefs.last_player()?, Some(LastPlayer::AppleMusic));
        Ok(())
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
