// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/Clipboard/Service/{ClipboardTextIndexer,ClipboardTextWorker,ClipboardTextExtractor}.swift.
// Tinycast/Features/Clipboard/UI/ClipboardCoordinator.swift.

use std::path::PathBuf;
use std::time::Duration;

use super::{
    Board, BoardError, BoardWrite, Content, Entry, EntryId, WriteOrigin, write_if_current,
};

const MAX_TEXT_BYTES: usize = 32_000;

/// On-device recognition limits shared with the platform adapter.
pub const OCR_TIMEOUT: Duration = Duration::from_secs(60);
pub(super) const OCR_TIMEOUT_MS: i64 = 60_000;
pub const OCR_MAX_FILE_BYTES: u64 = 32_000_000;
pub const OCR_MAX_SIDE: u32 = 4_096;
pub const OCR_MAX_PIXELS: u32 = 2_048 * 2_048;
pub const OCR_MAX_PAGES: usize = 64;

/// Type of a referenced path, determined by the system's filename-extension registry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FileKind {
    Image,
    Movie,
    Audio,
    Pdf,
    Folder,
    #[default]
    Other,
}

/// An image or PDF path eligible for recognition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OcrSource {
    Image(PathBuf),
    Pdf(PathBuf),
}

impl OcrSource {
    /// Returns the image or PDF to recognize for an eligible entry.
    pub fn from_entry(
        entry: &Entry,
        kind: impl FnOnce(&std::path::Path) -> FileKind,
    ) -> Option<Self> {
        match &entry.content {
            Content::Image(path) => Some(Self::Image(path.clone())),
            Content::File(path) => match kind(path) {
                FileKind::Image => Some(Self::Image(path.clone())),
                FileKind::Pdf => Some(Self::Pdf(path.clone())),
                _ => None,
            },
            Content::Text(_) => None,
        }
    }

    /// Returns the source path, for local file checks and system recognition.
    pub fn path(&self) -> &std::path::Path {
        match self {
            Self::Image(path) | Self::Pdf(path) => path,
        }
    }
}

/// One recognition request to run on a worker with a sixty-second deadline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OcrJob {
    pub entry: EntryId,
    pub source: OcrSource,
    pub deadline: i64,
    pub(super) generation: u64,
}

/// Completion from on-device recognition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OcrResult {
    Text(String),
    NoText,
    Unavailable,
    Failed,
}

/// The image Copy Text action's result, suitable for a notice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyTextResult {
    Copied,
    NoText,
    Unavailable,
    ClipboardChanged,
    Failed,
    Cancelled,
}

/// Image Copy Text requests, independent of the indexed search preference.
#[derive(Debug, Default)]
pub struct CopyText {
    generation: u64,
    active: Option<(u64, i64)>,
}

impl CopyText {
    /// Begins a manual image recognition request and cancels any older request.
    pub fn begin(
        &mut self,
        entry: &Entry,
        board: &impl Board,
        now: i64,
        kind: impl FnOnce(&std::path::Path) -> FileKind,
    ) -> Option<OcrJob> {
        let source @ OcrSource::Image(_) = OcrSource::from_entry(entry, kind)? else {
            return None;
        };
        self.generation = self.generation.wrapping_add(1);
        self.active = Some((self.generation, board.version()));
        Some(OcrJob {
            entry: entry.id,
            source,
            deadline: now.saturating_add(OCR_TIMEOUT_MS),
            generation: self.generation,
        })
    }

    /// Cancels the pending manual recognition request.
    pub fn cancel(&mut self) {
        self.active = None;
    }

    /// Copies fresh recognized text as an ordinary copy only if the clipboard is unchanged.
    pub fn finish(
        &mut self,
        job: OcrJob,
        result: OcrResult,
        board: &mut impl Board,
        now: i64,
    ) -> CopyTextResult {
        let Some((generation, version)) = self.active else {
            return CopyTextResult::Cancelled;
        };
        if generation != job.generation {
            return CopyTextResult::Cancelled;
        }
        self.active = None;
        if now >= job.deadline {
            return CopyTextResult::Failed;
        }
        let text = match result {
            OcrResult::Text(text) => text,
            OcrResult::NoText => return CopyTextResult::NoText,
            OcrResult::Unavailable => return CopyTextResult::Unavailable,
            OcrResult::Failed => return CopyTextResult::Failed,
        };
        let text = bounded_text(&text);
        if text.is_empty() {
            return CopyTextResult::NoText;
        }
        match write_if_current(
            board,
            version,
            &BoardWrite::Text(text.to_owned()),
            WriteOrigin::Ordinary,
        ) {
            Ok(_) => CopyTextResult::Copied,
            Err(BoardError::Changed) => CopyTextResult::ClipboardChanged,
            Err(_) => CopyTextResult::Failed,
        }
    }
}

pub(super) fn bounded_text(text: &str) -> &str {
    let text = text.trim();
    let mut end = text.len().min(MAX_TEXT_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or_default()
}
