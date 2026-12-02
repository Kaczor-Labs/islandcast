//! Mac Tools: six reversible Finder switches and Touch ID for sudo.
//!
//! The rules live here and reach macOS only through [`PreferenceBackend`] and
//! [`SudoTouchIdBackend`], so every edge case is tested with fakes.

mod finder;
mod plist;
mod touch_id;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};

pub use finder::{
    FinderTweaks, JOURNAL_FILE, Journal, JournalEntry, PreferenceBackend, Snapshot, TweakState,
    UndoReport,
};
pub use plist::export_value;
pub use touch_id::{
    SUDO_LOCAL, SudoTouchIdBackend, TouchIdStatus, install_command, rendered, set_touch_id, status,
    touch_id_status,
};

pub const FINDER: &str = "com.apple.finder";
pub const GLOBAL: &str = "NSGlobalDomain";

/// One Finder switch the Mac Tools page offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tweak {
    PathBar,
    Extensions,
    HiddenFiles,
    SkipTrashWarning,
    SaveToDisk,
    ShowLibrary,
}

impl Tweak {
    pub const ALL: [Self; 6] = [
        Self::PathBar,
        Self::Extensions,
        Self::HiddenFiles,
        Self::SkipTrashWarning,
        Self::SaveToDisk,
        Self::ShowLibrary,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::PathBar => "mac-tools-path-bar",
            Self::Extensions => "mac-tools-extensions",
            Self::HiddenFiles => "mac-tools-hidden-files",
            Self::SkipTrashWarning => "mac-tools-trash-warning",
            Self::SaveToDisk => "mac-tools-save-to-disk",
            Self::ShowLibrary => "mac-tools-library",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::PathBar => "Show Finder path bar",
            Self::Extensions => "Show all filename extensions",
            Self::HiddenFiles => "Show hidden files",
            Self::SkipTrashWarning => "Skip warning before emptying Trash",
            Self::SaveToDisk => "Save to disk by default instead of iCloud",
            Self::ShowLibrary => "Show ~/Library folder",
        }
    }

    pub fn location(self) -> Location {
        let (domain, key) = match self {
            Self::PathBar => (FINDER, "ShowPathbar"),
            Self::Extensions => (GLOBAL, "AppleShowAllExtensions"),
            Self::HiddenFiles => (FINDER, "AppleShowAllFiles"),
            Self::SkipTrashWarning => (FINDER, "WarnOnEmptyTrash"),
            Self::SaveToDisk => (GLOBAL, "NSDocumentSaveNewDocumentsToCloud"),
            Self::ShowLibrary => return Location::LibraryFolder,
        };
        Location::Default {
            domain: domain.to_owned(),
            key: key.to_owned(),
        }
    }

    pub fn for_location(location: &Location) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|tweak| tweak.location() == *location)
    }

    /// Whether switching on writes `false`: "skip the warning" and "save to disk" turn a
    /// system default that is `true` off. For `~/Library` the stored flag is "hidden".
    const fn inverted(self) -> bool {
        matches!(
            self,
            Self::SkipTrashWarning | Self::SaveToDisk | Self::ShowLibrary
        )
    }

    /// What macOS assumes for the stored flag when the key is absent.
    const fn absent_means(self) -> bool {
        self.inverted()
    }

    /// The value written to turn the switch `on` or off.
    pub fn written(self, on: bool) -> Value {
        Value::Bool(on != self.inverted())
    }

    /// Whether the switch shows on for a stored value, `None` meaning the key is absent.
    pub fn is_on(self, value: Option<&Value>) -> bool {
        let flag = value
            .and_then(Value::as_bool)
            .unwrap_or(self.absent_means());
        flag != self.inverted()
    }

    /// Finder rereads these only when it relaunches.
    pub const fn restarts_finder(self) -> bool {
        !matches!(self, Self::SaveToDisk | Self::ShowLibrary)
    }
}

/// Where a switch keeps its state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Location {
    Default {
        domain: String,
        key: String,
    },
    /// The `hidden` file flag on `~/Library`, stored as [`Value::Bool`].
    LibraryFolder,
}

impl Location {
    /// The same place under its canonical domain name.
    #[must_use]
    pub fn canonical(self) -> Self {
        match self {
            Self::Default { domain, key } => Self::Default {
                domain: canonical_domain(&domain).to_owned(),
                key,
            },
            other => other,
        }
    }
}

/// `defaults` accepts several names for the global domain; the journal keeps one.
pub fn canonical_domain(domain: &str) -> &str {
    match domain {
        ".GlobalPreferences" | "-g" | "-globalDomain" | "Apple Global Domain" => GLOBAL,
        other => other,
    }
}

/// A preference value Mac Tools can write back exactly.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "lowercase")]
pub enum Value {
    Bool(bool),
    Integer(i64),
    Real(f64),
    String(String),
}

impl Value {
    /// How CFPreferences reads the value as a boolean.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(flag) => Some(*flag),
            Self::Integer(number) => Some(*number != 0),
            Self::Real(number) => Some(*number != 0.0),
            Self::String(text) => match text.to_ascii_lowercase().as_str() {
                "yes" | "true" | "1" => Some(true),
                "no" | "false" | "0" => Some(false),
                _ => None,
            },
        }
    }
}

/// What a backend could not do.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BackendError {
    /// The stored value is a dictionary, array, date or data.
    #[error("the current value has a type Mac Tools can't restore")]
    Unsupported,
    #[error("the administrator prompt was canceled")]
    Cancelled,
    #[error("{0}")]
    Failed(String),
}

/// Why a Mac Tools change did not happen.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("Another Mac Tools change is still running.")]
    Busy,
    #[error(
        "The Mac Tools journal is damaged, so Finder changes are blocked. Nothing was overwritten."
    )]
    CorruptJournal,
    #[error("Couldn’t save the Mac Tools journal: {0}")]
    Journal(String),
    #[error("“{0}” is managed by a configuration profile.")]
    Managed(&'static str),
    #[error("macOS didn’t keep the new value, so it was put back.")]
    Refused,
    #[error("Authorization was canceled.")]
    Cancelled,
    #[error("{0}")]
    Backend(String),
}

impl From<BackendError> for Error {
    fn from(error: BackendError) -> Self {
        match error {
            BackendError::Cancelled => Self::Cancelled,
            other => Self::Backend(other.to_string()),
        }
    }
}
