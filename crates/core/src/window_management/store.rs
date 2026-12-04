// Ported to Rust on 2026-12-01 from Tinycast (AGPL-3.0-or-later).
// Tinycast/Features/WindowManagement/Model/CustomWindowSizeStore.swift @ 876b61dc64397444a8f1c45629530e5657552d3e

use std::collections::{HashMap, HashSet};
use std::path::Path;

use caseless::Caseless as _;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Serialize;
use serde_json::Value;
use unicase::UniCase;
use unicode_normalization::UnicodeNormalization as _;
use uuid::Uuid;

use super::{ActionId, BuiltIn, CustomSize, Settings, Shortcut, SizeDraft, SizeId};

/// A Settings row with the saved binding, if any.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Action {
    pub id: ActionId,
    pub title: String,
    pub shortcut: Option<Shortcut>,
}

/// An error reading or updating authored Window Management data.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("enter a name for the size")]
    EmptyName,
    #[error("names cannot contain null characters")]
    InvalidName,
    #[error("a custom size with this name already exists")]
    DuplicateName,
    #[error("this window action no longer exists")]
    UnknownAction,
    #[error("this shortcut cannot be recorded")]
    InvalidShortcut,
    #[error("the shortcut belongs to {owner}")]
    ShortcutConflict { owner: String },
    #[error("could not create the window management directory")]
    Directory(#[from] std::io::Error),
    #[error("could not read or write window management data")]
    Database(#[from] rusqlite::Error),
    #[error("could not decode or encode the window management backup")]
    Backup(#[from] serde_json::Error),
}

/// Persistent settings, custom sizes and shortcuts in one SQLite database.
#[derive(Debug)]
pub struct WindowStore {
    pub(crate) db: Connection,
}

impl WindowStore {
    /// Opens or creates the Window Management database inside the supplied directory.
    pub fn open(directory: &Path) -> Result<Self, StoreError> {
        std::fs::create_dir_all(directory)?;
        Self::from_connection(Connection::open(
            directory.join("window-management.sqlite3"),
        )?)
    }

    /// Starts with the default settings and an empty in-memory library.
    pub fn in_memory() -> Result<Self, StoreError> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    fn from_connection(db: Connection) -> Result<Self, StoreError> {
        crate::cache::limit_page_cache(&db, crate::cache::SMALL_STORE_KIB)?;
        db.execute_batch(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS settings (
                 id INTEGER PRIMARY KEY CHECK (id = 1),
                 record TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS sizes (
                 id TEXT PRIMARY KEY NOT NULL,
                 record TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS shortcuts (
                 action TEXT PRIMARY KEY NOT NULL,
                 binding TEXT NOT NULL UNIQUE
             );
             COMMIT;",
        )?;
        Ok(Self { db })
    }

    /// Returns the current enable flag and gap, using defaults for a new store.
    pub fn settings(&self) -> Result<Settings, StoreError> {
        let record: Option<String> = self
            .db
            .query_row("SELECT record FROM settings WHERE id = 1", [], |row| {
                row.get(0)
            })
            .optional()?;
        let settings: Settings = record
            .and_then(|record| serde_json::from_str(&record).ok())
            .unwrap_or_default();
        Ok(settings.with_gap(i32::from(settings.gap)))
    }

    /// Updates the feature preferences while preserving sizes and bindings.
    pub fn set_settings(&self, settings: Settings) -> Result<(), StoreError> {
        let settings = settings.with_gap(i32::from(settings.gap));
        self.db.execute(
            "INSERT INTO settings (id, record) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET record = excluded.record",
            [serde_json::to_string(&settings)?],
        )?;
        Ok(())
    }

    /// Lists the saved sizes by case-insensitive name, with UUIDs breaking ties.
    pub fn custom_sizes(&self) -> Result<Vec<CustomSize>, StoreError> {
        let mut query = self
            .db
            .prepare("SELECT id, record FROM sizes ORDER BY id")?;
        let rows = query.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut sizes = Vec::new();
        for row in rows {
            let (id, record) = row?;
            if let Some(size) = decode_size(&id, &record) {
                sizes.push(size);
            }
        }
        let mut sizes = clean_library(sizes);
        sizes.sort_by(|left, right| {
            UniCase::new(left.draft.name.as_str())
                .cmp(&UniCase::new(right.draft.name.as_str()))
                .then(left.id.cmp(&right.id))
        });
        Ok(sizes)
    }

    /// Looks up a saved size by the same ID used for shortcuts and links.
    pub fn custom_size(&self, id: SizeId) -> Result<Option<CustomSize>, StoreError> {
        let id = id.to_string();
        let data: Option<String> = self
            .db
            .query_row("SELECT record FROM sizes WHERE id = ?1", [&id], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(data.and_then(|data| decode_size(&id, &data)))
    }

    /// Creates a size with a new UUID after trimming and validating its name.
    pub fn create_size(&mut self, draft: SizeDraft) -> Result<SizeId, StoreError> {
        let id = SizeId(Uuid::new_v4());
        self.edit_size(id, draft)?;
        Ok(id)
    }

    /// Saves an edited draft under its original UUID, recreating a deleted record if needed.
    pub fn edit_size(&mut self, id: SizeId, draft: SizeDraft) -> Result<(), StoreError> {
        let draft = draft.cleaned()?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut query = tx.prepare("SELECT id, record FROM sizes WHERE id <> ?1")?;
            let rows = query.query_map([id.to_string()], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            let name = name_key(&draft.name);
            for row in rows {
                let (other_id, record) = row?;
                if decode_size(&other_id, &record)
                    .is_some_and(|size| name_key(&size.draft.name) == name)
                {
                    return Err(StoreError::DuplicateName);
                }
            }
        }
        tx.execute(
            "INSERT INTO sizes (id, record) VALUES (?1, ?2)
             ON CONFLICT(id) DO UPDATE SET record = excluded.record",
            params![id.to_string(), serde_json::to_string(&draft)?],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Deletes the size and its binding atomically, returning the ID for shared reference cleanup.
    pub fn delete_size(&mut self, id: SizeId) -> Result<Option<ActionId>, StoreError> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let deleted = tx.execute("DELETE FROM sizes WHERE id = ?1", [id.to_string()])?;
        let action = ActionId::Custom(id);
        tx.execute(
            "DELETE FROM shortcuts WHERE action = ?1",
            [action.to_string()],
        )?;
        tx.commit()?;
        Ok((deleted != 0).then_some(action))
    }

    /// Lists the built-ins in Settings order, followed by custom sizes.
    pub fn actions(&self) -> Result<Vec<Action>, StoreError> {
        let shortcuts = self.shortcuts()?;
        let mut actions = Vec::from(BuiltIn::ALL.map(|command| {
            let id = ActionId::BuiltIn(command);
            Action {
                id,
                title: command.title().to_owned(),
                shortcut: shortcuts.get(&id).copied(),
            }
        }));
        actions.extend(self.custom_sizes()?.into_iter().map(|size| {
            let id = ActionId::Custom(size.id);
            Action {
                id,
                title: size.draft.name,
                shortcut: shortcuts.get(&id).copied(),
            }
        }));
        Ok(actions)
    }

    /// Searches Settings rows by title, with an exact title match before partial matches.
    pub fn search(&self, query: &str) -> Result<Vec<Action>, StoreError> {
        let query = UniCase::new(query.trim()).to_folded_case();
        let mut actions = self.actions()?;
        actions.retain(|action| {
            UniCase::new(action.title.as_str())
                .to_folded_case()
                .contains(&query)
        });
        actions.sort_by_key(|action| UniCase::new(action.title.as_str()).to_folded_case() != query);
        Ok(actions)
    }

    /// Returns the bindings the app should currently register.
    pub fn active_shortcuts(&self) -> Result<Vec<(ActionId, Shortcut)>, StoreError> {
        if !self.settings()?.enabled {
            return Ok(Vec::new());
        }
        Ok(self
            .actions()?
            .into_iter()
            .filter_map(|row| row.shortcut.map(|key| (row.id, key)))
            .collect())
    }

    /// Replaces or clears one binding while preserving the previous binding on conflict.
    pub fn set_shortcut(
        &mut self,
        action: ActionId,
        binding: Option<Shortcut>,
        other_bindings: &[(Shortcut, &str)],
    ) -> Result<(), StoreError> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let ActionId::Custom(id) = action {
            let id = id.to_string();
            let row: Option<String> = tx
                .query_row("SELECT record FROM sizes WHERE id = ?1", [&id], |row| {
                    row.get(0)
                })
                .optional()?;
            if row.and_then(|record| decode_size(&id, &record)).is_none() {
                return Err(StoreError::UnknownAction);
            }
        }
        let action = action.to_string();
        if let Some(binding) = binding {
            if !binding.is_valid() {
                return Err(StoreError::InvalidShortcut);
            }
            if let Some((_, owner)) = other_bindings.iter().find(|(other, _)| *other == binding) {
                return Err(StoreError::ShortcutConflict {
                    owner: (*owner).to_owned(),
                });
            }
            let binding = serde_json::to_string(&binding)?;
            let previous: Option<String> = tx
                .query_row(
                    "SELECT action FROM shortcuts WHERE binding = ?1 AND action <> ?2",
                    params![binding, action],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(owner) = previous {
                return Err(StoreError::ShortcutConflict { owner });
            }
            tx.execute(
                "INSERT INTO shortcuts (action, binding) VALUES (?1, ?2)
                 ON CONFLICT(action) DO UPDATE SET binding = excluded.binding",
                params![action, binding],
            )?;
        } else {
            tx.execute("DELETE FROM shortcuts WHERE action = ?1", [action])?;
        }
        tx.commit()?;
        Ok(())
    }

    fn shortcuts(&self) -> Result<HashMap<ActionId, Shortcut>, StoreError> {
        let mut query = self.db.prepare("SELECT action, binding FROM shortcuts")?;
        let rows = query.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut shortcuts = HashMap::new();
        for row in rows {
            let (id, binding) = row?;
            if let (Some(id), Ok(binding)) = (
                ActionId::from_entry_id(&id),
                serde_json::from_str::<Shortcut>(&binding),
            ) && binding.is_valid()
            {
                shortcuts.insert(id, binding);
            }
        }
        Ok(shortcuts)
    }

    pub(crate) fn read_backup(db: Connection) -> Result<String, StoreError> {
        let mut tables = 0;
        db.pragma_query(None, "table_list", |row| {
            let schema: String = row.get(0)?;
            let name: String = row.get(1)?;
            let kind: String = row.get(2)?;
            if schema == "main"
                && kind == "table"
                && matches!(name.as_str(), "settings" | "sizes" | "shortcuts")
            {
                tables += 1;
            }
            Ok(())
        })?;
        if tables != 3 {
            return Err(rusqlite::Error::InvalidQuery.into());
        }
        Self { db }.export_backup()
    }

    /// Serializes authored preferences, sizes and bindings for backup or a settings mirror.
    pub fn export_backup(&self) -> Result<String, StoreError> {
        #[derive(Serialize)]
        struct Backup {
            settings: Settings,
            sizes: Vec<CustomSize>,
            shortcuts: Vec<(String, Shortcut)>,
        }
        let backup = Backup {
            settings: self.settings()?,
            sizes: self.custom_sizes()?,
            shortcuts: self
                .actions()?
                .into_iter()
                .filter_map(|row| row.shortcut.map(|shortcut| (row.id.to_string(), shortcut)))
                .collect(),
        };
        Ok(serde_json::to_string_pretty(&backup)?)
    }

    /// Replaces authored data atomically, cleaning entries and skipping invalid or duplicate rows.
    pub fn import_backup(&mut self, json: &str) -> Result<(), StoreError> {
        #[derive(serde::Deserialize)]
        struct Backup {
            #[serde(default)]
            settings: Settings,
            #[serde(default)]
            sizes: Value,
            #[serde(default)]
            shortcuts: Vec<Value>,
        }
        let backup: Backup = serde_json::from_str(json)?;
        let sizes = clean_library(
            backup
                .sizes
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|value| serde_json::from_value::<CustomSize>(value.clone()).ok()),
        );
        let known: HashSet<_> = sizes.iter().map(|size| size.id).collect();
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch("DELETE FROM settings; DELETE FROM sizes; DELETE FROM shortcuts;")?;
        let settings = backup.settings.with_gap(i32::from(backup.settings.gap));
        tx.execute(
            "INSERT INTO settings VALUES (1, ?1)",
            [serde_json::to_string(&settings)?],
        )?;
        for size in sizes {
            tx.execute(
                "INSERT INTO sizes VALUES (?1, ?2)",
                params![size.id.to_string(), serde_json::to_string(&size.draft)?],
            )?;
        }
        for value in backup.shortcuts {
            let Ok((id, shortcut)) = serde_json::from_value::<(String, Shortcut)>(value) else {
                continue;
            };
            let Some(action) = ActionId::from_entry_id(&id) else {
                continue;
            };
            if !shortcut.is_valid()
                || matches!(action, ActionId::Custom(id) if !known.contains(&id))
            {
                continue;
            }
            tx.execute(
                "INSERT OR IGNORE INTO shortcuts VALUES (?1, ?2)",
                params![action.to_string(), serde_json::to_string(&shortcut)?],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

fn decode_size(id: &str, record: &str) -> Option<CustomSize> {
    let draft: SizeDraft = serde_json::from_str(record).ok()?;
    Some(CustomSize {
        id: id.parse().ok()?,
        draft: draft.cleaned().ok()?,
    })
}

/// Case-insensitive and canonically equivalent names compare equal, as Swift strings do.
fn name_key(name: &str) -> String {
    name.chars().nfd().default_case_fold().nfd().collect()
}

fn clean_library(sizes: impl IntoIterator<Item = CustomSize>) -> Vec<CustomSize> {
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    let mut cleaned = Vec::new();
    for size in sizes {
        let Ok(draft) = size.draft.cleaned() else {
            continue;
        };
        let name = name_key(&draft.name);
        if ids.insert(size.id) && names.insert(name) {
            cleaned.push(CustomSize { draft, ..size });
        }
    }
    cleaned
}
