use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use super::{
    Codec, Color, ColorFormat, Command, CommandSettings, Container, Destination, Hotkey,
    Preferences, RecordingSettings,
};

/// An error reading or writing capture preferences.
#[derive(Debug, thiserror::Error)]
#[error("could not access capture preferences")]
pub struct StoreError(#[from] rusqlite::Error);

/// SQLite preferences and a five-entry color history in the caller's data directory.
#[derive(Debug)]
pub struct Store(pub(crate) Connection);

impl Store {
    /// Open or create the capture database in an existing data directory.
    ///
    /// # Errors
    /// Returns an error if the database cannot be opened or initialized.
    pub fn open(directory: &Path) -> Result<Self, StoreError> {
        Self::initialize(Connection::open(directory.join("capture.sqlite3"))?)
    }

    fn initialize(mut connection: Connection) -> Result<Self, StoreError> {
        crate::cache::limit_page_cache(&connection, crate::cache::SMALL_STORE_KIB)?;
        let migration = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        migration.execute_batch(
            "CREATE TABLE IF NOT EXISTS preferences (
                slot INTEGER PRIMARY KEY CHECK(slot = 0),
                screenshots INTEGER NOT NULL, color_picker INTEGER NOT NULL,
                destination INTEGER NOT NULL, folder BLOB,
                show_own_windows INTEGER NOT NULL, color_format INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS commands (
                id TEXT PRIMARY KEY, alias TEXT, key_code INTEGER,
                modifiers INTEGER, shown INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS recent_colors (hex TEXT NOT NULL UNIQUE);
            CREATE TABLE IF NOT EXISTS recording_preferences (
                slot INTEGER PRIMARY KEY CHECK(slot = 0),
                enabled INTEGER NOT NULL, system_audio INTEGER NOT NULL, microphone INTEGER NOT NULL,
                codec INTEGER NOT NULL, container INTEGER NOT NULL, folder BLOB
            );",
        )?;
        let has_edit_preference = migration.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('preferences') WHERE name = 'edit_after_capture')",
            [], |row| row.get::<_, bool>(0),
        )?;
        if !has_edit_preference {
            migration.execute_batch(
                "ALTER TABLE preferences ADD COLUMN edit_after_capture INTEGER NOT NULL DEFAULT 0",
            )?;
        }
        migration.commit()?;
        Ok(Self(connection))
    }

    /// Read preferences, with defaults for a new store and unknown destination or format.
    ///
    /// # Errors
    /// Returns an error if the database cannot be read.
    pub fn preferences(&self) -> Result<Preferences, StoreError> {
        let mut preferences = self
            .0
            .query_row(
                "SELECT screenshots, color_picker, destination, folder,
            show_own_windows, color_format, edit_after_capture FROM preferences WHERE slot = 0",
                [],
                |row| {
                    Ok(Preferences {
                        screenshots: row.get(0)?,
                        color_picker: row.get(1)?,
                        destination: match row.get::<_, i64>(2)? {
                            1 => Destination::File,
                            2 => Destination::Both,
                            _ => Destination::Clipboard,
                        },
                        screenshot_folder: row
                            .get::<_, Option<Vec<u8>>>(3)?
                            .map(|bytes| PathBuf::from(std::ffi::OsString::from_vec(bytes))),
                        show_own_windows: row.get(4)?,
                        color_format: ColorFormat::from_storage(row.get(5)?),
                        edit_after_capture: row.get(6)?,
                        recording: RecordingSettings::default(),
                    })
                },
            )
            .optional()?
            .unwrap_or_default();
        preferences.recording = self
            .0
            .query_row(
                "SELECT enabled, system_audio, microphone, codec, container, folder
             FROM recording_preferences WHERE slot = 0",
                [],
                |row| {
                    Ok(RecordingSettings {
                        enabled: row.get(0)?,
                        system_audio: row.get(1)?,
                        microphone: row.get(2)?,
                        codec: if row.get::<_, i64>(3)? == 1 {
                            Codec::Hevc
                        } else {
                            Codec::H264
                        },
                        container: if row.get::<_, i64>(4)? == 1 {
                            Container::Mp4
                        } else {
                            Container::Mov
                        },
                        folder: row
                            .get::<_, Option<Vec<u8>>>(5)?
                            .map(|bytes| PathBuf::from(std::ffi::OsString::from_vec(bytes))),
                    })
                },
            )
            .optional()?
            .unwrap_or_default();
        Ok(preferences)
    }

    /// Replace the preferences as one atomic update.
    ///
    /// # Errors
    /// Returns an error if the database cannot be written.
    pub fn save_preferences(&self, preferences: &Preferences) -> Result<(), StoreError> {
        let destination = match preferences.destination {
            Destination::Clipboard => 0,
            Destination::File => 1,
            Destination::Both => 2,
        };
        let folder = preferences
            .screenshot_folder
            .as_deref()
            .map(|path| path.as_os_str().as_bytes());
        let transaction = self.0.unchecked_transaction()?;
        transaction.execute(
            "INSERT OR REPLACE INTO preferences VALUES (0, ?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                preferences.screenshots,
                preferences.color_picker,
                destination,
                folder,
                preferences.show_own_windows,
                preferences.color_format.storage(),
                preferences.edit_after_capture
            ],
        )?;
        let recording = &preferences.recording;
        transaction.execute(
            "INSERT OR REPLACE INTO recording_preferences VALUES (0, ?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                recording.enabled,
                recording.system_audio,
                recording.microphone,
                i64::from(recording.codec == Codec::Hevc),
                i64::from(recording.container == Container::Mp4),
                recording
                    .folder
                    .as_deref()
                    .map(|path| path.as_os_str().as_bytes())
            ],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Update the recording switch while preserving other preferences.
    ///
    /// # Errors
    /// Returns an error if the database cannot be written.
    pub fn set_recording_enabled(&self, enabled: bool) -> Result<(), StoreError> {
        self.0.execute(
            "INSERT INTO recording_preferences VALUES (0, ?1, 1, 0, 0, 0, NULL)
             ON CONFLICT(slot) DO UPDATE SET enabled = excluded.enabled",
            params![enabled],
        )?;
        Ok(())
    }

    /// Read launcher and shortcut settings for a built-in command.
    ///
    /// # Errors
    /// Returns an error if the database cannot be read.
    pub fn command(&self, command: Command) -> Result<CommandSettings, StoreError> {
        Ok(self
            .0
            .query_row(
                "SELECT alias, key_code, modifiers, shown FROM commands WHERE id = ?1",
                [command.id()],
                |row| {
                    let key_code = row.get(1)?;
                    Ok(CommandSettings {
                        alias: row.get(0)?,
                        hotkey: row.get::<_, Option<u32>>(2)?.map(|modifiers| Hotkey {
                            key_code,
                            modifiers,
                        }),
                        shown: row.get(3)?,
                    })
                },
            )
            .optional()?
            .unwrap_or_default())
    }

    /// Create or edit a command override, removing aliases made only of whitespace.
    ///
    /// # Errors
    /// Returns an error if the database cannot be written.
    pub fn save_command(
        &self,
        command: Command,
        settings: &CommandSettings,
    ) -> Result<(), StoreError> {
        let alias = settings
            .alias
            .as_deref()
            .filter(|alias| !alias.trim().is_empty());
        let hotkey = settings
            .hotkey
            .filter(|key| key.key_code.is_some() || key.modifiers != 0);
        self.0.execute(
            "INSERT OR REPLACE INTO commands VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                command.id(),
                alias,
                hotkey.and_then(|key| key.key_code),
                hotkey.map(|key| key.modifiers),
                settings.shown
            ],
        )?;
        Ok(())
    }

    /// Delete an override and restore the built-in command defaults.
    ///
    /// # Errors
    /// Returns an error if the database cannot be written.
    pub fn reset_command(&self, command: Command) -> Result<(), StoreError> {
        self.0
            .execute("DELETE FROM commands WHERE id = ?1", [command.id()])?;
        Ok(())
    }

    /// List enabled commands for Settings, including hidden launcher commands.
    ///
    /// # Errors
    /// Returns an error if preferences or command overrides cannot be read.
    pub fn list(&self) -> Result<Vec<(Command, CommandSettings)>, StoreError> {
        let preferences = self.preferences()?;
        Command::ALL
            .into_iter()
            .filter(|command| preferences.enabled(command.feature()))
            .map(|command| Ok((command, self.command(command)?)))
            .collect()
    }

    /// Find visible enabled commands by case-insensitive title, search terms or alias.
    ///
    /// # Errors
    /// Returns an error if preferences or command overrides cannot be read.
    pub fn search(&self, query: &str) -> Result<Vec<Command>, StoreError> {
        let query = query.to_lowercase();
        let matches = |value: &str| value.to_lowercase().contains(query.trim());
        Ok(self
            .list()?
            .into_iter()
            .filter(|(command, settings)| {
                settings.shown
                    && (matches(command.title())
                        || command.keywords().iter().any(|term| matches(term))
                        || settings.alias.as_deref().is_some_and(matches))
            })
            .map(|(command, _)| command)
            .collect())
    }

    /// Read valid recent colors, newest first, in their stored 8-bit precision.
    ///
    /// # Errors
    /// Returns an error if history cannot be read.
    pub fn recent_colors(&self) -> Result<Vec<Color>, StoreError> {
        let mut query = self
            .0
            .prepare("SELECT hex FROM recent_colors ORDER BY rowid DESC LIMIT 5")?;
        let rows = query.query_map([], |row| row.get::<_, String>(0))?;
        let mut colors = Vec::new();
        for row in rows {
            if let Some(color) = Color::from_hex(&row?) {
                colors.push(color);
            }
        }
        Ok(colors)
    }

    pub(super) fn record_color(&mut self, color: Color) -> Result<(), StoreError> {
        let entry = color.format(ColorFormat::Hex);
        let transaction = self.0.transaction()?;
        transaction.execute("DELETE FROM recent_colors WHERE hex = ?1", [&entry])?;
        transaction.execute("INSERT INTO recent_colors(hex) VALUES (?1)", [&entry])?;
        transaction.execute(
            "DELETE FROM recent_colors WHERE rowid NOT IN
            (SELECT rowid FROM recent_colors ORDER BY rowid DESC LIMIT 5)",
            [],
        )?;
        transaction.commit()?;
        Ok(())
    }
}
