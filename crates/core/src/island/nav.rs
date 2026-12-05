//! Where `Esc` goes in the open panel: one stack, the same on every host.
//!
//! The order is the launcher's and the design decisions' (`docs/features/launcher.md`,
//! `docs/design-decisions.md` §1): an open action menu closes first, then the Launcher's search
//! clears, then its list folds into the bar, then a full page returns to where it was opened, and
//! last the panel closes.

/// Where a full page returns to on `Esc`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Root {
    Overview,
    Launcher,
}

/// What the panel shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Closed,
    Overview,
    Launcher,
    /// A full page. `from` is `None` when it opened straight from the pill or a command, so `Esc`
    /// closes the panel.
    Page {
        from: Option<Root>,
    },
}

/// What one `Esc` did; the host performs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Esc {
    CloseMenu,
    ClearQuery,
    FoldList,
    Back(Root),
    ClosePanel,
    /// The panel was closed already.
    Ignored,
}

/// The panel's navigation state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Nav {
    view: View,
    query: bool,
    expanded: bool,
    menu: bool,
}

impl Nav {
    pub fn view(&self) -> View {
        self.view
    }

    /// The Launcher's search holds text. Kept while a page opened from the Launcher shows.
    pub fn has_query(&self) -> bool {
        self.query
    }

    /// The Launcher's list is expanded below the bar. Kept like the query.
    pub fn is_expanded(&self) -> bool {
        self.expanded
    }

    pub fn menu_open(&self) -> bool {
        self.menu
    }

    /// Opens the Overview from any state, with a fresh Launcher behind it.
    pub fn open_overview(&mut self) {
        *self = Self {
            view: View::Overview,
            ..Self::default()
        };
    }

    /// Opens the Launcher from any state, at rest: no text, list folded.
    pub fn open_launcher(&mut self) {
        *self = Self {
            view: View::Launcher,
            ..Self::default()
        };
    }

    /// Opens a full page. From another page it keeps that page's origin (`Ctrl+1..4` jumps), and
    /// from the Launcher it keeps the search so `Esc` returns to it.
    pub fn open_page(&mut self) {
        let from = match self.view {
            View::Closed => None,
            View::Overview => Some(Root::Overview),
            View::Launcher => Some(Root::Launcher),
            View::Page { from } => from,
        };
        if from != Some(Root::Launcher) {
            (self.query, self.expanded) = (false, false);
        }
        self.view = View::Page { from };
        self.menu = false;
    }

    /// The Launcher's search changed. Text expands the list; clearing it leaves the list as it is.
    pub fn set_query(&mut self, has_text: bool) {
        if self.view == View::Launcher {
            self.query = has_text;
            self.expanded |= has_text;
        }
    }

    /// The Launcher's list was expanded (Down on the empty bar) or folded.
    pub fn set_expanded(&mut self, expanded: bool) {
        if self.view == View::Launcher {
            self.expanded = expanded;
        }
    }

    pub fn open_menu(&mut self) {
        self.menu = self.view != View::Closed;
    }

    pub fn close_menu(&mut self) {
        self.menu = false;
    }

    /// Closes the panel and forgets every level.
    pub fn close(&mut self) {
        *self = Self::default();
    }

