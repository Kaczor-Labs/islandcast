// Ported from Tinycast, Tinycast/Features/Emoji/Service/PinnedEmojiStore.swift, Tinycast/Features/Emoji/Service/FrequentEmojiStore.swift and Tinycast/Features/Emoji/UI/EmojiCoordinator.swift, ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::path::Path;
use std::{error, fmt};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::chord::Chord;

use super::{Action, Catalog, Columns, Entry, Library, PinMove, Preferences, Tone, Usage};

const PIN_CAP: u16 = 3_000;
const HISTORY_CAP: u16 = 300;

/// Opening or changing the emoji database failed.
#[derive(Debug)]
pub struct StoreError(rusqlite::Error);

impl fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("couldn't access Emoji & Symbols storage")
    }
}

impl error::Error for StoreError {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        Some(&self.0)
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        Self(error)
    }
}

/// SQLite-backed settings, ordered favorites, and capped history.
#[derive(Debug)]
pub struct Store {
    pub(crate) connection: Connection,
    pending_usage: Vec<Usage>,
}

impl Store {
    /// Opens the feature's database inside a caller-provided directory.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be initialized or read.
    pub fn open(directory: &Path) -> Result<Self, StoreError> {
        Self::initialize(Connection::open(directory.join("emoji.sqlite3"))?)
    }

    /// Opens empty, in-memory storage for a temporary picker session.
    ///
    /// # Errors
    ///
    /// Returns an error if SQLite cannot initialize the database.
    pub fn in_memory() -> Result<Self, StoreError> {
        Self::initialize(Connection::open_in_memory()?)
    }

    /// Whether this store writes changes to a database on disk.
    pub fn is_persistent(&self) -> bool {
        self.connection.path().is_some_and(|path| !path.is_empty())
    }

    fn initialize(mut connection: Connection) -> Result<Self, StoreError> {
        crate::cache::limit_page_cache(&connection, crate::cache::SMALL_STORE_KIB)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute_batch(
            "CREATE TABLE IF NOT EXISTS pins (
                position INTEGER PRIMARY KEY,
                glyph TEXT NOT NULL UNIQUE CHECK(glyph <> '')
            );
            CREATE TABLE IF NOT EXISTS usage (
                position INTEGER PRIMARY KEY,
                glyph TEXT NOT NULL UNIQUE CHECK(glyph <> ''),
                count INTEGER NOT NULL CHECK(count > 0),
                last_used INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS preferences (
                slot INTEGER PRIMARY KEY CHECK(slot = 1),
                columns INTEGER NOT NULL CHECK(columns BETWEEN 6 AND 10),
                tone INTEGER NOT NULL CHECK(tone BETWEEN 0 AND 5)
            );
            CREATE TABLE IF NOT EXISTS command_shortcut (
                slot INTEGER PRIMARY KEY CHECK(slot = 1),
                chord TEXT NOT NULL
            );",
        )?;
        transaction.execute(
            "DELETE FROM pins WHERE position IN (SELECT position FROM pins ORDER BY position LIMIT -1 OFFSET ?1)",
            [PIN_CAP],
        )?;
        transaction.commit()?;
        Ok(Self {
            connection,
            pending_usage: Vec::new(),
        })
    }

    /// Reads the persisted density and tone, using defaults for a new picker.
    ///
    /// # Errors
    ///
    /// Returns an error if the stored preference row cannot be read.
    pub fn preferences(&self) -> Result<Preferences, StoreError> {
        let preferences = self.connection.query_row(
            "SELECT COALESCE((SELECT columns FROM preferences), 8),
                    COALESCE((SELECT tone FROM preferences), 0)",
            [],
            |row| {
                let columns = row.get::<_, u8>(0)?;
                let tone = row.get::<_, u8>(1)?;
                let tone = Tone::ALL.get(usize::from(tone)).copied();
                match (Columns::from_count(columns), tone) {
                    (Some(columns), Some(tone)) => Ok(Preferences { columns, tone }),
                    _ => Err(rusqlite::Error::InvalidQuery),
                }
            },
        )?;
        Ok(preferences)
    }

    /// Saves the default column count and skin tone for new picker sessions.
    ///
    /// # Errors
    ///
    /// Returns an error if the preferences cannot be written.
    pub fn set_preferences(&mut self, preferences: Preferences) -> Result<(), StoreError> {
        self.connection.execute(
            "INSERT INTO preferences VALUES (1, ?1, ?2)
             ON CONFLICT(slot) DO UPDATE SET columns = excluded.columns, tone = excluded.tone",
            params![preferences.columns as u8, preferences.tone as u8],
        )?;
        Ok(())
    }

