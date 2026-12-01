// Ported from Tinycast, Tinycast/Features/Snippets/Model/SnippetRepository.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use tempfile::NamedTempFile;

use super::{Draft, Error, Id, Issue, Snapshot, Snippet, markdown};

/// The Markdown library rooted in one caller-selected directory.
#[derive(Clone, Debug)]
pub struct Snippets {
    folder: PathBuf,
}

impl Snippets {
    /// Create or open a library folder without moving existing entries.
    pub fn open(folder: &Path) -> Result<Self, Error> {
        fs::create_dir_all(folder).map_err(io_error(folder))?;
        let folder = fs::canonicalize(folder).map_err(io_error(folder))?;
        Ok(Self { folder })
    }

    /// Return the standardized library directory for reloads and Finder actions.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Load readable entries and report per-file issues without hiding readable neighbors.
    pub fn list(&self) -> Result<Snapshot, Error> {
        // A folder removed behind the app's back comes back empty, as every source load ensures it
        // (Tinycast/Features/Snippets/Model/SnippetRepository.swift:135-138).
        fs::create_dir_all(&self.folder).map_err(io_error(&self.folder))?;
        let mut snapshot = Snapshot::default();
        for entry in fs::read_dir(&self.folder).map_err(io_error(&self.folder))? {
            let path = entry.map_err(io_error(&self.folder))?.path();
            if !markdown_path(&path) {
                continue;
            }
            let id = Id(path);
            match fs::metadata(id.path()) {
                Ok(metadata) if metadata.is_file() => match self.find(&id) {
                    Ok(record) => snapshot.records.push(record),
                    Err(error) => snapshot.issues.push(Issue { id, error }),
                },
                Ok(_) => {}
                Err(source) => {
                    let error = io_error(id.path())(source);
                    snapshot.issues.push(Issue { id, error });
                }
            }
        }
        snapshot
            .records
            .sort_by_cached_key(|row| (super::super::fold(&row.draft.name), row.id.clone()));
        snapshot
            .issues
            .sort_by(|left, right| left.id.cmp(&right.id));
        Ok(snapshot)
    }

    /// Reopen or retry one file and return its current revision.
    pub fn find(&self, id: &Id) -> Result<Snippet, Error> {
        let revision = self.read(id)?;
        let draft = markdown::parse(&revision, id.path())?;
        Ok(Snippet {
            id: id.clone(),
            draft,
            revision,
        })
    }

    /// Create a Markdown file, adding a suffix when the generated name is already in use.
    pub fn create(&self, draft: &Draft) -> Result<Snippet, Error> {
        let draft = draft.validated()?;
        let _lock = self.try_lock()?;
        self.create_locked(draft)
    }

    /// Append normalized import rows without changing keyword-listening consent.
    pub fn import(&self, drafts: &[Draft]) -> Result<Vec<Snippet>, Error> {
        let drafts: Vec<_> = drafts
            .iter()
            .map(Draft::validated)
            .collect::<Result<_, _>>()?;
        let _lock = self.try_lock()?;
        let mut added: Vec<Snippet> = Vec::new();
        for draft in drafts {
            match self.create_locked(draft) {
                Ok(row) => added.push(row),
                Err(error) => {
                    for row in added.iter().rev() {
                        if self.check_revision(row).is_ok() {
                            fs::remove_file(row.id.path()).map_err(io_error(row.id.path()))?;
                        }
                    }
                    return Err(error);
                }
            }
        }
        Ok(added)
    }

    /// Replace the file atomically if its text still matches the editor's saved revision.
    pub fn edit(&self, original: &Snippet, draft: &Draft) -> Result<Snippet, Error> {
        let draft = draft.validated()?;
        let revision = markdown::format(&draft);
        let _lock = self.try_lock()?;
        let temp = self.temporary(&revision)?;
        self.check_revision(original)?;
        let path = original.id.path();
        temp.persist(path)
            .map_err(|error| io_error(path)(error.error))?;
        Ok(Snippet {
            id: original.id.clone(),
            draft,
            revision,
        })
    }

    /// Delete only the source revision the caller confirmed.
    pub fn delete(&self, original: &Snippet) -> Result<(), Error> {
        let _lock = self.try_lock()?;
        self.check_revision(original)?;
        fs::remove_file(original.id.path()).map_err(io_error(original.id.path()))
    }

    fn create_locked(&self, draft: Draft) -> Result<Snippet, Error> {
        let revision = markdown::format(&draft);
        let basename = slug(&draft.name);
        let mut temp = self.temporary(&revision)?;
        for suffix in 1u64.. {
            let name = if suffix == 1 {
                format!("{basename}.md")
            } else {
                format!("{basename}-{suffix}.md")
            };
            let path = self.folder.join(name);
            match temp.persist_noclobber(&path) {
                Ok(_) => {
                    return Ok(Snippet {
                        id: Id(path),
                        draft,
                        revision,
                    });
                }
                Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                    temp = error.file
                }
                Err(error) => return Err(io_error(&path)(error.error)),
            }
        }
        Err(io_error(&self.folder)(io::Error::other(
            "no available snippet filenames",
        )))
    }

    fn read(&self, id: &Id) -> Result<String, Error> {
        let path = id.path();
        if path.parent() != Some(self.folder.as_path()) || !markdown_path(path) {
            return Err(Error::OutsideLibrary);
        }
        let access = |error: io::Error| {
            if error.kind() == io::ErrorKind::NotFound {
                Error::Deleted
            } else {
                io_error(path)(error)
            }
        };
        if !fs::metadata(path).map_err(access)?.is_file() {
            return Err(Error::OutsideLibrary);
        }
        fs::read_to_string(path).map_err(access)
    }

    fn check_revision(&self, original: &Snippet) -> Result<(), Error> {
        if self.read(&original.id)? == original.revision {
            Ok(())
        } else {
            Err(Error::Changed)
        }
    }

    fn temporary(&self, text: &str) -> Result<NamedTempFile, Error> {
        let mut temp = NamedTempFile::new_in(&self.folder).map_err(io_error(&self.folder))?;
        temp.write_all(text.as_bytes())
            .map_err(io_error(&self.folder))?;
        temp.as_file().sync_all().map_err(io_error(&self.folder))?;
        Ok(temp)
    }

    fn try_lock(&self) -> Result<File, Error> {
        let path = self.folder.join(".islandcast-snippets.lock");
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(io_error(&path))?;
        file.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => Error::Busy,
            TryLockError::Error(source) => io_error(&path)(source),
        })?;
        Ok(file)
    }
}

fn markdown_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            !name.starts_with('.')
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        })
}

fn slug(name: &str) -> String {
    // Keep room for extension and suffix within the filesystem's component limit.
    const MAX_BYTES: usize = 200;
    let lowercase = name.to_lowercase();
    let mut slug = String::new();
    for word in lowercase
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
    {
        if !slug.is_empty() {
            slug.push('-');
        }
        for ch in word.chars() {
            if slug.len() + ch.len_utf8() > MAX_BYTES {
                return slug.trim_end_matches('-').to_owned();
            }
            slug.push(ch);
        }
    }
    if slug.is_empty() {
        "snippet".into()
    } else {
        slug
    }
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> Error + '_ {
    move |source| Error::Io {
        path: path.to_owned(),
        source,
    }
}