    /// Steps back one level.
    pub fn esc(&mut self) -> Esc {
        let step = match self.view {
            View::Closed => return Esc::Ignored,
            _ if self.menu => Esc::CloseMenu,
            View::Launcher if self.query => Esc::ClearQuery,
            View::Launcher if self.expanded => Esc::FoldList,
            View::Page { from: Some(root) } => Esc::Back(root),
            _ => Esc::ClosePanel,
        };
        match step {
            Esc::CloseMenu => self.menu = false,
            Esc::ClearQuery => self.query = false,
            Esc::FoldList => self.expanded = false,
            Esc::Back(Root::Overview) => self.view = View::Overview,
            Esc::Back(Root::Launcher) => self.view = View::Launcher,
            Esc::ClosePanel | Esc::Ignored => self.close(),
        }
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launcher(query: bool, expanded: bool) -> Nav {
        let mut nav = Nav::default();
        nav.open_launcher();
        nav.set_expanded(expanded);
        nav.set_query(query);
        nav
    }

    #[test]
    fn a_closed_panel_ignores_esc_and_every_change_but_opening() {
        let mut nav = Nav::default();
        assert_eq!(nav.esc(), Esc::Ignored);
        nav.open_menu();
        nav.set_query(true);
        nav.set_expanded(true);
        assert_eq!(nav, Nav::default());
    }

    #[test]
    fn esc_in_the_launcher_closes_the_menu_then_clears_then_folds_then_closes() {
        let mut nav = launcher(true, true);
        nav.open_menu();
        assert!(nav.menu_open() && nav.has_query() && nav.is_expanded());
        assert_eq!(nav.esc(), Esc::CloseMenu);
        assert_eq!(nav.esc(), Esc::ClearQuery);
        assert_eq!(
            (nav.view(), nav.has_query(), nav.is_expanded()),
            (View::Launcher, false, true)
        );
        assert_eq!(nav.esc(), Esc::FoldList);
        assert_eq!((nav.view(), nav.is_expanded()), (View::Launcher, false));
        assert_eq!(nav.esc(), Esc::ClosePanel);
        assert_eq!(nav, Nav::default());
        assert_eq!(nav.esc(), Esc::Ignored);
    }

    #[test]
    fn typing_expands_the_list_and_clearing_keeps_it() {
        let mut nav = launcher(false, false);
        nav.set_query(true);
        assert!(nav.is_expanded());
        nav.set_query(false);
        assert!(nav.is_expanded() && !nav.has_query());
        assert_eq!(launcher(false, true).esc(), Esc::FoldList);
        assert_eq!(launcher(false, false).esc(), Esc::ClosePanel);
    }

    #[test]
    fn esc_on_the_overview_closes_unless_a_menu_is_open() {
        let mut nav = Nav::default();
        nav.open_overview();
        nav.open_menu();
        assert_eq!(nav.esc(), Esc::CloseMenu);
        assert_eq!(nav.view(), View::Overview);
        assert_eq!(nav.esc(), Esc::ClosePanel);
        assert_eq!(nav, Nav::default());
    }

    #[test]
    fn launcher_state_only_changes_in_the_launcher() {
        let mut nav = Nav::default();
        nav.open_overview();
        nav.set_query(true);
        nav.set_expanded(true);
        assert!(!nav.has_query() && !nav.is_expanded());
        nav.open_page();
        nav.set_query(true);
        assert!(!nav.has_query());
    }

    #[test]
    fn a_page_returns_to_the_overview_that_opened_it() {
        let mut nav = Nav::default();
        nav.open_overview();
        nav.open_page();
        assert_eq!(
            nav.view(),
            View::Page {
                from: Some(Root::Overview)
            }
        );
        assert_eq!(nav.esc(), Esc::Back(Root::Overview));
        assert_eq!(nav.view(), View::Overview);
        assert_eq!(nav.esc(), Esc::ClosePanel);
    }

    #[test]
    fn a_page_returns_to_the_search_that_opened_it() {
        let mut nav = launcher(true, true);
        nav.open_menu();
        nav.open_page();
        assert_eq!(
            nav.view(),
            View::Page {
                from: Some(Root::Launcher)
            }
        );
        assert!(!nav.menu_open(), "a page opens with no menu");
        assert_eq!(nav.esc(), Esc::Back(Root::Launcher));
        assert_eq!(
            (nav.view(), nav.has_query(), nav.is_expanded()),
            (View::Launcher, true, true)
        );
        assert_eq!(nav.esc(), Esc::ClearQuery);
    }

    #[test]
    fn jumping_between_pages_keeps_the_first_origin() {
        let mut nav = Nav::default();
        nav.open_overview();
        nav.open_page();
        nav.open_page();
        nav.open_page();
        assert_eq!(nav.esc(), Esc::Back(Root::Overview));

        let mut direct = Nav::default();
        direct.open_page();
        direct.open_page();
        assert_eq!(direct.view(), View::Page { from: None });
        assert_eq!(direct.esc(), Esc::ClosePanel);
        assert_eq!(direct, Nav::default());
    }

    #[test]
    fn a_menu_on_a_page_closes_before_the_page() {
        let mut nav = Nav::default();
        nav.open_overview();
        nav.open_page();
        nav.open_menu();
        assert_eq!(nav.esc(), Esc::CloseMenu);
        assert_eq!(
            nav.view(),
            View::Page {
                from: Some(Root::Overview)
            }
        );
        nav.open_menu();
        nav.close_menu();
        assert_eq!(nav.esc(), Esc::Back(Root::Overview));
    }

    #[test]
    fn opening_a_root_resets_the_levels_above_it() {
        let mut nav = launcher(true, true);
        nav.open_menu();
        nav.open_overview();
        assert_eq!(nav.view(), View::Overview);
        assert!(!nav.menu_open() && !nav.has_query() && !nav.is_expanded());

        let mut nav = launcher(true, true);
        nav.open_page();
        nav.open_launcher();
        assert_eq!(
            (nav.view(), nav.has_query(), nav.is_expanded()),
            (View::Launcher, false, false)
        );
        assert_eq!(
            nav.esc(),
            Esc::ClosePanel,
            "Ctrl+K from a page opens a Launcher at rest"
        );
    }

    #[test]
    fn close_forgets_everything_from_any_state() {
        let mut nav = launcher(true, true);
        nav.open_menu();
        nav.open_page();
        nav.close();
        assert_eq!(nav, Nav::default());
        nav.open_launcher();
        assert_eq!(nav.esc(), Esc::ClosePanel);
    }
}
