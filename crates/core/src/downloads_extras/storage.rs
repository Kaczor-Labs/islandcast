//! SQLite persistence shared by the feature's Settings and queue records.

use std::{fs, path::Path};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use serde::de::DeserializeOwned;
use thiserror::Error;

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
pub struct Store(Connection);

impl Store {
    /// Opens or creates the feature database and its tables.
    pub fn open(directory: &Path) -> Result<Self, StoreError> {
        fs::create_dir_all(directory)?;
        Self::from_connection(Connection::open(
            directory.join("downloads-extras.sqlite3"),
        )?)
    }

    fn from_connection(connection: Connection) -> Result<Self, StoreError> {
        connection.execute_batch(
            "PRAGMA synchronous = FULL;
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
        // Preserve the original serialized bytes, including values that never decoded.
        transaction.execute(
            "INSERT INTO feature_records SELECT ?2, payload FROM feature_records WHERE name = ?1
             ON CONFLICT(name) DO UPDATE SET payload = excluded.payload",
            (name, format!("{name}.bad")),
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
