use std::io::{self, Write};
use std::path::{Path, PathBuf};

use islandcast_core::launcher::index::Entry;
use islandcast_core::script_commands::{Catalog, Mode, Plan, PlanError, scan};
use islandcast_core::text_items::placeholders::Arguments;

const FOLDER_FILE: &str = "script-commands-folder";

/// The script catalogue and the input to the Tools worker.
#[derive(Debug, Default)]
pub struct Host {
    catalogue: Catalog,
}

impl Host {
    /// Reads the chosen directory when the launcher opens or Reload is requested.
    pub fn reload(&mut self, directory: &Path) -> &Catalog {
        self.catalogue = scan(directory);
        &self.catalogue
    }

    /// Returns the cached commands for the launcher index.
    pub fn entries(&self) -> Vec<Entry> {
        self.catalogue.entries()
    }

    /// Validates arguments and returns a worker job without starting a child.
    ///
    /// # Errors
    /// Returns an argument validation error from the chosen script header.
    pub fn prepare(&self, id: &str, values: &Arguments) -> Result<Option<Job>, PlanError> {
        self.catalogue
            .command(id)
            .map(|script| {
                Ok(Job {
                    plan: script.plan(values)?,
                    title: script.header.title.clone(),
                    mode: script.header.mode,
                })
            })
            .transpose()
    }
}

/// A script execution request with its output presentation metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub plan: Plan,
    pub title: String,
    pub mode: Mode,
}

/// Reads the saved script folder, falling back to the app's default.
pub fn directory(data: &Path) -> Option<PathBuf> {
    std::fs::read_to_string(data.join(FOLDER_FILE))
        .ok()
        .map(|text| PathBuf::from(text.trim()))
        .filter(|path| path.is_absolute())
        .or_else(super::default_directory)
}

/// Saves an explicit script directory choice without triggering a scan.
///
/// # Errors
/// Returns an error for an invalid path or an unsuccessful write.
pub fn save_directory(data: &Path, directory: &Path) -> io::Result<()> {
    let path = directory
        .to_str()
        .filter(|path| directory.is_absolute() && !path.contains('\0') && path.trim() == *path)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid script directory"))?;
    std::fs::create_dir_all(data)?;
    let mut temporary = tempfile::NamedTempFile::new_in(data)?;
    temporary.write_all(path.as_bytes())?;
    temporary.as_file().sync_all()?;
    temporary.persist(data.join(FOLDER_FILE))?;
    Ok(())
}
