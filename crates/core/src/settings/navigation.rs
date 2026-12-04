// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Settings/SettingsHistory.swift and SettingsNavigationState.swift.
// AGPL-3.0-or-later.
//
// Changed in the port: the source's subpages are left out, because no Islandcast page has one.

//! One window's session: the page shown, the way back and forward, and the place a search
//! result asked the page to reveal.

use super::anchor::{ScrollRequest, Target};
use super::tab::Tab;

/// Browser semantics: choosing a page truncates what was ahead, and re-choosing it is not a move.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Navigation {
    current: Tab,
    back: Vec<Tab>,
    forward: Vec<Tab>,
    requests: u64,
    /// Set by a search result, consumed by the page that scrolls to it.
    scroll_request: Option<ScrollRequest>,
    /// The place lit right now. One source for the whole window, so a page swap can't lose it.
    flashing: Option<Target>,
}

impl Navigation {
    pub fn new(current: Tab) -> Self {
        Self {
            current,
            back: Vec::new(),
            forward: Vec::new(),
            requests: 0,
            scroll_request: None,
            flashing: None,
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

    pub fn scroll_request(&self) -> Option<ScrollRequest> {
        self.scroll_request
    }

    pub fn flashing(&self) -> Option<Target> {
        self.flashing
    }

    /// A sidebar row just navigates.
    pub fn select(&mut self, tab: Tab) {
        // Any navigation puts the previous pulse out, so a stale light can't outlive its page.
        self.flashing = None;
        if tab == self.current {
            return;
        }
        self.back.push(self.current);
        self.forward.clear();
        self.current = tab;
    }

    /// A search result navigates and asks the page to reveal one place on it.
    pub fn reveal(&mut self, target: Target) -> ScrollRequest {
        self.select(target.tab());
        self.requests += 1;
        let request = ScrollRequest::new(target, self.requests);
        self.scroll_request = Some(request);
        request
    }

    pub fn begin_flash(&mut self, target: Target) {
        self.flashing = Some(target);
    }

    /// Ends the pulse, unless a later jump has already lit something else.
    pub fn end_flash(&mut self, target: Target) {
        if self.flashing == Some(target) {
            self.flashing = None;
        }
    }

    /// Releases a request once its pulse is over, unless a later jump replaced it.
    pub fn clear(&mut self, request: ScrollRequest) {
        if self.scroll_request == Some(request) {
            self.scroll_request = None;
        }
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

    #[test]
    fn a_search_result_navigates_and_asks_for_one_reveal() {
        use crate::settings::anchor::Anchor;

        let row = Target::Row(Anchor::CLIPBOARD_HISTORY, "Keep history for");
        let mut navigation = Navigation::new(Tab::General);
        let first = navigation.reveal(row);
        assert_eq!(navigation.tab(), Tab::Clipboard);
        assert!(navigation.can_go_back(), "a result's jump is a move");
        assert_eq!(navigation.scroll_request(), Some(first));

        let second = navigation.reveal(row);
        assert_ne!(first, second, "picking the same result again asks again");
        assert!(!navigation.can_go_forward());
        navigation.go_back();
        assert_eq!(
            navigation.tab(),
            Tab::General,
            "the second pick was no move"
        );

        navigation.go_forward();
        navigation.begin_flash(row);
        navigation.clear(first);
        assert_eq!(
            navigation.scroll_request(),
            Some(second),
            "a replaced request releases nothing"
        );
        let later = Target::Section(Anchor::CLIPBOARD_COMMANDS);
        navigation.end_flash(later);
        assert_eq!(
            navigation.flashing(),
            Some(row),
            "another jump's light stays"
        );
        navigation.end_flash(row);
        navigation.clear(second);
        assert_eq!(navigation.flashing(), None);
        assert_eq!(navigation.scroll_request(), None);

        navigation.begin_flash(row);
        navigation.select(Tab::About);
        assert_eq!(navigation.flashing(), None, "navigating puts the pulse out");
    }
}
