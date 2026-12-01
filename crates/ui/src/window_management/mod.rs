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
    (symbol, IconTint::Mint)
}

fn command_symbol(command: BuiltIn) -> &'static str {
    use BuiltIn::*;
    match command {
        LeftHalf => "rectangle.lefthalf.filled",
        RightHalf => "rectangle.righthalf.filled",
        TopHalf => "rectangle.tophalf.filled",
        BottomHalf => "rectangle.bottomhalf.filled",
        TopLeftQuarter => "rectangle.inset.topleading.filled",
        TopRightQuarter => "rectangle.inset.toptrailing.filled",
        BottomLeftQuarter => "rectangle.inset.bottomleading.filled",
        BottomRightQuarter => "rectangle.inset.bottomtrailing.filled",
        FirstThreeFourths => "rectangle.lefthalf.inset.filled",
        LastThreeFourths => "rectangle.righthalf.inset.filled",
        FirstThird | FirstTwoThirds => "rectangle.leadingthird.inset.filled",
        LastThird | LastTwoThirds => "rectangle.trailingthird.inset.filled",
        CenterThird | Center => "rectangle.center.inset.filled",
        Maximize => "arrow.up.left.and.arrow.down.right",
        AlmostMaximize => "rectangle.inset.filled",
        ReasonableSize => "macwindow",
        MaximizeHeight => "arrow.up.and.down",
        MaximizeWidth => "arrow.left.and.right",
        CenterHalf => "rectangle.split.3x1",
        CenterTwoThirds => "rectangle.split.3x1.fill",
        MakeLarger => "plus.magnifyingglass",
        MakeSmaller => "minus.magnifyingglass",
        Restore => "arrow.uturn.backward",
        MoveLeft => "arrow.left",
        MoveRight => "arrow.right",
        MoveUp => "arrow.up",
        MoveDown => "arrow.down",
        MoveToLeftEdge => "arrow.left.to.line",
        MoveToRightEdge => "arrow.right.to.line",
        MoveToTopEdge => "arrow.up.to.line",
        MoveToBottomEdge => "arrow.down.to.line",
        NextDisplay | PreviousDisplay => "rectangle.on.rectangle.angled",
        ToggleFullscreen => "arrow.up.left.and.arrow.down.right.square",
        PreviousSpace => "chevron.backward.2",
        NextSpace => "chevron.forward.2",
    }
}

mod size_editor;
pub(crate) use size_editor::SizeEditor;
