//! macOS services for quicklink and snippet activation.

mod accessibility;
mod clock;
mod keyword;
mod links;
mod shortcuts;
mod transfer;
mod watch;

pub use accessibility::{TextTarget, accessibility_granted, request_accessibility};
pub use clock::Clock;
pub use keyword::{
    KeywordEvent, KeywordTap, SYNTHETIC_EVENT_TAG, WorkspaceActivity, WorkspaceWatch,
    session_active,
};
pub use links::{MacLinks, clipboard_text, compare_names};
pub use shortcuts::{ShortcutError, ShortcutRegistration};
pub use transfer::{ClipboardTransfer, on_clipboard_transfer};
pub use watch::{SnippetWatch, WatchError};
