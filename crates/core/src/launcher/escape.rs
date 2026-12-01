// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Palette/PaletteEscapeAction.swift, with the tests from Tests/PaletteEscapeTests.swift.
// AGPL-3.0-or-later.
//
// Changed in the port: the argument-field and escape-key-setting inputs are left out here.
// Escape in a Quicklink argument field is handled by the UI before this runs, and the
// Escape Key Behavior setting in General is applied by the caller on `HidePalette`.

//! Ordered like a bare backspace: the launcher is only left once the search field is empty.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscapeAction {
    ClearMenuQuery,
    CloseMenu,
    ClearQuery,
    HidePalette,
}

impl EscapeAction {
    /// `menu_query` is `None` while no menu is open.
    pub fn resolve(menu_query: Option<&str>, query: &str) -> Self {
        if let Some(menu_query) = menu_query {
            return Self::menu(menu_query);
        }
        if !query.is_empty() {
            return Self::ClearQuery;
        }
        Self::HidePalette
    }

    pub fn menu(query: &str) -> Self {
        if query.is_empty() {
            Self::CloseMenu
        } else {
            Self::ClearMenuQuery
        }
    }
}

#[cfg(test)]
mod tests {
    use super::EscapeAction::{self, *};

    #[test]
    fn one_press_never_skips_a_step() {
        assert_eq!(EscapeAction::resolve(Some("paste"), ""), ClearMenuQuery);
        assert_eq!(EscapeAction::resolve(Some(""), "notes"), CloseMenu);
        assert_eq!(EscapeAction::resolve(None, "notes"), ClearQuery);
        assert_eq!(EscapeAction::resolve(None, ""), HidePalette);
    }
}
