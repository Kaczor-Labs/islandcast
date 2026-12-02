//! SQLite persistence shared by the feature's Settings and queue records.

use std::{fs, path::Path, time::Duration};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use serde::de::DeserializeOwned;
use thiserror::Error;

pub(crate) const DATABASE: &str = "downloads-extras.sqlite3";

/// Local storage failures that Settings can display.
#[derive(Debug, Error)]
pub enum StoreError {
    #[error("could not access feature storage: {0}")]
    Io(#[from] std::io::Error),
    #[error("could not read or write feature database: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("could not decode or encode the stored record: {0}")]
    Encoding(#[from] serde_json::Error),
    #[error("the feature has used all available record IDs")]
    IdExhausted,
}

/// The feature's SQLite file in a caller-supplied directory.
#[derive(Debug)]
pub struct Store(pub(crate) Connection);

impl Store {
    /// Opens or creates the feature database and its tables.
    pub fn open(directory: &Path) -> Result<Self, StoreError> {
        fs::create_dir_all(directory)?;
        Self::from_connection(Connection::open(directory.join(DATABASE))?)
    }

    fn from_connection(connection: Connection) -> Result<Self, StoreError> {
        // The launcher also uses this store on the main thread.
        connection.busy_timeout(Duration::from_millis(250))?;
        crate::cache::limit_page_cache(&connection, crate::cache::SMALL_STORE_KIB)?;
        connection.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = FULL;
             CREATE TABLE IF NOT EXISTS feature_records (
                name TEXT PRIMARY KEY, payload BLOB NOT NULL
             );",
        )?;
        Ok(Self(connection))
    }

    pub(super) fn read<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>, StoreError> {
        read(&self.0, name)
    }

    pub(super) fn write<T: Serialize>(&self, name: &str, value: &T) -> Result<(), StoreError> {
        write(&self.0, name, value)
    }

    pub(super) fn update<T: Serialize + DeserializeOwned + Default, R>(
        &mut self,
        name: &str,
        change: impl FnOnce(&mut T) -> Result<R, StoreError>,
    ) -> Result<R, StoreError> {
        let transaction = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut data = read(&transaction, name)?.unwrap_or_default();
        let result = change(&mut data)?;
        write(&transaction, name, &data)?;
        transaction.commit()?;
        Ok(result)
    }

    pub(super) fn remove(&self, name: &str) -> Result<(), StoreError> {
        self.0
            .execute("DELETE FROM feature_records WHERE name = ?1", [name])?;
        Ok(())
    }

    pub(super) fn preserve_bad(&mut self, name: &str) -> Result<(), StoreError> {
        let transaction = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        // An earlier recovery moves to a numbered name first, so no payload is lost
        // (Tinycast/Features/…/Downloads/Service/DownloadQueue.swift:278).
        let bad = format!("{name}.bad");
        let older: i64 = transaction.query_row(
            "SELECT COUNT(*) FROM feature_records WHERE name = ?1 OR name LIKE ?1 || '.%'",
            [&bad],
            |row| row.get(0),
        )?;
        transaction.execute(
            "UPDATE feature_records SET name = ?2 WHERE name = ?1",
            (&bad, format!("{bad}.{older}")),
        )?;
        // Preserve the original serialized bytes, including values that never decoded.
        transaction.execute(
            "INSERT INTO feature_records SELECT ?2, payload FROM feature_records WHERE name = ?1",
            (name, &bad),
        )?;
        transaction.execute("DELETE FROM feature_records WHERE name = ?1", [name])?;
        transaction.commit()?;
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn memory() -> Self {
        Self::from_connection(Connection::open_in_memory().unwrap()).unwrap()
    }
}

fn read<T: DeserializeOwned>(connection: &Connection, name: &str) -> Result<Option<T>, StoreError> {
    let payload: Option<Vec<u8>> = connection
        .query_row(
            "SELECT payload FROM feature_records WHERE name = ?1",
            [name],
            |row| row.get(0),
        )
        .optional()?;
    Ok(payload.as_deref().map(serde_json::from_slice).transpose()?)
}

fn write<T: Serialize>(connection: &Connection, name: &str, value: &T) -> Result<(), StoreError> {
    connection.execute(
        "INSERT INTO feature_records VALUES (?1, ?2)
         ON CONFLICT(name) DO UPDATE SET payload = excluded.payload",
        (name, serde_json::to_vec(value)?),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrades_existing_store_and_commits_while_a_reader_holds_a_snapshot() {
        let folder = tempfile::tempdir().unwrap();
        let mut reader = Connection::open(folder.path().join("downloads-extras.sqlite3")).unwrap();
        reader
            .execute_batch(
                "CREATE TABLE feature_records (name TEXT PRIMARY KEY, payload BLOB NOT NULL);",
            )
            .unwrap();
        write(&reader, "record", &1).unwrap();
        let writer = Store::open(folder.path()).unwrap();
        writer.0.busy_timeout(Duration::ZERO).unwrap();

        let snapshot = reader.transaction().unwrap();
        assert_eq!(read::<u32>(&snapshot, "record").unwrap(), Some(1));
        writer.write("record", &2).unwrap();
        assert_eq!(read::<u32>(&snapshot, "record").unwrap(), Some(1));
        snapshot.commit().unwrap();
        assert_eq!(read::<u32>(&reader, "record").unwrap(), Some(2));
    }
}
