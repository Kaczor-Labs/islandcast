// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Settings/SettingsTab.swift. AGPL-3.0-or-later.
//
// Changed in the port: only the pages Islandcast has are kept, and its own pages are added in
// a section of their own.

//! The Settings pages and the sidebar sections that group them.

use crate::IconTint;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    General,
    Backup,
    About,
    Applications,
    SystemActions,
    Quicklinks,
    Clipboard,
    Snippets,
    FileSearch,
    WindowManagement,
    Emoji,
    Island,
    KeyboardMouse,
    Dictation,
    DisplaySound,
    Capture,
    ClipboardFiles,
    Downloads,
    SmallTools,
    ScriptCommands,
}

impl Tab {
    pub const ALL: [Self; 20] = [
        Self::General,
        Self::Backup,
        Self::About,
        Self::Applications,
        Self::SystemActions,
        Self::Quicklinks,
        Self::Clipboard,
        Self::Snippets,
        Self::FileSearch,
        Self::WindowManagement,
        Self::Emoji,
        Self::Island,
        Self::KeyboardMouse,
        Self::Dictation,
        Self::DisplaySound,
        Self::Capture,
        Self::ClipboardFiles,
        Self::Downloads,
        Self::SmallTools,
        Self::ScriptCommands,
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
            Self::Quicklinks => "quicklinks",
            Self::Snippets => "snippets",
            Self::FileSearch => "file-search",
            Self::Clipboard => "clipboard",
            Self::ClipboardFiles => "clipboard-files",
            Self::Downloads => "downloads",
            Self::SmallTools => "small-tools",
            Self::ScriptCommands => "script-commands",
            Self::Dictation => "dictation",
            Self::Island => "island",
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
            Self::Quicklinks => "Quicklinks",
            Self::Snippets => "Snippets",
            Self::FileSearch => "File Search",
            Self::Clipboard => "Clipboard",
            Self::ClipboardFiles => "Clipboard & Files",
            Self::Downloads => "Downloads",
            Self::SmallTools => "Small Tools",
            Self::ScriptCommands => "Script Commands",
            Self::Dictation => "Dictation",
            Self::Island => "Island",
        }
    }

    pub fn system_image(self) -> &'static str {
        match self {
            Self::General => "switch.2",
            Self::Backup => "arrow.up.arrow.down",
            Self::Applications => "square.grid.2x2.fill",
            Self::SystemActions => "bolt.fill",
            Self::About => "info.circle.fill",
            Self::KeyboardMouse => "keyboard",
            Self::DisplaySound => "speaker.wave.2",
            Self::Emoji => "face.smiling.inverse",
            Self::WindowManagement => "macwindow",
            Self::Capture => "camera.viewfinder",
            Self::Quicklinks => "link",
            Self::Snippets => "curlybraces",
            Self::FileSearch => "doc.text.magnifyingglass",
            Self::Clipboard => "list.clipboard.fill",
            Self::ClipboardFiles => "doc.on.clipboard.fill",
            Self::Downloads => "arrow.down.circle.fill",
            Self::SmallTools => "wrench.and.screwdriver.fill",
            Self::ScriptCommands => "terminal.fill",
            Self::Dictation => "waveform",
            Self::Island => "capsule.fill",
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
            Self::WindowManagement => IconTint::Cyan,
            Self::Capture => IconTint::Blue,
            Self::Quicklinks | Self::FileSearch => IconTint::Blue,
            Self::Snippets => IconTint::Orange,
            Self::Clipboard | Self::ClipboardFiles => IconTint::Indigo,
            Self::Downloads => IconTint::Cyan,
            Self::SmallTools => IconTint::Gray,
            Self::ScriptCommands => IconTint::Gray,
            Self::Dictation => IconTint::Cyan,
            Self::Island => IconTint::Gray,
        }
    }
}

/// Declaration order is display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    General,
    Launcher,
    Features,
    Islandcast,
    Advanced,
}

impl Section {
    pub const ALL: [Self; 5] = [
        Self::General,
        Self::Launcher,
        Self::Features,
        Self::Islandcast,
        Self::Advanced,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Launcher => "Launcher",
            Self::Features => "Features",
            Self::Islandcast => "Islandcast",
            Self::Advanced => "Advanced",
        }
    }

    pub fn tabs(self) -> &'static [Tab] {
        match self {
            Self::General => &[Tab::General, Tab::Backup, Tab::About],
            Self::Launcher => &[Tab::Applications, Tab::SystemActions, Tab::Quicklinks],
            Self::Features => &[
                Tab::Clipboard,
                Tab::Snippets,
                Tab::FileSearch,
                Tab::WindowManagement,
                Tab::Emoji,
            ],
            Self::Islandcast => &[
                Tab::Island,
                Tab::KeyboardMouse,
                Tab::Dictation,
                Tab::DisplaySound,
                Tab::Capture,
                Tab::ClipboardFiles,
                Tab::Downloads,
                Tab::SmallTools,
                Tab::ScriptCommands,
            ],
            Self::Advanced => &[],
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
