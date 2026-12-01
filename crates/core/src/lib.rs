//! Pure logic: no OS calls, so it builds and is tested on Linux. One module per feature.
//!
//! Geometry is in AppKit's global coordinates: points, y grows upward, and the primary display's
//! bottom-left corner is the origin.

pub mod capture;
pub mod clipboard;
pub mod downloads_extras;
pub mod emoji;
pub mod fuzzy;
pub mod island;
pub mod keyboard_mouse;
pub mod launcher;
pub mod text_items;
mod tint;
pub mod window_management;

pub use tint::IconTint;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Display {
    pub frame: Rect,
    /// How far the menu bar reaches down from the top of the display; 0 while it is hidden.
    pub menu_bar_height: f64,
    pub built_in: bool,
}

pub mod display_sound;
