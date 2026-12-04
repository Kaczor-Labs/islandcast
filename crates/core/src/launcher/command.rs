// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5 (icons and tints from v0.17.0),
// Tinycast/Features/Launcher/Model/CommandID.swift and CommandCatalog.swift.
// AGPL-3.0-or-later.
//
// Changed in the port: only the commands Islandcast has are kept, under Islandcast's name. Kill
// Process is Islandcast's own.

//! The launcher's own commands: the rows that open Settings and quit the app.

use super::index::{Entry, Kind, caseless_compare};
use crate::IconTint;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Command {
    Settings,
    About,
    Quit,
    SearchEmoji,
    SearchFiles,
    CreateQuicklink,
    SearchQuicklinks,
    ImportQuicklinks,
    ExportQuicklinks,
    SearchSnippets,
    CreateSnippet,
    ClipboardHistory,
    PasteSequentially,
    PastePlainText,
    CopyPath,
    RenameInFinder,
    KillProcess,
    MacTools,
    UndoFinderTweaks,
    NoiseControlAnc,
    NoiseControlTransparency,
    NoiseControlAdaptive,
    NoiseControlOff,
    AiUsage,
    SystemMonitor,
}

impl Command {
    pub const ALL: [Self; 25] = [
        Self::Settings,
        Self::About,
        Self::Quit,
        Self::SearchEmoji,
        Self::SearchFiles,
        Self::CreateQuicklink,
        Self::SearchQuicklinks,
        Self::ImportQuicklinks,
        Self::ExportQuicklinks,
        Self::SearchSnippets,
        Self::CreateSnippet,
        Self::ClipboardHistory,
        Self::PasteSequentially,
        Self::PastePlainText,
        Self::CopyPath,
        Self::RenameInFinder,
        Self::KillProcess,
        Self::MacTools,
        Self::UndoFinderTweaks,
        Self::NoiseControlAnc,
        Self::NoiseControlTransparency,
        Self::NoiseControlAdaptive,
        Self::NoiseControlOff,
        Self::AiUsage,
        Self::SystemMonitor,
    ];

