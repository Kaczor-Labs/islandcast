// Ported from Tinycast, Tinycast/Features/Snippets/Model/Snippet.swift and
// Tinycast/Features/Snippets/UI/SnippetCoordinator.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

//! Markdown snippets, keyword activation and target-checked delivery.

mod delivery;
mod keyword;
mod markdown;
mod store;

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[cfg(feature = "storage")]
use super::database;
use super::placeholders::{
    Arguments, BlankArgument, DynamicValues, Expansion, Reference, Template, TextContext,
};

pub use delivery::{
    DeliveryError, DeliveryStep, Editor, Field, Insertion, KeywordDelivery, Replacement, deliver,
    plan, try_native_delivery,
};
pub use keyword::{
    Input, KeywordBuffer, KeywordMatch, ListenerAction, ListenerState, TapState, listener_action,
};
pub use store::Snippets;

/// Editable snippet data persisted with its Markdown body.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Draft {
    /// Display name, independent of the file path.
    pub name: String,
    /// Optional suffix trigger.
    pub keyword: Option<String>,
    /// Original template including whitespace and line endings.
    pub body: String,
    /// Whether references and automatic expansion can use this entry.
    pub enabled: bool,
    /// Request a confirmation message after successful insertion.
    pub confirm: bool,
    /// Pin flag carried across Markdown edits.
    pub pinned: bool,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            name: String::new(),
            keyword: None,
            body: String::new(),
            enabled: true,
            confirm: false,
            pinned: false,
        }
    }
}

impl Draft {
    /// The body's length as the user counts it, one per grapheme, as Swift's `String.count` does
    /// for the preview's Characters (Tinycast/Features/Snippets/UI/SnippetsListView.swift:174).
    pub fn characters(&self) -> usize {
        unicode_segmentation::UnicodeSegmentation::graphemes(self.body.as_str(), true).count()
    }

    fn validated(&self) -> Result<Self, Error> {
        let name = markdown::nonempty(&self.name).ok_or(Error::EmptyName)?;
        let keyword = self.keyword.as_deref().and_then(markdown::nonempty);
        Ok(Self {
            name,
            keyword,
            body: self.body.clone(),
            enabled: self.enabled,
            confirm: self.confirm,
            pinned: self.pinned,
        })
    }
}

/// A snippet's stable identity, based on the standardized source path.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Id(PathBuf);

impl Id {
    /// Return the source path, independent of its display name.
    pub fn path(&self) -> &Path {
        &self.0
    }
}

/// One readable snippet and the source revision the editor should preserve.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snippet {
    /// Path-based identity.
    pub id: Id,
    content: Arc<SnippetContent>,
}

/// Authored data shared by the library, preview and editor.
#[derive(Debug, Eq, PartialEq)]
pub struct SnippetContent {
    /// Editable data read from the source file.
    pub draft: Draft,
    revision_header: String,
}

impl Deref for Snippet {
    type Target = SnippetContent;

    fn deref(&self) -> &Self::Target {
        &self.content
    }
}

/// One unreadable file, independent of the rest of the library.
#[derive(Debug)]
pub struct Issue {
    /// Source file to retry or repair.
    pub id: Id,
    /// Why the file could not be loaded.
    pub error: Error,
}

/// Names the file, as Tinycast/Features/Snippets/Settings/SnippetsSettingsView.swift:153-160 does.
impl std::fmt::Display for Issue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let file = self.id.path().file_name().unwrap_or_default();
        write!(f, "{}: {}", file.to_string_lossy(), self.error)
    }
}

/// An independently reloadable view of readable records and unreadable files.
#[derive(Debug, Default)]
pub struct Snapshot {
    /// Readable entries sorted by name and path.
    pub records: Vec<Snippet>,
    /// Load issues sorted by path.
    pub issues: Vec<Issue>,
}

impl Snapshot {
    /// Search Settings by display name or keyword, including disabled rows.
    pub fn search(&self, query: &str) -> impl Iterator<Item = &Snippet> {
        let query = super::fold(query.trim());
        self.records.iter().filter(move |row| {
            super::fold(&row.draft.name).contains(&query)
                || row
                    .draft
                    .keyword
                    .as_deref()
                    .is_some_and(|keyword| super::fold(keyword).contains(&query))
        })
    }

    /// Compile one enabled snippet with references from this snapshot and capture its run inputs.
    pub fn prepare<D: DynamicValues>(
        &self,
        id: &Id,
        context: TextContext,
        dynamic: D,
    ) -> Result<Prepared<'_, D>, Error> {
        let row = self
            .records
            .iter()
            .find(|row| row.id == *id)
            .ok_or(Error::Deleted)?;
        if !row.draft.enabled {
            return Err(Error::Disabled);
        }
        let references: Vec<_> = self
            .records
            .iter()
            .filter(|row| row.draft.enabled)
            .map(reference)
            .collect();
        Ok(Prepared {
            template: Template::snippet(reference(row), &references),
            context,
            dynamic,
            name: &row.draft.name,
            confirm: row.draft.confirm,
        })
    }
}

fn reference(row: &Snippet) -> Reference<'_> {
    Reference {
        id: row.id.path(),
        name: &row.draft.name,
        keyword: row.draft.keyword.as_deref(),
        body: &row.draft.body,
    }
}

/// A snippet expansion that retains the original clipboard, selection and clock through prompting.
#[derive(Debug)]
pub struct Prepared<'a, D> {
    template: Template<'a>,
    context: TextContext,
    dynamic: D,
    /// Name used for successful-insertion feedback.
    pub name: &'a str,
    /// Whether to show feedback after verified delivery.
    pub confirm: bool,
}

