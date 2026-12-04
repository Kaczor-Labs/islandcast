//! Clipboard history, Clipboard & Files preferences, and the rules shared with macOS.

mod capture;
mod entry;
mod finder;
mod links;
mod ocr;
mod paste;
mod polling;
mod screen;
mod settings;
#[cfg(feature = "storage")]
mod store;
#[cfg(feature = "storage")]
pub(crate) use store::DATABASE;

pub use capture::{
    Backlog, Board, BoardError, BoardItem, BoardWrite, Capture, CaptureEnvironment, Captured, Copy,
    Flavor, Format, Frame, HISTORY_INTERVAL, HISTORY_REST_AFTER, HISTORY_TOLERANCE, ImageCapture,
    Pace, SECRET_CHECKPOINT_RETRIES, Snapshot, SnapshotItem, WriteOrigin, checkpoint_backlog,
    history_pace, write_if_current,
};
pub use entry::{
    Calendar, Content, Entry, EntryId, Group, MAX_TEXT_LENGTH, PasteAction, ReturnKey, TypeFilter,
};
pub use finder::{
    Browser, CopyPath, CopyPathError, CopyPathReader, CopyPathResult, CopyPathTarget,
    CopyPathToken, FinderFocus, FinderKey, FinderKeyEvent, FinderKeys, FinderRequest, FinderRoute,
    ImageKeyRoute, ImageSaveError, ImageSaveToken, ImageSaves, MAX_FINDER_IMAGE_BYTES, RenameFront,
    Window, save_png,
};
pub use links::{LinkRules, clean_web_link, local_path};
pub use ocr::{
    CopyText, CopyTextResult, FileKind, OCR_MAX_FILE_BYTES, OCR_MAX_PAGES, OCR_MAX_PIXELS,
    OCR_MAX_SIDE, OCR_TIMEOUT, OcrJob, OcrResult, OcrSource,
};
pub use paste::{
    DragPayload, HistoryAction, HistoryDelivery, HistoryEffect, HistoryTarget, NativePaste,
    PasteSequence, PlainPaste, PlainPasteEffect, PlainPasteError, PlainPasteHost, PlainPasteResult,
};
pub use polling::{HistoryPollAction, HistoryPollEvent, HistoryPolling, Session};
pub use screen::{
    Action, Chord, DELETE_ALL_CONFIRM, DELETE_ALL_MESSAGE, DELETE_ALL_TITLE, Details, EscapeAction,
    FILTER_HELP, FILTER_MENU_WIDTH, Key, LIST_WIDTH, ListRow, MenuRow, Modifiers, PLACEHOLDER,
    PREVIEW_PIXELS, ROW_PIXELS, SWATCH, actions, file_size, filter_rows, info_rows, list_rows,
    matching, menu_header, notice, offers_copy_text, row_title,
};
pub use settings::{Command, CommandSettings, Retention, Settings, Shortcut, Storage, Switch};
#[cfg(feature = "storage")]
pub use store::{
    ClearHistory, History, HistoryError, ImageStager, IndexedSearch, OcrQueue, SearchResults,
    StagedImage,
};

/// Returns Clipboard History's folder inside the app data directory.
#[must_use]
pub fn folder(data: &std::path::Path) -> std::path::PathBuf {
    data.join("Clipboard")
}

#[cfg(all(test, feature = "storage"))]
mod tests;
