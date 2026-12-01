// Ported from Tinycast v0.17.0 (c2690533874e22df6bef89e8288b2e4e246bc258), AGPL-3.0-or-later.
// Tinycast/Features/FileSearch/{Model/FileSearchFilter,Model/FileSearchResult,UI/FileSearchScreen}.swift.

//! File Search query, ranking and preferences.

mod policy;
mod query;

pub use policy::{DEFAULT_IGNORES, DEFAULT_SCOPES, Policy, Preferences, abbreviate, expand};
pub use query::{NameMatch, Query, Ranking, answers_launcher, launcher_results, name_mask};

use std::path::{Path, PathBuf};

/// File categories in the palette's filter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Folders,
    Documents,
    Images,
    Audio,
    Video,
    Archives,
}

impl Filter {
    pub const ALL: [Self; 7] = [
        Self::All,
        Self::Folders,
        Self::Documents,
        Self::Images,
        Self::Audio,
        Self::Video,
        Self::Archives,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::All => "All Types",
            Self::Folders => "Folders",
            Self::Documents => "Documents",
            Self::Images => "Images",
            Self::Audio => "Audio",
            Self::Video => "Videos",
            Self::Archives => "Archives",
        }
    }

    pub fn empty_message(self) -> &'static str {
        match self {
            Self::All => "No files found",
            Self::Folders => "No folders found",
            Self::Documents => "No documents found",
            Self::Images => "No images found",
            Self::Audio => "No audio found",
            Self::Video => "No videos found",
            Self::Archives => "No archives found",
        }
    }
}

/// Index lifecycle reported to the Settings and palette views.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Off,
    NeedsAccess,
    Building(usize),
    Ready {
        items: usize,
        built_at: u64,
    },
    Failed,
}

impl Status {
    pub fn can_rebuild(&self) -> bool {
        matches!(self, Self::Ready { .. } | Self::Failed)
    }
}

/// An indexed or explicitly requested file or folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub path: PathBuf,
    pub name: String,
    pub parent: String,
    pub directory: bool,
}

impl Hit {
    pub fn new(path: PathBuf, directory: bool, home: &Path) -> Self {
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        let parent = path
            .parent()
            .map_or_else(String::new, |parent| abbreviate(parent, home));
        Self {
            path,
            name,
            parent,
            directory,
        }
    }

    pub fn favorite_key(&self) -> Option<String> {
        let url = if self.directory {
            url::Url::from_directory_path(&self.path)
        } else {
            url::Url::from_file_path(&self.path)
        };
        url.ok().map(Into::into)
    }

    pub fn from_favorite(key: &str, home: &Path) -> Option<Self> {
        let url = url::Url::parse(key.strip_prefix("file:///").map(|_| key)?).ok()?;
        if url.query().is_some() || url.fragment().is_some() {
            return None;
        }
        Some(Self::new(
            url.to_file_path().ok()?,
            url.path().ends_with('/'),
            home,
        ))
    }
}

/// Actions shared by the dedicated screen and the root launcher's file rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Open,
    Reveal,
    Share,
    Favorite,
    CopyFile,
    PasteFile,
    CopyName,
    CopyPath,
    Trash,
}

impl Action {
    pub fn shortcut(shortcut: crate::launcher::shortcut::PaletteShortcut) -> Option<Self> {
        use crate::launcher::shortcut::PaletteShortcut;
        Some(match shortcut {
            PaletteShortcut::ToggleFavorite => Self::Favorite,
            PaletteShortcut::CopyFile => Self::CopyFile,
            PaletteShortcut::CopyName => Self::CopyName,
            PaletteShortcut::CopyPath => Self::CopyPath,
            PaletteShortcut::PasteFile => Self::PasteFile,
            PaletteShortcut::Delete => Self::Trash,
            _ => return None,
        })
    }
}

pub fn actions(
    hit: &Hit,
    favorites: crate::launcher::menu::FavoriteActions,
    target: Option<&str>,
) -> crate::launcher::menu::MenuContent {
    use crate::launcher::menu::{MenuAction, MenuContent, MenuItem};
    let item = |title, symbol, action| MenuItem::new(title, symbol, MenuAction::File(action));
    let open = if hit.directory {
        ("Open Folder", "folder")
    } else {
        ("Open File", "doc")
    };
    let mut items = vec![
        item(open.0, open.1, Action::Open).shortcut("↵"),
        item("Show in Finder", "folder", Action::Reveal).shortcut("⌘↵"),
        item("Share…", "square.and.arrow.up", Action::Share),
    ];
    items.extend(favorites.items());
    items.extend([
        item("Copy File", "doc.on.clipboard", Action::CopyFile)
            .section()
            .shortcut("⇧⌘C"),
        MenuItem::new(
            target.map_or_else(
                || "Paste File".to_owned(),
                |target| format!("Paste File to {target}"),
            ),
            "doc.on.clipboard",
            MenuAction::File(Action::PasteFile),
        )
        .shortcut("⇧⌘V"),
        item("Copy Name", "doc.on.clipboard", Action::CopyName).shortcut("⌥⌘C"),
        item("Copy Path", "doc.on.clipboard", Action::CopyPath).shortcut("⌃⌘C"),
        item("Move to Trash", "trash", Action::Trash)
            .section()
            .shortcut("⌃X")
            .destructive(),
    ]);
    MenuContent {
        header: Some(hit.name.clone()),
        items,
    }
}
