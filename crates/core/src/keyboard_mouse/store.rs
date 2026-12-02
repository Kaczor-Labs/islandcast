use std::fmt;
use std::fs;
use std::path::Path;

use rusqlite::Connection;

use super::{Feature, QuitMode, Settings, Switch};

fn key(feature: Feature) -> &'static str {
    match feature {
        Feature::HideCommandM => "hide_command_m",
        Feature::ShowDesktop => "show_desktop",
        Feature::QuitProtection => "quit_protection",
        Feature::TrackpadMiddleClick => "trackpad_middle_click",
    }
}

/// Failure to open or update the SQLite preferences.
#[derive(Debug)]
pub struct StoreError {
    source: Box<dyn std::error::Error + Send + Sync>,
}

impl StoreError {
    fn from_error(error: impl std::error::Error + Send + Sync + 'static) -> Self {
        Self {
            source: Box::new(error),
        }
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "keyboard and mouse settings: {}", self.source)
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.source.as_ref())
    }
}

/// Stores keyboard and mouse preferences in one file under a caller-supplied folder.
#[derive(Debug)]
pub struct Store(pub(crate) Connection);

impl Store {
    /// Opens `keyboard-mouse.sqlite3`, creating the folder and schema if needed.
    ///
    /// # Errors
    /// Returns an error if the folder, database, or schema cannot be opened or created.
    pub fn open(folder: &Path) -> Result<Self, StoreError> {
        fs::create_dir_all(folder).map_err(StoreError::from_error)?;
        Connection::open(folder.join("keyboard-mouse.sqlite3"))
            .and_then(Self::initialize)
            .map_err(StoreError::from_error)
    }

    fn initialize(connection: Connection) -> rusqlite::Result<Self> {
        crate::cache::limit_page_cache(&connection, crate::cache::SMALL_STORE_KIB)?;
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS keyboard_mouse_settings (
                key TEXT PRIMARY KEY NOT NULL,
                value TEXT NOT NULL
            ) STRICT;",
        )?;
        Ok(Self(connection))
    }

    /// Reads all four switches and quit settings in one snapshot, with defaults for missing values.
    ///
    /// # Errors
    /// Returns an error if SQLite cannot read the stored settings.
    pub fn load(&self) -> Result<Settings, StoreError> {
        self.read().map_err(StoreError::from_error)
    }

    fn read(&self) -> rusqlite::Result<Settings> {
        let mut settings = Settings::default();
        let mut statement = self
            .0
            .prepare("SELECT key, value FROM keyboard_mouse_settings")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let name: String = row.get(0)?;
            let value: String = row.get(1)?;
            if let Some(feature) = Feature::ALL
                .into_iter()
                .find(|feature| key(*feature) == name)
            {
                if value == "off" {
                    settings.set_switch(feature, Switch::Off);
                }
            } else if name == "quit_mode" && value == "double_press" {
                settings.set_quit_mode(QuitMode::DoublePress);
            } else if name == "quit_enabled" && value == "off" {
                settings.disable_legacy_quit_gate();
            }
        }
        Ok(settings)
    }

    /// Saves one switch without overwriting other preferences.
    ///
    /// # Errors
    /// Returns an error if SQLite cannot write the switch.
    pub fn set_switch(&self, feature: Feature, value: Switch) -> Result<(), StoreError> {
        let value = match value {
            Switch::On => "on",
            Switch::Off => "off",
        };
        self.write(key(feature), value)
    }

    /// Saves the confirmation method independently of the Quit Protection switch.
    ///
    /// # Errors
    /// Returns an error if SQLite cannot write the mode.
    pub fn set_quit_mode(&self, mode: QuitMode) -> Result<(), StoreError> {
        let value = match mode {
            QuitMode::Hold => "hold",
            QuitMode::DoublePress => "double_press",
        };
        self.write("quit_mode", value)
    }

    fn write(&self, key: &str, value: &str) -> Result<(), StoreError> {
        self.0
            .execute(
                "INSERT INTO keyboard_mouse_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                (key, value),
            )
            .map_err(StoreError::from_error)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_independent_updates() {
        let store = Store::initialize(Connection::open_in_memory().unwrap()).unwrap();
        assert_eq!(store.load().unwrap(), Settings::default());
        store.set_quit_mode(QuitMode::DoublePress).unwrap();
        store
            .set_switch(Feature::QuitProtection, Switch::Off)
            .unwrap();
        store
            .set_switch(Feature::HideCommandM, Switch::Off)
            .unwrap();
        let settings = store.load().unwrap();
        assert!(!settings.protects_quit());
        assert_eq!(settings.quit_mode(), QuitMode::DoublePress);
        assert_eq!(settings.switch(Feature::ShowDesktop), Switch::On);
        assert_eq!(settings.switch(Feature::TrackpadMiddleClick), Switch::On);
        store
            .set_switch(Feature::QuitProtection, Switch::On)
            .unwrap();
        assert!(store.load().unwrap().protects_quit());
        assert_eq!(
            store.load().unwrap().switch(Feature::HideCommandM),
            Switch::Off
        );
    }

    #[test]
    fn unknown_mode_defaults_to_hold_and_legacy_gate_is_independent() {
        let store = Store::initialize(Connection::open_in_memory().unwrap()).unwrap();
        store.write("quit_mode", "unknown").unwrap();
        store.write("quit_enabled", "off").unwrap();
        let settings = store.load().unwrap();
        assert_eq!(settings.quit_mode(), QuitMode::Hold);
        assert_eq!(settings.switch(Feature::QuitProtection), Switch::On);
        assert!(!settings.protects_quit());
    }
}
