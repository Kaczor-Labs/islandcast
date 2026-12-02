// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5 (icons and tints from v0.17.0),
// Tinycast/Features/Settings/SettingsTab.swift. AGPL-3.0-or-later.
//
// Changed in the port: only the pages Islandcast has are kept, and its own pages join the
// source's section whose pages are of the same kind.

//! The Settings pages and the sidebar sections that group them.

use crate::IconTint;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    General,
    Island,
    AiUsage,
    Applications,
    SystemActions,
    ScriptCommands,
    Quicklinks,
    Clipboard,
    ClipboardFiles,
    Snippets,
    FileSearch,
    WindowManagement,
    KeyboardMouse,
    DisplaySound,
    Emoji,
    Capture,
    Dictation,
    Downloads,
    Transcription,
    SmallTools,
    MacTools,
    Backup,
    About,
}

impl Tab {
    pub const ALL: [Self; 23] = [
        Self::General,
        Self::Island,
        Self::AiUsage,
        Self::Applications,
        Self::SystemActions,
        Self::ScriptCommands,
        Self::Quicklinks,
        Self::Clipboard,
        Self::ClipboardFiles,
        Self::Snippets,
        Self::FileSearch,
        Self::WindowManagement,
        Self::KeyboardMouse,
        Self::DisplaySound,
        Self::Emoji,
        Self::Capture,
        Self::Dictation,
        Self::Downloads,
        Self::Transcription,
        Self::SmallTools,
        Self::MacTools,
        Self::Backup,
        Self::About,
    ];

    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tab| tab.slug() == slug)
    }

    /// Spelled out, so renaming a case never breaks a saved link.
    pub fn slug(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Backup => "backup",
            Self::Applications => "applications",
            Self::SystemActions => "system-actions",
            Self::About => "about",
            Self::KeyboardMouse => "keyboard-mouse",
            Self::DisplaySound => "display-sound",
            Self::Emoji => "emoji",
            Self::WindowManagement => "window-management",
            Self::Capture => "capture",
            Self::Dictation => "dictation",
            Self::Quicklinks => "quicklinks",
            Self::Snippets => "snippets",
            Self::FileSearch => "file-search",
            Self::Clipboard => "clipboard",
            Self::ClipboardFiles => "clipboard-files",
            Self::Downloads => "downloads",
            Self::Transcription => "transcription",
            Self::SmallTools => "small-tools",
            Self::MacTools => "mac-tools",
            Self::ScriptCommands => "script-commands",
            Self::Island => "island",
            Self::AiUsage => "ai-usage",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Backup => "Backup",
            Self::Applications => "Applications",
            Self::SystemActions => "System Actions",
            Self::About => "About",
            Self::KeyboardMouse => "Keyboard & Mouse",
            Self::DisplaySound => "Display & Sound",
            Self::Emoji => "Emoji & Symbols",
            Self::WindowManagement => "Window Management",
            Self::Capture => "Capture",
            Self::Dictation => "Dictation",
            Self::Quicklinks => "Quicklinks",
            Self::Snippets => "Snippets",
            Self::FileSearch => "File Search",
            Self::Clipboard => "Clipboard",
            Self::ClipboardFiles => "Clipboard & Files",
            Self::Downloads => "Downloads",
            Self::Transcription => "Transcription",
            Self::SmallTools => "Small Tools",
            Self::MacTools => "Mac Tools",
            Self::ScriptCommands => "Script Commands",
            Self::Island => "Island",
            Self::AiUsage => "AI Usage",
        }
    }

    pub fn system_image(self) -> &'static str {
        match self {
            Self::General => "switch.2",
            Self::Backup => "arrow.up.arrow.down.circle.fill",
            Self::Applications => "square.grid.2x2.fill",
            Self::SystemActions => "bolt.fill",
            Self::About => "info.circle.fill",
            Self::KeyboardMouse => "keyboard",
            Self::DisplaySound => "speaker.wave.2",
            Self::Emoji => "face.smiling.inverse",
            Self::WindowManagement => "macwindow",
            Self::Capture => "camera.viewfinder",
            Self::Dictation => "mic.fill",
            Self::Quicklinks => "link",
            Self::Snippets => "curlybraces",
            Self::FileSearch => "doc.text.magnifyingglass",
            Self::Clipboard => "list.clipboard.fill",
            Self::ClipboardFiles => "doc.on.clipboard.fill",
            Self::Downloads => "arrow.down.circle.fill",
            Self::Transcription => "waveform",
            Self::SmallTools => "wrench.and.screwdriver.fill",
            Self::MacTools => "hammer.fill",
            Self::ScriptCommands => "terminal.fill",
            Self::Island => "capsule.fill",
            Self::AiUsage => "chart.bar.fill",
        }
    }

    pub fn tint(self) -> IconTint {
        match self {
            Self::General | Self::About => IconTint::Gray,
            Self::Applications | Self::Backup => IconTint::Cyan,
            Self::SystemActions => IconTint::Orange,
            Self::KeyboardMouse => IconTint::Graphite,
            Self::DisplaySound => IconTint::Gray,
            Self::Emoji => IconTint::Orange,
            Self::WindowManagement => IconTint::Mint,
            Self::Capture => IconTint::Blue,
            Self::Dictation => IconTint::Purple,
            Self::Quicklinks | Self::FileSearch => IconTint::Blue,
            Self::Snippets => IconTint::Brown,
            Self::Clipboard | Self::ClipboardFiles => IconTint::Indigo,
            Self::Downloads => IconTint::Cyan,
            Self::Transcription => IconTint::Indigo,
            Self::SmallTools | Self::MacTools => IconTint::Gray,
            Self::ScriptCommands => IconTint::Graphite,
            Self::Island => IconTint::Gray,
            Self::AiUsage => IconTint::Purple,
        }
    }
}

/// Declaration order is display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    General,
    Launcher,
    Features,
    Advanced,
}

impl Section {
    pub const ALL: [Self; 4] = [
        Self::General,
        Self::Launcher,
        Self::Features,
        Self::Advanced,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Launcher => "Launcher",
            Self::Features => "Features",
            Self::Advanced => "Advanced",
        }
    }

    pub fn tabs(self) -> &'static [Tab] {
        match self {
            // The app's own surface, as General and Permissions are.
            Self::General => &[Tab::General, Tab::Island, Tab::AiUsage],
            // Script Commands is the source's Commands page, where the source puts it.
            Self::Launcher => &[
                Tab::Applications,
                Tab::SystemActions,
                Tab::ScriptCommands,
                Tab::Quicklinks,
            ],
            // Each page beside the one closest to it.
            Self::Features => &[
                Tab::Clipboard,
                Tab::ClipboardFiles,
                Tab::Snippets,
                Tab::FileSearch,
                Tab::WindowManagement,
                Tab::KeyboardMouse,
                Tab::DisplaySound,
                Tab::Emoji,
                Tab::Capture,
                Tab::Dictation,
                Tab::Downloads,
                Tab::Transcription,
                Tab::SmallTools,
                Tab::MacTools,
            ],
            Self::Advanced => &[Tab::Backup, Tab::About],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_sits_in_exactly_one_section_and_reads_back_from_its_slug() {
        let listed: Vec<Tab> = Section::ALL
            .iter()
            .flat_map(|section| section.tabs().iter().copied())
            .collect();
        assert_eq!(listed, Tab::ALL);
        for tab in Tab::ALL {
            assert_eq!(Tab::from_slug(tab.slug()), Some(tab));
            assert!(!tab.title().is_empty() && !tab.system_image().is_empty());
        }
    }
}
