// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/Backup/Model/BackupArchive.swift.

#![cfg(target_os = "macos")]

mod archive;

pub use archive::{open, seal};

use std::ffi::CString;
use std::io;
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;

/// Replace an existing data directory atomically. Both directories must be on the same volume.
/// On success the old directory is at `replacement`.
///
/// # Errors
/// Returns an error if macOS cannot swap the directories.
pub fn swap_directories(replacement: &Path, data: &Path) -> io::Result<()> {
    let source = CString::new(replacement.as_os_str().as_bytes())?;
    let destination = CString::new(data.as_os_str().as_bytes())?;
    // SAFETY: Both strings are NUL-terminated and live through the call.
    if unsafe { libc::renamex_np(source.as_ptr(), destination.as_ptr(), libc::RENAME_SWAP) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