    /// The entry's id, and the value stored for it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Settings => "command:settings",
            Self::About => "command:about",
            Self::Quit => "command:quit",
            Self::SearchEmoji => "command:search-emoji",
            Self::SearchFiles => "command:search-files",
            Self::CreateQuicklink => "command:create-quicklink",
            Self::SearchQuicklinks => "command:search-quicklinks",
            Self::ImportQuicklinks => "command:import-quicklinks",
            Self::ExportQuicklinks => "command:export-quicklinks",
            Self::SearchSnippets => "command:search-snippets",
            Self::CreateSnippet => "command:create-snippet",
            Self::ClipboardHistory => "command:clipboard-history",
            Self::PasteSequentially => "command:paste-sequentially",
            Self::PastePlainText => "command:paste-plain-text",
            Self::CopyPath => "command:copy-path",
            Self::RenameInFinder => "command:finder-rename",
            Self::KillProcess => "command:kill-process",
            Self::MacTools => "command:mac-tools",
            Self::UndoFinderTweaks => "command:mac-tools-undo-finder",
            Self::NoiseControlAnc => "command:noise-control-anc",
            Self::NoiseControlTransparency => "command:noise-control-transparency",
            Self::NoiseControlAdaptive => "command:noise-control-adaptive",
            Self::NoiseControlOff => "command:noise-control-off",
            Self::AiUsage => "command:ai-usage",
            Self::SystemMonitor => "command:system-monitor",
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
            Self::SearchFiles => "Search Files",
            Self::CreateQuicklink => "Create Quicklink",
            Self::SearchQuicklinks => "Search Quicklinks",
            Self::ImportQuicklinks => "Import Quicklinks",
            Self::ExportQuicklinks => "Export Quicklinks",
            Self::SearchSnippets => "Search Snippets",
            Self::CreateSnippet => "Create Snippet",
            Self::ClipboardHistory => "Clipboard History",
            Self::PasteSequentially => "Paste Sequentially",
            Self::PastePlainText => "Paste Plain Text",
            Self::CopyPath => "Copy Path",
            Self::RenameInFinder => "Rename in Finder",
            Self::KillProcess => "Kill Process",
            Self::MacTools => "Mac Tools",
            Self::UndoFinderTweaks => "Mac Tools: Undo All Finder Tweaks",
            Self::NoiseControlAnc => "Noise Control: Active Noise Cancellation",
            Self::NoiseControlTransparency => "Noise Control: Transparency",
            Self::NoiseControlAdaptive => "Noise Control: Adaptive",
            Self::NoiseControlOff => "Noise Control: Off",
            Self::AiUsage => "AI Usage",
            Self::SystemMonitor => "System Monitor",
        }
    }

    pub fn sf_symbol(self) -> &'static str {
        match self {
            Self::Settings => "gearshape.fill",
            Self::About => "info.circle.fill",
            Self::Quit => "power",
            Self::SearchEmoji => "face.smiling.inverse",
            Self::SearchFiles => "doc.text.magnifyingglass",
            Self::CreateQuicklink => "link.badge.plus",
            Self::SearchQuicklinks => "link",
            Self::ImportQuicklinks => "square.and.arrow.down.fill",
            Self::ExportQuicklinks => "square.and.arrow.up.fill",
            Self::SearchSnippets => "curlybraces",
            Self::CreateSnippet => "plus.rectangle.on.rectangle.fill",
            Self::ClipboardHistory => "list.clipboard.fill",
            Self::PasteSequentially => "arrow.right.doc.on.clipboard",
            Self::PastePlainText => "doc.plaintext",
            Self::CopyPath => "doc.on.clipboard",
            Self::RenameInFinder => "pencil",
            Self::KillProcess => "xmark.octagon.fill",
            Self::MacTools => "hammer.fill",
            Self::UndoFinderTweaks => "arrow.uturn.backward.circle.fill",
            Self::NoiseControlAnc
            | Self::NoiseControlTransparency
            | Self::NoiseControlAdaptive
            | Self::NoiseControlOff => "airpodspro",
            Self::AiUsage => "chart.bar.fill",
            Self::SystemMonitor => "gauge.with.dots.needle.67percent",
        }
    }

    pub fn tint(self) -> IconTint {
        match self {
            Self::Settings | Self::About | Self::MacTools | Self::UndoFinderTweaks => {
                IconTint::Gray
            }
            Self::Quit | Self::KillProcess => IconTint::Red,
            Self::SearchEmoji => IconTint::Orange,
            Self::SearchFiles => IconTint::Blue,
            Self::CreateQuicklink => IconTint::Blue,
            Self::SearchQuicklinks => IconTint::Blue,
            Self::ImportQuicklinks => IconTint::Blue,
            Self::ExportQuicklinks => IconTint::Blue,
            Self::SearchSnippets | Self::CreateSnippet => IconTint::Brown,
            Self::ClipboardHistory
            | Self::PasteSequentially
            | Self::PastePlainText
            | Self::CopyPath
            | Self::RenameInFinder => IconTint::Indigo,
            Self::NoiseControlAnc
            | Self::NoiseControlTransparency
            | Self::NoiseControlAdaptive
            | Self::NoiseControlOff => IconTint::Gray,
            Self::AiUsage => IconTint::Purple,
            Self::SystemMonitor => IconTint::Green,
        }
    }

    // Tinycast v0.17.0, Launcher/Model/CommandID.swift:239.
    pub(super) fn suggestion_priority(self) -> Option<i32> {
        match self {
            Self::ClipboardHistory => Some(80),
            Self::SearchFiles => Some(70),
            Self::SearchEmoji => Some(50),
            Self::CreateQuicklink | Self::CreateSnippet => Some(30),
            _ => None,
        }
    }

    /// Words the command is found by and never ranked by.
    pub fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::PasteSequentially => &["clipboard", "paste next", "history"],
            Self::PastePlainText => &["unformatted", "clipboard", "rich text"],
            Self::CopyPath => &["finder", "file", "folder", "url", "link", "document"],
            Self::RenameInFinder => &["rename", "file"],
            Self::KillProcess => &[
                "kill a process",
                "force quit",
                "terminate",
                "end task",
                "pid",
            ],
            Self::MacTools => &["finder", "touch id", "sudo", "hidden files", "path bar"],
            Self::UndoFinderTweaks => &["finder", "revert", "restore", "defaults"],
            Self::NoiseControlAnc
            | Self::NoiseControlTransparency
            | Self::NoiseControlAdaptive
            | Self::NoiseControlOff => &[
                "headphones",
                "airpods",
                "anc",
                "listening mode",
                "bluetooth",
            ],
            Self::AiUsage => &["agents", "quota", "limits", "claude", "codex"],
            Self::SystemMonitor => &[
                "cpu",
                "memory",
                "disk",
                "network",
                "processes",
                "activity",
                "eject",
            ],
            _ => &[],
        }
    }
}

/// The commands as entries, sorted by name.
pub fn entries() -> Vec<Entry> {
    let mut entries: Vec<Entry> = Command::ALL
        .iter()
        .filter(|&&command| command != Command::SearchFiles)
        .map(|command| {
            let mut entry = Entry::new(command.id(), command.name(), Kind::Command);
            entry.alternate_titles = vec![command.name().to_owned()];
            entry.keywords = command
                .keywords()
                .iter()
                .map(|&word| word.to_owned())
                .collect();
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
                "AI Usage",
                "Clipboard History",
                "Copy Path",
                "Create Quicklink",
                "Create Snippet",
                "Export Quicklinks",
                "Import Quicklinks",
                "Islandcast Settings",
                "Kill Process",
                "Mac Tools",
                "Mac Tools: Undo All Finder Tweaks",
                "Noise Control: Active Noise Cancellation",
                "Noise Control: Adaptive",
                "Noise Control: Off",
                "Noise Control: Transparency",
                "Paste Plain Text",
                "Paste Sequentially",
                "Quit Islandcast",
                "Rename in Finder",
                "Search Emoji & Symbols",
                "Search Quicklinks",
                "Search Snippets",
                "System Monitor"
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
