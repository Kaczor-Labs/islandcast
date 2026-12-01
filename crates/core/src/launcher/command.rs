// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Launcher/Model/CommandID.swift and CommandCatalog.swift.
// AGPL-3.0-or-later.
//
// Changed in the port: only the commands Islandcast has are kept, under Islandcast's name.

//! The launcher's own commands: the rows that open Settings and quit the app.

use super::index::{Entry, Kind, caseless_compare};
use crate::IconTint;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Command {
    Settings,
    About,
    Quit,
    SearchEmoji,
}

impl Command {
    pub const ALL: [Self; 4] = [Self::Settings, Self::About, Self::Quit, Self::SearchEmoji];

    /// The entry's id, and the value stored for it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Settings => "command:settings",
            Self::About => "command:about",
            Self::Quit => "command:quit",
            Self::SearchEmoji => "command:search-emoji",
        }
    }

    pub fn for_entry_id(entry_id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|command| command.id() == entry_id)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Settings => "Islandcast Settings",
            Self::About => "About Islandcast",
            Self::Quit => "Quit Islandcast",
            Self::SearchEmoji => "Search Emoji & Symbols",
        }
    }

    pub fn sf_symbol(self) -> &'static str {
        match self {
            Self::Settings => "gearshape.fill",
            Self::About => "info.circle.fill",
            Self::Quit => "power",
            Self::SearchEmoji => "face.smiling.inverse",
        }
    }

    pub fn tint(self) -> IconTint {
        match self {
            Self::Settings | Self::About => IconTint::Gray,
            Self::Quit => IconTint::Red,
            Self::SearchEmoji => IconTint::Orange,
        }
    }
}

/// The commands as entries, sorted by name.
pub fn entries() -> Vec<Entry> {
    let mut entries: Vec<Entry> = Command::ALL
        .iter()
        .map(|command| {
            let mut entry = Entry::new(command.id(), command.name(), Kind::Command);
            entry.alternate_titles = vec![command.name().to_owned()];
            entry
        })
        .collect();
    entries.sort_by(|a, b| caseless_compare(&a.name, &b.name));
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_is_an_entry_that_reads_back() {
        let entries = entries();
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "About Islandcast",
                "Islandcast Settings",
                "Quit Islandcast",
                "Search Emoji & Symbols"
            ]
        );
        for entry in &entries {
            let command = Command::for_entry_id(&entry.id).expect("a command's entry names it");
            assert_eq!(entry.kind, Kind::Command);
            assert!(!command.sf_symbol().is_empty());
        }
        assert_eq!(Command::for_entry_id("command:support"), None);
    }
}
