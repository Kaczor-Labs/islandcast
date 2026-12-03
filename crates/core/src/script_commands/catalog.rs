//! The commands folder as launcher entries, and the argument vector a run receives.

use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use rustix::fs::{Mode, OFlags, open};
use thiserror::Error;

use super::{ArgumentKind, Header, HeaderError};
use crate::launcher::index::{Entry, Kind, caseless_compare};
use crate::text_items::placeholders::{Argument, Arguments};

pub const ENTRY_PREFIX: &str = "script-command:";
/// Only the start of a file is read for its header.
const HEADER_BYTES: u64 = 64 * 1024;
/// More files than this in the folder are left unread.
const FILE_LIMIT: usize = 512;
/// What JavaScript's `encodeURIComponent` leaves alone, as Raycast's `percentEncoded` does.
const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptCommand {
    pub path: PathBuf,
    pub header: Header,
}

/// What a run executes: the script itself, never a shell, with each value as its own argument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub program: PathBuf,
    pub arguments: Vec<String>,
    pub directory: PathBuf,
}

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum PlanError {
    #[error("Fill in {0}.")]
    Missing(String),
    #[error("{0} cannot contain a null character.")]
    Null(String),
    #[error("Choose one of the values listed for {0}.")]
    NotAnOption(String),
}

impl ScriptCommand {
    pub fn entry_id(&self) -> String {
        format!("{ENTRY_PREFIX}{}", self.path.display())
    }

    /// The fields the launcher shows inline, named by placeholder and unique within the command.
    pub fn fields(&self) -> Vec<Argument> {
        let mut fields: Vec<Argument> = Vec::new();
        for (index, spec) in self.header.arguments.iter().enumerate() {
            let mut name = spec.placeholder.clone();
            if fields.iter().any(|field| field.name == name) {
                let mut suffix = index + 1;
                loop {
                    let candidate = format!("{name} {suffix}");
                    if !fields.iter().any(|field| field.name == candidate) {
                        name = candidate;
                        break;
                    }
                    suffix += 1;
                }
            }
            fields.push(Argument {
                name,
                options: spec.options.clone(),
                default: spec.options.first().cloned(),
                required: !spec.optional,
            });
        }
        fields
    }

    pub fn entry(&self) -> Entry {
        let mut entry = Entry::new(self.entry_id(), self.header.title.clone(), Kind::Command);
        entry.subtitle = self.header.package_name.clone();
        entry.symbol = Some(self.header.symbol().to_owned());
        entry.keywords = ["script".to_owned()]
            .into_iter()
            .chain(self.header.package_name.clone())
            .chain(self.header.description.clone())
            .collect();
        entry.arguments = self.fields();
        entry
    }

    /// Turns the launcher's field values into the argument vector, one value per argument. An
    /// empty optional value is passed as an empty string, so later positions stay in place.
    pub fn plan(&self, values: &Arguments) -> Result<Plan, PlanError> {
        let mut arguments = Vec::new();
        for (spec, field) in self.header.arguments.iter().zip(self.fields()) {
            let given = values
                .get(&field.name)
                .map(String::as_str)
                .filter(|value| !value.trim().is_empty());
            let value = match (given, spec.kind) {
                (Some(value), ArgumentKind::Dropdown)
                    if !spec.options.iter().any(|o| o == value) =>
                {
                    return Err(PlanError::NotAnOption(field.name));
                }
                (Some(value), _) => value,
                (None, ArgumentKind::Dropdown) => field.default.as_deref().unwrap_or_default(),
                (None, _) if spec.optional => "",
                (None, _) => return Err(PlanError::Missing(field.name)),
            };
            if value.contains('\0') {
                return Err(PlanError::Null(field.name));
            }
            arguments.push(if spec.percent_encoded {
                utf8_percent_encode(value, COMPONENT).to_string()
            } else {
                value.to_owned()
            });
        }
        Ok(Plan {
            program: self.path.clone(),
            arguments,
            directory: self
                .path
                .parent()
                .map_or_else(|| PathBuf::from("/"), Path::to_path_buf),
        })
    }
}

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum SkipReason {
    #[error("script is not an executable file")]
    NotExecutable,
    #[error(transparent)]
    Header(HeaderError),
    #[error("could not read script: {0}")]
    Unreadable(String),
}

/// A file in the folder that is not listed, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skip {
    pub path: PathBuf,
    pub reason: SkipReason,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    /// Sorted by title, then path.
    pub commands: Vec<ScriptCommand>,
    /// Sorted by path.
    pub skipped: Vec<Skip>,
}

impl Catalog {
    pub fn command(&self, entry_id: &str) -> Option<&ScriptCommand> {
        self.commands
            .iter()
            .find(|command| command.entry_id() == entry_id)
    }

    pub fn entries(&self) -> Vec<Entry> {
        self.commands.iter().map(ScriptCommand::entry).collect()
    }
}

/// Reads the folder's top level once. Hidden files, folders and anything but regular files are
/// ignored; a missing folder is an empty catalog.
pub fn scan(directory: &Path) -> Catalog {
    let Ok(listing) = fs::read_dir(directory) else {
        return Catalog::default();
    };
    let mut paths: Vec<PathBuf> = listing
        .filter_map(|item| item.ok().map(|item| item.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| !name.starts_with('.'))
        })
        .collect();
    paths.sort();
    paths.truncate(FILE_LIMIT);
    let mut catalog = Catalog::default();
    for path in paths {
        // Follows a link, so a linked script counts; a FIFO or device is never opened.
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        match read_header(&path, &metadata) {
            Ok(header) => catalog.commands.push(ScriptCommand { path, header }),
            Err(reason) => catalog.skipped.push(Skip { path, reason }),
        }
    }
    catalog.commands.sort_by(|a, b| {
        caseless_compare(&a.header.title, &b.header.title).then_with(|| a.path.cmp(&b.path))
    });
    catalog
}

/// Reads a script header from an executable file, following a symlink to its target.
///
/// # Errors
///
/// Returns the reason the script cannot be listed or run.
pub fn read_executable_header(path: &Path) -> Result<Header, SkipReason> {
    read_header(
        path,
        &fs::metadata(path).map_err(|error| unreadable(&error))?,
    )
}

fn read_header(path: &Path, metadata: &fs::Metadata) -> Result<Header, SkipReason> {
    let valid =
        |metadata: &fs::Metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0;
    if !valid(metadata) {
        return Err(SkipReason::NotExecutable);
    }
    // Opening nonblocking keeps a file replaced with a FIFO from stalling the scan or worker.
    let fd = open(
        path,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
    )
    .map_err(|error| unreadable(&error))?;
    let file = fs::File::from(fd);
    if !valid(&file.metadata().map_err(|error| unreadable(&error))?) {
        return Err(SkipReason::NotExecutable);
    }
    let mut bytes = Vec::new();
    file.take(HEADER_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|error| unreadable(&error))?;
    Header::parse(&String::from_utf8_lossy(&bytes)).map_err(SkipReason::Header)
}

fn unreadable(error: &impl std::fmt::Display) -> SkipReason {
    SkipReason::Unreadable(error.to_string())
}