    /// Reads the optional global shortcut for opening the picker.
    ///
    /// # Errors
    ///
    /// Returns an error if the record is unreadable or has invalid JSON.
    pub fn shortcut(&self) -> Result<Option<Chord>, StoreError> {
        let saved: Option<String> = self
            .connection
            .query_row(
                "SELECT chord FROM command_shortcut WHERE slot = 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        saved
            .map(|json| {
                serde_json::from_str::<Chord>(&json)
                    .map(|chord| chord.is_valid().then_some(chord))
                    .map_err(|error| {
                        rusqlite::Error::FromSqlConversionFailure(
                            0,
                            rusqlite::types::Type::Text,
                            Box::new(error),
                        )
                        .into()
                    })
            })
            .transpose()
            .map(Option::flatten)
    }

    /// Saves or clears the global shortcut for opening the picker.
    ///
    /// # Errors
    ///
    /// Returns an error if SQLite cannot commit the change.
    pub fn set_shortcut(&mut self, chord: Option<Chord>) -> Result<(), StoreError> {
        if let Some(chord) = chord {
            let json = serde_json::to_string(&chord)
                .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
            self.connection.execute(
                "INSERT INTO command_shortcut VALUES (1, ?1)
                 ON CONFLICT(slot) DO UPDATE SET chord = excluded.chord",
                [json],
            )?;
        } else {
            self.connection
                .execute("DELETE FROM command_shortcut WHERE slot = 1", [])?;
        }
        Ok(())
    }

    /// Reads pins in authored order and usage in recency order.
    ///
    /// # Errors
    ///
    /// Returns an error if either list cannot be read.
    pub fn library(&mut self) -> Result<Library, StoreError> {
        let transaction = self.connection.transaction()?;
        let pins = read_pins(&transaction)?;
        let mut usage: Vec<_> = {
            let mut statement = transaction
                .prepare("SELECT glyph, count, last_used FROM usage ORDER BY position DESC")?;
            let records = statement.query_map([], |row| {
                Ok(Usage {
                    glyph: row.get(0)?,
                    count: row.get(1)?,
                    last_used: row.get(2)?,
                })
            })?;
            records.collect::<Result<_, _>>()?
        };
        transaction.commit()?;
        for used in self.pending_usage.iter().rev() {
            add_usage(&mut usage, &used.glyph, used.count, used.last_used);
        }
        Ok(Library { pins, usage })
    }

    /// Appends a pin or removes it if already present, returning its new pinned state.
    ///
    /// # Errors
    ///
    /// Returns an error if the pins cannot be written.
    pub fn toggle_pin(&mut self, entry: &Entry) -> Result<bool, StoreError> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let glyph = entry.glyph();
        let added = transaction.execute("DELETE FROM pins WHERE glyph = ?1", [glyph])? == 0;
        if added {
            transaction.execute("INSERT INTO pins (glyph) VALUES (?1)", [glyph])?;
        }
        transaction.commit()?;
        Ok(added)
    }

