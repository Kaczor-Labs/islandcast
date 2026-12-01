//! The Settings window's rules: its pages, how they are grouped, how it moves between them and
//! what its search finds.
//!
//! Ported from Tinycast file by file; each file's header names its source. `window_frame` is
//! Islandcast's own: Settings grows out of the island pill.

pub mod anchor;
pub mod general;
pub mod navigation;
pub mod search;
pub mod tab;

use crate::Rect;

/// The open window's size in AppKit points, Tinycast's `Theme.Size.settingsWindow`.
pub const WINDOW_WIDTH: f64 = 900.0;
pub const WINDOW_HEIGHT: f64 = 700.0;
/// The sidebar's fixed width.
pub const SIDEBAR_WIDTH: f64 = 232.0;

/// The open window's frame: the resting pill's horizontal centre and top edge.
pub fn window_frame(pill: Rect) -> Rect {
    pill.grown_from_top(WINDOW_WIDTH, WINDOW_HEIGHT)
}
