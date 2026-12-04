// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/DesignSystem/Theme.swift (the default interface size, dark appearance).
// AGPL-3.0-or-later.
//
// Changed in the port: the values are constants instead of an environment value, because
// Islandcast has one interface size. Dynamic Type styles are written as the point sizes macOS
// gives them.

//! Every measurement, colour and timing the views share.

use std::time::Duration;

use gpui_kit::{Hsla, hsla};

pub mod spacing {
    pub const XXS: f32 = 2.0;
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 6.0;
    pub const MD: f32 = 8.0;
    pub const LG: f32 = 10.0;
    pub const XL: f32 = 12.0;
    pub const SECTION_HEADER_BOTTOM: f32 = 4.0;
    pub const SECTION_SPACING: f32 = 12.0;
}

pub mod radius {
    pub const PANEL: f32 = 26.0;
    pub const ROW: f32 = 10.0;
    pub const MENU_ROW: f32 = 10.0;
    pub const MENU_PANEL: f32 = 16.0;
    pub const CARD: f32 = 10.0;
    pub const KEY_CAP: f32 = 6.0;
}

pub mod size {
    /// The widest the closed island grows for a pushed badge.
    pub const BADGE_MAX_WIDTH: f32 = 320.0;
    pub const HEADER_HEIGHT: f32 = 36.0;
    pub const HEADER_ICON_SLOT: f32 = 22.0;
    pub const HEADER_PADDING: f32 = 10.0;
    pub const HEADER_GUTTER: f32 = 16.0;
    pub const BOTTOM_BAR_HEIGHT: f32 = 52.0;
    pub const BAR_BUTTON_HEIGHT: f32 = 28.0;
    pub const RESULT_ROW_ICON: f32 = 26.0;
    pub const KEY_CAP: f32 = 18.0;
    pub const MENU_BUTTON: f32 = 36.0;
    pub const ACTION_MENU_WIDTH: f32 = 320.0;
    pub const MENU_ICON: f32 = 20.0;
    pub const MENU_ROW_HEIGHT: f32 = 36.0;
    pub const MENU_ROW_SPACING: f32 = 1.0;
    pub const MENU_SECTION_HEADER: f32 = 16.0;
    pub const HAIRLINE: f32 = 1.0;
    /// How far the list's fade reaches past each bar.
    pub const TOP_FADE_OVERSHOOT: f32 = 32.0;
    pub const BOTTOM_FADE_OVERSHOOT: f32 = 28.0;
}

pub mod font {
    pub const SEARCH_FIELD: f32 = 20.0;
    pub const HEADER_ICON: f32 = 18.0;
    pub const ROW_TITLE: f32 = 13.0;
    pub const ROW_TRAILING: f32 = 12.0;
    pub const SECTION_HEADER: f32 = 11.0;
    pub const CALC_RESULT: f32 = 22.0;
    pub const CALC_ARROW: f32 = 15.0;
    pub const KEY_CAP: f32 = 10.0;
    pub const BAR: f32 = 12.0;
    pub const MENU_ROW: f32 = 13.0;
    pub const MENU_SYMBOL: f32 = 14.0;
    pub const EMPTY_ICON: f32 = 26.0;
}

pub mod duration {
    use super::Duration;

    /// The launcher growing out of the pill, ease-out.
    pub const ENTER: Duration = Duration::from_millis(180);
    /// The launcher shrinking back, ease-in.
    pub const EXIT: Duration = Duration::from_millis(120);
}

pub fn white(alpha: f32) -> Hsla {
    hsla(0.0, 0.0, 1.0, alpha)
}

pub fn black(alpha: f32) -> Hsla {
    hsla(0.0, 0.0, 0.0, alpha)
}

/// The tint over the blur that makes it the panel's surface.
pub fn panel_scrim() -> Hsla {
    black(0.40)
}

pub fn selection() -> Hsla {
    white(0.10)
}

pub fn row_hover() -> Hsla {
    white(0.05)
}

pub fn menu_hover() -> Hsla {
    white(0.10)
}

pub fn separator() -> Hsla {
    white(0.10)
}

pub fn control_surface() -> Hsla {
    white(0.10)
}

pub fn border() -> Hsla {
    white(0.20)
}

pub fn text_primary() -> Hsla {
    white(1.0)
}

pub fn text_secondary() -> Hsla {
    white(0.60)
}

pub fn text_tertiary() -> Hsla {
    white(0.40)
}

pub fn menu_symbol() -> Hsla {
    white(0.70)
}

pub fn card_fill() -> Hsla {
    white(0.05)
}

/// The system orange in the dark appearance.
pub fn warning() -> Hsla {
    gpui_kit::rgb(0x00FF_9F0A).into()
}

/// The system red in the dark appearance.
pub fn destructive() -> Hsla {
    gpui_kit::rgb(0x00FF_453A).into()
}

/// A menu drawn inside the panel has no blur of its own, so it is opaque.
pub fn menu_surface() -> Hsla {
    gpui_kit::rgb(0x002A_2A2C).into()
}
