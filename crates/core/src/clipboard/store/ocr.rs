// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/Clipboard/Service/{ClipboardTextIndexer,ClipboardTextWorker,ClipboardTextExtractor}.swift.
// Tinycast/Features/Clipboard/UI/ClipboardCoordinator.swift.

use std::collections::HashMap;
use std::time::Duration;

use rusqlite::params;

use super::{COLUMNS, History, HistoryError};
use crate::clipboard::ocr::{OCR_TIMEOUT_MS, bounded_text};
use crate::clipboard::{EntryId, FileKind, OcrJob, OcrResult, OcrSource};

const BACKGROUND_INTERVAL: i64 = 250;
const IDLE_BEFORE_WORK: Duration = Duration::from_secs(2);
const RETRY_DELAY: i64 = 30_000;
const MAX_ATTEMPTS: u8 = 3;

#[derive(Debug)]
struct Pending {
    entry: EntryId,
    deadline: i64,
    capture_ticket: u64,
}

/// Schedules a single recognition job at a time using caller-provided idle time and clock.
#[derive(Debug, Default)]
pub struct OcrQueue {
    generation: u64,
    in_flight: Option<Pending>,
    retry: HashMap<EntryId, (u8, i64)>,
    earliest: Option<i64>,
    /// The history's change count when a scan last found nothing to read. Until it moves, the
    /// queue stays quiet, as the source's indexer sleeps until items change.
    quiet: Option<u64>,
}

impl OcrQueue {
    /// Invalidates the outstanding job when history or indexing closes.
    pub fn cancel(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.in_flight = None;
        self.earliest = None;
        self.quiet = None;
        self.retry.clear();
    }

    /// Whether recognition may still have something to read, so History's timer keeps ticking.
    pub fn has_work(&self, history: &History) -> bool {
        if !history.settings.index_text
            || !history.settings.history_enabled
            || history.capture.secret_prompt_is_open()
        {
            return false;
        }
        if self.in_flight.is_some() {
            return true;
        }
        history
            .store_ref()
            .is_ok_and(|store| self.quiet != Some(store.db.total_changes()))
    }

    /// Next one-shot wake when recognition has work left.
    pub fn next_deadline(&self, history: &History, now: i64) -> Option<i64> {
        if !self.has_work(history) {
            return None;
        }
        if let Some(pending) = &self.in_flight {
            return Some(pending.deadline);
        }
        self.earliest
            .filter(|due| *due > now)
            .or_else(|| {
                self.retry
                    .values()
                    .filter_map(|(attempts, due)| {
                        (*attempts < MAX_ATTEMPTS && *due > now).then_some(*due)
                    })
                    .min()
            })
            .or(Some(now))
    }

    /// Claims the newest eligible job if the system has been idle for two seconds.
    pub fn next(
        &mut self,
        history: &History,
        now: i64,
        idle: Duration,
        kind: impl Fn(&std::path::Path) -> FileKind,
    ) -> Result<Option<OcrJob>, HistoryError> {
        if !history.settings.index_text || !history.settings.history_enabled {
            self.cancel();
            return Ok(None);
        }
        if history.capture.secret_prompt_is_open() {
            return Ok(None);
        }
        let capture_ticket = history.capture.image_ticket();
        if let Some(pending) = &self.in_flight {
            if now < pending.deadline {
                return Ok(None);
            }
            if pending.capture_ticket == capture_ticket {
                self.failed(pending.entry, now);
            }
            self.in_flight = None;
        }
        if self.earliest.is_some_and(|due| now < due) {
            return Ok(None);
        }
        if idle < IDLE_BEFORE_WORK {
            self.earliest = Some(now.saturating_add(2_000 + BACKGROUND_INTERVAL));
            return Ok(None);
        }
        let store = history.store_ref()?;
        let changes = store.db.total_changes();
        if self.quiet == Some(changes) {
            return Ok(None);
        }
        let mut statement = store.db.prepare(&format!(
            "SELECT {COLUMNS} FROM items i JOIN recency r USING(id) LEFT JOIN text_extractions t USING(id)
             WHERE i.kind IN (1, 2) AND t.id IS NULL ORDER BY r.rank DESC"
        ))?;
        let mut rows = statement.query([])?;
        // Only rows still in history and waiting out their retry delay keep the queue awake.
        let mut retrying = false;
        while let Some(row) = rows.next()? {
            let entry = super::read_entry(row, &store.images)?;
            if let Some((attempts, due)) = self.retry.get(&entry.id) {
                if *attempts >= MAX_ATTEMPTS {
                    continue;
                }
                if now < *due {
                    retrying = true;
                    continue;
                }
            }
            if let Some(source) = OcrSource::from_entry(&entry, &kind) {
                self.generation = self.generation.wrapping_add(1);
                let deadline = now.saturating_add(OCR_TIMEOUT_MS);
                self.in_flight = Some(Pending {
                    entry: entry.id,
                    deadline,
                    capture_ticket,
                });
                return Ok(Some(OcrJob {
                    entry: entry.id,
                    source,
                    deadline,
                    generation: self.generation,
                }));
            }
        }
        self.quiet = (!retrying).then_some(changes);
        Ok(None)
    }

    /// Saves recognized text from the current job or places a failed item on its retry delay.
    pub fn finish(
        &mut self,
        history: &mut History,
        job: OcrJob,
        result: OcrResult,
        now: i64,
    ) -> Result<(), HistoryError> {
        let Some(pending) = &self.in_flight else {
            return Ok(());
        };
        if job.generation != self.generation
            || pending.entry != job.entry
            || pending.deadline != job.deadline
        {
            return Ok(());
        }
        let capture_ticket = pending.capture_ticket;
        self.in_flight = None;
        if capture_ticket != history.capture.image_ticket() {
            return Ok(());
        }
        self.earliest = Some(now.saturating_add(BACKGROUND_INTERVAL));
        if !history.settings.index_text || !history.settings.history_enabled {
            self.cancel();
            return Ok(());
        }
        let store = history.store_mut()?;
        if store.entry(job.entry)?.is_none() {
            self.retry.remove(&job.entry);
            return Ok(());
        }
        let result = if now >= job.deadline {
            OcrResult::Failed
        } else {
            result
        };
        let text = match result {
            OcrResult::Text(text) => bounded_text(&text).to_owned(),
            OcrResult::NoText => String::new(),
            OcrResult::Unavailable | OcrResult::Failed => {
                self.failed(job.entry, now);
                return Ok(());
            }
        };
        self.retry.remove(&job.entry);
        store.db.execute(
            "INSERT INTO text_extractions VALUES(?1, ?2) ON CONFLICT(id) DO UPDATE SET value=excluded.value",
            params![job.entry.0, text],
        )?;
        Ok(())
    }
    fn failed(&mut self, id: EntryId, now: i64) {
        let failure = self.retry.entry(id).or_default();
        failure.0 += 1;
        failure.1 = now.saturating_add(RETRY_DELAY);
    }
}
