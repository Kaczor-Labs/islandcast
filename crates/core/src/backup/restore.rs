use std::fs;
use std::io;
use std::path::Path;

use super::{
    BEFORE_RESTORE_PREFIX, INCOMPLETE, STAGE_PREFIX, prepare_install, sweep_stages, validate,
};

const PENDING: &str = ".islandcast-pending-restore";
const TOKEN: &str = "restore-id";
pub(super) const INSTALLED: &str = ".islandcast-restore-id";

/// Subdirectory of a private restore stage containing the extracted format 2 payload.
pub const RESTORE_PAYLOAD: &str = "bundle";

/// Queue a validated restore stage for startup. The stage must be beside the data directory.
///
/// # Errors
/// Returns an error if the stage cannot be marked or moved into place.
pub fn queue_restore(data: &Path, stage: &Path) -> io::Result<()> {
    let parent = data_parent(data)?;
    fs::write(stage.join(TOKEN), uuid::Uuid::new_v4().to_string())?;
    fs::rename(stage, parent.join(PENDING))
}

/// Apply an approved restore under the data lock before opening any stores. `swap` must exchange
/// both directories atomically and leave them in place on error. Returns whether a restore was
/// installed or had already been installed by an interrupted run.
///
/// # Errors
/// Returns an error if startup preparation, validation or installation fails. The installer
/// attempts to discard a failed request. After installation, cleanup failures are logged and
/// the receipt prevents a pending request from being applied again.
pub fn install_pending(
    data: &Path,
    swap: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<bool> {
    let parent = data_parent(data)?;
    sweep_stages(parent)?;
    let pending = parent.join(PENDING);
    if !pending.try_exists()? {
        return Ok(false);
    }
    if let Err(error) = apply_pending(data, parent, &pending, swap) {
        if let Err(cleanup) = discard_pending(parent, &pending) {
            eprintln!("Islandcast could not clear the failed restore: {cleanup}");
        }
        return Err(error);
    }
    let cleanup = (|| {
        remove_if_present(&data.join(INCOMPLETE))?;
        discard_pending(parent, &pending)?;
        remove_if_present(&data.join(INSTALLED))
    })();
    if let Err(error) = cleanup {
        eprintln!("Islandcast could not clear the finished restore: {error}");
    }
    Ok(true)
}

fn apply_pending(
    data: &Path,
    parent: &Path,
    pending: &Path,
    swap: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let token = fs::read_to_string(pending.join(TOKEN))?;
    let exists = match fs::symlink_metadata(data) {
        Ok(attributes) if attributes.is_dir() => true,
        Ok(_) => {
            return Err(io::Error::other(
                "Islandcast's data path is not a directory",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(error),
    };
    if fs::read_to_string(data.join(INSTALLED)).as_deref().ok() == Some(&token) {
        return Ok(());
    }
    let bundle = pending.join(RESTORE_PAYLOAD);
    validate(&bundle).map_err(io::Error::other)?;
    remove_if_present(&data.join(INCOMPLETE))?;
    let replacement = tempfile::Builder::new()
        .prefix(BEFORE_RESTORE_PREFIX)
        .tempdir_in(parent)?;
    fs::write(replacement.path().join(INCOMPLETE), "")?;
    prepare_install(&bundle, data, replacement.path()).map_err(io::Error::other)?;
    fs::write(replacement.path().join(INSTALLED), token)?;
    if exists {
        swap(replacement.path(), data)?;
        let _ = replacement.keep();
    } else {
        fs::rename(replacement.path(), data)?;
    }
    Ok(())
}

fn discard_pending(parent: &Path, pending: &Path) -> io::Result<()> {
    let cleanup = tempfile::Builder::new()
        .prefix(STAGE_PREFIX)
        .tempdir_in(parent)?;
    fs::rename(pending, cleanup.path().join(RESTORE_PAYLOAD))
}

fn data_parent(data: &Path) -> io::Result<&Path> {
    data.parent()
        .ok_or_else(|| io::Error::other("Missing data folder"))
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
