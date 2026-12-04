// Ported from Tinycast, Tinycast/Features/Quicklinks/Model/QuicklinkStore.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::fs;
use std::io::{ErrorKind, Write as _};
use std::path::Path;

use rusqlite::{Connection, OptionalExtension as _, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use super::super::{database, fold, snippets};
use super::archive::{self, ImportReport};
use super::{Bindings, Draft, Error, Id, Preferences, Quicklink, Ranking, Shortcut};

const PREFERENCES: &str = "quicklinks";

/// The quicklink library backed by one database in the supplied application data folder.
#[derive(Debug)]
pub struct Quicklinks {
    connection: Connection,
    compare_names: fn(&str, &str) -> Ordering,
}

impl Quicklinks {
    /// Open the library, leaving a broken or unrecognized database untouched.
    ///
    /// # Errors
    /// Returns a storage error if the database cannot be initialized or read.
    pub fn open(folder: &Path) -> Result<Self, Error> {
        Self::open_ordered_by(folder, |left, right| fold(left).cmp(&fold(right)))
    }

    /// Open with the platform's localized case-insensitive name comparator.
    pub fn open_ordered_by(
        folder: &Path,
        compare_names: fn(&str, &str) -> Ordering,
    ) -> Result<Self, Error> {
        let connection = database::open(folder).map_err(Error::Storage)?;
        let store = Self {
            connection,
            compare_names,
        };
        store.list()?;
        store.preferences()?;
        Ok(store)
    }

    pub(crate) fn validate_backup(connection: &Connection) -> Result<(), Error> {
        database::validate(connection).map_err(Error::Storage)?;
        ordered_rows(connection, |_, _| Ordering::Equal)?;
        database::preference::<Preferences>(connection, PREFERENCES).map_err(Error::Storage)?;
        database::preference::<snippets::Preferences>(connection, "snippets")
            .map_err(Error::Storage)?;
        database::preference::<snippets::Shortcuts>(connection, "text-item-shortcuts")
            .map_err(Error::Storage)?;
        Ok(())
    }

    /// Read feature switches independently of whether rows exist.
    pub fn preferences(&self) -> Result<Preferences, Error> {
        database::preference(&self.connection, PREFERENCES).map_err(Error::Storage)
    }

    /// Save the feature switches without changing any saved item.
    pub fn set_preferences(&self, preferences: Preferences) -> Result<(), Error> {
        database::set_preference(&self.connection, PREFERENCES, &preferences)
            .map_err(Error::Storage)
    }

    /// List all saved rows for Settings, including disabled rows.
    pub fn list(&self) -> Result<Vec<Quicklink>, Error> {
        ordered_rows(&self.connection, self.compare_names)
    }

    /// Filter Settings by case-insensitive name or saved destination.
    pub fn search(&self, query: &str) -> Result<Vec<Quicklink>, Error> {
        let query = fold(query.trim());
        Ok(self
            .list()?
            .into_iter()
            .filter(|row| {
                fold(&row.draft.name).contains(&query) || fold(&row.draft.link).contains(&query)
            })
            .collect())
    }

    /// List enabled argument-browser rows by name, including rows hidden from root search.
    pub fn browse(&self, query: &str) -> Result<Vec<Quicklink>, Error> {
        if !self.preferences()?.enabled {
            return Ok(Vec::new());
        }
        let query = fold(query.trim());
        Ok(self
            .list()?
            .into_iter()
            .filter(|row| row.enabled && fold(&row.draft.name).contains(&query))
            .collect())
    }

    /// Return the eligible root slice in source order for the launcher's shared ranker.
    pub fn root_entries(&self) -> Result<Vec<Quicklink>, Error> {
        let preferences = self.preferences()?;
        if !preferences.enabled || !preferences.show_in_launcher {
            return Ok(Vec::new());
        }
        Ok(self
            .list()?
            .into_iter()
            .filter(|row| row.enabled && row.draft.show_in_root)
            .collect())
    }

    /// Match root rows by relevance, favorites and usage before the launcher applies its global cap.
    pub fn root_search(&self, query: &str, now: i64) -> Result<Vec<Quicklink>, Error> {
        let query = query.trim();
        let mut matches: Vec<_> = self
            .root_entries()?
            .into_iter()
            .filter_map(|row| row.match_kind(query, now).map(|kind| (kind, row)))
            .collect();
        matches.sort_by(|(left_kind, left), (right_kind, right)| {
            right_kind
                .cmp(left_kind)
                .then_with(|| right.bindings.favorite.cmp(&left.bindings.favorite))
                .then_with(|| right.usage_score(now).total_cmp(&left.usage_score(now)))
        });
        Ok(matches.into_iter().map(|(_, row)| row).collect())
    }

    /// Enumerate shortcuts that should be registered while the feature is enabled.
    pub fn shortcuts(&self) -> Result<Vec<(Id, Shortcut)>, Error> {
        Ok(self
            .browse("")?
            .into_iter()
            .filter_map(|row| row.bindings.shortcut.map(|shortcut| (row.id, shortcut)))
            .collect())
    }

    /// Read a row by identity or report that it was deleted.
    pub fn find(&self, id: &Id) -> Result<Quicklink, Error> {
        row_by_id(&self.connection, id)
    }

    /// Create an enabled quicklink with a fresh identity and the supplied creation timestamp.
    pub fn create(&mut self, draft: &Draft, now: i64) -> Result<Quicklink, Error> {
        let draft = draft.validated()?;
        self.transaction(|tx| {
            let row = Quicklink {
                id: Id::new(),
                pinned_at: draft.pinned.then_some(now),
                draft,
                enabled: true,
                created_at: now,
                bindings: Bindings::default(),
                ranking: Ranking::default(),
            };
            insert(tx, &row)?;
            Ok(row)
        })
    }

    /// Save editable fields while preserving identity, creation date, bindings and enabled state.
    pub fn edit(&mut self, id: &Id, draft: &Draft, now: i64) -> Result<Quicklink, Error> {
        let draft = draft.validated()?;
        self.update(id, |row| {
            row.pinned_at = draft.pinned.then(|| row.pinned_at.unwrap_or(now));
            row.draft = draft;
        })
    }

    /// Toggle eligibility while retaining the row and its launcher metadata.
    pub fn set_enabled(
        &mut self,
        id: &Id,
        enabled: super::super::Enabled,
    ) -> Result<Quicklink, Error> {
        self.update(id, |row| row.enabled = enabled.is_on())
    }

    /// Save launcher metadata, trimming the alias and treating a blank alias as absent.
    pub fn set_bindings(&mut self, id: &Id, mut bindings: Bindings) -> Result<Quicklink, Error> {
        bindings.alias = bindings
            .alias
            .as_deref()
            .map(str::trim)
            .filter(|alias| !alias.is_empty())
            .map(str::to_owned);
        if bindings
            .alias
            .as_ref()
            .is_some_and(|alias| alias.contains('\0'))
        {
            return Err(Error::NullCharacter);
        }
        self.update(id, |row| row.bindings = bindings)
    }

    /// Copy the authored row under a unique name without its pin, bindings or usage history.
    pub fn duplicate(&mut self, id: &Id, now: i64) -> Result<Quicklink, Error> {
        self.transaction(|tx| {
            let mut row = row_by_id(tx, id)?;
            let base = format!("{} Copy", row.draft.name);
            let mut name = base.clone();
            for suffix in 2u64.. {
                if !name_taken(tx, &name, &row.id)? {
                    break;
                }
                name = format!("{base} {suffix}");
            }
            row.id = Id::new();
            row.created_at = now;
            row.draft.name = name;
            row.draft.pinned = false;
            row.pinned_at = None;
            row.bindings = Bindings::default();
            row.ranking = Ranking::default();
            insert(tx, &row)?;
            Ok(row)
        })
    }

    /// Remove the row and all metadata keyed to its identity in one write.
    pub fn delete(&mut self, id: &Id) -> Result<(), Error> {
        let removed = self
            .connection
            .execute("DELETE FROM quicklinks WHERE id = ?1", [id.as_str()])
            .map_err(storage)?;
        if removed == 0 {
            return Err(Error::Deleted);
        }
        Ok(())
    }

    /// Record a root activation before the opener is called.
    pub fn record_visit(&mut self, id: &Id, query: &str, now: i64) -> Result<Quicklink, Error> {
        self.update(id, |row| row.ranking.visit(now, query))
    }

    /// Export every saved row as readable v1 JSON, excluding launcher bindings and usage.
    pub fn export_json(&self) -> Result<Vec<u8>, Error> {
        archive::encode(&self.list()?)
    }

    /// Write a complete v1 export before atomically replacing the destination.
    ///
    /// # Errors
    /// Returns an error if the library cannot be exported or the file cannot be installed.
    pub fn export_to(&self, destination: &Path) -> Result<(), Error> {
        let bytes = self.export_json()?;
        let directory = destination
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let mut staged = tempfile::NamedTempFile::new_in(directory).map_err(Error::WriteArchive)?;
        staged.write_all(&bytes).map_err(Error::WriteArchive)?;
        match fs::symlink_metadata(destination) {
            Ok(metadata) if metadata.is_file() => staged
                .as_file()
                .set_permissions(metadata.permissions())
                .map_err(Error::WriteArchive)?,
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(Error::WriteArchive(error)),
        }
        staged.as_file().sync_all().map_err(Error::WriteArchive)?;
        staged
            .persist(destination)
            .map_err(|error| Error::WriteArchive(error.error))?;
        Ok(())
    }

    /// Append valid archive rows with fresh identities and distinguish duplicates from invalid rows.
    pub fn import_json(&mut self, json: &[u8], now: i64) -> Result<ImportReport, Error> {
        let (candidates, invalid) = archive::decode(json, now)?;
        let compare_names = self.compare_names;
        self.transaction(|tx| {
            let existing = ordered_rows(tx, compare_names)?;
            let mut names: HashSet<_> = existing.iter().map(|row| fold(&row.draft.name)).collect();
            let mut links: HashSet<_> = existing.into_iter().map(|row| row.draft.link).collect();
            let mut report = ImportReport {
                invalid,
                ..ImportReport::default()
            };
            for row in candidates {
                let name = fold(&row.draft.name);
                if names.contains(&name) || links.contains(&row.draft.link) {
                    report.duplicates += 1;
                    continue;
                }
                insert(tx, &row)?;
                names.insert(name);
                links.insert(row.draft.link);
                report.imported += 1;
            }
            Ok(report)
        })
    }

    fn update(&mut self, id: &Id, edit: impl FnOnce(&mut Quicklink)) -> Result<Quicklink, Error> {
        self.transaction(|tx| {
            let mut row = row_by_id(tx, id)?;
            edit(&mut row);
            if name_taken(tx, &row.draft.name, id)? {
                return Err(Error::DuplicateName);
            }
            let name = fold(&row.draft.name);
            tx.execute(
                "UPDATE quicklinks SET name = ?1, data = ?2 WHERE id = ?3",
                params![name, encode_row(&row)?, id.as_str()],
            )
            .map_err(storage)?;
            Ok(row)
        })
    }

    fn transaction<T>(
        &mut self,
        operation: impl FnOnce(&Transaction<'_>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage)?;
        let result = operation(&tx)?;
        tx.commit().map_err(storage)?;
        Ok(result)
    }
}

fn storage(error: impl std::error::Error + Send + Sync + 'static) -> Error {
    Error::Storage(Box::new(error))
}

fn name_taken(connection: &Connection, name: &str, except: &Id) -> Result<bool, Error> {
    connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM quicklinks WHERE name = ?1 AND id != ?2)",
            params![fold(name), except.as_str()],
            |row| row.get(0),
        )
        .map_err(storage)
}

