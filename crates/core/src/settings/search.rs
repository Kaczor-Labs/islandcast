// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Settings/SettingsSearchCatalog.swift. AGPL-3.0-or-later.
//
// Changed in the port: the index lists the pages Islandcast has and, on each, the rows the page
// draws; a row the source keeps from its user is not listed. Islandcast's own pages are listed
// after the ported ones: a page, then its main switches, with the words of a switch's options and
// commands riding on the switch. A row the port draws as a button lands on its section. Titles
// are not localized, so a row needs no localization key among its keywords.

//! What Settings offers to search, and how a query ranks it.

use super::anchor::{Anchor, Target};
use super::tab::Tab;
use crate::fuzzy::{self, Query};
use crate::launcher::system_action::SystemAction;

/// How many results the sidebar lists.
pub const RESULT_LIMIT: usize = 50;

/// One thing a query can find: a page, a section of one or a single setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Entry {
    tab: Tab,
    target: Option<Target>,
    title: &'static str,
    keywords: &'static [&'static str],
}

impl Entry {
    /// One setting, which its page draws as a row with this title. Taking the page from the
    /// anchor is what makes a row filed under the wrong page unwritable.
    const fn row(anchor: Anchor, title: &'static str, keywords: &'static [&'static str]) -> Self {
        Self {
            tab: anchor.tab(),
            target: Some(Target::Row(anchor, title)),
            title,
            keywords,
        }
    }

    /// A whole section, for a result no single row answers: a list, or a group of commands.
    const fn group(anchor: Anchor, title: &'static str, keywords: &'static [&'static str]) -> Self {
        Self {
            tab: anchor.tab(),
            target: Some(Target::Section(anchor)),
            title,
            keywords,
        }
    }

    const fn system_action(action: SystemAction) -> Self {
        Self::row(Anchor::SYSTEM_ACTIONS_SYSTEM_ACTIONS, action.name(), &[])
    }

    const fn pane(tab: Tab, keywords: &'static [&'static str]) -> Self {
        Self {
            tab,
            target: None,
            title: tab.title(),
            keywords,
        }
    }

    pub const fn tab(&self) -> Tab {
        self.tab
    }

    /// Where picking this result lands; `None` for the page itself, which is its own result.
    pub const fn target(&self) -> Option<Target> {
        self.target
    }

    pub const fn title(&self) -> &'static str {
        self.title
    }

    pub const fn keywords(&self) -> &'static [&'static str] {
        self.keywords
    }

    pub fn anchor(&self) -> Option<Anchor> {
        self.target.map(Target::anchor)
    }

    /// Stable across queries, so a list can key a result's row by it.
    pub fn id(&self) -> String {
        let section = self.anchor().map_or("", Anchor::title);
        format!("{}/{section}/{}", self.tab.title(), self.title)
    }

    /// The page, then the section when it is not named after the page.
    pub fn breadcrumb(&self) -> String {
        let page = self.tab.title();
        match self.anchor() {
            Some(anchor) if anchor.title() != page => format!("{page} › {}", anchor.title()),
            _ => page.to_owned(),
        }
    }
}

/// The entries a query finds, best first, at most `limit` of them.
pub fn results(raw: &str, limit: usize) -> Vec<Entry> {
    let terms: Vec<Query> = raw.split_whitespace().map(Query::new).collect();
    if terms.is_empty() {
        return Vec::new();
    }
    // Catalog order is the tie-break, so results don't reshuffle between equal-scoring rows.
    let mut hits: Vec<(i64, usize)> = ENTRIES
        .iter()
        .enumerate()
        .filter_map(|(rank, entry)| Some((score(&terms, entry)?, rank)))
        .collect();
    hits.sort_by(|left, right| right.0.cmp(&left.0).then(left.1.cmp(&right.1)));
    hits.into_iter()
        .take(limit)
        .map(|(_, rank)| ENTRIES[rank])
        .collect()
}

/// Every term must land somewhere; a term matched in the title outranks one found off it.
fn score(terms: &[Query], entry: &Entry) -> Option<i64> {
    let mut title_score = 0;
    let mut title_matches = 0;
    for term in terms {
        if let Some(hit) = fuzzy::score(term, entry.title) {
            title_matches += 1;
            title_score += hit;
            continue;
        }
        let found_off_title = entry
            .keywords
            .iter()
            .any(|keyword| fuzzy::score(term, keyword).is_some())
            || fuzzy::score(term, &entry.breadcrumb()).is_some();
        if !found_off_title {
            return None;
        }
    }
    let band = if title_matches == terms.len() {
        2_000_000
    } else if title_matches > 0 {
        1_000_000
    } else {
        0
    };
    // A page outranks its own rows, so a bare "clipboard" lands on the page, not on a row.
    let page = if entry.target.is_none() { 500_000 } else { 0 };
    Some(band + title_score + page)
}

