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

    /// Stage in a host-owned private directory on the destination volume.
    ///
    /// # Errors
    /// Returns an error when the destination or staging directory cannot be opened.
    pub fn new_in(destination: &Path, directory: &Path) -> io::Result<Self> {
        let file = tempfile::Builder::new()
            .prefix(".islandcast-pending-")
            .tempfile_in(directory)?;
        Self::adopt(destination, file)
    }

    /// Take ownership of a completed attempt on the destination volume.
    ///
    /// # Errors
    /// Returns an error when the destination directory cannot be opened.
    pub fn adopt(destination: &Path, file: NamedTempFile) -> io::Result<Self> {
        let parent = destination
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .ok_or_else(missing_directory)?;
        Ok(Self {
            parent: File::open(parent)?,
            file,
            destination: destination.to_owned(),
        })
    }

    /// Final name requested by the caller.
    #[must_use]
    pub fn destination(&self) -> &Path {
        &self.destination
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

    /// Atomically replace the exact output path approved by the save dialog.
    ///
    /// # Errors
    /// Returns an error if syncing or replacing the destination fails.
    pub fn replace(self) -> io::Result<PathBuf> {
        self.file.as_file().sync_all()?;
        self.file
            .persist(&self.destination)
            .map_err(|error| error.error)?;
        self.parent.sync_all()?;
        Ok(self.destination)
    }

    /// Publishes under the requested name or a numbered sibling.
    ///
    /// # Errors
    /// Returns an error if the destination has no UTF-8 stem or publication fails.
    pub fn publish_unique(self) -> io::Result<PathBuf> {
        let stem = self
            .destination
            .file_stem()
            .and_then(|name| name.to_str())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing filename"))?;
        let suffix = self
            .destination
            .extension()
            .and_then(|ext| ext.to_str())
            .map_or_else(String::new, |ext| format!(".{ext}"));
        let mut file = self.file;
        file.as_file().sync_all()?;
        for collision in 0..=u32::MAX {
            let path = if collision == 0 {
                self.destination.clone()
            } else {
                self.destination
                    .with_file_name(format!("{stem} ({collision}){suffix}"))
            };
            match file.persist_noclobber(&path) {
                Ok(_) => {
                    self.parent.sync_all()?;
                    return Ok(path);
                }
                Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                    file = error.file;
                }
                Err(error) => return Err(error.error),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "no available output name",
        ))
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

fn missing_directory() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "missing staging directory")
}
