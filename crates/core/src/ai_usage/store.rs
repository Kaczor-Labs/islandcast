//! The account list and the last known reports, as JSON files in the app's data folder.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{Account, Cache};

const ACCOUNTS: &str = "ai-usage-accounts.json";
const CACHE: &str = "ai-usage-cache.json";

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("could not read or write {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The account list could not be read; it was set aside so nothing overwrites it.
    #[error("{path} was not a valid account list and was moved to {moved}")]
    Invalid { path: PathBuf, moved: PathBuf },
}

#[derive(Serialize, Deserialize)]
struct Accounts {
    accounts: Vec<Account>,
}

#[derive(Clone, Debug)]
pub struct Store {
    folder: PathBuf,
}

impl Store {
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
        }
    }

    /// The saved accounts; none when nothing is saved yet.
    ///
    /// # Errors
    ///
    /// [`StoreError::Invalid`] when the file is not an account list. It is renamed with an
    /// `.invalid` suffix first, so the next save starts a new list without losing it.
    pub fn load_accounts(&self) -> Result<Vec<Account>, StoreError> {
        let path = self.folder.join(ACCOUNTS);
        let Some(text) = read(&path)? else {
            return Ok(Vec::new());
        };
        match serde_json::from_str::<Accounts>(&text) {
            Ok(saved) => Ok(saved.accounts),
            Err(_) => {
                let moved = path.with_extension("json.invalid");
                std::fs::rename(&path, &moved).map_err(|source| StoreError::Io {
                    path: path.clone(),
                    source,
                })?;
                Err(StoreError::Invalid { path, moved })
            }
        }
    }

    /// # Errors
    ///
    /// When the folder or the file cannot be written.
    pub fn save_accounts(&self, accounts: &[Account]) -> Result<(), StoreError> {
        #[derive(Serialize)]
        struct Saved<'a> {
            accounts: &'a [Account],
        }
        self.write(ACCOUNTS, &Saved { accounts })
    }

    /// The last known reports. The cache is only a copy, so a missing or unreadable file is an
    /// empty cache.
    pub fn load_cache(&self) -> Cache {
        read(&self.folder.join(CACHE))
            .ok()
            .flatten()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// # Errors
    ///
    /// When the folder or the file cannot be written.
    pub fn save_cache(&self, cache: &Cache) -> Result<(), StoreError> {
        self.write(CACHE, cache)
    }

    /// Writes a sibling file and renames it over the old one, so a crash never leaves half a
    /// file.
    fn write(&self, name: &str, value: &impl Serialize) -> Result<(), StoreError> {
        let path = self.folder.join(name);
        let io = |source| StoreError::Io {
            path: path.clone(),
            source,
        };
        std::fs::create_dir_all(&self.folder).map_err(io)?;
        let text = serde_json::to_vec_pretty(value).map_err(|error| io(error.into()))?;
        let mut file = tempfile::NamedTempFile::new_in(&self.folder).map_err(io)?;
        file.write_all(&text).map_err(io)?;
        file.persist(&path).map_err(|error| io(error.error))?;
        Ok(())
    }
}

fn read(path: &Path) -> Result<Option<String>, StoreError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(StoreError::Io {
            path: path.to_owned(),
            source,
        }),
    }
}