fn insert(connection: &Connection, row: &Quicklink) -> Result<(), Error> {
    if name_taken(connection, &row.draft.name, &row.id)? {
        return Err(Error::DuplicateName);
    }
    connection
        .execute(
            "INSERT INTO quicklinks (id, name, data) VALUES (?1, ?2, ?3)",
            params![row.id.as_str(), fold(&row.draft.name), encode_row(row)?],
        )
        .map_err(storage)?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct Stored<D, B, R> {
    draft: D,
    enabled: bool,
    created_at: i64,
    pinned_at: Option<i64>,
    bindings: B,
    ranking: R,
}

fn encode_row(row: &Quicklink) -> Result<String, Error> {
    serde_json::to_string(&Stored {
        draft: &row.draft,
        enabled: row.enabled,
        created_at: row.created_at,
        pinned_at: row.pinned_at,
        bindings: &row.bindings,
        ranking: &row.ranking,
    })
    .map_err(storage)
}

fn decode_row(id: String, data: &str) -> Result<Quicklink, Error> {
    let Stored {
        draft,
        enabled,
        created_at,
        pinned_at,
        bindings,
        ranking,
    } = serde_json::from_str(data).map_err(storage)?;
    Ok(Quicklink {
        id: Id(id),
        draft,
        enabled,
        created_at,
        pinned_at,
        bindings,
        ranking,
    })
}

fn row_by_id(connection: &Connection, id: &Id) -> Result<Quicklink, Error> {
    let data: String = connection
        .query_row(
            "SELECT data FROM quicklinks WHERE id = ?1",
            [id.as_str()],
            |row| row.get(0),
        )
        .optional()
        .map_err(storage)?
        .ok_or(Error::Deleted)?;
    decode_row(id.as_str().to_owned(), &data)
}

fn ordered_rows(
    connection: &Connection,
    compare_names: fn(&str, &str) -> Ordering,
) -> Result<Vec<Quicklink>, Error> {
    let mut stmt = connection
        .prepare("SELECT id, data FROM quicklinks")
        .map_err(storage)?;
    let mut rows = stmt.query([]).map_err(storage)?;
    let mut result = Vec::new();
    while let Some(row) = rows.next().map_err(storage)? {
        result.push(decode_row(
            row.get(0).map_err(storage)?,
            &row.get::<_, String>(1).map_err(storage)?,
        )?);
    }
    result.sort_by(|left, right| {
        let order = match (left.pinned_at, right.pinned_at) {
            (Some(left), Some(right)) => left.cmp(&right),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => compare_names(&left.draft.name, &right.draft.name),
        };
        order.then_with(|| left.id.cmp(&right.id))
    });
    Ok(result)
}
