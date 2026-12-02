// Ported from Tinycast, Tinycast/Features/Quicklinks/Model/Quicklink.swift and
// Tinycast/Features/Launcher/Model/LauncherRankingStore.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

//! Saved destinations, transfer, launcher matching and activation.

mod activation;
#[cfg(feature = "storage")]
mod archive;
mod destination;
#[cfg(feature = "storage")]
mod store;

use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;
#[cfg(feature = "storage")]
use unicode_segmentation::UnicodeSegmentation as _;

use super::fold;
use super::placeholders::Template;

pub use activation::{Attempt, Handler, Launch, LinkPlatform, OpenError, OpenRequest, Source};
#[cfg(feature = "storage")]
pub use activation::{request_open, request_open_after_selection};
#[cfg(feature = "storage")]
pub use archive::{ImportReport, ImportRowError};
pub use destination::Destination;
#[cfg(feature = "storage")]
pub use store::Quicklinks;

/// A quicklink's stable UUID, shared by the library, bindings and launcher ranking.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Id(String);

impl Id {
    #[cfg(feature = "storage")]
    fn new() -> Self {
        Self(uuid::Uuid::new_v4().to_string())
    }

    /// Borrow the UUID for a launcher entry or shortcut key.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Values edited in the quicklink form.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    /// Display name.
    pub name: String,
    /// Destination text, which may contain placeholders.
    pub link: String,
    /// Chosen application's bundle identifier, or the system default.
    pub bundle_id: Option<String>,
    /// Chosen system icon, or automatic detection.
    pub icon: Option<String>,
    /// Include in the root results when enabled.
    pub show_in_root: bool,
    /// Place in the ordered pinned block.
    pub pinned: bool,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            name: String::new(),
            link: String::new(),
            bundle_id: None,
            icon: None,
            show_in_root: true,
            pinned: false,
        }
    }
}

impl Draft {
    /// Return a trimmed, validated draft without changing any saved record.
    pub fn validated(&self) -> Result<Self, Error> {
        let name = self.name.trim();
        let link = self.link.trim();
        // Tinycast/Features/Quicklinks/Model/QuicklinkStore.swift:224-230 trims the optional
        // fields and drops blank ones.
        let optional = |value: &Option<String>| {
            value
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };
        let bundle_id = optional(&self.bundle_id);
        let icon = optional(&self.icon);
        if name.is_empty() {
            return Err(Error::EmptyName);
        }
        if link.is_empty() {
            return Err(Error::EmptyLink);
        }
        if [
            Some(name),
            Some(link),
            bundle_id.as_deref(),
            icon.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|value| value.contains('\0'))
        {
            return Err(Error::NullCharacter);
        }
        if !destination::has_braces(link) && Destination::resolve(link, Path::new("/")).is_none() {
            return Err(Error::InvalidDestination);
        }
        Ok(Self {
            name: name.into(),
            link: link.into(),
            bundle_id,
            icon,
            show_in_root: self.show_in_root,
            pinned: self.pinned,
        })
    }
}

/// A shortcut modeled independently of any macOS registration API.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Shortcut {
    /// macOS virtual keycode.
    pub key_code: u16,
    /// Control modifier.
    pub control: bool,
    /// Option modifier.
    pub option: bool,
    /// Shift modifier.
    pub shift: bool,
    /// Command modifier.
    pub command: bool,
}

/// Metadata that stays attached to the saved identity when editing or disabling an item.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Bindings {
    /// Optional root-search alias.
    pub alias: Option<String>,
    /// Configured shortcut, including while registration is suppressed.
    pub shortcut: Option<Shortcut>,
    /// Root favorite flag independent of the browser pin.
    pub favorite: bool,
}

/// Saved row used by Settings, the argument browser and the root launcher.
#[derive(Clone, Debug, PartialEq)]
pub struct Quicklink {
    /// Stable row identity.
    pub id: Id,
    /// Editable fields.
    pub draft: Draft,
    /// Whether this row can be activated.
    pub enabled: bool,
    /// Creation time in Unix milliseconds.
    pub created_at: i64,
    /// Pin time in Unix milliseconds.
    pub pinned_at: Option<i64>,
    /// Separate launcher metadata excluded from exports.
    pub bindings: Bindings,
    ranking: Ranking,
}

