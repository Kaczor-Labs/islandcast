//! Clipboard history, Clipboard & Files preferences, and the rules shared with macOS.

mod capture;
mod entry;
mod finder;
mod links;
mod ocr;
mod paste;
mod settings;
#[cfg(feature = "storage")]
mod store;

pub use capture::{
    Board, BoardError, BoardItem, BoardWrite, Capture, CaptureEnvironment, Captured, Copy, Flavor,
    Format, Frame, HISTORY_INTERVAL, HISTORY_TOLERANCE, ImageCapture, Snapshot, SnapshotItem,
    WriteOrigin, write_if_current,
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
    PlainPaste, PlainPasteEffect, PlainPasteError, PlainPasteHost, PlainPasteResult,
};
pub use settings::{Command, CommandSettings, Retention, Settings, Shortcut, Switch};
#[cfg(feature = "storage")]
pub use store::{History, HistoryError, OcrQueue, SearchResults, Storage};

#[cfg(all(test, feature = "storage"))]
mod tests;
