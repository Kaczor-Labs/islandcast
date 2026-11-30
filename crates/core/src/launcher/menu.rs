//! What a row can do: the actions menu's contents, which also name the keyboard shortcuts.

use super::{Calculation, Entry, Kind, SystemAction};

/// One thing the launcher asks the application to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Open the application at this bundle path.
    Open(String),
    ShowInFinder(String),
    Run(SystemAction),
    ToggleFavorite(String),
    /// Swap a favourite with its neighbour this many places away.
    MoveFavorite(String, isize),
    RestartApplication(String),
    QuitApplication(String),
    ForceQuitApplication(String),
    /// Put this text on the clipboard.
    Copy(String),
    /// Replace the search field's text with a calculation's answer.
    UseAnswer(String),
    QuitIslandcast,
}

impl Command {
    /// Whether the launcher shrinks back into the pill once the command is sent.
    pub fn closes_launcher(&self) -> bool {
        !matches!(
            self,
            Self::ToggleFavorite(_) | Self::MoveFavorite(..) | Self::UseAnswer(_)
        )
    }
}

/// One row of a menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    pub title: String,
    /// The system symbol in the row's icon slot.
    pub symbol: &'static str,
    /// The chord that runs the row without opening the menu, one glyph per key; empty for none.
    pub shortcut: &'static str,
    /// A rule is drawn above this row.
    pub starts_section: bool,
    pub destructive: bool,
    pub command: Command,
}

impl MenuItem {
    fn new(title: &str, symbol: &'static str, shortcut: &'static str, command: Command) -> Self {
        Self {
            title: title.to_owned(),
            symbol,
            shortcut,
            starts_section: false,
            destructive: false,
            command,
        }
    }

    fn starting_section(mut self) -> Self {
        self.starts_section = true;
        self
    }
}

/// A menu's header and rows. The first row is the primary action, which Return runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
    pub header: String,
    pub items: Vec<MenuItem>,
}

/// Where an entry sits among the favourites, which decides the move rows it offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FavoritePosition {
    pub index: usize,
    pub count: usize,
}

/// The actions an entry offers. Restart and the two quits appear only for a running application.
pub fn entry_menu(entry: &Entry, running: bool, favorite: Option<FavoritePosition>) -> Menu {
    let id = || entry.id().to_owned();
    let mut items = Vec::new();
    match entry.kind() {
        Kind::Application => {
            items.push(MenuItem::new(
                entry.kind().open_verb(),
                "list.dash.header.rectangle",
                "↵",
                Command::Open(id()),
            ));
            items.push(MenuItem::new(
                "Show in Finder",
                "folder",
                "⌘↵",
                Command::ShowInFinder(id()),
            ));
        }
        Kind::SystemAction(action) => items.push(MenuItem::new(
            entry.kind().open_verb(),
            "list.bullet.rectangle",
            "↵",
            Command::Run(action),
        )),
    }

    let (title, symbol) = if favorite.is_some() {
        ("Remove from Favorites", "star.slash")
    } else {
        ("Add to Favorites", "star")
    };
    items.push(
        MenuItem::new(title, symbol, "⇧⌘F", Command::ToggleFavorite(id())).starting_section(),
    );
    if let Some(position) = favorite {
        if position.index > 0 {
            items.push(MenuItem::new(
                "Move Favorite Up",
                "arrow.up",
                "⌥⌘↑",
                Command::MoveFavorite(id(), -1),
            ));
        }
        if position.index + 1 < position.count {
            items.push(MenuItem::new(
                "Move Favorite Down",
                "arrow.down",
                "⌥⌘↓",
                Command::MoveFavorite(id(), 1),
            ));
        }
    }

    if running && entry.kind() == Kind::Application {
        items.push(
            MenuItem::new(
                "Restart Application",
                "arrow.clockwise",
                "⌘R",
                Command::RestartApplication(id()),
            )
            .starting_section(),
        );
        items.push(MenuItem::new(
            "Quit Application",
            "power",
            "⌃⇧Q",
            Command::QuitApplication(id()),
        ));
        items.push(MenuItem::new(
            "Force Quit Application",
            "xmark.circle",
            "⌃⌥⇧Q",
            Command::ForceQuitApplication(id()),
        ));
    }
    Menu {
        header: entry.title().to_owned(),
        items,
    }
}

