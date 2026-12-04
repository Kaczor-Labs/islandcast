// Ported from Tinycast v0.17.0 (c2690533874e22df6bef89e8288b2e4e246bc258), AGPL-3.0-or-later.
// Tinycast/Features/FileSearch/{Model/FileSearchFilter,Model/FileSearchResult,UI/FileSearchScreen}.swift.

//! File Search query, ranking and preferences.

mod policy;
mod query;
pub mod snapshot;

pub use policy::{DEFAULT_IGNORES, DEFAULT_SCOPES, Policy, Preferences, abbreviate, expand};
pub use query::{NameMatch, Query, Ranking, answers_launcher, launcher_results, name_mask};

use std::collections::HashSet;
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

/// Volume paths temporarily excluded from results from a still-open index.
#[derive(Clone, Debug, Default)]
pub struct UnmountedVolumes(HashSet<PathBuf>);

impl UnmountedVolumes {
    /// Excludes the mount point and every path below it.
    pub fn unmount(&mut self, root: PathBuf) {
        self.0.insert(root);
    }

    /// Clears the exclusion when the volume is mounted again.
    pub fn mount(&mut self, root: &Path) {
        self.0.remove(root);
    }

    /// Reports whether all volumes can contribute results.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Checks a candidate before it occupies a ranking slot.
    pub fn excludes(&self, path: &Path) -> bool {
        self.0.iter().any(|root| path.starts_with(root))
    }

    /// Drops hits from volumes unmounted since the search began.
    pub fn retain_hits(&self, hits: &mut Vec<Hit>) {
        hits.retain(|hit| !self.excludes(&hit.path));
    }
}

/// The path and folder flag of an exactly typed location, or `None` when it names nothing.
///
/// Folders on the way are resolved by the filesystem, but a symbolic link named last stays the
/// link, as the source's canonical path does, so Trash and the other actions reach the link and
/// never its target (`Tinycast/Features/FileSearch/Service/FileIndex.swift:132`).
pub fn typed_location(location: &str, home: &Path) -> Option<(PathBuf, bool)> {
    let path = if location == "~" {
        home.to_owned()
    } else if let Some(tail) = location.strip_prefix("~/") {
        policy::home_join(home, tail)
    } else {
        PathBuf::from(location)
    };
    let wants_folder = location.ends_with('/');
    if !wants_folder && path.symlink_metadata().ok()?.is_symlink() {
        // A broken link names nothing.
        path.metadata().ok()?;
        let parent = path.parent()?.canonicalize().ok()?;
        return Some((parent.join(path.file_name()?), false));
    }
    let path = path.canonicalize().ok()?;
    let directory = path.metadata().ok()?.is_dir();
    (directory || !wants_folder).then_some((path, directory))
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

/// Reads up to `limit` bytes from the start of a regular file. A pipe, socket or device
/// gives `None` without waiting for a writer.
pub fn read_head(path: &Path, limit: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
        .open(path)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit as u64).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn an_unmount_removes_cached_hits_and_late_results_from_that_volume() {
        let volume = PathBuf::from("/Volumes/Media");
        let other = PathBuf::from("/Volumes/Media Backup/report");
        let home = Path::new("/home");
        let original = [
            Hit::new(volume.clone(), true, home),
            Hit::new(volume.join("photos/trip"), true, home),
            Hit::new(other.clone(), false, home),
        ];
        let mut volumes = UnmountedVolumes::default();
        assert!(!volumes.excludes(&volume));
        volumes.unmount(volume.clone());
        let mut hits = original.to_vec();
        volumes.retain_hits(&mut hits);
        assert_eq!(hits, [Hit::new(other.clone(), false, home)]);
        assert!(volumes.excludes(&original[1].path));
        volumes.mount(&volume);
        assert!(!volumes.excludes(&volume.join("photos/trip")));
    }

    #[test]
    fn a_preview_reads_the_head_of_a_file_and_skips_a_pipe_without_waiting() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes.txt");
        fs::write(&file, "hello world").unwrap();
        assert_eq!(read_head(&file, 5).as_deref(), Some(&b"hello"[..]));
        let pipe = dir.path().join("pipe");
        // mkfifo(1) exists on macOS and Linux; rustix has no mknod on Apple targets.
        let made = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap();
        assert!(made.success());
        // A hang is a failure: the read runs on a thread, capped at five seconds.
        let (done, read) = std::sync::mpsc::channel();
        std::thread::spawn(move || done.send(read_head(&pipe, 5)));
        assert_eq!(
            read.recv_timeout(std::time::Duration::from_secs(5)),
            Ok(None)
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_typed_symlink_stays_the_link_while_folders_on_the_way_resolve() {
        let fixture = tempfile::tempdir().unwrap();
        let dir = fixture.path().canonicalize().unwrap();
        let nested = dir.join("Actual/Nested");
        fs::create_dir_all(&nested).unwrap();
        fs::write(dir.join("Actual/Report.txt"), b"r").unwrap();
        fs::write(dir.join("Report.txt"), b"r").unwrap();
        let link = dir.join("Link");
        std::os::unix::fs::symlink(&nested, &link).unwrap();
        let file_link = dir.join("FileLink");
        std::os::unix::fs::symlink(dir.join("Report.txt"), &file_link).unwrap();
        std::os::unix::fs::symlink(dir.join("Gone"), dir.join("Broken")).unwrap();
        let typed = |location: &Path| typed_location(location.to_str().unwrap(), &dir);

        assert_eq!(
            typed(&link),
            Some((link.clone(), false)),
            "a folder link stays the link"
        );
        assert_eq!(typed(&file_link), Some((file_link.clone(), false)));
        assert_eq!(
            typed(&dir.join("Link/../Report.txt")),
            Some((dir.join("Actual/Report.txt"), false)),
            "the filesystem follows the link before taking its parent"
        );
        assert_eq!(
            typed(&dir.join("Link/")),
            Some((nested.clone(), true)),
            "a trailing slash asks for the folder behind the link"
        );
        assert_eq!(
            typed(&dir.join("Broken")),
            None,
            "a broken link names nothing"
        );
        assert_eq!(typed(&dir.join("Missing/../Report.txt")), None);
        assert_eq!(
            typed(&dir.join("Report.txt/")),
            None,
            "a trailing slash needs a folder"
        );
        assert_eq!(typed_location("~", &dir), Some((dir.clone(), true)));
        assert_eq!(
            typed_location("~//Report.txt", &dir),
            Some((dir.join("Report.txt"), false)),
            "extra slashes after ~ stay rooted under home"
        );
    }
}
