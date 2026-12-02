//! Settings, still selection, manual editing, OCR and color sampling.

mod catalog;
pub mod editor;
mod image;
mod recognize;
mod recording;
#[cfg(feature = "storage")]
mod session;
mod settings;
#[cfg(feature = "storage")]
mod store;
mod system;

pub use image::{
    DisplayStill, Frozen, Image, Pixels, Selection, Window, WindowStills, composited_window,
    covering_display, gesture_pixels, same_window_frame,
};
pub use recognize::{Color, ColorFormat, Observation, order_text, preferred_languages};
pub use recording::{
    Codec, Container, RECORDING_NAME_FORMAT, RecordingSettings, RecordingTarget, RecordingTargets,
    Trim, pending_recording_owner, recording_export_stem, recording_size,
};
#[cfg(feature = "storage")]
pub use session::{Capture, Job, Notice, Output, Start};
pub use settings::{Command, CommandSettings, Destination, Feature, Hotkey, Preferences};
#[cfg(feature = "storage")]
pub use store::{Store, StoreError};
pub use system::{Cancellation, Error, System, WindowSharing};

/// A coordinate in screen points, or image-local points when used by the editor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    /// Horizontal coordinate.
    pub x: f64,
    /// Vertical coordinate, positive down from the primary display's top edge.
    pub y: f64,
}
