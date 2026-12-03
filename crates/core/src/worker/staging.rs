use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use tempfile::NamedTempFile;

/// Owns a private attempt file beside its intended destination.
#[derive(Debug)]
pub struct StagedFile {
    file: NamedTempFile,
    destination: PathBuf,
    parent: File,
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
            parent: File::open(parent)?,
            file: tempfile::Builder::new()
                .prefix(".islandcast-pending-")
                .tempfile_in(parent)?,
            destination: destination.to_owned(),
        })
    }

    /// Publishes a complete file atomically without overwriting an existing result.
    ///
    /// # Errors
    /// An existing destination returns `AlreadyExists`. A directory sync error can occur
    /// after the completed file is visible at the destination.
    pub fn publish(self) -> io::Result<()> {
        self.file.as_file().sync_all()?;
        self.file
            .persist_noclobber(self.destination)
            .map_err(|error| error.error)?;
        self.parent.sync_all()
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
