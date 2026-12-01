// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/DesignSystem/PopoverMenu.swift (`PopoverMenuItem`, `PopoverMenuContent`, `listExtent`),
// Tinycast/Palette/PaletteScreen.swift (`matching`), Tinycast/Palette/ActionMenuSearchQuery.swift,
// Tinycast/Features/Launcher/UI/AppActionsMenu.swift,
// Tinycast/Features/Launcher/UI/FavoriteActions.swift and
// Tinycast/Features/Calculator/UI/CalculatorCardView.swift (`CalcActionsMenu`), with the tests from
// Tests/ActionMenuSearchTests.swift. AGPL-3.0-or-later.
//
// Changed in the port: a row names its action instead of holding a closure, so the launcher
// runs it and a test can read it. Section titles inside a menu, loading rows and row details
// are left out, because no Islandcast menu has them. So are the rows for deep links,
// uninstalling, quicklinks, snippets and extensions, which Islandcast does not have. The app
// menu, from Tinycast/Palette/RootPaletteView.swift, keeps About, Settings and Quit.

//! What the launcher's menus hold, how typing filters them and how tall they open.

use super::command::Command;
use super::index::{Entry, Kind};
use crate::downloads_extras::inline::{Calculation, ColorFormat, Swatch, Value};
use crate::fuzzy;

/// What choosing a menu row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAction {
    Open,
    ShowInFinder,
    ToggleFavorite,
    MoveFavorite(isize),
    ResetRanking,
    HideFromSearch,
    Restart,
    Quit,
    ForceQuit,
    CopyAnswer,
    PutAnswerInSearchBar,
    CopyCalculation,
    CopyColor(ColorFormat),
    /// One of the launcher's own commands: Settings or About.
    RunCommand(Command),
    QuitIslandcast,
    TextItem(crate::text_items::launcher::ItemAction),
    File(crate::file_search::Action),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    pub title: String,
    /// An SF Symbol name.
    pub symbol: &'static str,
    pub is_enabled: bool,
    pub starts_section: bool,
    /// Drawn one key cap per glyph.
    pub shortcut: Option<&'static str>,
    pub is_destructive: bool,
    pub action: MenuAction,
}

impl MenuItem {
    pub fn new(title: impl Into<String>, symbol: &'static str, action: MenuAction) -> Self {
        Self {
            title: title.into(),
            symbol,
            is_enabled: true,
            starts_section: false,
            shortcut: None,
            is_destructive: false,
            action,
        }
    }

    pub(crate) fn shortcut(mut self, shortcut: &'static str) -> Self {
        self.shortcut = Some(shortcut);
        self
    }

    pub(crate) fn section(mut self) -> Self {
        self.starts_section = true;
        self
    }

    pub(crate) fn destructive(mut self) -> Self {
        self.is_destructive = true;
        self
    }

    /// What the keyboard and pointer may land on; a disabled row only states itself.
    pub fn is_selectable(&self) -> bool {
        self.is_enabled
    }
}

/// A menu's header and rows, built once and consumed by render and keyboard alike.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuContent {
    pub header: Option<String>,
    pub items: Vec<MenuItem>,
}

/// A folded menu query reused for every row title in one menu rebuild.
#[derive(Clone, Debug)]
pub struct SearchQuery {
    needle: Option<fuzzy::Query>,
}