impl<D: DynamicValues> Prepared<'_, D> {
    /// Collect all missing fields before the caller opens its argument dialog.
    pub fn missing_arguments(&self, values: &Arguments) -> Vec<super::placeholders::Argument> {
        self.template.missing_arguments(values, BlankArgument::Keep)
    }

    /// Whether this expansion needs the captured editor's selection.
    pub fn reads_selection(&self) -> bool {
        self.template.reads_selection()
    }

    /// Expand with the saved context, keeping submitted empty arguments as actual values.
    pub fn run(&self, values: &Arguments) -> Result<Expansion, Vec<super::placeholders::Argument>> {
        self.template
            .expand(&self.context, values, BlankArgument::Keep, &self.dynamic)
    }
}

/// Snippet enablement and the optional override for the Markdown folder.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// Persisted user consent to listen for keywords.
    pub enabled: bool,
    /// Override for this installation, outside library content.
    pub folder: Option<PathBuf>,
    /// Include snippet rows alongside apps and commands.
    pub show_in_launcher: bool,
    /// Use Copy instead of Paste as the primary launcher action.
    pub copy_by_default: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            enabled: false,
            folder: None,
            show_in_launcher: true,
            copy_by_default: false,
        }
    }
}

impl Preferences {
    /// Read the saved feature settings from a caller-owned application data folder.
    #[cfg(feature = "storage")]
    pub fn load(app_data: &Path) -> Result<Self, Error> {
        let connection = database::open(app_data).map_err(Error::Preferences)?;
        database::preference(&connection, "snippets").map_err(Error::Preferences)
    }

    /// Persist enablement and folder choice without changing snippet files.
    #[cfg(feature = "storage")]
    pub fn save(&self, app_data: &Path) -> Result<(), Error> {
        let connection = database::open(app_data).map_err(Error::Preferences)?;
        database::set_preference(&connection, "snippets", self).map_err(Error::Preferences)
    }

    /// Resolve the custom folder or the default Markdown directory.
    pub fn folder(&self, app_data: &Path) -> PathBuf {
        self.folder
            .clone()
            .unwrap_or_else(|| app_data.join("Snippets"))
    }
}

/// Global chords for snippet files and the feature's built-in commands.
#[cfg(feature = "storage")]
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Shortcuts(std::collections::BTreeMap<String, super::quicklinks::Shortcut>);

#[cfg(feature = "storage")]
impl Shortcuts {
    pub fn load(app_data: &Path) -> Result<Self, Error> {
        let connection = database::open(app_data).map_err(Error::Preferences)?;
        database::preference(&connection, "text-item-shortcuts").map_err(Error::Preferences)
    }

    pub fn save(&self, app_data: &Path) -> Result<(), Error> {
        let connection = database::open(app_data).map_err(Error::Preferences)?;
        database::set_preference(&connection, "text-item-shortcuts", self)
            .map_err(Error::Preferences)
    }

    pub fn get(&self, id: &str) -> Option<super::quicklinks::Shortcut> {
        self.0.get(id).copied()
    }

    pub fn set(&mut self, id: String, shortcut: Option<super::quicklinks::Shortcut>) {
        if let Some(shortcut) = shortcut {
            self.0.insert(id, shortcut);
        } else {
            self.0.remove(&id);
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, super::quicklinks::Shortcut)> {
        self.0.iter().map(|(id, shortcut)| (id.as_str(), *shortcut))
    }

    /// Drops the chords of snippet files a complete snapshot no longer lists, so a new file at a
    /// deleted one's path starts without its shortcut (Tinycast/App/AppCore.swift:435). Says
    /// whether any went.
    pub fn prune_snippets(&mut self, snapshot: &Snapshot) -> bool {
        let before = self.0.len();
        self.0.retain(|id, _| {
            id.strip_prefix("snippet:").is_none_or(|path| {
                let path = Path::new(path);
                let records = snapshot.records.iter().map(|record| &record.id);
                let issues = snapshot.issues.iter().map(|issue| &issue.id);
                records.chain(issues).any(|known| known.path() == path)
            })
        });
        self.0.len() != before
    }
}

/// Validation or storage failure with enough detail to retry or display a notice.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    /// The display name is required.
    #[error("enter a name for the snippet")]
    EmptyName,
    /// The snippet was removed from the current library.
    #[error("the snippet was deleted")]
    Deleted,
    /// The row is disabled.
    #[error("the snippet is disabled")]
    Disabled,
    /// The source no longer matches the revision the caller opened.
    #[error("the snippet changed on disk")]
    Changed,
    /// The identity does not belong to this library.
    #[error("the snippet is outside the library folder")]
    OutsideLibrary,
    /// A file with the same revision is locked by another writer.
    #[error("another operation is writing the snippet library")]
    Busy,
    /// A file's frontmatter is invalid.
    #[error("invalid frontmatter on line {line}: {reason}")]
    Frontmatter {
        /// One-based line number.
        line: usize,
        /// Explanation of the invalid line.
        reason: &'static str,
    },
    /// A folder or file operation failed.
    #[error("could not access {}: {source}", path.display())]
    Io {
        /// Affected folder or file.
        path: PathBuf,
        /// Original filesystem error.
        #[source]
        source: std::io::Error,
    },
    /// Feature preferences could not be opened or saved.
    #[error("snippet preferences are unavailable")]
    Preferences(#[source] Box<dyn std::error::Error + Send + Sync>),
}
