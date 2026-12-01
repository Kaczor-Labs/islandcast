//! The launcher's rules: what it lists, how a query ranks it and what a row does.
//!
//! Ported from Tinycast file by file; each file's header names its source. `panel_frame` is
//! Islandcast's own: the launcher grows out of the island pill.

pub mod aliases;
pub mod bundle_names;
pub mod calc;
pub mod edge_dissolve;
pub mod escape;
pub mod favorites;
pub mod fuzzy;
pub mod index;
pub mod menu;
pub mod naming;
pub mod order;
pub mod palette;
pub mod ranking;
pub mod reveal;
pub mod romanization;
pub mod search_text;
pub mod shortcut;
pub mod stored;
pub mod suggestions;
pub mod system_action;
pub mod visibility;

#[cfg(test)]
mod fuzz_tests;

use crate::Rect;

/// The open panel's size in AppKit points.
pub const PANEL_WIDTH: f64 = 750.0;
pub const PANEL_HEIGHT: f64 = 475.0;

/// The open panel's frame: the resting pill's horizontal centre and top edge.
pub fn panel_frame(pill: Rect) -> Rect {
    Rect {
        x: (pill.x + (pill.width - PANEL_WIDTH) / 2.0).floor(),
        y: pill.y + pill.height - PANEL_HEIGHT,
        width: PANEL_WIDTH,
        height: PANEL_HEIGHT,
    }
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