impl SearchQuery {
    pub fn new(text: &str) -> Self {
        let trimmed = text.trim();
        Self {
            needle: (!trimmed.is_empty()).then(|| fuzzy::Query::new(trimmed)),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.needle.is_none()
    }

    pub fn score(&self, candidate: &str) -> Option<i64> {
        match &self.needle {
            None => Some(0),
            Some(needle) => fuzzy::score(needle, candidate),
        }
    }
}

impl MenuContent {
    /// The rows a query keeps and the strongest of them. A section boundary survives even when
    /// the row that carried it is filtered out.
    pub fn matching(&self, query: &SearchQuery) -> (MenuContent, Option<usize>) {
        if query.is_empty() {
            return (self.clone(), None);
        }
        let mut pending_section = false;
        let mut matches: Vec<MenuItem> = Vec::new();
        let mut best: Option<(usize, i64)> = None;
        for original in &self.items {
            if original.starts_section {
                pending_section = true;
            }
            let Some(score) = query.score(&original.title) else {
                continue;
            };
            let mut item = original.clone();
            item.starts_section = pending_section && !matches.is_empty();
            pending_section = false;
            let selectable = item.is_selectable();
            matches.push(item);
            if selectable && score > best.map_or(i64::MIN, |(_, score)| score) {
                best = Some((matches.len() - 1, score));
            }
        }
        let content = MenuContent {
            header: self.header.clone(),
            items: matches,
        };
        (content, best.map(|(index, _)| index))
    }

    /// The height of the rows and of the part shown: `(content, viewport)`. The cap ends
    /// mid-row, never on a separator. `hairline` is one device pixel in points.
    pub fn list_extent(&self, hairline: f64) -> (f64, f64) {
        let capacity = (VISIBLE_ROWS * (ROW_HEIGHT + ROW_SPACING)).round() + self.header_extent();
        let mut offset = self.header_extent();
        let mut fold = 0.0;
        for (index, item) in self.items.iter().enumerate() {
            if index > 0 {
                offset += if item.starts_section {
                    LIST_INSET * 2.0 + hairline
                } else {
                    ROW_SPACING
                };
            }
            let mid_row = (offset + ROW_HEIGHT / 2.0).floor();
            if mid_row <= capacity {
                fold = mid_row;
            }
            offset += ROW_HEIGHT;
        }
        let viewport = if offset > capacity {
            offset.min(fold)
        } else {
            offset
        };
        (offset, viewport)
    }

    pub fn header_extent(&self) -> f64 {
        if self.header.is_some() {
            SECTION_HEADER + 4.0 * 1.5 + ROW_SPACING
        } else {
            0.0
        }
    }
}

pub const ROW_HEIGHT: f64 = 36.0;
pub const ROW_SPACING: f64 = 1.0;
pub const SECTION_HEADER: f64 = 16.0;
pub const VISIBLE_ROWS: f64 = 5.5;
pub const LIST_INSET: f64 = 8.0;

/// What the favorites rows of a menu may do for one row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FavoriteActions {
    pub is_favorite: bool,
    pub can_move_up: bool,
    pub can_move_down: bool,
}

impl FavoriteActions {
    pub(crate) fn items(self) -> Vec<MenuItem> {
        let (title, symbol) = if self.is_favorite {
            ("Remove from Favorites", "star.slash")
        } else {
            ("Add to Favorites", "star")
        };
        let mut items = vec![
            MenuItem::new(title, symbol, MenuAction::ToggleFavorite)
                .section()
                .shortcut("⇧⌘F"),
        ];
        if self.can_move_up {
            items.push(
                MenuItem::new("Move Favorite Up", "arrow.up", MenuAction::MoveFavorite(-1))
                    .shortcut("⌥⌘↑"),
            );
        }
        if self.can_move_down {
            items.push(
                MenuItem::new(
                    "Move Favorite Down",
                    "arrow.down",
                    MenuAction::MoveFavorite(1),
                )
                .shortcut("⌥⌘↓"),
            );
        }
        items
    }
}

