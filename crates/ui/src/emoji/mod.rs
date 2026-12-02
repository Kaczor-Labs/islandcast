// Ported from Tinycast, Tinycast/Features/Emoji/UI/EmojiScreen.swift and Tinycast/Features/Emoji/UI/EmojiGridView.swift, ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.
//! The launcher's emoji picker and requests it sends to the app.

mod grid;
mod menu;

pub(crate) use grid::{Grid, Row};
pub(crate) use menu::{Choice, PickerMenu, Surface, filter_icon};

use gpui_kit::SharedString;
use islandcast_core::chord::Chord;
use islandcast_core::emoji::{Action, Catalog, Entry, Filter, Library, PinMove, Preferences};

/// An operation that needs the app's emoji store or the macOS adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Request {
    Deliver(Entry, Action),
    TogglePin(Entry),
    MovePin(Entry, PinMove),
    Preferences(Preferences),
    Shortcut(Option<Chord>),
    RecordShortcut(bool),
}

/// Which leading grid section to reconcile after a store update.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LibraryChange {
    Use,
    TogglePin,
    MovePin,
}

/// How the picker was summoned and where Escape returns.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Origin {
    Launcher,
    Shortcut,
}

#[derive(Default)]
pub(crate) struct Picker {
    pub catalog: Option<Catalog>,
    pub library: Library,
    pub preferences: Preferences,
    pub shortcut: Option<Chord>,
    pub shortcut_note: Option<SharedString>,
    pub storage_warning: Option<&'static str>,
    pub session: Option<Session>,
}

pub(crate) struct Session {
    pub query: String,
    pub filter: Filter,
    pub grid: Grid,
    pub menu: Option<PickerMenu>,
    pub paste_title: SharedString,
    pub paste_icon_path: Option<String>,
    /// A picker opened from the launcher can return to it.
    pub can_go_back: bool,
    /// Opened over a feature's page, which it hides until it goes back
    /// (Tinycast/Palette/PaletteCoordinator.swift:74-80 pushes the picker over the screen).
    pub covers_page: bool,
}

impl Session {
    pub fn new(
        picker: &Picker,
        target_name: Option<&str>,
        icon_path: Option<String>,
        can_go_back: bool,
    ) -> Self {
        let filter = Filter::default();
        Self {
            query: String::new(),
            filter,
            grid: Grid::new(
                picker.catalog.as_ref(),
                filter,
                picker.preferences.columns,
                &picker.library,
            ),
            menu: None,
            paste_title: target_name
                .map_or_else(|| "Paste".into(), |name| format!("Paste to {name}").into()),
            paste_icon_path: icon_path,
            can_go_back,
            covers_page: false,
        }
    }
}

#[cfg(test)]
mod tests;
