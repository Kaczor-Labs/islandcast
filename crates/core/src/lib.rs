//! Pure logic: no OS calls, so it builds and is tested on Linux. One module per feature.
//!
//! Geometry is in AppKit's global coordinates: points, y grows upward, and the primary display's
//! bottom-left corner is the origin.

pub mod ai_usage;
pub mod alarm;
pub mod archives;
#[cfg(feature = "storage")]
pub mod backup;
pub mod bluetooth;
pub mod cache;
pub mod capture;
pub mod chord;
pub mod clipboard;
pub mod day;
pub mod dictation;
pub mod downloads_extras;
pub mod emoji;
pub mod file_search;
pub mod fuzzy;
pub mod hyper_key;
pub mod ipc;
pub mod island;
pub mod keyboard_mouse;
pub mod launcher;
pub mod mac_tools;
pub mod music;
pub mod processes;
pub mod script_commands;
pub mod settings;
pub mod speech;
#[cfg(feature = "storage")]
pub mod storage;
pub mod system_monitor;
pub mod system_notices;
pub mod taildrop;
pub mod text_items;
pub mod timer;
mod tint;
pub mod transcription_server;
pub mod url_cleaner;
pub mod window_management;
pub mod worker;

mod child_group;

pub(crate) use dictation::{
    Destination as DictationDestination, MAX_SAMPLES as MAX_DICTATION_SAMPLES,
    Phase as DictationPhase, Session as DictationSession, Token as DictationToken,
};
pub use tint::{IconStyle, IconTint, Ramp, Rgba, TilePaint};
pub(crate) use transcription_server::Pending as PendingHttp;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    /// A frame of the given size that shares this one's horizontal centre and top edge: where
    /// a surface that grows out of the island pill sits.
    pub fn grown_from_top(self, width: f64, height: f64) -> Self {
        Self {
            x: (self.x + (self.width - width) / 2.0).floor(),
            y: self.y + self.height - height,
            width,
            height,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Display {
    pub frame: Rect,
    /// How far the menu bar reaches down from the top of the display; 0 while it is hidden.
    pub menu_bar_height: f64,
    pub built_in: bool,
}

pub mod display_sound;
