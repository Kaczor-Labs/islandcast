//! The Settings window's rules: its pages, how they are grouped, how it moves between them and
//! what its search finds.
//!
//! Ported from Tinycast file by file; each file's header names its source.

pub mod anchor;
pub mod general;
pub mod navigation;
pub mod search;
pub mod tab;

/// The window's opening size and its resize floor in AppKit points, Tinycast's
/// `Theme.Size.settingsWindow`.
pub const WINDOW_WIDTH: f64 = 900.0;
pub const WINDOW_HEIGHT: f64 = 700.0;
/// The sidebar's fixed width, `Theme.Size.settingsSidebar`.
pub const SIDEBAR_WIDTH: f64 = 232.0;
