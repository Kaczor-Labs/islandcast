// Ported from Tinycast, Tinycast/Features/Snippets/Model/SnippetRepository.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tempfile::NamedTempFile;

use super::{Draft, Error, Id, Issue, Snapshot, Snippet, SnippetContent, markdown};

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
        self.load(None)
    }

    /// Load the library and find the paths to watch for linked entries.
    pub fn list_with_linked_paths(&self) -> Result<(Snapshot, Vec<PathBuf>), Error> {
        let mut linked_paths = BTreeSet::new();
        let snapshot = self.load(Some(&mut linked_paths))?;
        Ok((snapshot, linked_paths.into_iter().collect()))
    }

    fn load(&self, mut linked_paths: Option<&mut BTreeSet<PathBuf>>) -> Result<Snapshot, Error> {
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
            if let Some(paths) = linked_paths.as_deref_mut() {
                linked_file_paths(id.path(), paths);
            }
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
        Ok(snippet(id.clone(), draft, &revision))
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
        Ok(snippet(original.id.clone(), draft, &revision))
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
                    return Ok(snippet(Id(path), draft, &revision));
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
        let current = self.read(&original.id)?;
        if current.strip_prefix(&original.revision_header) == Some(&original.draft.body) {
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

fn snippet(id: Id, draft: Draft, source: &str) -> Snippet {
    // The parser keeps the body as a byte-exact suffix of the source.
    let revision_header = source
        .strip_suffix(draft.body.as_str())
        .expect("the snippet body must be an exact suffix of its source")
        .to_owned();
    Snippet {
        id,
        content: Arc::new(SnippetContent {
            draft,
            revision_header,
        }),
    }
}

fn linked_file_paths(path: &Path, targets: &mut BTreeSet<PathBuf>) {
    let mut current = path.to_owned();
    while let Ok(link) = fs::read_link(&current) {
        let Some(parent) = current.parent() else {
            break;
        };
        let Some(target) = watchable_path(&parent.join(link)) else {
            break;
        };
        if !targets.insert(target.clone()) {
            break;
        }
        current = target;
    }
}

fn watchable_path(path: &Path) -> Option<PathBuf> {
    let mut path = path;
    while let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        if let Ok(parent) = parent.canonicalize() {
            return Some(parent.join(name));
        }
        path = parent;
    }
    None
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[should_panic(expected = "the snippet body must be an exact suffix of its source")]
    fn rejects_a_body_that_is_not_the_source_suffix() {
        snippet(
            Id(PathBuf::from("entry.md")),
            Draft {
                body: "Z".into(),
                ..Draft::default()
            },
            "éX",
        );
    }

    #[test]
    fn clones_share_the_body_and_keep_exact_revision_checks() {
        let temp = tempfile::tempdir().unwrap();
        let library = Snippets::open(temp.path()).unwrap();
        let path = library.folder().join("entry.md");
        let text = "---\r\nname: \"Entry\"\r\n---\r\nA long body\n";
        fs::write(&path, text).unwrap();
        let snippet = library.list().unwrap().records.pop().unwrap();
        let clone = snippet.clone();
        assert!(std::ptr::eq(
            snippet.draft.body.as_str(),
            clone.draft.body.as_str()
        ));

        fs::write(path, text.replace("name:", "NAME:")).unwrap();
        assert!(matches!(library.delete(&clone), Err(Error::Changed)));
    }
}
