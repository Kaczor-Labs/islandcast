// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Settings/SettingsAnchor.swift. AGPL-3.0-or-later.
//
// Changed in the port: only the sections of the pages Islandcast has are named, with the header
// each page draws, and Islandcast's own pages are added. Titles are not localized, so an anchor
// is a constant.

//! The places on a Settings page a search result can land on.

use super::tab::Tab;

/// One section of a page, named once so the catalog and the page cannot disagree: a search
/// result carries the anchor, and the page draws the same header.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Anchor {
    tab: Tab,
    title: &'static str,
}

// Named `<PAGE>_<SECTION>` throughout, so the constant for a section is guessable from it. A
// page whose rows sit under no header has one anchor, named after the page.
impl Anchor {
    pub const GENERAL_GLOBAL_SHORTCUTS: Self = Self::new(Tab::General, "Global Shortcuts");
    pub const GENERAL_GENERAL: Self = Self::new(Tab::General, "General");
    pub const GENERAL_APPEARANCE: Self = Self::new(Tab::General, "Appearance");
    pub const GENERAL_HYPER_KEY: Self = Self::new(Tab::General, "Hyper Key");
    pub const GENERAL_CALCULATOR: Self = Self::new(Tab::General, "Calculator");
    pub const GENERAL_SEARCH: Self = Self::new(Tab::General, "Search");
    pub const GENERAL_SCRIPT_FOLDER: Self = Self::new(Tab::General, "Script Folder");

    pub const APPLICATIONS_APPLICATIONS: Self = Self::new(Tab::Applications, "Applications");
    pub const APPLICATIONS_SEARCH_SCOPES: Self = Self::new(Tab::Applications, "Search Scopes");

    pub const SYSTEM_ACTIONS_SYSTEM_ACTIONS: Self = Self::new(Tab::SystemActions, "System Actions");

    pub const QUICKLINKS_QUICKLINKS: Self = Self::new(Tab::Quicklinks, "Quicklinks");
    pub const QUICKLINKS_COMMANDS: Self = Self::new(Tab::Quicklinks, "Commands");
    pub const QUICKLINKS_BEHAVIOUR: Self = Self::new(Tab::Quicklinks, "Behaviour");
    pub const QUICKLINKS_IMPORT_EXPORT: Self = Self::new(Tab::Quicklinks, "Import & Export");

    pub const CLIPBOARD_CLIPBOARD: Self = Self::new(Tab::Clipboard, "Clipboard");
    pub const CLIPBOARD_COMMANDS: Self = Self::new(Tab::Clipboard, "Commands");
    pub const CLIPBOARD_HISTORY: Self = Self::new(Tab::Clipboard, "History");
    pub const CLIPBOARD_EXCLUDED_APPLICATIONS: Self =
        Self::new(Tab::Clipboard, "Excluded Applications");

    pub const SNIPPETS_SNIPPETS: Self = Self::new(Tab::Snippets, "Snippets");
    pub const SNIPPETS_COMMANDS: Self = Self::new(Tab::Snippets, "Commands");
    pub const SNIPPETS_LIBRARY: Self = Self::new(Tab::Snippets, "Library");

    pub const WINDOW_MANAGEMENT_WINDOW_MANAGEMENT: Self =
        Self::new(Tab::WindowManagement, "Window Management");
    pub const WINDOW_MANAGEMENT_OPTIONS: Self = Self::new(Tab::WindowManagement, "Options");
    pub const WINDOW_MANAGEMENT_CUSTOM_SIZES: Self =
        Self::new(Tab::WindowManagement, "Custom Sizes");

    pub const FILE_SEARCH: Self = Self::new(Tab::FileSearch, "File Search");
    pub const FILE_SEARCH_ACCESS: Self = Self::new(Tab::FileSearch, "Full Disk Access");
    pub const FILE_SEARCH_INDEX: Self = Self::new(Tab::FileSearch, "Index");
    pub const FILE_SEARCH_COMMANDS: Self = Self::new(Tab::FileSearch, "Commands");
    pub const FILE_SEARCH_SCOPES: Self = Self::new(Tab::FileSearch, "Search Scopes");
    pub const FILE_SEARCH_IGNORES: Self = Self::new(Tab::FileSearch, "Ignore Patterns");

