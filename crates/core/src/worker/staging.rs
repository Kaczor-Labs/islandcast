use std::io::{self, Write};
use std::path::{Path, PathBuf};

use tempfile::NamedTempFile;

/// Owns a private attempt file beside its intended destination.
#[derive(Debug)]
pub struct StagedFile {
    file: NamedTempFile,
    destination: PathBuf,
}

impl StagedFile {
    /// Starts a fresh attempt. Old partial files are never opened as a new attempt.
    ///
    /// # Errors
    /// Returns an error if the destination has no parent or staging cannot be created.
    pub fn new(destination: &Path) -> io::Result<Self> {
        let parent = destination
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "missing staging directory")
            })?;
        Ok(Self {
            file: tempfile::Builder::new()
                .prefix(".islandcast-pending-")
                .tempfile_in(parent)?,
            destination: destination.to_owned(),
        })
    }

    /// Publishes a complete file atomically without overwriting an existing result.
    ///
    /// # Errors
    /// Returns an error if synchronization or publication fails. Failure discards this attempt.
    pub fn publish(self) -> io::Result<()> {
        self.file.as_file().sync_all()?;
        self.file
            .persist_noclobber(self.destination)
            .map_err(|error| error.error)?;
        Ok(())
    }
}

impl Write for StagedFile {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.file.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}