/// The index. Hand-written: a page can't be asked what rows it holds, so a new row is searchable
/// only once it is listed here. Page order, then section order within a page, so this reads as a
/// table of contents.
pub static ENTRIES: &[Entry] = &[
    // General
    Entry::pane(Tab::General, &["preferences", "settings"]),
    Entry::row(
        Anchor::GENERAL_GLOBAL_SHORTCUTS,
        "Show Launcher",
        &["hotkey", "shortcut", "summon", "palette"],
    ),
    Entry::row(
        Anchor::GENERAL_GENERAL,
        "Launch at login",
        &["startup", "login item", "start", "boot"],
    ),
    Entry::row(
        Anchor::GENERAL_GENERAL,
        "Pop to Root Search",
        &["reset", "timeout", "back"],
    ),
    Entry::row(
        Anchor::GENERAL_GENERAL,
        "Escape Key Behavior",
        &["escape", "esc", "back", "close", "navigate"],
    ),
    Entry::row(
        Anchor::GENERAL_APPEARANCE,
        "Show animations",
        &[
            "motion",
            "transitions",
            "reduce motion",
            "effects",
            "instant",
        ],
    ),
    Entry::row(
        Anchor::GENERAL_HYPER_KEY,
        "Hyper Key",
        &["modifier", "remap", "caps lock", "capslock"],
    ),
    Entry::row(
        Anchor::GENERAL_HYPER_KEY,
        "Quick Press",
        &["tap", "escape", "single press"],
    ),
    Entry::row(
        Anchor::GENERAL_HYPER_KEY,
        "Include Shift (⇧)",
        &["modifier", "chord"],
    ),
    Entry::row(
        Anchor::GENERAL_HYPER_KEY,
        "Secure Input Compatibility",
        &["password", "secure input", "right control"],
    ),
    Entry::row(
        Anchor::GENERAL_CALCULATOR,
        "Number format",
        &[
            "decimal",
            "comma",
            "separator",
            "locale",
            "region",
            "thousands",
        ],
    ),
    Entry::row(
        Anchor::GENERAL_CALCULATOR,
        "Exchange rates",
        &["currency", "convert", "refresh"],
    ),
    Entry::row(
        Anchor::GENERAL_SEARCH,
        "Show suggestions",
        &["frequent", "recent", "recommended", "empty", "root search"],
    ),
    Entry::row(
        Anchor::GENERAL_SEARCH,
        "Search sensitivity",
        &[
            "fuzzy",
            "strict",
            "loose",
            "matching",
            "typo",
            "root search",
        ],
    ),
    Entry::row(
        Anchor::GENERAL_SEARCH,
        "Learned ranking",
        &["reset", "history", "order", "privacy"],
    ),
    Entry::row(
        Anchor::GENERAL_SCRIPT_FOLDER,
        "Commands folder",
        &["script commands", "raycast", "scripts", "reload"],
    ),
    // Applications
    Entry::pane(Tab::Applications, &["apps", "index", "launcher"]),
    Entry::row(
        Anchor::APPLICATIONS_APPLICATIONS,
        "Enable Applications",
        &["hide apps", "visibility"],
    ),
    Entry::group(
        Anchor::APPLICATIONS_SEARCH_SCOPES,
        "Search Scopes",
        &["folders", "indexed", "locations", "add folder"],
    ),
    Entry::group(
        Anchor::APPLICATIONS_APPLICATIONS,
        "Aliases and shortcuts",
        &["alias", "hotkey", "per app", "hide"],
    ),
    // System Actions
    Entry::pane(
        Tab::SystemActions,
        &["sleep", "lock", "restart", "shut down", "empty trash"],
    ),
    Entry::row(
        Anchor::SYSTEM_ACTIONS_SYSTEM_ACTIONS,
        "Enable System Actions",
        &["hide", "visibility"],
    ),
    Entry::system_action(SystemAction::HideOtherApps),
    Entry::system_action(SystemAction::LogOut),
    Entry::system_action(SystemAction::ShowDesktop),
    Entry::system_action(SystemAction::ShowScreenSaver),
    Entry::system_action(SystemAction::Sleep),
    Entry::system_action(SystemAction::ToggleBluetooth),
    Entry::system_action(SystemAction::ToggleHiddenFiles),
    Entry::system_action(SystemAction::ToggleMicrophoneMute),
    Entry::system_action(SystemAction::ToggleStageManager),
    Entry::system_action(SystemAction::ToggleAppearance),
    Entry::system_action(SystemAction::UnhideAllApps),
    // Quicklinks
    Entry::pane(Tab::Quicklinks, &["url", "bookmark", "link"]),
    Entry::row(
        Anchor::QUICKLINKS_QUICKLINKS,
        "Enable quicklinks",
        &["url", "bookmark"],
    ),
    Entry::row(
        Anchor::QUICKLINKS_QUICKLINKS,
        "Add Quicklink",
        &["new", "url", "bookmark", "alias"],
    ),
    Entry::group(
        Anchor::QUICKLINKS_COMMANDS,
        "Quicklink commands",
        &["shortcut", "launcher", "search", "import", "export"],
    ),
    Entry::row(
        Anchor::QUICKLINKS_BEHAVIOUR,
        "Open in a new window",
        &["browser", "tab"],
    ),
    Entry::row(
        Anchor::QUICKLINKS_BEHAVIOUR,
        "Pass selected text as argument",
        &["selection", "hotkey", "shortcut", "argument"],
    ),
    Entry::row(
        Anchor::QUICKLINKS_BEHAVIOUR,
        "Confirm before deleting",
        &["ask", "delete", "prompt"],
    ),
    Entry::row(
        Anchor::QUICKLINKS_IMPORT_EXPORT,
        "Import quicklinks",
        &["json", "restore"],
    ),
    Entry::row(
        Anchor::QUICKLINKS_IMPORT_EXPORT,
        "Export quicklinks",
        &["json", "backup"],
    ),
    // Clipboard
    Entry::pane(Tab::Clipboard, &["paste", "history", "copy", "pasteboard"]),
    Entry::row(
        Anchor::CLIPBOARD_CLIPBOARD,
        "Enable Clipboard History",
        &["disable", "turn off", "monitor", "record", "privacy"],
    ),
    Entry::group(
        Anchor::CLIPBOARD_COMMANDS,
        "Clipboard commands",
        &["shortcut", "hotkey", "launcher", "paste", "browser"],
    ),
    Entry::row(
        Anchor::CLIPBOARD_COMMANDS,
        "Paste Sequentially",
        &["shortcut", "hotkey", "paste next", "history"],
    ),
    Entry::row(
        Anchor::CLIPBOARD_HISTORY,
        "Keep history for",
        &["retention", "delete", "privacy", "expire"],
    ),
    Entry::row(
        Anchor::CLIPBOARD_HISTORY,
        "Search text in images and PDFs",
        &[
            "OCR",
            "recognize",
            "scan",
            "screenshot",
            "background",
            "idle",
        ],
    ),
    Entry::row(
        Anchor::CLIPBOARD_HISTORY,
        "Default action",
        &["enter", "return", "paste", "copy", "primary"],
    ),
    Entry::group(
        Anchor::CLIPBOARD_EXCLUDED_APPLICATIONS,
        "Excluded Applications",
        &["exclude", "password manager", "ignore", "privacy"],
    ),
    Entry::row(
        Anchor::CLIPBOARD_EXCLUDED_APPLICATIONS,
        "Clear history",
        &["delete", "erase", "wipe"],
    ),
    // Snippets
    Entry::pane(
        Tab::Snippets,
        &["expansion", "keyword", "text replacement", "template"],
    ),
    Entry::row(
        Anchor::SNIPPETS_SNIPPETS,
        "Enable snippets",
        &["expansion", "keystrokes", "accessibility"],
    ),
    Entry::row(
        Anchor::SNIPPETS_SNIPPETS,
        "Default action",
        &["enter", "return", "paste", "copy", "primary"],
    ),
    Entry::group(
        Anchor::SNIPPETS_COMMANDS,
        "Snippet commands",
        &["shortcut", "hotkey", "launcher", "browser"],
    ),
    Entry::row(
        Anchor::SNIPPETS_LIBRARY,
        "New Snippet",
        &["add", "keyword", "expansion"],
    ),
    Entry::row(
        Anchor::SNIPPETS_LIBRARY,
        "Snippets Folder",
        &[
            "reveal", "finder", "markdown", "files", "location", "path", "dotfiles",
        ],
    ),
    // Window Management
    Entry::pane(
        Tab::WindowManagement,
        &[
            "tile",
            "halves",
            "thirds",
            "maximize",
            "snap",
            "layouts",
            "arrangement",
        ],
    ),
    Entry::row(
        Anchor::WINDOW_MANAGEMENT_WINDOW_MANAGEMENT,
        "Enable window management",
        &["tile", "accessibility"],
    ),
    Entry::row(
        Anchor::WINDOW_MANAGEMENT_OPTIONS,
        "Gap between windows",
        &["padding", "spacing", "margin", "points"],
    ),
    Entry::row(
        Anchor::WINDOW_MANAGEMENT_OPTIONS,
        "Wrap around displays",
        &[
            "next display",
            "previous display",
            "monitor",
            "screens",
            "loop",
        ],
    ),
    Entry::row(
        Anchor::WINDOW_MANAGEMENT_OPTIONS,
        "Keep aspect ratio",
        &[
            "next display",
            "previous display",
            "monitor",
            "scale",
            "resize",
        ],
    ),
    Entry::group(
        Anchor::WINDOW_MANAGEMENT_OPTIONS,
        "Window commands",
        &["shortcut", "alias", "left half", "maximize", "center"],
    ),
    Entry::group(
        Anchor::WINDOW_MANAGEMENT_CUSTOM_SIZES,
        "Custom Sizes",
        &[
            "custom",
            "size",
            "resize",
            "dimensions",
            "pixels",
            "points",
            "percent",
            "alias",
        ],
    ),
    Entry::group(
        Anchor::WINDOW_MANAGEMENT_CUSTOM_SIZES,
        "New Custom Size",
        &["add", "create", "resize", "window size"],
    ),
    // File Search
    Entry::pane(Tab::FileSearch, &["files", "folders", "find", "disk"]),
    Entry::row(
        Anchor::FILE_SEARCH,
        "Enable File Search",
        &["index", "disk", "show in launcher", "root search"],
    ),
    Entry::group(
        Anchor::FILE_SEARCH_ACCESS,
        "Full Disk Access",
        &["permission", "privacy", "grant", "fda"],
    ),
    Entry::group(
        Anchor::FILE_SEARCH_INDEX,
        "File index",
        &["rebuild", "refresh", "reindex", "indexed files"],
    ),
    Entry::group(
        Anchor::FILE_SEARCH_COMMANDS,
        "File search commands",
        &["shortcut", "launcher"],
    ),
    Entry::group(
        Anchor::FILE_SEARCH_SCOPES,
        "Search Scopes",
        &["folders", "locations", "home", "whole disk", "add folder"],
    ),
    Entry::row(
        Anchor::FILE_SEARCH_SCOPES,
        "Include hidden files",
        &["dotfiles", "dot folders", "invisible"],
    ),
    Entry::group(
        Anchor::FILE_SEARCH_IGNORES,
        "Ignore Patterns",
        &["exclude", "glob", "node_modules", "skip", "ignore folder"],
    ),
    // Emoji & Symbols
    Entry::pane(Tab::Emoji, &["picker", "character", "unicode", "smiley"]),
    Entry::group(
        Anchor::EMOJI_COMMANDS,
        "Emoji commands",
        &["shortcut", "hotkey", "launcher", "picker"],
    ),
    Entry::row(
        Anchor::EMOJI_APPEARANCE,
        "Emoji Skin Tone",
        &["colour", "color", "fitzpatrick", "default"],
    ),
    Entry::row(
        Anchor::EMOJI_APPEARANCE,
        "Column Count",
        &["columns", "density", "zoom", "six", "eight", "ten"],
    ),
    // Backup
    Entry::pane(Tab::Backup, &["export", "import", "restore"]),
    Entry::row(Anchor::BACKUP_EXPORT, "Export Backup", &["save", "archive"]),
    Entry::group(
        Anchor::BACKUP_NOT_INCLUDED,
        "Not Included",
        &["excluded", "downloads", "caches", "permissions"],
    ),
    Entry::row(
        Anchor::BACKUP_RESTORE,
        "Backup File",
        &["restore", "choose"],
    ),
    // About
    Entry::pane(Tab::About, &["version", "licence", "license", "credits"]),
    Entry::group(
        Anchor::ABOUT_LINKS,
        "Links",
        &["github", "source", "issues", "website"],
    ),
    // Islandcast's own pages
    Entry::pane(Tab::Island, &["islandcast", "notch"]),
    Entry::row(
        Anchor::ISLAND,
        "Show in screenshots and videos",
        &["screen recording", "screen sharing", "capture", "hide"],
    ),
    Entry::row(
        Anchor::ISLAND,
        "System Monitor",
        &["cpu", "memory", "disk", "network", "processes", "eject"],
    ),
    Entry::row(
        Anchor::ISLAND,
        "Music Player in Island",
        &["now playing", "song", "track", "play pause"],
    ),
    Entry::row(
        Anchor::ISLAND_APPEARANCE,
        "Display placement",
        &[
            "island", "pill", "monitor", "external", "built-in", "primary", "screen",
        ],
    ),
    Entry::row(
        Anchor::ISLAND_APPEARANCE,
        "Resting pill size",
        &["island", "width", "height", "compact", "standard", "wide"],
    ),
    Entry::row(
        Anchor::ISLAND_APPEARANCE,
        "Resting pill opacity",
        &[
            "island",
            "tint",
            "transparency",
            "subtle",
            "balanced",
            "solid",
        ],
    ),
    Entry::row(
        Anchor::ISLAND_APPEARANCE,
        "Reset to Defaults",
        &["island", "appearance", "pill", "placement"],
    ),
    Entry::row(
        Anchor::ISLAND_NOTICES,
        "Low disk space",
        &["storage", "free space", "notice", "alert"],
    ),
    Entry::row(
        Anchor::ISLAND_NOTICES,
        "Low battery",
        &["power", "charge", "notice", "alert"],
    ),
    Entry::row(
        Anchor::ISLAND_NOTICES,
        "Low Bluetooth battery",
        &["notices", "headphones", "airpods", "mouse", "keyboard"],
    ),
    Entry::row(
        Anchor::ISLAND_DAY,
        "Day in the Island",
        &[
            "weather", "forecast", "markets", "stocks", "calendar", "events", "today",
        ],
    ),
    Entry::row(
        Anchor::ISLAND_DAY,
        "City",
        &["weather", "location", "place", "forecast"],
    ),
    Entry::row(
        Anchor::ISLAND_DAY,
        "Symbols",
        &["stocks", "markets", "tickers", "quotes"],
    ),
    Entry::row(
        Anchor::ISLAND_DAY,
        "Calendar Access",
        &["events", "agenda", "permission", "Grant Access…"],
    ),
    Entry::row(
        Anchor::ISLAND_ALARMS,
        "Island Alarms",
        &["alarm", "alarms", "snooze", "wake up", "clock", "ring"],
    ),
    Entry::pane(
        Tab::AiUsage,
        &["islandcast", "agents", "quota", "limits", "claude", "codex"],
    ),
    Entry::pane(Tab::KeyboardMouse, &["islandcast", "addons"]),
    Entry::row(
        Anchor::KEYBOARD_MOUSE,
        "Hide with ⌘M",
        &[
            "command m",
            "minimize",
            "front app",
            "Needs Accessibility access",
        ],
    ),
    Entry::row(
        Anchor::KEYBOARD_MOUSE,
        "Show Desktop with F3",
        &[
            "mission control",
            "restore windows",
            "Needs Accessibility access",
        ],
    ),
    Entry::row(
        Anchor::KEYBOARD_MOUSE,
        "Quit Protection",
        &[
            "command q",
            "slip",
            "Confirm by",
            "hold",
            "double press",
            "Needs Accessibility access",
        ],
    ),
    Entry::row(
        Anchor::KEYBOARD_MOUSE,
        "Trackpad middle click",
        &[
            "three-finger",
            "tap",
            "Three Finger Drag",
            "Needs Accessibility access",
        ],
    ),
    Entry::pane(Tab::DisplaySound, &["islandcast", "addons"]),
    Entry::row(
        Anchor::DISPLAY_SOUND_DISPLAY,
        "Display Brightness",
        &[
            "brightness keys",
            "external",
            "monitor",
            "Extra dimming",
            "backlight",
            "Needs Accessibility access",
        ],
    ),
    Entry::row(
        Anchor::DISPLAY_SOUND_SOUND,
        "Stop Apple Music opening on media keys",
        &[
            "music block",
            crate::display_sound::Toggle::ResumeLastPlayer.label(),
            crate::display_sound::Toggle::RESUME_DESCRIPTION,
            "musicBlockResumeLastPlayer",
            "Needs Accessibility access",
        ],
    ),
    Entry::row(
        Anchor::DISPLAY_SOUND_SOUND,
        "Volume in Island",
        &[
            "volume keys",
            "overlay",
            "mute",
            "speakers",
            "Needs Accessibility access",
        ],
    ),
    Entry::pane(Tab::Capture, &["islandcast", "addons"]),
    Entry::row(
        Anchor::CAPTURE,
        "Screenshots",
        &[
            "Capture Area",
            "Capture Screen",
            "Capture Text",
            "Edit Last Screenshot",
            "ocr",
            "annotate",
            "Edit after capture",
            "Screenshot destination",
            "Screenshot folder",
        ],
    ),
    Entry::row(
        Anchor::CAPTURE,
        "Screen Recording",
        &[
            "Record Area",
            "Record Window",
            "Record Screen",
            "Record system audio",
            "Record microphone",
            "Video codec",
            "File format",
            "Recording folder",
            "trim",
        ],
    ),
    Entry::row(
        Anchor::CAPTURE,
        "Color Picker",
        &[
            "Pick Color",
            "eyedropper",
            "hex",
            "rgb",
            "hsl",
            "Color format",
            "Recent picks",
        ],
    ),
    Entry::row(
        Anchor::CAPTURE,
        "Show in screenshots and videos",
        &["screen sharing", "hide"],
    ),
    Entry::pane(Tab::ClipboardFiles, &["islandcast", "addons"]),
    Entry::row(
        Anchor::CLIPBOARD_FILES_CLIPBOARD,
        "Paste Plain Text",
        &["formatting", "unformatted", "Needs Accessibility access"],
    ),
    Entry::row(
        Anchor::CLIPBOARD_FILES_CLIPBOARD,
        "Copy Path",
        &["finder selection", "browser link", "document"],
    ),
    Entry::row(
        Anchor::CLIPBOARD_FILES_CLIPBOARD,
        "Clean Copied Links",
        &["tracking parameters", "utm", "url"],
    ),
    Entry::row(
        Anchor::CLIPBOARD_FILES_FINDER,
        "Cut and paste in Finder",
        &["move files", "command x"],
    ),
    Entry::row(
        Anchor::CLIPBOARD_FILES_FINDER,
        "Quick rename in Finder",
        &["selected file", "folder", "shortcut"],
    ),
    Entry::row(
        Anchor::CLIPBOARD_FILES_FINDER,
        "Paste images as files in Finder",
        &["copied image", "png", "save"],
    ),
    Entry::row(
        Anchor::CLIPBOARD_FILES_FINDER,
        crate::taildrop::TITLE,
        &["Tailscale", "send files", "devices", "files & downloads"],
    ),
    Entry::row(
        Anchor::CLIPBOARD_FILES_ARCHIVES,
        "Archives",
        &["zip", "hatchzip"],
    ),
    Entry::row(
        Anchor::CLIPBOARD_FILES_ARCHIVES,
        "Make Islandcast the default app for archives",
        &["open with"],
    ),
    Entry::row(
        Anchor::CLIPBOARD_FILES_ARCHIVES,
        "Extract in place",
        &["unzip", "space"],
    ),
    Entry::row(
        Anchor::CLIPBOARD_FILES_ARCHIVE_COMMANDS,
        crate::archives::Command::Extract.title(),
        &["unzip"],
    ),
    Entry::row(
        Anchor::CLIPBOARD_FILES_ARCHIVE_COMMANDS,
        crate::archives::Command::CancelAll.title(),
        &["stop"],
    ),
    Entry::row(
        Anchor::CLIPBOARD_FILES_ARCHIVE_COMMANDS,
        crate::archives::Command::Zip.title(),
        &["pack"],
    ),
    Entry::row(
        Anchor::CLIPBOARD_FILES_ARCHIVE_COMMANDS,
        crate::archives::Command::SevenZip.title(),
        &["pack"],
    ),
    Entry::row(
        Anchor::CLIPBOARD_FILES_ARCHIVE_COMMANDS,
        crate::archives::Command::TarZstd.title(),
        &["pack"],
    ),
    Entry::pane(Tab::Dictation, &["microphone", "speech to text", "voice"]),
    Entry::row(
        Anchor::DICTATION,
        "Enable Dictation",
        &["mic", "offline", "local"],
    ),
    Entry::row(Anchor::DICTATION_OPTIONS, "Shortcut", &["global hotkey"]),
    Entry::row(
        Anchor::DICTATION_OPTIONS,
        "Shortcut behavior",
        &["toggle", "hold to talk"],
    ),
    Entry::row(
        Anchor::DICTATION_OPTIONS,
        "Destination",
        &["paste", "copy", "clipboard"],
    ),
    Entry::row(
        Anchor::DICTATION_OPTIONS,
        "Transcription Model",
        &["parakeet ultra"],
    ),
    Entry::pane(Tab::Downloads, &["islandcast", "addons"]),
    Entry::row(
        Anchor::DOWNLOADS,
        "Downloads",
        &[
            "video",
            "audio",
            "transcripts",
            "webpages",
            "clipboard links",
            "Fast Downloads with aria2c",
        ],
    ),
    Entry::row(
        Anchor::DOWNLOADS,
        "Distill",
        &[
            "transcribe",
            "save links",
            "Distill Timestamps",
            "Markdown folder",
            "Distill queue",
        ],
    ),
    Entry::row(
        Anchor::DOWNLOADS,
        "Torrents",
        &[
            "magnet",
            "aria2c",
            "Default torrent app",
            "Use Wi-Fi and a plugged-in iPhone together",
            "Personal Hotspot",
        ],
    ),
    Entry::row(
        Anchor::DOWNLOADS,
        "Disable Automatic iPhone Backups",
        &["finder", "sync"],
    ),
    Entry::row(
        Anchor::DOWNLOADS_TRANSCRIPTION,
        "Parakeet Ultra",
        &[
            "model",
            "dictation",
            "download",
            "remove",
            "speech",
            "voice",
            "transcribe",
            "transcription",
        ],
    ),
    Entry::pane(
        Tab::Transcription,
        &[
            "share local transcription with other apps",
            "server",
            "port",
            "token",
            "openai",
            "parakeet",
        ],
    ),
    Entry::pane(Tab::SmallTools, &["islandcast", "addons"]),
    Entry::row(
        Anchor::SMALL_TOOLS,
        "Small Tools",
        &[
            "passwords",
            "short links",
            "clean url",
            "tracking",
            "airdrop",
        ],
    ),
    Entry::row(
        Anchor::SMALL_TOOLS_CALCULATOR,
        "Calculator History",
        &["results", "shortcut", "launcher"],
    ),
    Entry::row(
        Anchor::SMALL_TOOLS_TIMER,
        "Island Timer",
        &["countdown", "focus", "pomodoro"],
    ),
    Entry::pane(
        Tab::ScriptCommands,
        &["islandcast", "custom", "script", "shell", "terminal"],
    ),
    Entry::row(
        Anchor::SCRIPT_COMMANDS,
        "Enable custom commands",
        &["script", "shell"],
    ),
    Entry::row(
        Anchor::SCRIPT_COMMANDS,
        "Add Custom Command",
        &["new", "script", "shell", "shortcut"],
    ),
    Entry::pane(
        Tab::MacTools,
        &["finder", "defaults", "tweaks", "islandcast"],
    ),
    Entry::row(
        Anchor::MAC_TOOLS_FINDER,
        "Show Finder path bar",
        &["path", "breadcrumb"],
    ),
    Entry::row(
        Anchor::MAC_TOOLS_FINDER,
        "Show all filename extensions",
        &["file extensions", "suffix"],
    ),
    Entry::row(
        Anchor::MAC_TOOLS_FINDER,
        "Show hidden files",
        &["dotfiles", "invisible"],
    ),
    Entry::row(
        Anchor::MAC_TOOLS_FINDER,
        "Skip warning before emptying Trash",
        &["trash", "confirm", "empty"],
    ),
    Entry::row(
        Anchor::MAC_TOOLS_FINDER,
        "Save to disk by default instead of iCloud",
        &["icloud", "save dialog", "documents"],
    ),
    Entry::row(
        Anchor::MAC_TOOLS_FINDER,
        "Show ~/Library folder",
        &["library", "home", "hidden"],
    ),
    Entry::group(
        Anchor::MAC_TOOLS_FINDER,
        "Undo All Finder Tweaks",
        &["revert", "restore", "reset"],
    ),
    Entry::group(
        Anchor::MAC_TOOLS_SECURITY,
        "Touch ID for sudo",
        &["terminal", "pam", "fingerprint", "administrator"],
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Islandcast's own pages, in the order the index lists them.
    const OWN: [Tab; 12] = [
        Tab::Island,
        Tab::AiUsage,
        Tab::KeyboardMouse,
        Tab::DisplaySound,
        Tab::Capture,
        Tab::ClipboardFiles,
        Tab::Dictation,
        Tab::Downloads,
        Tab::Transcription,
        Tab::SmallTools,
        Tab::ScriptCommands,
        Tab::MacTools,
    ];

    fn found(query: &str) -> Vec<Entry> {
        results(query, RESULT_LIMIT)
    }

    fn finds(query: &str, title: &str) -> bool {
        found(query).iter().any(|entry| entry.title() == title)
    }

    fn own_rows() -> Vec<&'static Entry> {
        ENTRIES
            .iter()
            .filter(|entry| OWN.contains(&entry.tab()))
            .collect()
    }

    #[test]
    fn every_page_is_listed_once_ahead_of_its_rows() {
        let panes: Vec<Tab> = ENTRIES
            .iter()
            .filter(|entry| entry.target().is_none())
            .map(Entry::tab)
            .collect();
        let mut sorted = panes.clone();
        sorted.sort_by_key(|tab| Tab::ALL.iter().position(|listed| listed == tab));
        sorted.dedup();
        assert_eq!(sorted, Tab::ALL, "every page has exactly one page row");

        let mut seen = Vec::new();
        for entry in ENTRIES {
            if entry.target().is_none() {
                seen.push(entry.tab());
            }
            assert_eq!(
                seen.last(),
                Some(&entry.tab()),
                "{} follows its page's row",
                entry.id()
            );
        }
        let mut ids: Vec<String> = ENTRIES.iter().map(Entry::id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), ENTRIES.len(), "ids are unique");
    }

    #[test]
    fn system_action_search_lands_on_the_named_row() {
        for action in [
            SystemAction::Sleep,
            SystemAction::LogOut,
            SystemAction::ShowScreenSaver,
            SystemAction::ToggleMicrophoneMute,
            SystemAction::ShowDesktop,
            SystemAction::ToggleAppearance,
            SystemAction::ToggleStageManager,
            SystemAction::ToggleHiddenFiles,
            SystemAction::HideOtherApps,
            SystemAction::UnhideAllApps,
            SystemAction::ToggleBluetooth,
        ] {
            let matching = found(action.name())
                .into_iter()
                .find(|entry| entry.title() == action.name());
            assert_eq!(
                matching.and_then(|entry| entry.target()),
                Some(Target::Row(
                    Anchor::SYSTEM_ACTIONS_SYSTEM_ACTIONS,
                    action.name(),
                ))
            );
        }
    }

    #[test]
    fn an_empty_query_finds_nothing_and_the_limit_caps_the_list() {
        assert!(found("").is_empty());
        assert!(found("   ").is_empty());
        assert_eq!(results("e", 3).len(), 3);
        assert!(found("zzqqxxj").is_empty());
    }

    #[test]
    fn island_appearance_rows_are_found_by_what_they_change() {
        for (query, title) in [
            ("island appearance", "Display placement"),
            ("placement", "Display placement"),
            ("built-in display", "Display placement"),
            ("pill size", "Resting pill size"),
            ("pill opacity", "Resting pill opacity"),
            ("island transparency", "Resting pill opacity"),
            ("island reset", "Reset to Defaults"),
        ] {
            let entry = found(query)
                .into_iter()
                .find(|entry| entry.title() == title);
            assert_eq!(
                entry.and_then(|entry| entry.anchor()),
                Some(Anchor::ISLAND_APPEARANCE),
                "{query}"
            );
        }
    }

    #[test]
    fn every_notice_row_sits_under_the_one_notices_heading() {
        for title in ["Low disk space", "Low battery", "Low Bluetooth battery"] {
            let entry = ENTRIES.iter().find(|entry| entry.title() == title);
            assert_eq!(
                entry.and_then(Entry::anchor),
                Some(Anchor::ISLAND_NOTICES),
                "{title}"
            );
        }
    }

    #[test]
    fn a_page_outranks_its_own_rows() {
        let clipboard = found("clipboard");
        assert_eq!(clipboard[0].tab(), Tab::Clipboard);
        assert_eq!(clipboard[0].target(), None);
        assert_eq!(found("backup")[0].tab(), Tab::Backup);
        assert_eq!(found("notch")[0].tab(), Tab::Island);
        let island = found("island");
        assert_eq!(island[0].tab(), Tab::Island);
        assert_eq!(island[0].anchor(), None);
    }

    #[test]
    fn a_term_in_the_title_outranks_one_found_off_it() {
        // "history" is in the first title and only a keyword of the second.
        let hits = found("history");
        let titled = hits
            .iter()
            .position(|entry| entry.title() == "Keep history for");
        let keyword = hits
            .iter()
            .position(|entry| entry.title() == "Learned ranking");
        assert!(titled.is_some() && titled < keyword);

        // Every term must land somewhere: the title, a keyword or the breadcrumb.
        assert!(finds("clipboard retention", "Keep history for"));
        assert!(!finds("clipboard zzqq", "Keep history for"));
        assert!(finds("behaviour confirm", "Confirm before deleting"));
    }

    #[test]
    fn equal_scores_keep_catalog_order() {
        let tabs: Vec<Tab> = found("default action")
            .iter()
            .take(2)
            .map(Entry::tab)
            .collect();
        assert_eq!(tabs, [Tab::Clipboard, Tab::Snippets]);
    }

    #[test]
    fn a_breadcrumb_names_the_page_and_the_section() {
        let crumb = |title: &str| {
            ENTRIES
                .iter()
                .find(|entry| entry.title() == title)
                .map(Entry::breadcrumb)
        };
        assert_eq!(
            crumb("Volume in Island").as_deref(),
            Some("Display & Sound › Sound")
        );
        assert_eq!(crumb("Quicklinks").as_deref(), Some("Quicklinks"));
        // A section named after its page is not said twice.
        assert_eq!(crumb("Screenshots").as_deref(), Some("Capture"));
        assert_eq!(
            crumb("Enable Applications").as_deref(),
            Some("Applications")
        );
    }

    #[test]
    fn rows_the_source_keeps_from_its_user_are_not_listed() {
        for title in [
            "Appearance",
            "Language",
            "Show in menu bar",
            "Auto-switch input source",
            "Follow the cursor across displays",
            "Drag to move the launcher",
            "Cycling",
            "Shortcut preset",
            "Window Layouts",
            "Rooms",
            "New Layout",
            "New Room",
            "Layout and room commands",
            "Support",
            "Check for Updates",
        ] {
            assert!(
                !ENTRIES.iter().any(|entry| entry.title() == title),
                "{title} is listed"
            );
        }
        assert!(
            found("permissions")
                .iter()
                .all(|entry| entry.title() != "Permissions")
        );
        assert!(finds("github", "Links"));
    }

    #[test]
    fn the_day_rows_are_found_by_what_the_page_shows() {
        assert!(finds("weather", "Day in the Island"));
        assert!(finds("stocks", "Symbols"));
        assert!(finds("calendar", "Calendar Access"));
    }

    #[test]
    fn alarms_are_found_on_the_island_page() {
        for query in ["alarm", "snooze", "wake up"] {
            assert!(finds(query, "Island Alarms"), "{query}");
        }
    }

    #[test]
    fn the_own_pages_list_a_page_row_then_their_main_switches() {
        let titles: Vec<&str> = own_rows().iter().map(|entry| entry.title()).collect();
        assert_eq!(
            titles,
            [
                "Island",
                "Show in screenshots and videos",
                "System Monitor",
                "Music Player in Island",
                "Display placement",
                "Resting pill size",
                "Resting pill opacity",
                "Reset to Defaults",
                "Low disk space",
                "Low battery",
                "Low Bluetooth battery",
                "Day in the Island",
                "City",
                "Symbols",
                "Calendar Access",
                "Island Alarms",
                "AI Usage",
                "Keyboard & Mouse",
                "Hide with ⌘M",
                "Show Desktop with F3",
                "Quit Protection",
                "Trackpad middle click",
                "Display & Sound",
                "Display Brightness",
                "Stop Apple Music opening on media keys",
                "Volume in Island",
                "Capture",
                "Screenshots",
                "Screen Recording",
                "Color Picker",
                "Show in screenshots and videos",
                "Clipboard & Files",
                "Paste Plain Text",
                "Copy Path",
                "Clean Copied Links",
                "Cut and paste in Finder",
                "Quick rename in Finder",
                "Paste images as files in Finder",
                crate::taildrop::TITLE,
                "Archives",
                "Make Islandcast the default app for archives",
                "Extract in place",
                "Extract Archive…",
                "Cancel All Extractions",
                "Compress to ZIP",
                "Compress to 7z",
                "Compress to .tar.zst",
                "Dictation",
                "Enable Dictation",
                "Shortcut",
                "Shortcut behavior",
                "Destination",
                "Transcription Model",
                "Downloads",
                "Downloads",
                "Distill",
                "Torrents",
                "Disable Automatic iPhone Backups",
                "Parakeet Ultra",
                "Transcription",
                "Small Tools",
                "Small Tools",
                "Calculator History",
                "Island Timer",
                "Script Commands",
                "Enable custom commands",
                "Add Custom Command",
                "Mac Tools",
                "Show Finder path bar",
                "Show all filename extensions",
                "Show hidden files",
                "Skip warning before emptying Trash",
                "Save to disk by default instead of iCloud",
                "Show ~/Library folder",
                "Undo All Finder Tweaks",
                "Touch ID for sudo",
            ]
        );
        let panes: Vec<Tab> = own_rows()
            .iter()
            .filter(|entry| entry.anchor().is_none())
            .map(|entry| entry.tab())
            .collect();
        assert_eq!(panes, OWN, "a page row has no anchor");
    }

    #[test]
    fn a_switch_is_found_by_its_options_commands_and_page() {
        assert!(finds("screen recording", "Show in screenshots and videos"));
        assert!(finds("capture area", "Screenshots"));
        assert!(finds("eyedropper", "Color Picker"));
        assert!(finds("mission control", "Show Desktop with F3"));
        assert!(finds(
            "music block",
            "Stop Apple Music opening on media keys"
        ));
        assert!(finds("accessibility", "Trackpad middle click"));
        assert!(finds("now playing", "Music Player in Island"));
        let media_keys = Target::Row(
            Anchor::DISPLAY_SOUND_SOUND,
            "Stop Apple Music opening on media keys",
        );
        assert_eq!(
            found("Play key resumes the last player")[0].target(),
            Some(media_keys)
        );
        assert_eq!(found("Spotify")[0].target(), Some(media_keys));

        let distill = Target::Row(Anchor::DOWNLOADS, "Distill");
        assert_eq!(found("Distill Timestamps")[0].target(), Some(distill));
        assert!(
            found("Markdown folder")
                .iter()
                .any(|entry| entry.target() == Some(distill)),
            "an option's name lands on the switch that owns it"
        );
        let torrents = Target::Row(Anchor::DOWNLOADS, "Torrents");
        assert!(
            found("plugged-in iPhone")
                .iter()
                .any(|entry| entry.target() == Some(torrents)),
            "a switch shown only under another finds that one"
        );
        assert_eq!(found("Paste Plain Text")[0].tab(), Tab::ClipboardFiles);
        for query in ["dictation", "transcription", "parakeet"] {
            assert!(
                found(query)
                    .iter()
                    .any(|entry| entry.anchor() == Some(Anchor::DOWNLOADS_TRANSCRIPTION)),
                "{query} finds the Downloads transcription model"
            );
        }
        let archive_app = Target::Row(
            Anchor::CLIPBOARD_FILES_ARCHIVES,
            "Make Islandcast the default app for archives",
        );
        let islandcast = found("islandcast");
        assert!(
            islandcast
                .iter()
                .any(|entry| entry.target() == Some(archive_app))
        );
        assert!(islandcast.iter().all(|entry| {
            OWN.contains(&entry.tab())
                && (entry.target().is_none() || entry.target() == Some(archive_app))
        }));
    }
}