    pub const EMOJI_COMMANDS: Self = Self::new(Tab::Emoji, "Commands");
    pub const EMOJI_APPEARANCE: Self = Self::new(Tab::Emoji, "Appearance");

    pub const BACKUP_EXPORT: Self = Self::new(Tab::Backup, "Export");
    pub const BACKUP_NOT_INCLUDED: Self = Self::new(Tab::Backup, "Not Included");
    pub const BACKUP_RESTORE: Self = Self::new(Tab::Backup, "Restore");

    pub const ABOUT_LINKS: Self = Self::new(Tab::About, "Links");

    pub const ISLAND: Self = Self::new(Tab::Island, "Island");
    pub const ISLAND_APPEARANCE: Self = Self::new(Tab::Island, "Appearance");
    pub const ISLAND_NOTICES: Self = Self::new(Tab::Island, "Notices");
    pub const ISLAND_DAY: Self = Self::new(Tab::Island, "Day");
    pub const ISLAND_ALARMS: Self = Self::new(Tab::Island, "Alarms");
    pub const KEYBOARD_MOUSE: Self = Self::new(Tab::KeyboardMouse, "Keyboard & Mouse");
    pub const DOWNLOADS_TRANSCRIPTION: Self = Self::new(Tab::Downloads, "Transcription Model");
    pub const DISPLAY_SOUND_DISPLAY: Self = Self::new(Tab::DisplaySound, "Display");
    pub const DISPLAY_SOUND_SOUND: Self = Self::new(Tab::DisplaySound, "Sound");
    pub const DICTATION: Self = Self::new(Tab::Dictation, "Dictation");
    pub const DICTATION_OPTIONS: Self = Self::new(Tab::Dictation, "Options");
    pub const CAPTURE: Self = Self::new(Tab::Capture, "Capture");
    pub const CLIPBOARD_FILES_CLIPBOARD: Self = Self::new(Tab::ClipboardFiles, "Clipboard");
    pub const CLIPBOARD_FILES_FINDER: Self = Self::new(Tab::ClipboardFiles, "Finder");
    pub const CLIPBOARD_FILES_ARCHIVES: Self = Self::new(Tab::ClipboardFiles, "Archives");
    pub const CLIPBOARD_FILES_ARCHIVE_COMMANDS: Self =
        Self::new(Tab::ClipboardFiles, "Archive Commands");
    pub const DOWNLOADS: Self = Self::new(Tab::Downloads, "Downloads");
    pub const SMALL_TOOLS: Self = Self::new(Tab::SmallTools, "Small Tools");
    pub const SMALL_TOOLS_CALCULATOR: Self = Self::new(Tab::SmallTools, "Calculator");
    pub const SMALL_TOOLS_TIMER: Self = Self::new(Tab::SmallTools, "Timer");
    pub const SCRIPT_COMMANDS: Self = Self::new(Tab::ScriptCommands, "Script Commands");
    pub const MAC_TOOLS_FINDER: Self = Self::new(Tab::MacTools, "Finder");
    pub const MAC_TOOLS_SECURITY: Self = Self::new(Tab::MacTools, "Security");

    const fn new(tab: Tab, title: &'static str) -> Self {
        Self { tab, title }
    }

    pub const fn tab(self) -> Tab {
        self.tab
    }

    /// The section's own header text, which is also what a result's breadcrumb reads.
    pub const fn title(self) -> &'static str {
        self.title
    }
}

/// Where a search result lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Section(Anchor),
    /// The row's visible title, which is also the catalog entry's: they are the same string.
    Row(Anchor, &'static str),
}

impl Target {
    pub const fn anchor(self) -> Anchor {
        match self {
            Self::Section(anchor) | Self::Row(anchor, _) => anchor,
        }
    }

    pub const fn tab(self) -> Tab {
        self.anchor().tab()
    }
}

/// One jump asked for by a search result. The token is what makes picking the same result twice
/// scroll and pulse again, where two equal targets would compare equal and do nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollRequest {
    target: Target,
    token: u64,
}

impl ScrollRequest {
    pub(super) const fn new(target: Target, token: u64) -> Self {
        Self { target, token }
    }

    pub const fn target(self) -> Target {
        self.target
    }
}
