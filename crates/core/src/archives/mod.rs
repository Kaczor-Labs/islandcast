// Ported from Tinycast, Archives/ArchivesAddon.swift and Archives/Model/{ArchiveRoute,
// ArchiveJob,ArchiveFailure}.swift, fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b,
// AGPL-3.0-or-later.

mod listing;
mod placement;
mod process;
mod worker;
mod zip_names;

use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::chord::Chord;
use crate::launcher::index::{Entry, Kind};

pub use placement::CompressionPlan;
pub use process::Cancellation;
pub use worker::{ExtractionEnd, Question, Tools};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Command {
    Extract,
    CancelAll,
    Zip,
    SevenZip,
    TarZstd,
}

impl Command {
    pub const ALL: [Self; 5] = [
        Self::Extract,
        Self::CancelAll,
        Self::Zip,
        Self::SevenZip,
        Self::TarZstd,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Extract => "archive:extract-archive",
            Self::CancelAll => "archive:cancel-all-extractions",
            Self::Zip => "archive:compress-zip",
            Self::SevenZip => "archive:compress-7z",
            Self::TarZstd => "archive:compress-tar-zst",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Extract => "Extract Archive…",
            Self::CancelAll => "Cancel All Extractions",
            Self::Zip => "Compress to ZIP",
            Self::SevenZip => "Compress to 7z",
            Self::TarZstd => "Compress to .tar.zst",
        }
    }

    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Extract => "archivebox",
            Self::CancelAll => "xmark.circle",
            _ => "doc.zipper",
        }
    }

    pub fn entry(self) -> Entry {
        let mut entry = Entry::new(self.id(), self.title(), Kind::Command);
        entry.symbol = Some(self.symbol().to_owned());
        let keywords: &[&str] = match self {
            Self::Extract => &["unzip", "hatchzip"],
            Self::CancelAll => &[],
            Self::Zip => &["compress", "archive", "zip"],
            Self::SevenZip => &["compress", "archive", "7zip"],
            Self::TarZstd => &["compress", "archive", "zstd"],
        };
        for keyword in keywords {
            entry.add_alternate_title(keyword);
        }
        entry
    }

    pub const fn format(self) -> Option<Format> {
        match self {
            Self::Zip => Some(Format::Zip),
            Self::SevenZip => Some(Format::SevenZip),
            Self::TarZstd => Some(Format::TarZstd),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Binding {
    pub visible: bool,
    pub alias: String,
    pub hotkey: Option<Chord>,
}

impl Default for Binding {
    fn default() -> Self {
        Self {
            visible: true,
            alias: String::new(),
            hotkey: None,
        }
    }
}

/// The local Archives settings file.
pub const SETTINGS_FILE_NAME: &str = "archive-settings.json";

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub default_app: bool,
    pub claimed: bool,
    /// The default-app value whose failure was last reported, so a lasting failure shows once.
    pub claim_failure_shown: Option<bool>,
    pub in_place: bool,
    pub commands: std::collections::BTreeMap<Command, Binding>,
}

impl Settings {
    /// A value that cannot be read costs only its own setting.
    pub fn decode(text: &str) -> Self {
        crate::settings::from_json_by_key(text)
    }

    pub fn encode(&self) -> String {
        serde_json::to_string(self).expect("archive settings serialize")
    }

    /// Records a default-app change's outcome; true when its failure should be reported.
    pub fn claim_done(&mut self, desired: bool, success: bool) -> bool {
        if success {
            self.claimed = desired;
            self.claim_failure_shown = None;
            false
        } else {
            self.claim_failure_shown.replace(desired) != Some(desired)
        }
    }

    pub fn binding(&self, command: Command) -> Binding {
        self.commands.get(&command).cloned().unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    Zip,
    SevenZip,
    TarZstd,
}

impl Format {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::SevenZip => "7z",
            Self::TarZstd => "tar.zst",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Engine {
    HatchZip,
    Bsdtar,
    Unar,
    Gzip,
    Bzip2,
    Xz,
    Zstd,
}

const SUFFIXES: &[(&str, Engine)] = &[
    (".tar.bz2", Engine::HatchZip),
    (".tar.zst", Engine::Bsdtar),
    (".tar.gz", Engine::HatchZip),
    (".tar.xz", Engine::HatchZip),
    (".cpio", Engine::Bsdtar),
    (".sitx", Engine::Unar),
    (".tbz2", Engine::HatchZip),
    (".tzst", Engine::Bsdtar),
    (".arc", Engine::Unar),
    (".arj", Engine::Unar),
    (".bz2", Engine::Bzip2),
    (".cab", Engine::Bsdtar),
    (".iso", Engine::Bsdtar),
    (".lha", Engine::Unar),
    (".lzh", Engine::Unar),
    (".pkg", Engine::Bsdtar),
    (".rar", Engine::HatchZip),
    (".sit", Engine::Unar),
    (".tar", Engine::HatchZip),
    (".tbz", Engine::HatchZip),
    (".tgz", Engine::HatchZip),
    (".txz", Engine::HatchZip),
    (".xar", Engine::Bsdtar),
    (".zip", Engine::HatchZip),
    (".zoo", Engine::Unar),
    (".zst", Engine::Zstd),
    (".7z", Engine::HatchZip),
    (".gz", Engine::Gzip),
    (".xz", Engine::Xz),
    (".z", Engine::Unar),
];

pub const DEFAULT_EXTENSIONS: &[&str] = &[
    "zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "tbz2", "tbz", "xz", "txz", "zst", "tzst",
    "001", "cab", "xar", "cpio", "sit", "sitx", "Z",
];

#[derive(Debug, Eq, PartialEq)]
pub struct Route {
    pub engine: Engine,
    pub stem: String,
}

impl Route {
    pub fn for_name(name: &str) -> Option<Self> {
        let lower = name.to_ascii_lowercase();
        if let Some((base, suffix)) = name.rsplit_once('.')
            && !base.is_empty()
            && suffix.len() == 3
        {
            let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
            if digits(suffix) {
                let stem = Self::for_name(base).map_or_else(|| base.to_owned(), |route| route.stem);
                return Some(Self {
                    engine: Engine::HatchZip,
                    stem,
                });
            }
            if suffix
                .get(..1)
                .is_some_and(|head| head.eq_ignore_ascii_case("r"))
                && digits(&suffix[1..])
            {
                return Some(Self {
                    engine: Engine::HatchZip,
                    stem: base.to_owned(),
                });
            }
        }
        let &(suffix, engine) = SUFFIXES
            .iter()
            .find(|(suffix, _)| lower.len() > suffix.len() && lower.ends_with(suffix))?;
        let mut stem = &name[..name.len() - suffix.len()];
        if suffix == ".rar"
            && let Some((base, part)) = stem.rsplit_once('.')
            && !base.is_empty()
            && part
                .to_ascii_lowercase()
                .strip_prefix("part")
                .is_some_and(|number| {
                    !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
                })
        {
            stem = base;
        }
        Some(Self {
            engine,
            stem: stem.to_owned(),
        })
    }

    pub fn for_path(path: &Path) -> Option<Self> {
        Self::for_name(path.file_name()?.to_str()?)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Job {
    pub id: Uuid,
    pub archive: PathBuf,
    pub in_place: bool,
    pub needs_password: bool,
    pub stopped: Option<Fingerprint>,
}

impl Job {
    pub fn decode(text: &str) -> Vec<Self> {
        serde_json::from_str(text).unwrap_or_default()
    }

    pub fn encode(jobs: &[Self]) -> std::io::Result<Vec<u8>> {
        serde_json::to_vec(jobs).map_err(Into::into)
    }

    pub fn new(archive: PathBuf, in_place: bool) -> Self {
        Self {
            id: Uuid::new_v4(),
            archive,
            in_place,
            needs_password: false,
            stopped: None,
        }
    }

    pub fn staging(&self) -> PathBuf {
        self.archive
            .with_file_name(format!(".islandcast-extract-{}", self.id))
    }

    pub fn name(&self) -> String {
        name(&self.archive)
    }

    pub fn side_file(&self) -> PathBuf {
        let mut path = self.archive.as_os_str().to_owned();
        path.push(".hatchzip");
        path.into()
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Fingerprint {
    pub size: u64,
    pub stopped_at: u64,
}

impl Fingerprint {
    pub fn now(size: u64) -> Self {
        Self {
            size,
            stopped_at: timestamp(),
        }
    }

    pub fn expired(self) -> bool {
        timestamp().saturating_sub(self.stopped_at) > 7 * 24 * 60 * 60
    }
}

fn timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0} is not an archive Islandcast opens.")]
    NotArchive(String),
    #[error("{0} is not installed. Install it with: {1}")]
    MissingTool(&'static str, &'static str),
    #[error("Refused: its file list cannot be read safely.")]
    Listing,
    #[error("Refused: {0}")]
    Unsafe(String),
    #[error("{0}")]
    Tool(String),
    #[error("The password was not accepted.")]
    Password,
    #[error("Finish this extraction with hatchzip first.")]
    Elsewhere,
    #[error("Undo moves or renames, side files too.")]
    Moved,
    #[error("Select files or folders in Finder first.")]
    EmptySelection,
    #[error("Allow Automation access to read the Finder selection.")]
    FinderAutomation,
    #[error("Select items from one folder.")]
    SeveralFolders,
    #[error("Islandcast cannot write to {0}.")]
    NotWritable(String),
    #[error("{0} cannot be compressed.")]
    NotCompressible(String),
    #[error("Stopped")]
    Cancelled,
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[cfg(test)]
mod tests;
