// Ported to Rust on 2026-12-01 from Tinycast (AGPL-3.0-or-later).
// Tinycast/Features/Launcher/Service/AppIndex.swift @ 876b61dc64397444a8f1c45629530e5657552d3e
// Tinycast/Features/WindowManagement/Model/WindowCommand.swift @ 876b61dc64397444a8f1c45629530e5657552d3e

use islandcast_core::IconTint;
use islandcast_core::window_management::{ActionId, BuiltIn};

pub const CUSTOM_SIZE_SYMBOL: &str = "macwindow.and.cursorarrow";

pub fn launcher_icon(id: &str) -> (&'static str, IconTint) {
    let symbol = match ActionId::from_entry_id(id) {
        Some(ActionId::BuiltIn(command)) => command_symbol(command),
        _ => CUSTOM_SIZE_SYMBOL,
    };
    (symbol, IconTint::Cyan)
}

fn command_symbol(command: BuiltIn) -> &'static str {
    match command {
        BuiltIn::LeftHalf => "rectangle.lefthalf.filled",
        BuiltIn::RightHalf => "rectangle.righthalf.filled",
        BuiltIn::FirstThird | BuiltIn::FirstTwoThirds => "rectangle.leadingthird.inset.filled",
        BuiltIn::LastThird | BuiltIn::LastTwoThirds => "rectangle.trailingthird.inset.filled",
        BuiltIn::CenterThird | BuiltIn::Center => "rectangle.center.inset.filled",
        BuiltIn::Maximize => "arrow.up.left.and.arrow.down.right",
        BuiltIn::CenterHalf => "rectangle.split.3x1",
        BuiltIn::CenterTwoThirds => "rectangle.split.3x1.fill",
    }
}

mod size_editor;
pub use size_editor::SizeEditor;

pub(crate) fn shortcut_keycaps(
    shortcut: islandcast_core::window_management::Shortcut,
) -> Vec<String> {
    use islandcast_core::chord::GLOBE_GLYPH;
    use islandcast_core::window_management::{ModifierKey, Shortcut, TapCount};

    match shortcut {
        Shortcut::Chord(chord) => chord.keycaps(),
        Shortcut::Modifier { key, taps } => {
            let (side, glyph) = match key {
                ModifierKey::LeftCommand => (Some("L"), "⌘"),
                ModifierKey::RightCommand => (Some("R"), "⌘"),
                ModifierKey::LeftOption => (Some("L"), "⌥"),
                ModifierKey::RightOption => (Some("R"), "⌥"),
                ModifierKey::LeftControl => (Some("L"), "⌃"),
                ModifierKey::RightControl => (Some("R"), "⌃"),
                ModifierKey::LeftShift => (Some("L"), "⇧"),
                ModifierKey::RightShift => (Some("R"), "⇧"),
                ModifierKey::Function => (None, GLOBE_GLYPH),
            };
            side.into_iter()
                .chain([glyph])
                .chain((taps == TapCount::Double).then_some("×2"))
                .map(str::to_owned)
                .collect()
        }
    }
}