/// The actions a calculation offers.
pub fn calculation_menu(calculation: &Calculation) -> Menu {
    let answer = || calculation.answer.clone();
    Menu {
        header: calculation.expression.clone(),
        items: vec![
            MenuItem::new("Copy Answer", "doc.on.doc", "↵", Command::Copy(answer())),
            MenuItem::new(
                "Put Answer in Search Bar",
                "text.cursor",
                "⌘↵",
                Command::UseAnswer(answer()),
            ),
            MenuItem::new(
                "Copy Calculation",
                "doc.on.doc.fill",
                "⇧⌘↵",
                Command::Copy(format!("{} = {}", calculation.expression, answer())),
            ),
        ],
    }
}

/// The menu behind the round button at the panel's bottom left.
pub fn app_menu(version: &str) -> Menu {
    let mut quit = MenuItem::new(
        "Quit Islandcast",
        "rectangle.portrait.and.arrow.right",
        "",
        Command::QuitIslandcast,
    );
    quit.destructive = true;
    Menu {
        header: format!("Islandcast v{version}"),
        items: vec![quit],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(menu: &Menu) -> Vec<&str> {
        menu.items.iter().map(|item| item.title.as_str()).collect()
    }

    #[test]
    fn an_application_opens_first_and_offers_quitting_only_while_running() {
        let entry = Entry::application("/a/mail".into(), "Mail".into());
        let resting = entry_menu(&entry, false, None);
        assert_eq!(resting.header, "Mail");
        assert_eq!(
            titles(&resting),
            ["Open Application", "Show in Finder", "Add to Favorites"]
        );
        assert_eq!(resting.items[0].command, Command::Open("/a/mail".into()));
        assert_eq!(resting.items[0].shortcut, "↵");

        let running = entry_menu(&entry, true, None);
        assert_eq!(
            titles(&running)[3..],
            [
                "Restart Application",
                "Quit Application",
                "Force Quit Application"
            ]
        );
        assert!(running.items[3].starts_section);
    }

    #[test]
    fn a_favourite_moves_only_towards_a_neighbour() {
        let entry = Entry::system_action(SystemAction::LockScreen);
        let position = |index| Some(FavoritePosition { index, count: 3 });
        assert_eq!(
            titles(&entry_menu(&entry, true, position(0))),
            [
                "Run System Action",
                "Remove from Favorites",
                "Move Favorite Down"
            ]
        );
        assert_eq!(
            titles(&entry_menu(&entry, false, position(1)))[2..],
            ["Move Favorite Up", "Move Favorite Down"]
        );
        assert_eq!(
            titles(&entry_menu(&entry, false, position(2)))[2..],
            ["Move Favorite Up"]
        );
    }

    #[test]
    fn shortcuts_are_unique_within_a_menu() {
        let entry = Entry::application("/a/mail".into(), "Mail".into());
        let menu = entry_menu(&entry, true, Some(FavoritePosition { index: 1, count: 3 }));
        let mut shortcuts: Vec<_> = menu.items.iter().map(|item| item.shortcut).collect();
        shortcuts.sort_unstable();
        shortcuts.dedup();
        assert_eq!(shortcuts.len(), menu.items.len());
    }

    #[test]
    fn a_calculation_copies_its_answer_or_the_whole_line() {
        let calculation = Calculation {
            expression: "12 × 4.5".into(),
            answer: "54".into(),
        };
        let menu = calculation_menu(&calculation);
        assert_eq!(menu.items[0].command, Command::Copy("54".into()));
        assert_eq!(menu.items[2].command, Command::Copy("12 × 4.5 = 54".into()));
        assert!(!menu.items[1].command.closes_launcher());
    }
}
