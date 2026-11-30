use gpui_kit::assets::IconName;
use islandcast_ui::launcher::{
    BlankPage, Calculation, MenuAction, ResultIcon, ResultRow, SearchResult,
};
use islandcast_ui::settings::SystemCommand;

struct Sample {
    id: &'static str,
    title: &'static str,
    alias: &'static str,
    keys: &'static [&'static str],
    kind: Kind,
}

#[derive(Clone, Copy)]
enum Kind {
    Application { running: bool },
    System(IconName),
    Command(IconName),
    Window,
    Quicklink,
}

impl Sample {
    fn row(&self) -> ResultRow {
        let (kind, icon, primary, actions): (_, _, _, &[_]) = match self.kind {
            Kind::Application { running } => (
                "Application",
                if running {
                    ResultIcon::RunningApplication
                } else {
                    ResultIcon::Application
                },
                ("open", "Open Application"),
                if running {
                    &[
                        ("reveal", "Show in Finder"),
                        ("quit", "Quit Application"),
                        ("favorite", "Add to Favorites"),
                        ("copy", "Copy Name"),
                    ]
                } else {
                    &[
                        ("reveal", "Show in Finder"),
                        ("favorite", "Add to Favorites"),
                        ("copy", "Copy Name"),
                    ]
                },
            ),
            Kind::System(icon) => (
                "System Action",
                ResultIcon::System(icon),
                ("run", "Run Action"),
                &[
                    ("alias", "Assign Alias…"),
                    ("shortcut", "Assign Shortcut…"),
                    ("hide", "Hide from Launcher"),
                ],
            ),
            Kind::Command(icon) => (
                "Command",
                ResultIcon::System(icon),
                ("open", "Open Command"),
                &[("alias", "Assign Alias…"), ("shortcut", "Assign Shortcut…")],
            ),
            Kind::Window => (
                "Window Management",
                ResultIcon::System(IconName::PanelsTopLeft),
                ("move", "Move Window"),
                &[("shortcut", "Assign Shortcut…")],
            ),
            Kind::Quicklink => (
                "Quicklink",
                ResultIcon::System(IconName::Link),
                ("open", "Open Link"),
                &[("copy", "Copy Link"), ("edit", "Edit Quicklink")],
            ),
        };
        let row = ResultRow::new(
            self.id,
            self.title,
            kind,
            icon,
            MenuAction::new(primary.0, primary.1),
        )
        .with_keys(self.keys)
        .with_actions(
            actions
                .iter()
                .map(|&(id, label)| MenuAction::new(id, label)),
        );
        let row = if self.alias.is_empty() {
            row
        } else {
            row.with_alias(self.alias)
        };
        if matches!(self.kind, Kind::Quicklink) {
            row.with_subtitle("example.com")
        } else {
            row
        }
    }

    fn rank(&self, query: &str) -> Option<u8> {
        let title = self.title.to_ascii_lowercase();
        if self.alias == query {
            Some(0)
        } else if self.alias.starts_with(query) {
            Some(1)
        } else if title.starts_with(query) {
            Some(2)
        } else if title.split_whitespace().any(|word| word.starts_with(query)) {
            Some(3)
        } else {
            title.contains(query).then_some(4)
        }
    }
}

const fn sample(
    id: &'static str,
    title: &'static str,
    alias: &'static str,
    keys: &'static [&'static str],
    kind: Kind,
) -> Sample {
    Sample {
        id,
        title,
        alias,
        keys,
        kind,
    }
}

const fn app(
    id: &'static str,
    title: &'static str,
    alias: &'static str,
    keys: &'static [&'static str],
    running: bool,
) -> Sample {
    sample(id, title, alias, keys, Kind::Application { running })
}

const fn system(
    id: &'static str,
    title: &'static str,
    alias: &'static str,
    keys: &'static [&'static str],
    icon: IconName,
) -> Sample {
    sample(id, title, alias, keys, Kind::System(icon))
}