/// The ⌘K rows of an entry.
pub fn app_actions(
    app: &Entry,
    running: bool,
    favorites: FavoriteActions,
    has_ranking: bool,
) -> MenuContent {
    if let Some(menu) = app.text_item_menu {
        let mut items: Vec<_> = menu
            .actions()
            .into_iter()
            .map(|row| {
                let item = MenuItem::new(row.title, row.symbol, MenuAction::TextItem(row.action))
                    .shortcut(row.chord);
                match row.action {
                    crate::text_items::launcher::ItemAction::Delete => item.section().destructive(),
                    crate::text_items::launcher::ItemAction::Edit
                    | crate::text_items::launcher::ItemAction::Reveal => item.section(),
                    _ => item,
                }
            })
            .collect();
        items.extend(favorites.items());
        if has_ranking {
            items.push(MenuItem::new(
                "Reset Ranking",
                "arrow.counterclockwise",
                MenuAction::ResetRanking,
            ));
        }
        return MenuContent {
            header: Some(app.name.clone()),
            items,
        };
    }
    let descriptor = app.kind.descriptor();
    let primary_symbol = match app.kind {
        Kind::Application | Kind::Command => "list.dash.header.rectangle",
        Kind::SystemAction => "list.bullet.rectangle",
        Kind::WindowCommand => "macwindow",
        Kind::Quicklink => "link",
        Kind::Snippet => "curlybraces",
    };
    let mut items =
        vec![MenuItem::new(descriptor.open_verb, primary_symbol, MenuAction::Open).shortcut("↵")];
    if descriptor.can_reveal_in_finder {
        items.push(
            MenuItem::new("Show in Finder", "folder", MenuAction::ShowInFinder).shortcut("⌘↵"),
        );
    }
    items.extend(favorites.items());
    if has_ranking {
        items.push(MenuItem::new(
            "Reset Ranking",
            "arrow.counterclockwise",
            MenuAction::ResetRanking,
        ));
    }
    if app.can_hide_from_search() {
        items.push(
            MenuItem::new("Hide from Search", "eye.slash", MenuAction::HideFromSearch)
                .shortcut("⇧⌘H"),
        );
    }
    if running && app.kind == Kind::Application {
        items.push(
            MenuItem::new(
                "Restart Application",
                "arrow.clockwise",
                MenuAction::Restart,
            )
            .section()
            .shortcut("⌘R"),
        );
        items.push(MenuItem::new("Quit Application", "power", MenuAction::Quit).shortcut("⌃⇧Q"));
        items.push(
            MenuItem::new(
                "Force Quit Application",
                "xmark.circle",
                MenuAction::ForceQuit,
            )
            .shortcut("⌃⌥⇧Q"),
        );
    }
    MenuContent {
        header: Some(app.name.clone()),
        items,
    }
}

/// The ⌘K rows of the calculator card.
pub fn calc_actions(result: &Calculation) -> MenuContent {
    let mut items =
        vec![MenuItem::new("Copy Answer", "doc.on.doc", MenuAction::CopyAnswer).shortcut("↵")];
    if matches!(
        result.value,
        Value::Answer {
            chainable: true,
            ..
        }
    ) {
        items.push(
            MenuItem::new(
                "Put Answer in Search Bar",
                "text.cursor",
                MenuAction::PutAnswerInSearchBar,
            )
            .shortcut("⌘↵"),
        );
    }
    items.push(
        MenuItem::new(
            "Copy Calculation",
            "doc.on.doc.fill",
            MenuAction::CopyCalculation,
        )
        .shortcut("⇧⌘↵"),
    );
    MenuContent {
        header: Some(result.expression.clone()),
        items,
    }
}

/// The color card's copy formats, in presentation order.
pub fn color_actions(swatch: &Swatch) -> MenuContent {
    let items = swatch
        .formats()
        .map(|format| {
            let title = match format {
                ColorFormat::Hex => "Copy Hex",
                ColorFormat::HexWithAlpha => "Copy Hex with Alpha",
                ColorFormat::Rgba => "Copy RGBA",
                ColorFormat::Hsl => "Copy HSL",
                ColorFormat::HslWithAlpha => "Copy HSL with Alpha",
                ColorFormat::Oklch => "Copy OKLCH",
            };
            MenuItem::new(title, "doc.on.doc", MenuAction::CopyColor(format))
        })
        .collect();
    MenuContent {
        header: Some(swatch.primary()),
        items,
    }
}

