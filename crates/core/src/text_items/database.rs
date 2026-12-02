use std::fs;
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use serde::de::DeserializeOwned;

pub(super) type Failure = Box<dyn std::error::Error + Send + Sync>;

const VERSION: i32 = 1;

pub(crate) fn open(folder: &Path) -> Result<Connection, Failure> {
    fs::create_dir_all(folder)?;
    let mut connection = Connection::open(folder.join("quicklinks.sqlite3"))?;
    connection.busy_timeout(Duration::ZERO)?;
    crate::cache::limit_page_cache(&connection, crate::cache::SMALL_STORE_KIB)?;
    let version = version(&connection)?;
    if version != VERSION {
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        match self::version(&tx)? {
            VERSION => {}
            0 if tx.query_row("SELECT count(*) FROM sqlite_schema", [], |row| {
                row.get::<_, i64>(0)
            })? == 0 =>
            {
                tx.execute_batch(
                    "CREATE TABLE quicklinks (id TEXT PRIMARY KEY, name TEXT UNIQUE NOT NULL, data TEXT NOT NULL);
                     CREATE TABLE preferences (name TEXT PRIMARY KEY, data TEXT NOT NULL);",
                )?;
                tx.pragma_update(None, "user_version", VERSION)?;
            }
            _ => return Err(std::io::Error::other("unrecognized quicklinks database").into()),
        }
        tx.commit()?;
    }
    validate(&connection)?;
    Ok(connection)
}

pub(super) fn validate(connection: &Connection) -> Result<(), Failure> {
    if version(connection)? != VERSION {
        return Err(std::io::Error::other("unrecognized quicklinks database").into());
    }
    // A user-version alone does not establish that the database is readable.
    connection.prepare("SELECT id, name, data FROM quicklinks")?;
    connection.prepare("SELECT name, data FROM preferences")?;
    Ok(())
}

fn version(connection: &Connection) -> rusqlite::Result<i32> {
    connection.pragma_query_value(None, "user_version", |row| row.get(0))
}

pub(super) fn preference<T: Default + DeserializeOwned>(
    connection: &Connection,
    key: &str,
) -> Result<T, Failure> {
    let value: Option<String> = connection
        .query_row(
            "SELECT data FROM preferences WHERE name = ?1",
            [key],
            |row| row.get(0),
        )
        .optional()?;
    Ok(value
        .map(|value| serde_json::from_str(&value))
        .transpose()?
        .unwrap_or_default())
}

pub(super) fn set_preference(
    connection: &Connection,
    key: &str,
    value: &impl Serialize,
) -> Result<(), Failure> {
    let value = serde_json::to_string(value)?;
    connection.execute(
        "INSERT INTO preferences (name, data) VALUES (?1, ?2)
         ON CONFLICT(name) DO UPDATE SET data = excluded.data",
        [key, &value],
    )?;
    Ok(())
}
