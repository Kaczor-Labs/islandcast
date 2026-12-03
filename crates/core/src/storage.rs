//! Read-only health checks for the native host's SQLite stores.

use std::{fs, io, path::Path, time::Duration};

use rusqlite::{Connection, Error, ErrorCode, OpenFlags};
use serde::Serialize;

/// Whether an existing database can answer a read on its primary table.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Ready,
    Missing,
    Busy,
    Unavailable,
}

/// The health of the stores that participate in the native storage gate.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct StoreHealth {
    pub clipboard: State,
    pub downloads: State,
    pub indexed: bool,
}

/// Inspect the stores without creating, migrating or repairing a database. `indexed`
/// is true only when both of Clipboard History's FTS indexes accept a search.
#[must_use]
pub fn health(data: Option<&Path>) -> StoreHealth {
    let Some(data) = data else {
        return StoreHealth {
            clipboard: State::Unavailable,
            downloads: State::Unavailable,
            indexed: false,
        };
    };
    let clipboard = inspect(
        &crate::clipboard::folder(data).join(crate::clipboard::DATABASE),
        "SELECT id FROM items LIMIT 1",
    );
    let downloads = inspect(
        &data.join(crate::downloads_extras::DATABASE),
        "SELECT name FROM feature_records LIMIT 1",
    );
    let indexed = clipboard.as_ref().is_ok_and(|db| {
        can_read(
            db,
            "SELECT rowid FROM item_terms WHERE item_terms MATCH 'probe' LIMIT 1",
        )
        .is_ok()
            && can_read(
                db,
                "SELECT rowid FROM extraction_terms WHERE extraction_terms MATCH 'probe' LIMIT 1",
            )
            .is_ok()
    });
    StoreHealth {
        clipboard: clipboard.map_or_else(|state| state, |_| State::Ready),
        downloads: downloads.map_or_else(|state| state, |_| State::Ready),
        indexed,
    }
}

fn inspect(path: &Path, sql: &str) -> Result<Connection, State> {
    match fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(State::Missing),
        _ => return Err(State::Unavailable),
    }
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(state)?;
    db.busy_timeout(Duration::ZERO).map_err(state)?;
    can_read(&db, sql).map_err(state)?;
    Ok(db)
}

fn can_read(db: &Connection, sql: &str) -> rusqlite::Result<()> {
    db.prepare(sql)?.query([])?.next()?;
    Ok(())
}

fn state(error: Error) -> State {
    match error.sqlite_error_code() {
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => State::Busy,
        _ => State::Unavailable,
    }
}
