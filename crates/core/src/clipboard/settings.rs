// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/Settings/AppSettings.swift and
// Tinycast/Features/Clipboard/Settings/ClipboardSettingsView.swift.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{LinkRules, PasteAction};

/// Elapsed time before an unpinned item can be removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Retention {
    Day,
    Week,
    Month,
    #[default]
    ThreeMonths,
    SixMonths,
    Year,
    Forever,
}

#[cfg(feature = "storage")]
impl Retention {
    pub(super) fn cutoff(self, now: i64) -> Option<i64> {
        let days = match self {
            Self::Day => 1,
            Self::Week => 7,
            Self::Month => 30,
            Self::ThreeMonths => 90,
            Self::SixMonths => 180,
            Self::Year => 365,
            Self::Forever => return None,
        };
        Some(now.saturating_sub(days * 86_400_000))
    }
}

/// Independently configurable commands exposed to the launcher and hotkey registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Command {
    History,
    PastePlainText,
    CopyPath,
    RenameInFinder,
    PasteSequentially,
}

/// Physical key and modifier bits supplied by the shortcut recorder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shortcut {
    pub key_code: u16,
    pub modifiers: u32,
}

/// A command's alias, shortcut and launcher visibility.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CommandSettings {
    pub alias: String,
    pub shortcut: Option<Shortcut>,
    pub show_in_launcher: bool,
}

impl Default for CommandSettings {
    fn default() -> Self {
        Self {
            alias: String::new(),
            shortcut: None,
            show_in_launcher: true,
        }
    }
}

/// The six Clipboard & Files switches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Switch {
    PastePlainText,
    CopyPath,
    CleanCopiedLinks,
    FinderCutPaste,
    FinderRename,
    FinderPasteImage,
}

impl Switch {
    /// Returns whether Settings should offer an Accessibility grant for this switch.
    pub fn needs_accessibility(self) -> bool {
        matches!(
            self,
            Self::PastePlainText
                | Self::FinderCutPaste
                | Self::FinderRename
                | Self::FinderPasteImage
        )
    }
}

/// Persisted clipboard preferences, with application exclusions replacing the built-in set.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub history_enabled: bool,
    pub retention: Retention,
    pub default_action: PasteAction,
    pub index_text: bool,
    pub excluded_apps: BTreeSet<String>,
    pub switches: BTreeSet<Switch>,
    pub commands: BTreeMap<Command, CommandSettings>,
    pub links: LinkRules,
    pub taildrop: crate::taildrop::Preferences,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            history_enabled: true,
            retention: Retention::default(),
            default_action: PasteAction::default(),
            index_text: false,
            excluded_apps: ["com.apple.keychainaccess", "com.apple.Passwords"]
                .map(str::to_owned)
                .into(),
            switches: BTreeSet::new(),
            commands: BTreeMap::new(),
            links: LinkRules::default(),
            taildrop: crate::taildrop::Preferences::default(),
        }
    }
}

impl Settings {
    /// Returns whether a command's parent feature is enabled.
    pub fn command_enabled(&self, command: Command) -> bool {
        match command {
            Command::History | Command::PasteSequentially => self.history_enabled,
            Command::PastePlainText => self.switches.contains(&Switch::PastePlainText),
            Command::CopyPath => self.switches.contains(&Switch::CopyPath),
            Command::RenameInFinder => self.switches.contains(&Switch::FinderRename),
        }
    }

    /// Returns whether the command belongs in launcher results.
    pub fn command_visible(&self, command: Command) -> bool {
        self.command_enabled(command)
            && self
                .commands
                .get(&command)
                .is_none_or(|prefs| prefs.show_in_launcher)
    }

    /// Returns the saved shortcut even when its launcher result is hidden or its switch is off.
    pub fn shortcut(&self, command: Command) -> Option<Shortcut> {
        self.commands.get(&command)?.shortcut
    }
}

/// Where the active history is being stored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Storage {
    Disabled,
    #[default]
    Persistent,
    Session,
    /// Off because the saved preferences could not be read.
    Unavailable,
}