const ITEMS: &[Sample] = &[
    app("terminal", "Terminal", "term", &["Hyper", "T"], true),
    app("editor", "Editor", "edit", &["Hyper", "X"], true),
    app("browser", "Browser", "", &[], true),
    app("settings", "System Settings", "set", &["Hyper", ","], false),
    app("passwords", "Passwords", "pass", &["Hyper", "P"], false),
    app("search", "Search", "sea", &["Hyper", "B"], false),
    app("messages", "Messages", "", &[], false),
    app("files", "Files", "", &[], true),
    app("notes", "Notes", "", &[], false),
    app("music", "Music", "", &[], false),
    sample(
        "clipboard",
        "Clipboard History",
        "",
        &[],
        Kind::Command(IconName::Clipboard),
    ),
    sample(
        "emoji",
        "Search Emoji & Symbols",
        "emo",
        &["Hyper", "E"],
        Kind::Command(IconName::Sticker),
    ),
    sample(
        "snippets",
        "Search Snippets",
        "",
        &[],
        Kind::Command(IconName::TextCursorInput),
    ),
    sample(
        "center-third",
        "Center Third",
        "",
        &["⌃", "⌥", "F"],
        Kind::Window,
    ),
    sample("left-half", "Left Half", "", &[], Kind::Window),
    sample("right-half", "Right Half", "", &[], Kind::Window),
    sample("maximize", "Maximize", "", &[], Kind::Window),
    system("toggle-mute", "Toggle Mute", "mute", &[], IconName::VolumeX),
    system(
        "mute-microphone",
        "Mute Microphone",
        "mic",
        &[],
        IconName::MicOff,
    ),
    system("volume-0", "Set Volume to 0%", "v0", &[], IconName::Volume2),
    system(
        "volume-25",
        "Set Volume to 25%",
        "v25",
        &[],
        IconName::Volume2,
    ),
    system(
        "volume-50",
        "Set Volume to 50%",
        "v50",
        &[],
        IconName::Volume2,
    ),
    system(
        "volume-75",
        "Set Volume to 75%",
        "v75",
        &[],
        IconName::Volume2,
    ),
    system(
        "volume-100",
        "Set Volume to 100%",
        "v100",
        &[],
        IconName::Volume2,
    ),
    system("restart", "Restart", "rest", &[], IconName::RotateCw),
    system("shutdown", "Shut Down", "shut", &[], IconName::Power),
    system(
        "stage",
        "Toggle Stage Manager",
        "stage",
        &[],
        IconName::PanelsTopLeft,
    ),
    system("trash", "Show Trash", "tra", &[], IconName::Trash),
    system("empty-trash", "Empty Trash", "emp", &[], IconName::Trash),
    system("eject", "Eject All Disks", "eje", &[], IconName::Eject),
    system(
        "quit-all",
        "Quit All Applications",
        "quit",
        &[],
        IconName::CircleX,
    ),
    system(
        "dismiss-notifications",
        "Dismiss Notifications",
        "not",
        &["Hyper", "N"],
        IconName::BellOff,
    ),
    sample("quicklink", "Example quicklink", "", &[], Kind::Quicklink),
];

pub(crate) fn blank() -> BlankPage {
    BlankPage::new(
        rows(["terminal", "editor", "browser", "settings"]),
        rows(["clipboard", "emoji", "toggle-mute"]),
    )
}

fn rows<const N: usize>(ids: [&'static str; N]) -> Vec<ResultRow> {
    ids.iter()
        .filter_map(|id| ITEMS.iter().find(|item| item.id == *id).map(Sample::row))
        .collect()
}

pub(crate) fn search(query: &str) -> SearchResult {
    let lowercase = query.trim().to_ascii_lowercase();
    let expression = lowercase.replace([' ', '\t'], "").replace(['×', 'x'], "*");
    if expression == "12*4.5" {
        return SearchResult::Calculation(Calculation::new(query, "54"));
    }
    let mut ranked: Vec<_> = ITEMS
        .iter()
        .filter_map(|item| item.rank(&lowercase).map(|rank| (rank, item)))
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    SearchResult::Rows(ranked.into_iter().map(|(_, item)| item.row()).collect())
}

pub(crate) fn system_commands() -> impl Iterator<Item = SystemCommand> {
    ITEMS.iter().filter_map(|item| {
        let Kind::System(icon) = item.kind else {
            return None;
        };
        let command = SystemCommand::new(item.id, item.title, icon)
            .with_alias(item.alias)
            .with_shortcut(item.keys.join(" "));
        Some(if item.id == "shutdown" {
            command.hidden()
        } else {
            command
        })
    })
}

pub(crate) fn result_title(id: &str) -> Option<&'static str> {
    ITEMS
        .iter()
        .find(|item| item.id == id)
        .map(|item| item.title)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_alias_ranks_first() {
        let SearchResult::Rows(rows) = search("V50") else {
            panic!("v50 should find a command")
        };
        assert_eq!(rows.first().map(ResultRow::id), Some("volume-50"));
    }

    #[test]
    fn calculator_example_and_empty_search_are_distinct() {
        assert!(matches!(search("12 × 4.5"), SearchResult::Calculation(_)));
        assert!(matches!(search("zzzz"), SearchResult::Rows(rows) if rows.is_empty()));
    }
}
