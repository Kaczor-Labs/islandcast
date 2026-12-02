// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/Clipboard/Model/ClipboardStore.swift.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension, Row, Transaction, params};
use tempfile::{Builder, TempDir};
use thiserror::Error;
use unicode_segmentation::UnicodeSegmentation;

use super::entry::valid_text;
use super::{
    Capture, Captured, Content, Copy, Entry, EntryId, Retention, Settings, Storage, TypeFilter,
};

mod ocr;
pub use ocr::OcrQueue;

pub(crate) const DATABASE: &str = "clipboard.sqlite3";
const SECRET_WAIT: Duration = Duration::from_millis(250);
const WRITE_WAIT: Duration = Duration::from_millis(30);
const WORKER_WAIT: Duration = Duration::from_secs(5);
const RESIDENT: i64 = 1_000;
const SEARCH_LIMIT: u16 = 200;

const SCHEMA: &str = "
    PRAGMA secure_delete = ON;
    CREATE TABLE IF NOT EXISTS items (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        kind INTEGER NOT NULL,
        value TEXT NOT NULL,
        copied_at INTEGER NOT NULL,
        source TEXT,
        pinned_at INTEGER
    );
    CREATE INDEX IF NOT EXISTS items_pinned ON items(pinned_at);
    CREATE INDEX IF NOT EXISTS items_copied ON items(copied_at);
    CREATE TABLE IF NOT EXISTS text_extractions (
        id INTEGER PRIMARY KEY REFERENCES items(id) ON UPDATE CASCADE ON DELETE CASCADE,
        value TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS deleted_images (name TEXT PRIMARY KEY);
    CREATE TRIGGER IF NOT EXISTS queue_deleted_image AFTER DELETE ON items WHEN old.kind = 2
        BEGIN INSERT OR IGNORE INTO deleted_images VALUES(old.value); END;
    CREATE TABLE IF NOT EXISTS preferences (id INTEGER PRIMARY KEY CHECK(id = 1), value TEXT);
    CREATE TABLE IF NOT EXISTS pending_secret_checkpoint (id INTEGER PRIMARY KEY CHECK(id = 1));
    CREATE TEMP TABLE resident (id INTEGER PRIMARY KEY);
";

const SEARCH_SCHEMA: &str = "
    CREATE VIRTUAL TABLE IF NOT EXISTS item_terms USING fts5(value, content='items', content_rowid='id', tokenize='trigram');
    INSERT INTO item_terms(item_terms, rank) VALUES('secure-delete', 1);
    CREATE TRIGGER IF NOT EXISTS index_new_item AFTER INSERT ON items WHEN new.kind != 2 BEGIN
        INSERT INTO item_terms(rowid, value) VALUES(new.id, new.value);
    END;
    CREATE TRIGGER IF NOT EXISTS unindex_old_item AFTER DELETE ON items WHEN old.kind != 2 BEGIN
        INSERT INTO item_terms(item_terms, rowid, value) VALUES('delete', old.id, old.value);
    END;
    CREATE TRIGGER IF NOT EXISTS reindex_item AFTER UPDATE OF id, value ON items WHEN old.kind != 2 BEGIN
        INSERT INTO item_terms(item_terms, rowid, value) VALUES('delete', old.id, old.value);
        INSERT INTO item_terms(rowid, value) VALUES(new.id, new.value);
    END;
    CREATE VIRTUAL TABLE IF NOT EXISTS extraction_terms
        USING fts5(value, content='text_extractions', content_rowid='id', tokenize='trigram');
    INSERT INTO extraction_terms(extraction_terms, rank) VALUES('secure-delete', 1);
    CREATE TRIGGER IF NOT EXISTS index_new_extraction AFTER INSERT ON text_extractions BEGIN
        INSERT INTO extraction_terms(rowid, value) VALUES(new.id, new.value);
    END;
    CREATE TRIGGER IF NOT EXISTS unindex_old_extraction AFTER DELETE ON text_extractions BEGIN
        INSERT INTO extraction_terms(extraction_terms, rowid, value) VALUES('delete', old.id, old.value);
    END;
    CREATE TRIGGER IF NOT EXISTS reindex_extraction AFTER UPDATE OF value ON text_extractions BEGIN
        INSERT INTO extraction_terms(extraction_terms, rowid, value) VALUES('delete', old.id, old.value);
        INSERT INTO extraction_terms(rowid, value) VALUES(new.id, new.value);
    END;

";

// Logical display order follows insertion/promotion even across equal wall-clock timestamps.
// The stable item ID is separate from row recency.
const ORDER_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS recency (
        rank INTEGER PRIMARY KEY AUTOINCREMENT,
        id INTEGER NOT NULL UNIQUE REFERENCES items(id) ON DELETE CASCADE
    );
    CREATE TRIGGER IF NOT EXISTS rank_item AFTER INSERT ON items BEGIN
        INSERT INTO recency(id) VALUES(new.id);
    END;
";
const COLUMNS: &str = "i.id, i.kind, i.value, i.copied_at, i.source, i.pinned_at";

/// How a history or preferences operation failed.
#[derive(Debug, Error)]
pub enum HistoryError {
    #[error("clipboard history is disabled")]
    Disabled,
    #[error("clipboard text must be at most {0} characters")]
    TooLong(usize),
    #[error("the path cannot be stored")]
    InvalidPath,
    #[error("could not read or update clipboard history")]
    Database(#[from] rusqlite::Error),
    #[error("could not access owned clipboard files")]
    Files(#[from] io::Error),
    #[error("could not enable text recognition for clipboard history")]
    Recognition,
    #[error("could not read or write clipboard settings")]
    Settings(#[from] serde_json::Error),
    #[error("could not remove a submitted secret from clipboard history")]
    SecretKept,
}

/// One history query in display order, with the landing row and first ten pins.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchResults {
    pub entries: Vec<Entry>,
    pub landing: Option<EntryId>,
}

impl SearchResults {
    /// Returns a visible pin by zero-based shortcut order.
    pub fn pin(&self, digit_index: usize) -> Option<&Entry> {
        (digit_index < 10).then_some(())?;
        self.entries
            .iter()
            .take_while(|entry| entry.pinned_at.is_some())
            .nth(digit_index)
    }
}

/// Clipboard preferences and the open history connection, owned by a single caller.
#[derive(Debug)]
pub struct History {
    base: PathBuf,
    settings: Settings,
    store: Option<Store>,
    capture: Capture,
    pub(super) defer_image: Option<fn(super::ImageCapture)>,
    /// False when the saved preferences could not be read: this session's changes stay in
    /// memory, so they never write defaults over them.
    saves: bool,
}

/// The clipboard's page cache in KiB: larger than the other stores' for its search index.
const PAGE_CACHE_KIB: u32 = 1_024;

#[derive(Debug)]
struct Store {
    db: Connection,
    images: PathBuf,
    session: Option<Arc<TempDir>>,
    indexed: bool,
    clearing: bool,
}

#[derive(Debug)]
enum WorkerConnection {
    Disk {
        path: PathBuf,
        images: PathBuf,
    },
    Session {
        db: Connection,
        directory: Arc<TempDir>,
    },
}

impl WorkerConnection {
    fn open(self, flags: OpenFlags) -> Result<Store, HistoryError> {
        let (db, images, session) = match self {
            Self::Disk { path, images } => {
                (Connection::open_with_flags(path, flags)?, images, None)
            }
            Self::Session { db, directory } => {
                let images = directory.path().join("images");
                (db, images, Some(directory))
            }
        };
        db.busy_timeout(WORKER_WAIT)?;
        Ok(Store {
            db,
            images,
            session,
            indexed: false,
            clearing: false,
        })
    }
}

/// A search that can open and query the History index on a background thread.
#[derive(Debug)]
pub struct IndexedSearch {
    connection: WorkerConnection,
    indexed: bool,
    resident_rank: i64,
    query: String,
    filter: TypeFilter,
}

impl IndexedSearch {
    /// Returns ordinary and recognized-text matches in display order.
    pub fn run(self) -> Result<SearchResults, HistoryError> {
        let mut store = self.connection.open(OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        store.indexed = self.indexed;
        store.db.execute_batch("BEGIN")?;
        store.search_at_rank(&self.query, self.filter, true, self.resident_rank)
    }
}

/// A background clear bounded to the entries that existed when it was requested.
#[derive(Debug)]
pub struct ClearHistory {
    connection: Option<WorkerConnection>,
    newest_id: i64,
}

impl ClearHistory {
    /// Deletes unpinned entries and their owned files in batches.
    pub fn run(self) -> Result<(), HistoryError> {
        let Some(connection) = self.connection else {
            return Ok(());
        };
        let store = connection.open(OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        store
            .db
            .execute_batch("PRAGMA secure_delete=ON; PRAGMA foreign_keys=ON;")?;
        loop {
            let removed = store.db.execute(
                "DELETE FROM items WHERE id IN (
                    SELECT id FROM items WHERE id <= ?1 AND pinned_at IS NULL ORDER BY id LIMIT 32
                )",
                [self.newest_id],
            )?;
            if removed == 0 {
                break;
            }
            std::thread::yield_now();
        }
        store.clean_deleted()
    }
}

/// Directory for writing owned image files without holding the History connection.
#[derive(Clone, Debug)]
pub struct ImageStager {
    images: PathBuf,
    _session: Option<Arc<TempDir>>,
}

impl ImageStager {
    /// Writes a complete image. Dropping it removes the uncommitted file.
    pub fn stage_image(&self, png: &[u8]) -> Result<StagedImage, HistoryError> {
        Ok(StagedImage {
            image: write_image(&self.images, png)?,
            _session: self._session.clone(),
        })
    }
}

/// A complete image that has yet to be adopted by History.
#[derive(Debug)]
pub struct StagedImage {
    image: tempfile::NamedTempFile,
    _session: Option<Arc<TempDir>>,
}

fn write_image(folder: &Path, png: &[u8]) -> io::Result<tempfile::NamedTempFile> {
    let mut image = Builder::new()
        .prefix("clip-")
        .suffix(".png")
        .tempfile_in(folder)?;
    image.write_all(png)?;
    Ok(image)
}

impl History {
    /// Reads the newest resident plain text for placeholders. Disabled history is empty.
    ///
    /// # Errors
    /// Returns an error if the active history cannot be read.
    pub fn recent_text_for_expansion(&self) -> Result<Vec<String>, HistoryError> {
        let Some(store) = &self.store else {
            return Ok(Vec::new());
        };
        let mut query = store.db.prepare(
            "SELECT value FROM resident JOIN items i USING(id) JOIN recency r USING(id)
             WHERE kind = 0 ORDER BY r.rank DESC LIMIT 20",
        )?;
        let rows = query.query_map([], |row| row.get::<_, String>(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Opens history and preferences in the caller's folder, falling back to session storage when needed.
    pub fn open(folder: &Path, now: i64) -> Result<Self, HistoryError> {
        let (store, settings) = match Store::open(folder) {
            Ok(store) => {
                let settings = store.load_settings()?;
                (store, settings)
            }
            // The saved preferences still decide whether this session records, and from
            // which apps. Unreadable, history stays off rather than record with defaults.
            Err(_) => match Store::saved_settings(folder) {
                Some(settings) => (Store::session()?, settings),
                None => {
                    return Ok(Self {
                        base: folder.to_owned(),
                        settings: Settings {
                            history_enabled: false,
                            ..Settings::default()
                        },
                        store: None,
                        capture: Capture::default(),
                        defer_image: None,
                        saves: false,
                    });
                }
            },
        };
        let mut history = Self {
            base: folder.to_owned(),
            settings,
            store: Some(store),
            capture: Capture::default(),
            defer_image: None,
            saves: true,
        };
        if history.settings.history_enabled {
            if let Some(store) = &mut history.store
                && store.load(history.settings.retention, now).is_err()
            {
                let mut session = Store::session()?;
                session.load(history.settings.retention, now)?;
                history.store = Some(session);
            }
        } else {
            history.store = None;
        }
        Ok(history)
    }

    /// Reports whether history is backed by disk, by this session, or closed.
    pub fn storage(&self) -> Storage {
        match &self.store {
            None if !self.saves => Storage::Unavailable,
            None => Storage::Disabled,
            Some(store) if store.session.is_some() => Storage::Session,
            Some(_) => Storage::Persistent,
        }
    }

    /// Reads saved clipboard preferences without opening the writable history store.
    ///
    /// Defaults apply when the database is absent. An unreadable database returns `None`.
    pub fn saved_settings(folder: &Path) -> Option<Settings> {
        Store::saved_settings(folder)
    }

    /// Borrows the current persisted settings.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Saves preferences, applies retention immediately, and closes or reopens history as needed.
    pub fn set_settings(&mut self, settings: Settings, now: i64) -> Result<(), HistoryError> {
        if !self.saves {
            self.settings = Settings {
                history_enabled: false,
                ..settings
            };
            return Ok(());
        }
        if settings.history_enabled {
            if let Some(store) = &mut self.store {
                if settings.index_text && !store.indexed {
                    return Err(HistoryError::Recognition);
                }
                if settings.retention != self.settings.retention {
                    store.prune(settings.retention, now)?;
                }
                store.save_settings(&settings)?;
            } else {
                let mut store = Store::open(&self.base).or_else(|_| Store::session())?;
                if settings.index_text && !store.indexed {
                    return Err(HistoryError::Recognition);
                }
                store.load(settings.retention, now)?;
                store.save_settings(&settings)?;
                self.store = Some(store);
            }
        } else {
            match &self.store {
                Some(store) => store.save_settings(&settings)?,
                None => Store::open(&self.base)?.save_settings(&settings)?,
            }
            self.capture.stop();
            self.store = None;
        }
        self.settings = settings;
        Ok(())
    }

    /// Routes images drained by clipboard commands through the application's capture worker.
    pub fn defer_command_images(&mut self, enqueue: fn(super::ImageCapture)) {
        self.defer_image = Some(enqueue);
    }

    /// Gives the session owner access to capture version and suspension bookkeeping.
    pub fn capture(&mut self) -> &mut Capture {
        &mut self.capture
    }

    /// Polls clipboard history, saving text and files and returning encoded image work separately.
    pub fn poll(
        &mut self,
        board: &mut impl super::Board,
        environment: &super::CaptureEnvironment,
        now: i64,
    ) -> Result<Option<super::ImageCapture>, HistoryError> {
        let Some(copy) = self.capture.poll(board, environment, &self.settings) else {
            return Ok(None);
        };
        match copy.content {
            Captured::Image { bytes, format } => Ok(Some(super::ImageCapture {
                bytes,
                format,
                source: copy.source,
                ticket: self.capture.image_ticket(),
                copied_at: now,
            })),
            _ => {
                self.create(copy, now)?;
                Ok(None)
            }
        }
    }

    /// Saves an encoded PNG after checking that its asynchronous capture ticket still belongs to this session.
    pub fn finish_image(
        &mut self,
        image: super::ImageCapture,
        png: Vec<u8>,
        now: i64,
    ) -> Result<Option<EntryId>, HistoryError> {
        if !self.capture.accepts_image(image.ticket) {
            return Ok(None);
        }
        let retention = self.settings.retention;
        let store = self.store_mut()?;
        let entry = store.insert_image(&png, image.source.as_deref(), image.copied_at)?;
        store.prune(retention, now)?;
        Ok(Some(entry))
    }

    /// Returns the image directory for the active capture session.
    pub fn image_stager(&self) -> Result<ImageStager, HistoryError> {
        let store = self.store_ref()?;
        Ok(ImageStager {
            images: store.images.clone(),
            _session: store.session.clone(),
        })
    }

    /// Registers a staged capture only while its capture session is still valid.
    pub fn commit_staged_image(
        &mut self,
        image: super::ImageCapture,
        staged: StagedImage,
        now: i64,
    ) -> Result<Option<EntryId>, HistoryError> {
        if !self.capture.accepts_image(image.ticket) {
            return Ok(None);
        }
        let retention = self.settings.retention;
        let store = self.store_mut()?;
        let entry = store.commit_image(staged.image, image.source.as_deref(), image.copied_at)?;
        store.prune(retention, now)?;
        Ok(Some(entry))
    }

    /// Creates a text, file batch, or PNG copy with a caller-provided Unix timestamp in milliseconds.
    pub fn create(&mut self, copy: Copy, now: i64) -> Result<Vec<EntryId>, HistoryError> {
        let retention = self.settings.retention;
        let store = self.store_mut()?;
        let ids = match copy.content {
            Captured::Text(text) => {
                if text.trim().is_empty() {
                    return Ok(Vec::new());
                }
                check_length(&text)?;
                store.insert_values(0, &[text.as_str()], copy.source.as_deref(), now)?
            }
            Captured::Files(files) => {
                let paths = files
                    .iter()
                    .filter(|file| file.is_absolute())
                    .filter_map(|file| file.to_str())
                    .take(32)
                    .collect::<Vec<_>>();
                store.insert_values(1, &paths, copy.source.as_deref(), now)?
            }
            Captured::Image {
                bytes,
                format: super::Format::Png,
            } => vec![store.insert_image(&bytes, copy.source.as_deref(), now)?],
            Captured::Image { .. } => return Ok(Vec::new()),
        };
        store.prune(retention, now)?;
        Ok(ids)
    }

    /// Lists the resident history with oldest pins first and the latest unpinned copies next.
    pub fn list(&self) -> Result<SearchResults, HistoryError> {
        self.search("", TypeFilter::All)
    }

    /// Searches ordinary content then optionally includes recognized text.
    pub fn search(&self, query: &str, filter: TypeFilter) -> Result<SearchResults, HistoryError> {
        self.store_ref()?
            .search(query, filter, self.settings.index_text)
    }

    /// Prepares an OCR-aware search when the query can match recognized text.
    pub fn indexed_search(
        &self,
        query: &str,
        filter: TypeFilter,
    ) -> Result<Option<IndexedSearch>, HistoryError> {
        if !self.settings.index_text || !searches_extractions(trim_query(query), filter) {
            return Ok(None);
        }
        let store = self.store_ref()?;
        Ok(Some(IndexedSearch {
            connection: store.worker()?,
            indexed: store.indexed,
            resident_rank: store.resident_rank()?,
            query: query.to_owned(),
            filter,
        }))
    }

    /// Returns ordinary matches first so a UI can start displaying results before OCR search.
    pub fn search_ordinary(
        &self,
        query: &str,
        filter: TypeFilter,
    ) -> Result<SearchResults, HistoryError> {
        self.store_ref()?.search(query, filter, false)
    }

    /// Returns every retained row for a backup, including rows outside the resident window.
    pub fn retained(&self) -> Result<Vec<Entry>, HistoryError> {
        Ok(self.store_ref()?.rows(
            &format!("SELECT {COLUMNS} FROM items i JOIN recency r USING(id) ORDER BY r.rank DESC"),
            [],
        )?)
    }

    /// Freezes the retained IDs in chronological order for sequential paste.
    pub fn newest_ids(&self) -> Result<Vec<EntryId>, HistoryError> {
        let store = self.store_ref()?;
        let mut statement = store
            .db
            .prepare("SELECT id FROM recency ORDER BY rank DESC")?;
        Ok(statement
            .query_map([], |row| row.get(0).map(EntryId))?
            .collect::<Result<_, _>>()?)
    }

    /// Looks up a retained row by stable ID, including one outside the resident window.
    pub fn entry(&self, id: EntryId) -> Result<Option<Entry>, HistoryError> {
        Ok(self.store_ref()?.entry(id)?)
    }

    /// Applies a nonempty edit to a text row, keeping source, pin and ID.
    pub fn edit(&mut self, id: EntryId, text: &str) -> Result<Option<Entry>, HistoryError> {
        if text.is_empty() {
            return Ok(None);
        }
        check_length(text)?;
        let store = self.store_mut()?;
        let changed = store.db.execute(
            "UPDATE items SET value = ?1 WHERE id = ?2 AND kind = 0",
            params![text, id.0],
        )?;
        if changed == 0 {
            Ok(None)
        } else {
            Ok(store.entry(id)?)
        }
    }

    /// Toggles a pin, appending to pin order or returning the entry to newest history.
    pub fn toggle_pin(&mut self, id: EntryId, now: i64) -> Result<Option<Entry>, HistoryError> {
        let store = self.store_mut()?;
        let Some(entry) = store.entry(id)? else {
            return Ok(None);
        };
        if entry.pinned_at.is_some() {
            store.bump(id, now)?;
        } else {
            let latest: Option<i64> =
                store
                    .db
                    .query_row("SELECT max(pinned_at) FROM items", [], |row| row.get(0))?;
            let pin_time = latest.map_or(now, |time| now.max(time.saturating_add(1)));
            let transaction = store.db.transaction()?;
            transaction.execute(
                "UPDATE items SET pinned_at = ?1 WHERE id = ?2",
                params![pin_time, id.0],
            )?;
            transaction.execute("INSERT OR IGNORE INTO resident VALUES(?1)", [id.0])?;
            transaction.commit()?;
        }
        Ok(store.entry(id)?)
    }

    /// Promotes an unpinned row after a successful reuse, unless it is already newest.
    pub fn promote(&mut self, id: EntryId, now: i64) -> Result<(), HistoryError> {
        let store = self.store_mut()?;
        let entry = store.entry(id)?;
        if entry.is_some_and(|entry| entry.pinned_at.is_none())
            && store.newest()?.map(|entry| entry.id) != Some(id)
        {
            store.bump(id, now)?;
        }
        Ok(())
    }

    /// Deletes one row, including a pin, and schedules removal of its owned files.
    pub fn delete(&mut self, id: EntryId) -> Result<(), HistoryError> {
        let store = self.store_mut()?;
        store
            .db
            .execute("DELETE FROM items WHERE id = ?1", [id.0])?;
        store.clean_deleted()?;
        Ok(())
    }

    /// Clears all unpinned rows, including those outside the resident window.
    pub fn clear(&mut self) -> Result<(), HistoryError> {
        self.capture.invalidate_images();
        self.store_ref()?.clear_unpinned()
    }

    /// Clears unpinned history from Settings, even while capture is off.
    pub fn clear_all(&mut self) -> Result<(), HistoryError> {
        self.capture.invalidate_images();
        let closed_store;
        let store = match &self.store {
            Some(store) => store,
            None => {
                closed_store = Store::open(&self.base)?;
                &closed_store
            }
        };
        store.clear_unpinned()
    }

    /// Invalidates pending captures and prepares a clear that can run off the main thread.
    pub fn prepare_clear(&mut self) -> Result<ClearHistory, HistoryError> {
        self.capture.invalidate_images();
        let path = self.base.join(DATABASE);
        let (connection, newest_id) = if let Some(store) = &mut self.store {
            let job = (Some(store.worker()?), newest_id(&store.db)?);
            store.clearing = true;
            job
        } else if path.try_exists()? {
            let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            db.busy_timeout(WRITE_WAIT)?;
            (
                Some(WorkerConnection::Disk {
                    path,
                    images: self.base.join("images"),
                }),
                newest_id(&db)?,
            )
        } else {
            (None, 0)
        };
        Ok(ClearHistory {
            connection,
            newest_id,
        })
    }

    /// Reclaims resident entries and files left after a background clear.
    pub fn finish_clear(&mut self) -> Result<(), HistoryError> {
        if let Some(store) = &mut self.store {
            store.clearing = false;
            store.clean_resident()?;
            store.clean_deleted()?;
        }
        Ok(())
    }

    /// Opens a secret prompt, suspending capture and invalidating queued image captures.
    pub fn begin_secret_prompt(&mut self) {
        self.capture.open_secret_prompt();
    }

    /// Resumes capture at the current clipboard version and purges a submitted secret, if any.
    pub fn end_secret_prompt(
        &mut self,
        board: &impl super::Board,
        submitted: Option<&str>,
    ) -> Result<bool, HistoryError> {
        self.capture.close_secret_prompt(board);
        submitted.map_or(Ok(true), |secret| self.purge_secret(secret))
    }

    /// Deletes binary-exact submitted secret matches and tries to truncate the WAL.
    pub fn purge_secret(&mut self, secret: &str) -> Result<bool, HistoryError> {
        let mut opened;
        let store = match &mut self.store {
            Some(store) => store,
            None => {
                opened = Store::open(&self.base)?;
                &mut opened
            }
        };
        let base = secret
            .strip_suffix("\r\n")
            .or_else(|| secret.strip_suffix(['\n', '\r']))
            .unwrap_or(secret);
        // A busy store gets a short wait while the secret is still in hand; it is not kept.
        store.db.busy_timeout(SECRET_WAIT)?;
        let purged = (|| {
            let transaction = store.db.transaction()?;
            let deleted = transaction.execute(
                "DELETE FROM items WHERE kind != 2 AND value COLLATE BINARY IN (?1, ?2, ?3, ?4)",
                params![
                    base,
                    format!("{base}\n"),
                    format!("{base}\r"),
                    format!("{base}\r\n")
                ],
            )?;
            if deleted != 0 {
                transaction.execute(
                    "INSERT OR IGNORE INTO pending_secret_checkpoint VALUES(1)",
                    [],
                )?;
            }
            transaction.commit()
        })();
        store.db.busy_timeout(WRITE_WAIT)?;
        purged.map_err(|_| HistoryError::SecretKept)?;
        store.clean_deleted()?;
        store.checkpoint_secret()
    }

    /// Retries a pending WAL truncate without waiting for a reader lock.
    pub fn retry_secret_checkpoint(&self) -> Result<bool, HistoryError> {
        match &self.store {
            Some(store) => store.checkpoint_secret(),
            None => Store::open(&self.base)?.checkpoint_secret(),
        }
    }

    /// Returns the private directory for regenerable thumbnails of owned images.
    pub fn thumbnails(&self) -> Result<PathBuf, HistoryError> {
        Ok(self.store_ref()?.images.join(".thumbnails"))
    }

    /// Locates a cached preview and returns its target pixel edge for a renderer.
    pub fn thumbnail(
        &self,
        id: EntryId,
        max_side: u32,
    ) -> Result<Option<(PathBuf, u32)>, HistoryError> {
        let Some(Content::Image(path)) = self.entry(id)?.map(|entry| entry.content) else {
            return Ok(None);
        };
        let Some(edge) = [256, 1_080].into_iter().find(|edge| *edge >= max_side) else {
            return Ok(None);
        };
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(HistoryError::InvalidPath)?;
        let cache = self.thumbnails()?.join(format!("{name}-{edge}.png"));
        Ok(Some((cache, edge)))
    }

    /// Commits a worker thumbnail only while its original image still belongs to history.
    pub fn save_thumbnail(
        &self,
        id: EntryId,
        max_side: u32,
        png: &[u8],
    ) -> Result<(), HistoryError> {
        if let Some((path, _)) = self.thumbnail(id, max_side)? {
            let folder = self.thumbnails()?;
            let mut image = tempfile::NamedTempFile::new_in(&folder)?;
            image.write_all(png)?;
            image.persist(path).map_err(|error| error.error)?;
        }
        Ok(())
    }

    /// Gives the pages SQLite no longer needs back to the system.
    pub fn shrink_memory(&self) {
        if let Some(store) = &self.store {
            let _ = store.db.execute_batch("PRAGMA shrink_memory");
        }
    }

    #[cfg(test)]
    pub(crate) fn connection(&self) -> Option<&Connection> {
        self.store.as_ref().map(|store| &store.db)
    }

    /// Publishes a thumbnail only while the original still belongs to History.
    pub fn commit_staged_thumbnail(
        &self,
        id: EntryId,
        max_side: u32,
        staged: StagedImage,
    ) -> Result<(), HistoryError> {
        if let Some((path, _)) = self.thumbnail(id, max_side)?
            && staged.image.path().parent() == Some(self.store_ref()?.images.as_path())
        {
            staged.image.persist(path).map_err(|error| error.error)?;
        }
        Ok(())
    }

    fn store_ref(&self) -> Result<&Store, HistoryError> {
        self.store.as_ref().ok_or(HistoryError::Disabled)
    }

    fn store_mut(&mut self) -> Result<&mut Store, HistoryError> {
        self.store.as_mut().ok_or(HistoryError::Disabled)
    }
}

fn newest_id(db: &Connection) -> rusqlite::Result<i64> {
    db.query_row("SELECT COALESCE(max(id), 0) FROM items", [], |row| {
        row.get(0)
    })
}

fn check_length(text: &str) -> Result<(), HistoryError> {
    if valid_text(text) {
        Ok(())
    } else {
        Err(HistoryError::TooLong(super::MAX_TEXT_LENGTH))
    }
}

fn read_settings(db: &Connection) -> Result<Settings, HistoryError> {
    let stored: Option<String> = db
        .query_row("SELECT value FROM preferences WHERE id=1", [], |row| {
            row.get(0)
        })
        .optional()?;
    Ok(stored
        .map(|value| serde_json::from_str(&value))
        .transpose()?
        .unwrap_or_default())
}

impl Store {
    fn open(base: &Path) -> Result<Self, HistoryError> {
        let mut directories = fs::DirBuilder::new();
        directories.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            directories.mode(0o700);
        }
        directories.create(base)?;
        let base = base.canonicalize()?;
        let images = base.join("images");
        fs::create_dir_all(images.join(".thumbnails"))?;
        let path = base.join(DATABASE);
        create_private_database(&path)?;
        match Self::initialize(Connection::open(&path)?, images.clone(), None) {
            Err(HistoryError::Database(rusqlite::Error::SqliteFailure(error, _)))
                if matches!(
                    error.code,
                    ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase
                ) =>
            {
                // Unreadable preferences keep the file: a rebuild would record with defaults.
                let saved = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .map_err(HistoryError::from)
                    .and_then(|db| read_settings(&db))?;
                fs::remove_file(&path)?;
                for name in [
                    "clipboard.sqlite3-wal",
                    "clipboard.sqlite3-shm",
                    "clipboard.sqlite3-journal",
                ] {
                    remove_if_present(&base.join(name))?;
                }
                create_private_database(&path)?;
                let store = Self::initialize(Connection::open(path)?, images, None)?;
                store.save_settings(&saved)?;
                Ok(store)
            }
            result => result,
        }
    }

    fn session() -> Result<Self, HistoryError> {
        let temp = Arc::new(tempfile::tempdir()?);
        let images = temp.path().join("images");
        fs::create_dir_all(images.join(".thumbnails"))?;
        Self::initialize(Self::session_connection(&temp)?, images, Some(temp))
    }

    fn session_connection(directory: &TempDir) -> Result<Connection, HistoryError> {
        let name = directory
            .path()
            .file_name()
            .ok_or(HistoryError::InvalidPath)?;
        let uri = format!(
            "file:/islandcast-clipboard-{}?vfs=memdb",
            name.to_string_lossy()
        );
        Ok(Connection::open(uri)?)
    }

    fn worker(&self) -> Result<WorkerConnection, HistoryError> {
        Ok(if let Some(directory) = &self.session {
            WorkerConnection::Session {
                db: Self::session_connection(directory)?,
                directory: Arc::clone(directory),
            }
        } else {
            WorkerConnection::Disk {
                path: self.images.with_file_name(DATABASE),
                images: self.images.clone(),
            }
        })
    }

    fn initialize(
        mut db: Connection,
        images: PathBuf,
        session: Option<Arc<TempDir>>,
    ) -> Result<Self, HistoryError> {
        db.busy_timeout(WRITE_WAIT)?;
        crate::cache::limit_page_cache(&db, PAGE_CACHE_KIB)?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
        db.execute_batch(SCHEMA)?;
        db.execute_batch(ORDER_SCHEMA)?;
        let transaction = db.transaction()?;
        let indexed = transaction.execute_batch(SEARCH_SCHEMA).is_ok();
        if indexed {
            transaction.commit()?;
        } else {
            transaction.rollback()?;
        }
        let store = Self {
            db,
            images,
            session,
            indexed,
            clearing: false,
        };
        store.clean_deleted()?;
        store.checkpoint_secret()?;
        Ok(store)
    }

    fn load(&mut self, retention: Retention, now: i64) -> Result<(), HistoryError> {
        self.prune(retention, now)?;
        self.sweep_thumbnails()?;
        self.db.execute(
            "INSERT INTO resident SELECT id FROM items WHERE pinned_at IS NOT NULL
             UNION ALL SELECT id FROM
             (SELECT i.id FROM items i JOIN recency r USING(id) WHERE pinned_at IS NULL ORDER BY r.rank DESC LIMIT ?1)",
            [RESIDENT],
        )?;
        Ok(())
    }

    fn load_settings(&self) -> Result<Settings, HistoryError> {
        read_settings(&self.db)
    }

    /// Reads the saved preferences without writing, for a store that cannot open. Defaults
    /// when nothing was ever saved; `None` when a saved database cannot be read.
    fn saved_settings(base: &Path) -> Option<Settings> {
        let path = base.join(DATABASE);
        match fs::metadata(&path) {
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                return Some(Settings::default());
            }
            Err(_) => return None,
            Ok(_) => {}
        }
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
        db.busy_timeout(std::time::Duration::from_millis(500))
            .ok()?;
        read_settings(&db).ok()
    }

    fn save_settings(&self, settings: &Settings) -> Result<(), HistoryError> {
        self.db.execute(
            "INSERT OR REPLACE INTO preferences VALUES(1, ?1)",
            [serde_json::to_string(settings)?],
        )?;
        Ok(())
    }

    fn insert_values(
        &mut self,
        kind: i64,
        values: &[&str],
        source: Option<&str>,
        now: i64,
    ) -> Result<Vec<EntryId>, HistoryError> {
        if let [value] = values
            && let Some(entry) = self.newest()?
        {
            let duplicate = match entry.content {
                Content::Text(text) if kind == 0 => text == *value,
                Content::File(path) if kind == 1 => path.as_os_str() == *value,
                _ => false,
            };
            if duplicate {
                return Ok(Vec::new());
            }
        }
        let transaction = self.db.transaction()?;
        let mut ids = Vec::with_capacity(values.len());
        for value in values.iter().rev() {
            ids.push(insert(&transaction, kind, value, source, now)?);
            trim(&transaction)?;
        }
        ids.reverse();
        transaction.commit()?;
        Ok(ids)
    }

    fn insert_image(
        &mut self,
        bytes: &[u8],
        source: Option<&str>,
        now: i64,
    ) -> Result<EntryId, HistoryError> {
        self.commit_image(write_image(&self.images, bytes)?, source, now)
    }

    fn commit_image(
        &mut self,
        image: tempfile::NamedTempFile,
        source: Option<&str>,
        now: i64,
    ) -> Result<EntryId, HistoryError> {
        let path = image.path().to_owned();
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or(HistoryError::InvalidPath)?;
        let transaction = self.db.transaction()?;
        let id = insert(&transaction, 2, name, source, now)?;
        trim(&transaction)?;
        let (_file, _path) = image.keep().map_err(|error| error.error)?;
        if let Err(error) = transaction.commit() {
            let _ = remove_if_present(&path);
            return Err(error.into());
        }
        Ok(id)
    }

    fn newest(&self) -> rusqlite::Result<Option<Entry>> {
        let mut rows = self.rows(&format!(
            "SELECT {COLUMNS} FROM resident JOIN items i USING(id) JOIN recency r USING(id) ORDER BY r.rank DESC LIMIT 1"
        ), [])?;
        Ok(rows.pop())
    }

    fn entry(&self, id: EntryId) -> rusqlite::Result<Option<Entry>> {
        self.db
            .query_row(
                &format!("SELECT {COLUMNS} FROM items i WHERE id = ?1"),
                [id.0],
                |row| read_entry(row, &self.images),
            )
            .optional()
    }

    fn bump(&mut self, id: EntryId, now: i64) -> Result<(), HistoryError> {
        let transaction = self.db.transaction()?;
        transaction.execute("INSERT OR REPLACE INTO recency(id) VALUES(?1)", [id.0])?;
        transaction.execute(
            "UPDATE items SET copied_at = ?1, pinned_at = NULL WHERE id = ?2",
            params![now, id.0],
        )?;
        transaction.execute("INSERT OR IGNORE INTO resident VALUES(?1)", [id.0])?;
        trim(&transaction)?;
        transaction.commit()?;
        Ok(())
    }

    fn clear_unpinned(&self) -> Result<(), HistoryError> {
        self.db
            .execute("DELETE FROM items WHERE pinned_at IS NULL", [])?;
        self.clean_resident()?;
        self.clean_deleted()
    }

    fn prune(&self, retention: Retention, now: i64) -> Result<(), HistoryError> {
        if let Some(cutoff) = retention.cutoff(now) {
            self.db.execute(
                "DELETE FROM items WHERE pinned_at IS NULL AND copied_at < ?1",
                [cutoff],
            )?;
        }
        self.clean_resident()?;
        self.clean_deleted()?;
        Ok(())
    }

    fn clean_resident(&self) -> rusqlite::Result<()> {
        self.db.execute(
            "DELETE FROM resident WHERE id NOT IN (SELECT id FROM items)",
            [],
        )?;
        Ok(())
    }

    fn clean_deleted(&self) -> Result<(), HistoryError> {
        if self.clearing {
            return Ok(());
        }
        let mut stmt = self.db.prepare("SELECT name FROM deleted_images")?;
        let names = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        for name in names {
            if valid_image_name(&name) {
                remove_if_present(&self.images.join(&name))?;
                for edge in [256, 1_080] {
                    remove_if_present(
                        &self
                            .images
                            .join(".thumbnails")
                            .join(format!("{name}-{edge}.png")),
                    )?;
                }
            }
            self.db
                .execute("DELETE FROM deleted_images WHERE name = ?1", [&name])?;
        }
        Ok(())
    }

    fn sweep_thumbnails(&self) -> Result<(), HistoryError> {
        for file in fs::read_dir(self.images.join(".thumbnails"))? {
            let file = file?;
            let name = file.file_name();
            if let Some((blob, "256.png" | "1080.png")) =
                name.to_str().and_then(|name| name.rsplit_once('-'))
                && valid_image_name(blob)
                && !self.images.join(blob).exists()
            {
                remove_if_present(&file.path())?;
            }
        }
        Ok(())
    }

    fn checkpoint_secret(&self) -> Result<bool, HistoryError> {
        let pending = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM pending_secret_checkpoint)",
            [],
            |row| row.get::<_, bool>(0),
        )?;
        if !pending {
            return Ok(true);
        }
        let status: i32 = self
            .db
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
        if status != 0 {
            return Ok(false);
        }
        self.db
            .execute("DELETE FROM pending_secret_checkpoint", [])?;
        Ok(true)
    }

    fn rows(&self, sql: &str, args: impl rusqlite::Params) -> rusqlite::Result<Vec<Entry>> {
        let mut statement = self.db.prepare(sql)?;
        statement
            .query_map(args, |row| read_entry(row, &self.images))?
            .collect()
    }

    fn resident_rank(&self) -> rusqlite::Result<i64> {
        self.db.query_row(
            "SELECT COALESCE(min(r.rank), 9223372036854775807)
             FROM resident JOIN items i USING(id) JOIN recency r USING(id)
             WHERE i.pinned_at IS NULL",
            [],
            |row| row.get(0),
        )
    }

    fn search(
        &self,
        query: &str,
        filter: TypeFilter,
        index_text: bool,
    ) -> Result<SearchResults, HistoryError> {
        self.search_at_rank(query, filter, index_text, self.resident_rank()?)
    }

    fn search_at_rank(
        &self,
        query: &str,
        filter: TypeFilter,
        index_text: bool,
        resident_rank: i64,
    ) -> Result<SearchResults, HistoryError> {
        let query = trim_query(query);
        let is_short = query.graphemes(true).nth(2).is_none();
        let folded = query.to_lowercase();
        let matches = |entry: &Entry| {
            query.is_empty()
                || match &entry.content {
                    Content::Text(text) => text.to_lowercase().contains(&folded),
                    Content::File(path) => path.to_string_lossy().to_lowercase().contains(&folded),
                    Content::Image(_) => false,
                }
        };
        let matches_filter = |entry: &Entry| filter == TypeFilter::All || entry.kind() == filter;
        let mut pins = self.rows(
            &format!(
                "SELECT {COLUMNS} FROM items i WHERE pinned_at IS NOT NULL ORDER BY pinned_at, i.id"
            ),
            [],
        )?;
        pins.retain(matches);
        let indexed = self.indexed && !is_short;
        let phrase = format!("\"{}\"", query.replace('"', "\"\""));
        let disk_matches = indexed.then(|| {
            self.rows(
                &format!(
                    "SELECT {COLUMNS} FROM item_terms JOIN items i ON item_terms.rowid=i.id
                 JOIN recency r ON r.id=i.id WHERE item_terms MATCH ?1 AND i.pinned_at IS NULL
                 ORDER BY r.rank DESC LIMIT ?2"
                ),
                params![phrase, i64::from(SEARCH_LIMIT)],
            )
        });
        let mut recent: Vec<Entry> = match disk_matches {
            Some(Ok(entries)) => entries,
            _ => self
                .rows(
                    &format!(
                        "SELECT {COLUMNS} FROM items i JOIN recency r USING(id)
                 WHERE pinned_at IS NULL AND r.rank >= ?1 ORDER BY r.rank DESC"
                    ),
                    [resident_rank],
                )?
                .into_iter()
                .filter(matches)
                .collect(),
        };
        pins.retain(matches_filter);
        recent.retain(matches_filter);
        if index_text && searches_extractions(query, filter) {
            use std::collections::HashSet;
            let ids: HashSet<_> = pins.iter().chain(&recent).map(|entry| entry.id).collect();
            let budget = usize::from(SEARCH_LIMIT).saturating_sub(recent.len());
            let mut added = 0;
            let join = if indexed {
                "JOIN extraction_terms ON extraction_terms.rowid=i.id"
            } else {
                ""
            };
            let constraint = if indexed {
                "WHERE extraction_terms MATCH ?1"
            } else if is_short {
                "WHERE i.pinned_at IS NOT NULL OR r.rank >= ?1"
            } else {
                ""
            };
            let mut statement = self.db.prepare(&format!(
                "SELECT {COLUMNS}, t.value FROM text_extractions t JOIN items i USING(id)
                 JOIN recency r USING(id) {join} {constraint}
                 ORDER BY i.pinned_at IS NULL, i.pinned_at ASC, r.rank DESC"
            ))?;
            let mut rows = if indexed {
                statement.query([phrase])?
            } else if is_short {
                statement.query([resident_rank])?
            } else {
                statement.query([])?
            };
            while let Some(row) = rows.next()? {
                if added >= budget && row.get::<_, Option<i64>>(5)?.is_none() {
                    break;
                }
                if !indexed && !row.get::<_, String>(6)?.to_lowercase().contains(&folded) {
                    continue;
                }
                let entry = read_entry(row, &self.images)?;
                if !matches_filter(&entry) || ids.contains(&entry.id) {
                    continue;
                }
                if entry.pinned_at.is_some() {
                    pins.push(entry);
                } else if added < budget {
                    recent.push(entry);
                    added += 1;
                }
            }
            pins.sort_by_key(|entry| (entry.pinned_at, entry.id.0));
        }
        let landing = if query.is_empty() {
            recent.first().or_else(|| pins.first())
        } else {
            pins.first().or_else(|| recent.first())
        }
        .map(|entry| entry.id);
        pins.append(&mut recent);
        Ok(SearchResults {
            entries: pins,
            landing,
        })
    }
}

fn trim_query(query: &str) -> &str {
    query.trim_matches(|c: char| {
        c.is_whitespace() && !matches!(c, '\n' | '\r' | '\u{0085}' | '\u{2028}' | '\u{2029}')
    })
}

fn searches_extractions(query: &str, filter: TypeFilter) -> bool {
    !query.is_empty()
        && matches!(
            filter,
            TypeFilter::All | TypeFilter::File | TypeFilter::Image
        )
}

fn insert(
    transaction: &Transaction<'_>,
    kind: i64,
    value: &str,
    source: Option<&str>,
    now: i64,
) -> rusqlite::Result<EntryId> {
    transaction.execute(
        "INSERT INTO items(kind, value, copied_at, source) VALUES(?1, ?2, ?3, ?4)",
        params![kind, value, now, source],
    )?;
    let id = transaction.last_insert_rowid();
    transaction.execute("INSERT INTO resident VALUES(?1)", [id])?;
    Ok(EntryId(id))
}

fn trim(transaction: &Transaction<'_>) -> rusqlite::Result<()> {
    transaction.execute(
        "DELETE FROM resident WHERE id IN (SELECT i.id FROM resident JOIN items i USING(id)
         JOIN recency r USING(id) WHERE pinned_at IS NULL ORDER BY r.rank ASC
         LIMIT (SELECT count(*) > ?1 FROM resident JOIN items USING(id)))",
        [RESIDENT],
    )?;
    Ok(())
}

fn read_entry(row: &Row<'_>, images: &Path) -> rusqlite::Result<Entry> {
    let value: String = row.get(2)?;
    let content = match row.get::<_, i64>(1)? {
        0 => Content::Text(value),
        1 => Content::File(value.into()),
        2 if valid_image_name(&value) => Content::Image(images.join(value)),
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    Ok(Entry {
        id: EntryId(row.get(0)?),
        content,
        copied_at: row.get(3)?,
        source: row.get(4)?,
        pinned_at: row.get(5)?,
    })
}

fn valid_image_name(name: &str) -> bool {
    name.strip_prefix("clip-")
        .and_then(|value| value.strip_suffix(".png"))
        .is_some_and(|value| !value.is_empty() && value.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn create_private_database(path: &Path) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(path) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
