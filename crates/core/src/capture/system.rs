use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(feature = "storage")]
use super::StoreError;
use super::{Command, Frozen, Image, Observation, Preferences};

/// How the app's windows participate in capture.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum WindowSharing {
    /// Include regular app windows, excluding capture surfaces and private windows.
    #[default]
    Share,
    /// Exclude the app's own windows from its captures and request that the OS hide them.
    Hide,
}

impl From<&Preferences> for WindowSharing {
    fn from(preferences: &Preferences) -> Self {
        if preferences.show_own_windows {
            Self::Share
        } else {
            Self::Hide
        }
    }
}

/// User-facing failures with distinct recovery paths.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The command's master switch is off.
    #[error("{} is off", .0.title())]
    Off(Command),
    /// Direct capture requires a screen access grant.
    #[error("Screen Recording access is required.")]
    Permission,
    /// Selection geometry or the requested display is unavailable.
    #[error("Capture area is unavailable.")]
    Unavailable,
    /// The frontmost click target has no usable still; selection may continue.
    #[error("Capture area is unavailable.")]
    WindowUnavailable,
    /// A still could not be captured or encoded.
    #[error("Could not capture the screen.")]
    Capture,
    /// A screenshot file could not be written.
    #[error("Could not save the screenshot.")]
    Save(#[source] io::Error),
    /// Vision could not recognize text.
    #[error("Could not read text from the selection.")]
    Recognize,
    /// Recognition returned no nonblank text.
    #[error("No text found in the selected area.")]
    NoText,
    /// The clipboard rejected its new contents.
    #[error("Could not copy to clipboard.")]
    Clipboard,
    /// The session has no original screenshot.
    #[error("No screenshot to edit yet.")]
    NoOriginal,
    /// The color sampler failed.
    #[error("Could not pick a color.")]
    Sampler,
    /// An obsolete async result or out-of-order operation was submitted.
    #[error("capture operation is no longer active")]
    Inactive,
    /// Preferences could not be loaded or saved.
    #[cfg(feature = "storage")]
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Cancellation shared between a session and its capture worker.
#[derive(Clone, Debug)]
pub struct Cancellation(Arc<AtomicBool>);

impl Cancellation {
    #[cfg(feature = "storage")]
    pub(super) fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    /// Whether the worker should stop before reading more pixels or running OCR.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    #[cfg(feature = "storage")]
    pub(super) fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Operations the app supplies through the platform adapter or a test fake.
pub trait System {
    /// Request direct capture consent from the command handler, before starting its worker.
    fn request_screen_access(&self) -> bool;

    /// Provide a fresh per-editor redaction seed.
    ///
    /// # Errors
    /// Returns an error if the platform cannot supply randomness.
    fn editor_seed(&self) -> Result<u64, Error>;

    /// Take one display at the pointer using native pixels.
    ///
    /// # Errors
    /// Returns a permission, capture or unavailable-target error.
    fn screen(&self, sharing: WindowSharing, cancellation: &Cancellation) -> Result<Image, Error>;

    /// Freeze displays and eligible windows for pointer-based selection.
    ///
    /// # Errors
    /// Returns a permission, capture or unavailable-target error.
    fn freeze(&self, sharing: WindowSharing, cancellation: &Cancellation) -> Result<Frozen, Error>;

    /// Warm the recognizer when screenshots are enabled; callers may do this in the background.
    fn warm_recognizer(&self);

    /// Recognize the best candidate per text observation locally.
    ///
    /// # Errors
    /// Returns an error if recognition fails.
    fn recognize(
        &self,
        image: &Image,
        cancellation: &Cancellation,
    ) -> Result<Vec<Observation>, Error>;

    /// Replace the pasteboard with PNG data.
    ///
    /// # Errors
    /// Returns an error if the pasteboard rejected the image.
    fn copy_png(&self, png: &[u8]) -> Result<(), Error>;

    /// Replace the pasteboard with plain text.
    ///
    /// # Errors
    /// Returns an error if the pasteboard rejected the text.
    fn copy_text(&self, text: &str) -> Result<(), Error>;

    /// Open the Screen Recording privacy pane after denied OCR capture.
    fn open_screen_privacy(&self);

    /// Get the platform Downloads directory.
    fn downloads(&self) -> Option<PathBuf>;

    /// Get the local write time as a filename stem without extension.
    fn screenshot_stem(&self) -> String;
}
