use std::{
    fs, io,
    path::{Path, PathBuf},
};

use tempfile::TempPath;

pub(super) fn stage_whole_recording(source: &Path, destination: &Path) -> io::Result<()> {
    fs::hard_link(source, destination).or_else(|_| fs::copy(source, destination).map(|_| ()))
}

pub(super) fn recover_pending_recordings(
    directory: &Path,
    mut recover_one: impl FnMut(&Path) -> Option<PathBuf>,
) -> Option<PathBuf> {
    fs::read_dir(directory)
        .ok()?
        .flatten()
        .filter(|file| file.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|file| recover_one(&file.path()))
        .last()
}

pub(super) fn clipboard_folder(base: &Path) -> io::Result<tempfile::TempDir> {
    tempfile::Builder::new()
        .prefix("islandcast-recordings-")
        .tempdir_in(base)
}

pub(super) fn staging_folder(folder: &Path) -> io::Result<tempfile::TempDir> {
    fs::create_dir_all(folder)?;
    tempfile::Builder::new()
        .prefix(".islandcast-partial-")
        .tempdir_in(folder)
}

pub(super) fn persist_export(
    stage: PathBuf,
    folder: &Path,
    stem: &str,
    extension: &str,
) -> io::Result<PathBuf> {
    let mut stage = TempPath::try_from_path(stage)?;
    for collision in 0.. {
        let name = if collision == 0 {
            format!("{stem}.{extension}")
        } else {
            format!("{stem} ({collision}).{extension}")
        };
        let path = folder.join(name);
        match stage.persist_noclobber(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => stage = error.path,
            Err(error) => return Err(error.error),
        }
    }
    Err(io::Error::other("No recording filename available"))
}

/// Publish the finished edit and remove its staging copy only after publication.
pub fn rescue_export(source: &Path, folder: &Path) -> io::Result<PathBuf> {
    if source.parent() == Some(folder) {
        return Ok(source.to_owned());
    }
    let stem = source.file_stem().and_then(|name| name.to_str());
    let extension = source.extension().and_then(|extension| extension.to_str());
    let (Some(stem), Some(extension)) = (stem, extension) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid recording filename",
        ));
    };
    let staging = staging_folder(folder)?;
    let stage = staging.path().join("recording");
    stage_whole_recording(source, &stage)?;
    let destination = persist_export(stage, folder, stem, extension)?;
    if let Err(error) = fs::remove_file(source) {
        let _ = fs::remove_file(destination);
        return Err(error);
    }
    Ok(destination)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::MetadataExt;

    use super::*;

    #[test]
    fn clipboard_exports_use_a_named_temporary_directory_that_cleans_up_on_failure() {
        let temporary_root = tempfile::tempdir().unwrap();
        let folder = clipboard_folder(temporary_root.path()).unwrap();
        let path = folder.path().to_owned();
        assert_eq!(path.parent(), Some(temporary_root.path()));
        assert!(
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("islandcast-recordings-")
        );
        fs::write(path.join("export.mov"), b"edited").unwrap();
        drop(folder);
        assert!(!path.exists());
    }

    #[test]
    fn recovery_returns_a_real_reveal_path_only_after_a_successful_recovery() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("pending.mov");
        let ignored = folder.path().join("directory.mov");
        fs::write(&path, b"recorded").unwrap();
        fs::create_dir(&ignored).unwrap();
        let revealed = folder.path().join("Recovered.mov");

        assert_eq!(recover_pending_recordings(folder.path(), |_| None), None);
        assert_eq!(
            recover_pending_recordings(folder.path(), |file| {
                assert_eq!(file, path);
                Some(revealed.clone())
            }),
            Some(revealed)
        );
    }

    #[test]
    fn clipboard_failure_rescues_the_edited_cut_without_a_duplicate_or_clobber() {
        let folder = tempfile::tempdir().unwrap();
        let desktop = folder.path().join("Desktop");
        fs::create_dir(&desktop).unwrap();
        let original = folder.path().join("original.mov");
        let edited = folder.path().join("Edited.mp4");
        let existing = desktop.join("Edited.mp4");
        fs::write(&original, b"original recording").unwrap();
        fs::write(&edited, b"trimmed recording").unwrap();
        fs::write(&existing, b"existing recording").unwrap();

        let rescued = rescue_export(&edited, &desktop).unwrap();

        assert_eq!(rescued, desktop.join("Edited (1).mp4"));
        assert_eq!(fs::read(rescued).unwrap(), b"trimmed recording");
        assert!(!edited.exists());
        assert_eq!(fs::read(original).unwrap(), b"original recording");
        assert_eq!(fs::read(existing).unwrap(), b"existing recording");
    }

    #[test]
    fn staging_a_whole_recording_on_the_same_volume_shares_the_data() {
        let folder = tempfile::tempdir().unwrap();
        let original = folder.path().join("original.mov");
        let stage = folder.path().join("stage.mov");
        fs::write(&original, b"whole recording").unwrap();

        stage_whole_recording(&original, &stage).unwrap();
        assert_eq!(
            fs::metadata(&original).unwrap().ino(),
            fs::metadata(&stage).unwrap().ino()
        );
        fs::remove_file(&original).unwrap();
        assert_eq!(fs::read(&stage).unwrap(), b"whole recording");
    }
}
