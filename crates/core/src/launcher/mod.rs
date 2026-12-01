//! The launcher's rules: what it lists, how a query ranks it and what a row does.
//!
//! Ported from Tinycast file by file; each file's header names its source. `panel_frame` is
//! Islandcast's own: the launcher grows out of the island pill.

pub mod aliases;
pub mod app_hotkeys;
pub mod bundle_names;
pub mod command;
pub mod compact_bar;
pub mod edge_dissolve;
pub mod escape;
pub mod favorites;
pub mod index;
pub mod menu;
pub mod naming;
pub mod order;
pub mod palette;
pub mod ranking;
pub mod reveal;
pub mod romanization;
pub mod search_scopes;
pub mod search_text;
pub mod shortcut;
pub mod stored;
pub mod suggestions;
pub mod system_action;
pub mod visibility;

#[cfg(test)]
mod fuzz_tests;

use crate::Rect;
use crate::chord::{Chord, Modifiers};

/// Control–Option–Shift–Command–Space summons the launcher until the user records another.
pub const DEFAULT_SHORTCUT: Chord = Chord {
    key_code: 49,
    modifiers: Modifiers {
        command: true,
        option: true,
        control: true,
        shift: true,
        function: false,
    },
};

/// The open panel's size in AppKit points.
pub const PANEL_WIDTH: f64 = 750.0;
pub const PANEL_HEIGHT: f64 = 475.0;

/// The open panel's frame: the resting pill's horizontal centre and top edge.
pub fn panel_frame(pill: Rect) -> Rect {
    pill.grown_from_top(PANEL_WIDTH, PANEL_HEIGHT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_hangs_from_the_pill() {
        let pill = Rect {
            x: 912.0,
            y: 1056.0,
            width: 96.0,
            height: 24.0,
        };
        assert_eq!(
            panel_frame(pill),
            Rect {
                x: 585.0,
                y: 605.0,
                width: 750.0,
                height: 475.0
            }
        );
    }
}
