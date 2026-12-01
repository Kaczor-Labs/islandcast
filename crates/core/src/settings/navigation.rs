// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Settings/SettingsHistory.swift and SettingsNavigationState.swift.
// AGPL-3.0-or-later.
//
// Changed in the port: the scroll request and the pulse a search result asks for are left out,
// because Islandcast's Settings has no search.

//! One window's session: the page shown and the way back and forward.

use super::tab::Tab;

/// Browser semantics: choosing a page truncates what was ahead, and re-choosing it is not a move.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Navigation {
    current: Tab,
    back: Vec<Tab>,
    forward: Vec<Tab>,
}

impl Navigation {
    pub fn new(current: Tab) -> Self {
        Self {
            current,
            back: Vec::new(),
            forward: Vec::new(),
        }
    }

    pub fn tab(&self) -> Tab {
        self.current
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    pub fn select(&mut self, tab: Tab) {
        if tab == self.current {
            return;
        }
        self.back.push(self.current);
        self.forward.clear();
        self.current = tab;
    }

    pub fn go_back(&mut self) {
        let Some(previous) = self.back.pop() else {
            return;
        };
        self.forward.push(self.current);
        self.current = previous;
    }

    pub fn go_forward(&mut self) {
        let Some(next) = self.forward.pop() else {
            return;
        };
        self.back.push(self.current);
        self.current = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_moves_like_a_browsers() {
        let mut navigation = Navigation::new(Tab::General);
        assert!(!navigation.can_go_back() && !navigation.can_go_forward());

        navigation.select(Tab::General);
        assert!(
            !navigation.can_go_back(),
            "re-choosing a page is not a move"
        );

        navigation.select(Tab::Applications);
        navigation.select(Tab::About);
        navigation.go_back();
        assert_eq!(navigation.tab(), Tab::Applications);
        assert!(navigation.can_go_back() && navigation.can_go_forward());

        navigation.go_forward();
        assert_eq!(navigation.tab(), Tab::About);
        assert!(!navigation.can_go_forward());

        navigation.go_back();
        navigation.select(Tab::SystemActions);
        assert!(
            !navigation.can_go_forward(),
            "choosing a page drops what was ahead"
        );
        navigation.go_back();
        navigation.go_back();
        navigation.go_back();
        assert_eq!(navigation.tab(), Tab::General);
    }
}
