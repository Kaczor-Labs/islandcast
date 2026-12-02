// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/Backup/Model/{BackupBundle,BackupManifest}.swift and
// Tinycast/Features/Backup/Service/{BackupComposer,BackupApplier}.swift.

mod restore;
mod storage;

pub use restore::{RESTORE_PAYLOAD, install_pending, queue_restore};

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub const EXTENSION: &str = "islandcast";
const MANIFEST: &str = "manifest.json";
const FORMAT: u32 = 2;
const MANIFEST_LIMIT: u64 = 64 * 1024;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    #[error("This file isn't an Islandcast backup, or it's damaged.")]
    Damaged,
    #[error(
        "This backup was made by a different version of Islandcast (format {0}, expected {FORMAT}). Export again from the Mac that has your setup."
    )]
    Format(u32),
    #[error("Couldn't read {0}: {1}")]
    Read(String, #[source] io::Error),
    #[error("Couldn't write {0}: {1}")]
    Write(String, #[source] io::Error),
    #[error("Couldn't back up {0}: {1}")]
    Database(String, #[source] rusqlite::Error),
    #[error("Couldn't back up {0} while it was changing. Try exporting again.")]
    Busy(String),
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    format: u32,
    payload: String,
    app_version: String,
    created_at: String,
    counts: BTreeMap<String, usize>,
}

/// The default name offered in the save panel.
#[must_use]
pub fn suggested_name() -> String {
    format!(
        "Islandcast-{}.{EXTENSION}",
        OffsetDateTime::now_utc().date()
    )
}

/// Build the payload in a private, empty directory. Each database is a standalone SQLite snapshot.
/// Returns how many clipboard images were missing, whose clips the backup leaves out.
///
/// # Errors
/// Returns an error if a store cannot be read consistently or staging cannot be written.
pub fn compose(data: &Path, bundle: &Path, app_version: &str) -> Result<usize, Error> {
    let (counts, skipped) = storage::snapshot(data, bundle)?;
    let manifest = Manifest {
        format: FORMAT,
        payload: "islandcast".into(),
        app_version: app_version.into(),
        created_at: OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .map_err(|error| Error::Write(MANIFEST.into(), io::Error::other(error)))?,
        counts,
    };
    let bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|error| Error::Write(MANIFEST.into(), error.into()))?;
    fs::write(bundle.join(MANIFEST), bytes)
        .map_err(|error| Error::Write(MANIFEST.into(), error))?;
    Ok(skipped)
}

/// Check whether an archive entry belongs to the format before creating it in staging.
#[must_use]
pub fn allows(path: &Path, directory: bool) -> bool {
    if path == Path::new(MANIFEST) {
        return !directory;
    }
    storage::allows(path, directory)
}

/// Validate the complete table of contents and the data before asking for confirmation.
/// Returns the number of files the backup carries.
///
/// # Errors
/// Returns an error for an unreadable, unsupported, or inconsistent backup.
pub fn validate(bundle: &Path) -> Result<usize, Error> {
    let path = bundle.join(MANIFEST);
    if !fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file()) {
        return Err(Error::Damaged);
    }
    let file = File::open(path).map_err(|_| Error::Damaged)?;
    let mut bytes = Vec::new();
    file.take(MANIFEST_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Damaged)?;
    if bytes.len() as u64 > MANIFEST_LIMIT {
        return Err(Error::Damaged);
    }
    let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|_| Error::Damaged)?;
    if manifest.payload != "islandcast" {
        return Err(Error::Damaged);
    }
    if manifest.format != FORMAT {
        return Err(Error::Format(manifest.format));
    }
    OffsetDateTime::parse(&manifest.created_at, &Rfc3339).map_err(|_| Error::Damaged)?;
    if storage::validate(bundle)? != manifest.counts {
        return Err(Error::Damaged);
    }
    Ok(manifest.counts.values().sum())
}

/// Copy the approved payload into an empty installation directory. Preserve files outside the
/// backup's scope and omit obsolete SQLite sidecars before the caller swaps the directories.
///
/// # Errors
/// Returns an error if either tree cannot be read or its files cannot be linked on this volume.
pub fn prepare_install(bundle: &Path, data: &Path, install: &Path) -> Result<(), Error> {
    storage::prepare_install(bundle, data, install)
}

/// The name every restore stage in the data folder's parent starts with.
pub const STAGE_PREFIX: &str = ".islandcast-restore-";
/// The name a restore's replacement folder starts with. After the swap it holds the previous
/// data, kept for manual recovery.
pub const BEFORE_RESTORE_PREFIX: &str = ".islandcast-before-restore-";
/// Marks a replacement folder that was never swapped in. The installer writes it first and removes it
/// from the data folder after the swap and before any install, so a recovery copy never has it.
pub const INCOMPLETE: &str = ".islandcast-incomplete";

/// Remove the restore stages and unfinished replacement folders a killed run left in `parent`. Call it only while holding the data
/// lock and before any stage of this run exists; each one is a full copy of a backup.
///
/// # Errors
/// Returns an error if `parent` cannot be listed. A stage that cannot be removed is skipped.
pub fn sweep_stages(parent: &Path) -> io::Result<()> {
    for entry in fs::read_dir(parent)? {
        let entry = entry?;
        let is_stage = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(STAGE_PREFIX));
        let is_replacement = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(BEFORE_RESTORE_PREFIX));
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let path = entry.path();
        if is_stage || (is_replacement && path.join(INCOMPLETE).exists()) {
            let _ = fs::remove_dir_all(path);
        } else if is_replacement {
            // Removes only a replacement killed before its first file.
            let _ = fs::remove_dir(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