/// The rows behind the button at the bottom left.
pub fn app_menu(version: &str) -> MenuContent {
    MenuContent {
        header: Some(format!("Islandcast v{version}")),
        items: vec![
            MenuItem::new(
                Command::About.name(),
                "info.circle",
                MenuAction::RunCommand(Command::About),
            ),
            MenuItem::new(
                "Settings",
                "gearshape",
                MenuAction::RunCommand(Command::Settings),
            )
            .shortcut("⌘,"),
            MenuItem::new(
                "Quit Islandcast",
                "rectangle.portrait.and.arrow.right",
                MenuAction::QuitIslandcast,
            )
            .section()
            .destructive(),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menu_query_scores_titles_with_the_launcher_matcher() {
        let empty = SearchQuery::new("  \n");
        assert!(empty.is_empty());
        assert!(empty.score("Paste as Plain Text").is_some());

        let plain_text = SearchQuery::new("ptxt");
        assert!(!plain_text.is_empty());
        assert!(plain_text.score("Paste as Plain Text").is_some());
        assert!(plain_text.score("Copy to Clipboard").is_none());
        let ranked = SearchQuery::new("paste");
        assert!(ranked.score("Paste") > ranked.score("Paste as Plain Text"));

        assert!(SearchQuery::new("resume").score("Résumé").is_some());
        assert!(
            SearchQuery::new("  paste  ")
                .score("Paste to Finder")
                .is_some()
        );
    }

    fn sample() -> MenuContent {
        let favorites = FavoriteActions {
            is_favorite: true,
            can_move_up: true,
            can_move_down: false,
        };
        let app = Entry::new("/Applications/Notes.app", "Notes", Kind::Application);
        app_actions(&app, true, favorites, true)
    }

    #[test]
    fn an_application_lists_its_actions_in_the_source_order() {
        let titles: Vec<_> = sample().items.into_iter().map(|item| item.title).collect();
        assert_eq!(
            titles,
            [
                "Open Application",
                "Show in Finder",
                "Remove from Favorites",
                "Move Favorite Up",
                "Reset Ranking",
                "Hide from Search",
                "Restart Application",
                "Quit Application",
                "Force Quit Application",
            ]
        );
    }

    #[test]
    fn filtering_keeps_section_boundaries_and_picks_the_best_row() {
        let (kept, best) = sample().matching(&SearchQuery::new("quit"));
        let titles: Vec<_> = kept.items.iter().map(|item| item.title.as_str()).collect();
        assert_eq!(titles, ["Quit Application", "Force Quit Application"]);
        // The first kept row never opens a section, even though Restart did.
        assert!(!kept.items[0].starts_section);
        assert_eq!(best, Some(0));

        let (kept, _) = sample().matching(&SearchQuery::new("a"));
        let restart = kept
            .items
            .iter()
            .find(|item| item.action == MenuAction::Restart);
        assert!(restart.is_some_and(|item| item.starts_section));
        let (unchanged, best) = sample().matching(&SearchQuery::new(" "));
        assert_eq!(unchanged, sample());
        assert_eq!(best, None);
    }

    #[test]
    fn a_long_menu_folds_mid_row() {
        let (content, viewport) = sample().list_extent(0.5);
        // Header 23, nine rows of 36, six gaps of 1 and two section breaks of 16.5.
        assert_eq!(content, 23.0 + 9.0 * 36.0 + 6.0 + 2.0 * 16.5);
        assert!(viewport < content);
        assert!(viewport <= (5.5_f64 * 37.0).round() + 23.0);
        let short = app_menu("1.0");
        let (content, viewport) = short.list_extent(0.5);
        // Header 23, three rows of 36, one gap of 1 and one section break of 16.5.
        assert_eq!((content, viewport), (148.5, 148.5));
    }
}