    /// Moves a pin one visible neighbor in the given direction while preserving unknown pins.
    ///
    /// # Errors
    ///
    /// Returns an error if the pins cannot be read or written.
    pub fn move_pin(
        &mut self,
        catalog: &Catalog,
        entry: &Entry,
        direction: PinMove,
    ) -> Result<bool, StoreError> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut pins = read_pins(&transaction)?;
        let Some(position) = pins.iter().position(|pin| pin == entry.glyph()) else {
            return Ok(false);
        };
        let neighbor = match direction {
            PinMove::Up => pins[..position]
                .iter()
                .rposition(|pin| catalog.entry(pin).is_some()),
            PinMove::Down => pins
                .iter()
                .enumerate()
                .skip(position + 1)
                .find_map(|(index, pin)| catalog.entry(pin).is_some().then_some(index)),
        };
        let Some(neighbor) = neighbor else {
            return Ok(false);
        };
        pins.swap(position, neighbor);
        write_pins(&transaction, pins.iter().map(String::as_str))?;
        transaction.commit()?;
        Ok(true)
    }

    /// Replaces pins with the first 3,000 unique, nonempty glyphs from a backup.
    ///
    /// # Errors
    ///
    /// Returns an error if the pins cannot be written.
    pub fn replace_pins(&mut self, imported: &[String]) -> Result<(), StoreError> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut seen = HashSet::new();
        let pins = imported
            .iter()
            .map(String::as_str)
            .filter(|&glyph| !glyph.is_empty() && seen.insert(glyph))
            .take(usize::from(PIN_CAP));
        write_pins(&transaction, pins)?;
        transaction.commit()?;
        Ok(())
    }

    /// Replaces history with the newest positive tally per glyph, in recency order.
    ///
    /// # Errors
    ///
    /// Returns an error if the imported records cannot be written.
    pub fn replace_usage(&mut self, imported: &[Usage]) -> Result<(), StoreError> {
        let mut records: Vec<_> = imported
            .iter()
            .filter(|used| !used.glyph.is_empty() && used.count > 0)
            .collect();
        records.sort_by_key(|used| Reverse(used.last_used));
        let mut seen = HashSet::new();
        records.retain(|used| seen.insert(used.glyph.as_str()));
        records.truncate(usize::from(HISTORY_CAP));

        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute("DELETE FROM usage", [])?;
        {
            let mut statement = transaction
                .prepare("INSERT INTO usage (glyph, count, last_used) VALUES (?1, ?2, ?3)")?;
            for used in records.into_iter().rev() {
                statement.execute(params![used.glyph, used.count, used.last_used])?;
            }
        }
        transaction.commit()?;
        self.pending_usage.clear();
        Ok(())
    }

    /// Records a selected base glyph and delivers its toned text using the supplied platform boundary.
    ///
    /// # Errors
    ///
    /// Returns the delivery error if the platform fails. Usage write failures stay silent.
    pub fn run<T, E>(
        &mut self,
        selection: Option<&Entry>,
        tone: Tone,
        action: Action,
        used_at: i64,
        deliver: impl FnOnce(Action, &str) -> Result<T, E>,
    ) -> Result<Option<T>, E> {
        let Some(entry) = selection else {
            return Ok(None);
        };
        let _ = self.record(entry.glyph(), used_at);
        deliver(action, &entry.display(tone)).map(Some)
    }

    fn record(&mut self, glyph: &str, used_at: i64) -> rusqlite::Result<()> {
        // Keep a failed write visible in the session and fold it into the next successful write.
        add_usage(&mut self.pending_usage, glyph, 1, used_at);
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut statement = transaction.prepare(
                "INSERT INTO usage (glyph, count, last_used) VALUES (?1, ?2, ?3)
                 ON CONFLICT(glyph) DO UPDATE SET
                    position = excluded.position,
                    count = count + min(excluded.count, 9223372036854775807 - count),
                    last_used = excluded.last_used",
            )?;
            for used in self.pending_usage.iter().rev() {
                statement.execute(params![used.glyph, used.count, used.last_used])?;
            }
        }
        transaction.execute(
            "DELETE FROM usage WHERE position IN (
                SELECT position FROM usage ORDER BY position DESC LIMIT -1 OFFSET ?1
            )",
            [HISTORY_CAP],
        )?;
        transaction.commit()?;
        self.pending_usage.clear();
        Ok(())
    }
}

fn add_usage(records: &mut Vec<Usage>, glyph: &str, count: i64, last_used: i64) {
    let count = records
        .iter()
        .position(|used| used.glyph == glyph)
        .map_or(count, |index| {
            count.saturating_add(records.remove(index).count)
        });
    records.insert(
        0,
        Usage {
            glyph: glyph.to_owned(),
            count,
            last_used,
        },
    );
    records.truncate(usize::from(HISTORY_CAP));
}

fn read_pins(connection: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut statement = connection.prepare("SELECT glyph FROM pins ORDER BY position")?;
    statement.query_map([], |row| row.get(0))?.collect()
}

fn write_pins<'a>(
    connection: &Connection,
    pins: impl Iterator<Item = &'a str>,
) -> rusqlite::Result<()> {
    connection.execute("DELETE FROM pins", [])?;
    let mut statement = connection.prepare("INSERT INTO pins (glyph) VALUES (?1)")?;
    for glyph in pins {
        statement.execute([glyph])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Action, Catalog, Store, Tone, Usage};

    #[test]
    fn distinguishes_session_storage_from_disk_storage() {
        let directory = tempfile::tempdir().unwrap();
        assert!(Store::open(directory.path()).unwrap().is_persistent());
        assert!(!Store::in_memory().unwrap().is_persistent());
    }

    #[test]
    fn pin_errors_are_visible_and_history_errors_do_not_block_delivery() {
        let mut storage = Store::in_memory().unwrap();
        let catalog = Catalog::parse("A|aye|ob|0|", std::iter::empty());
        let entry = catalog.entry("A").unwrap();
        storage
            .connection
            .pragma_update(None, "query_only", true)
            .unwrap();
        assert!(storage.toggle_pin(entry).is_err());
        let result = storage.run(Some(entry), Tone::Default, Action::Copy, 10, |_, text| {
            Ok::<_, std::convert::Infallible>(text.to_string())
        });
        assert_eq!(result.unwrap().as_deref(), Some("A"));
        let library = storage.library().unwrap();
        assert_eq!(library.pins, Vec::<String>::new());
        assert_eq!(library.usage[0].glyph, "A");
        assert_eq!(library.usage[0].count, 1);

        storage
            .connection
            .pragma_update(None, "query_only", false)
            .unwrap();
        storage.record("A", 11).unwrap();
        assert_eq!(storage.pending_usage, Vec::<Usage>::new());
        let usage = storage.library().unwrap().usage;
        assert_eq!((usage[0].count, usage[0].last_used), (2, 11));
    }
}