impl Quicklink {
    /// Return the ordered arguments and context needs for this row.
    pub fn template(&self) -> Template<'_> {
        Template::quicklink(&self.draft.link)
    }

    /// Return the chosen or automatically detected icon, falling back to a link glyph.
    pub fn icon(&self) -> &str {
        self.draft.icon.as_deref().unwrap_or_else(|| {
            Destination::resolve(&self.draft.link, Path::new("/"))
                .map_or("link", |destination| destination.icon())
        })
    }

    /// Return the usage score at the supplied Unix millisecond timestamp.
    pub fn usage_score(&self, now: i64) -> f64 {
        self.ranking.score(now)
    }

    /// Return learned search terms while the row still has recent useful ranking history.
    pub fn learned_terms(&self, now: i64) -> &[String] {
        let recent = now.saturating_sub(self.ranking.opened_at) < TERM_WINDOW;
        if recent && self.usage_score(now) > 1.0 {
            &self.ranking.terms
        } else {
            &[]
        }
    }

    /// Score a root query against title, alias, and recent learned terms.
    pub fn match_kind(&self, query: &str, now: i64) -> Option<Match> {
        let query = fold(query.trim());
        let title = fold(&self.draft.name);
        let alias = self.bindings.alias.as_deref().map(fold).unwrap_or_default();
        if query.is_empty() || query == "quicklinks" {
            return Some(Match::Category);
        }
        if query == alias {
            return Some(Match::ExactAlias);
        }
        if query == title {
            return Some(Match::ExactName);
        }
        if title.starts_with(&query) || alias.starts_with(&query) {
            return Some(Match::Prefix);
        }
        if self.learned_terms(now).contains(&query) {
            return Some(Match::Learned);
        }
        [title, alias]
            .iter()
            .any(|text| subsequence(&query, text))
            .then_some(Match::Fuzzy)
    }
}

/// Launcher relevance classes in ascending order.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Match {
    /// Blank or exact feature category.
    Category,
    /// Title or alias subsequence.
    Fuzzy,
    /// A recent learned term.
    Learned,
    /// Prefix of title or alias.
    Prefix,
    /// Full title.
    ExactName,
    /// Full alias.
    ExactAlias,
}

fn subsequence(query: &str, candidate: &str) -> bool {
    let mut chars = candidate.chars();
    query.chars().all(|expected| chars.any(|ch| ch == expected))
}

const DAY: i64 = 86_400_000;
const HALF_LIFE: f64 = 10.0 * 86_400_000.0;
const TERM_WINDOW: i64 = 17 * DAY;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Ranking {
    score: f64,
    opened_at: i64,
    terms: Vec<String>,
}

impl Ranking {
    fn score(&self, now: i64) -> f64 {
        let elapsed = now.saturating_sub(self.opened_at).max(0);
        #[expect(
            clippy::cast_precision_loss,
            reason = "Decay is approximate in milliseconds"
        )]
        let periods = elapsed as f64 / HALF_LIFE;
        (self.score * (-periods).exp2()).max(1.0)
    }

    #[cfg(feature = "storage")]
    fn visit(&mut self, now: i64, query: &str) {
        self.score = self.score(now) + 100.0;
        self.opened_at = now;
        let query = fold(query.trim());
        if !query.is_empty()
            && query != "quicklinks"
            && query.graphemes(true).take(65).count() <= 64
        {
            self.terms.retain(|term| *term != query);
            self.terms.push(query);
            if self.terms.len() > 3 {
                self.terms.remove(0);
            }
        }
    }
}

/// Feature switches persisted alongside the library.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Preferences {
    /// Enable shortcuts, root rows and the argument browser.
    pub enabled: bool,
    /// Include eligible rows in the root launcher.
    pub show_in_launcher: bool,
    /// Seed the first text argument with selection when opening from a shortcut.
    #[serde(default)]
    pub pass_selected_text: bool,
    /// Request a new window where the destination handler supports it.
    #[serde(default)]
    pub new_window: bool,
    /// Require confirmation for browser deletion. Settings always confirms.
    pub confirm_browser_delete: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            enabled: false,
            show_in_launcher: true,
            confirm_browser_delete: true,
            pass_selected_text: false,
            new_window: false,
        }
    }
}

/// Validation, storage and transfer failures exposed to callers.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    /// The form name is blank.
    #[error("enter a name for the quicklink")]
    EmptyName,
    /// The form link is blank.
    #[error("enter a link to open")]
    EmptyLink,
    /// A field contains a null character.
    #[error("quicklink fields cannot contain null characters")]
    NullCharacter,
    /// Another saved record already has this name.
    #[error("a quicklink with this name already exists")]
    DuplicateName,
    /// The destination is neither recognizable nor templated.
    #[error("this does not look like a URL, file path, or deeplink")]
    InvalidDestination,
    /// The row was removed after it was selected or opened for editing.
    #[error("this quicklink was deleted")]
    Deleted,
    /// The database could not be opened or updated.
    #[error("quicklink storage is unavailable")]
    Storage(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// The archive has an invalid shape or unsupported version.
    #[error("invalid quicklink archive")]
    InvalidArchive(#[source] Option<Box<dyn std::error::Error + Send + Sync>>),
    /// The export file could not be written or installed.
    #[error("could not write quicklink export: {0}")]
    WriteArchive(#[source] std::io::Error),
    /// The archive or library has no rows to transfer.
    #[error("no quicklinks to transfer")]
    EmptyArchive,
    /// A date could not be represented in the v1 archive.
    #[error("invalid quicklink date")]
    InvalidDate,
}
