//! Geometry and surface roles without equivalents in the stock theme.

use gpui_kit::{Hsla, Pixels, hsla, px};

/// The island sits below the screen edge so its entire outline stays visible.
pub const ISLAND_TOP_INSET: Pixels = px(10.);
pub(crate) const PILL_WIDTH: Pixels = px(islandcast_core::island::PILL_WIDTH as f32);
pub(crate) const PILL_HEIGHT: Pixels = px(islandcast_core::island::PILL_HEIGHT as f32);
/// The longest activity keeps room for its label, meter and percentage.
pub(crate) const ACTIVITY_WIDTH: Pixels = px(288.);
/// The active controls need a taller capsule than the idle island.
pub(crate) const ACTIVITY_HEIGHT: Pixels = px(36.);
/// The launcher needs room for a title and all trailing row metadata.
pub const LAUNCHER_WIDTH: Pixels = px(720.);
/// The first opening frame precedes the measured layout of the search field.
pub(crate) const LAUNCHER_INITIAL_HEIGHT: Pixels = px(52.);
/// Two expanded groups fit before the launcher needs to scroll.
pub(crate) const LAUNCHER_LIST_MAX_HEIGHT: Pixels = px(384.);
/// Room for the expanded launcher and its popup within the gallery window.
pub const GALLERY_HEIGHT: Pixels = px(550.);
/// Leave the island's sides clear at the edges of the gallery window.
pub const GALLERY_WIDTH: Pixels = px(768.);
/// The settings window fits the four command columns beside navigation.
pub const SETTINGS_WIDTH: Pixels = px(1000.);
/// The settings window shows the navigation groups with minimal scrolling.
pub const SETTINGS_HEIGHT: Pixels = px(1000.);
/// Reserve the same trailing column in every launcher result.
pub(crate) const RESULT_KIND_WIDTH: Pixels = px(136.);
/// The existing pill lets the system blur show through its tint.
pub(crate) const PILL_FILL: Hsla = hsla(0., 0., 0., 0.6);
/// Expanded content needs an opaque backing over the desktop.
pub(crate) const ISLAND_FILL: Hsla = hsla(0., 0., 0., 1.);
/// The resting pill's thin light edge stays legible over the desktop blur.
pub(crate) const ISLAND_EDGE: Hsla = hsla(0., 0., 1., 0.25);
pub(crate) const ISLAND_EDGE_WIDTH: Pixels = px(0.5);
/// The floating window and the palette interior reveal the island outline.
pub const CLEAR_SURFACE: Hsla = hsla(0., 0., 0., 0.);
