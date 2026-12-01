// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/Backup/Service/{BackupActions,BackupStaging}.swift.

use std::cell::RefCell;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::{App, AppContext as _, AsyncApp, Entity, PathPromptOptions, SharedString};
use islandcast_core::backup as model;
use islandcast_mac::backup as mac;
use islandcast_ui::settings::backup::{Action, Backup, Status};
use tempfile::{Builder, TempDir};

use crate::data_folder;

const PENDING: &str = ".islandcast-pending-restore";
const BUNDLE: &str = "bundle";
const TOKEN: &str = "restore-id";
const INSTALLED: &str = ".islandcast-restore-id";

/// Keep two app processes from opening the data directory during a restore.
pub fn lock() -> io::Result<Option<File>> {
    let Some(data) = data_folder() else {
        return Ok(None);
    };
    let parent = data_parent(&data)?;
    fs::create_dir_all(parent)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(parent.join(".islandcast-data.lock"))?;
    file.try_lock()?;
    Ok(Some(file))
}

/// Apply an approved restore before any feature loads settings or opens a store.
pub fn restore_on_start() -> Option<Status> {
    let data = data_folder()?;
    if let Ok(parent) = data_parent(&data)
        && let Err(error) = model::sweep_stages(parent)
    {
        eprintln!("Islandcast could not clear old restore files: {error}");
    }
    match install_pending(&data) {
        Ok(false) => None,
        Ok(true) => Some(Status::Success("Backup restored.".into())),
        Err(error) => {
            if let Ok(parent) = data_parent(&data)
                && let Err(cleanup) = discard(parent, &parent.join(PENDING))
            {
                eprintln!("Islandcast could not clear the failed restore: {cleanup}");
            }
            Some(failure("Couldn't restore the backup", error))
        }
    }
}

pub fn page(initial: Option<Status>, cx: &mut App) -> Entity<Backup> {
    let view = cx.new(|_| Backup::new(initial, islandcast::images()));
    let prepared = Rc::new(RefCell::new(None));
    cx.subscribe(&view, move |view, action: &Action, cx| {
        let prepared = prepared.clone();
        let action = *action;
        cx.spawn(async move |cx| {
            run(action, view, prepared, cx).await;
        })
        .detach();
    })
    .detach();
    view
}

async fn run(
    action: Action,
    view: Entity<Backup>,
    prepared: Rc<RefCell<Option<TempDir>>>,
    cx: &mut AsyncApp,
) {
    let Some(data) = data_folder() else {
        view.update(cx, |view, cx| {
            view.finish(
                Some(Status::Failure(
                    "Couldn't find Islandcast's data folder.".into(),
                )),
                cx,
            );
        });
        return;
    };
    let status = match action {
        Action::Export => export(data, cx).await,
        Action::ChooseFile => {
            let prompt = cx.update(|cx| {
                cx.activate(true);
                cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Choose".into()),
                })
            });
            match prompt.await {
                Ok(Ok(Some(mut paths))) if paths.len() == 1 => {
                    let path = paths.remove(0);
                    let filename = SharedString::from(
                        path.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                    );
                    if let Some(previous) = prepared.take() {
                        cx.background_spawn(async move { drop(previous) }).detach();
                    }
                    view.update(cx, |view, _| view.clear_preview());
                    let result = cx
                        .background_spawn(async move { prepare(&data, &path) })
                        .await;
                    match result {
                        Ok((stage, count)) => {
                            prepared.replace(Some(stage));
                            view.update(cx, |view, _| view.prepared(filename, count));
                            None
                        }
                        Err(message) => Some(Status::Failure(message.into())),
                    }
                }
                Ok(Ok(_)) => None,
                _ => Some(Status::Failure("Couldn't open the file chooser.".into())),
            }
        }
        Action::Restore => {
            let stage = prepared.take();
            match stage {
                Some(stage) => {
                    let result = cx
                        .background_spawn(async move { queue(&data, &stage) })
                        .await;
                    view.update(cx, |view, _| view.clear_preview());
                    match result {
                        Ok(()) => {
                            cx.update(App::restart);
                            Some(Status::Success(
                                "Backup ready. Restart Islandcast to restore it.".into(),
                            ))
                        }
                        Err(error) => Some(failure("Couldn't prepare the restore", error)),
                    }
                }
                None => None,
            }
        }
    };
    view.update(cx, |view, cx| view.finish(status, cx));
}

async fn export(data: PathBuf, cx: &mut AsyncApp) -> Option<Status> {
    let location = cx.update(|cx| {
        cx.activate(true);
        cx.prompt_for_new_path(
            data.parent().and_then(Path::parent).unwrap_or(&data),
            Some(&model::suggested_name()),
        )
    });
    let destination = match location.await {
        Ok(Ok(Some(path))) => path,
        Ok(Ok(None)) => return None,
        _ => return Some(Status::Failure("Couldn't open the save dialog.".into())),
    };
    if destination.extension().and_then(|ext| ext.to_str()) != Some(model::EXTENSION) {
        return Some(Status::Failure(
            "Save the backup with the .islandcast extension.".into(),
        ));
    }
    let result = cx
        .background_spawn(async move { export_to(&data, &destination) })
        .await;
    Some(match result {
        Ok(0) => Status::Success("Backup exported.".into()),
        Ok(1) => Status::Success(
            "Backup exported. 1 clipboard image was unavailable and skipped.".into(),
        ),
        Ok(skipped) => Status::Success(
            format!("Backup exported. {skipped} clipboard images were unavailable and skipped.")
                .into(),
        ),
        Err(error) => Status::Failure(error.into()),
    })
}

/// Returns how many clipboard images were missing and left out.
fn export_to(data: &Path, destination: &Path) -> Result<usize, String> {
    let stage = tempfile::tempdir().map_err(|error| error.to_string())?;
    let skipped = model::compose(data, stage.path(), env!("CARGO_PKG_VERSION"))
        .map_err(|error| error.to_string())?;
    model::validate(stage.path()).map_err(|error| error.to_string())?;
    mac::seal(stage.path(), destination)
        .map_err(|error| format!("Couldn't write the backup file. {error}"))?;
    Ok(skipped)
}

fn prepare(data: &Path, path: &Path) -> Result<(TempDir, usize), String> {
    let parent = data_parent(data).map_err(|error| error.to_string())?;
    let stage = Builder::new()
        .prefix(model::STAGE_PREFIX)
        .tempdir_in(parent)
        .map_err(|error| error.to_string())?;
    let bundle = stage.path().join(BUNDLE);
    fs::create_dir(&bundle).map_err(|error| error.to_string())?;
    mac::open(path, &bundle, model::allows).map_err(|error| {
        if error.kind() == io::ErrorKind::InvalidData {
            model::Error::Damaged.to_string()
        } else {
            format!("Couldn't read the backup file. {error}")
        }
    })?;
    let count = model::validate(&bundle).map_err(|error| error.to_string())?;
    Ok((stage, count))
}

fn queue(data: &Path, stage: &TempDir) -> io::Result<()> {
    let parent = data_parent(data)?;
    let token = stage
        .path()
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| io::Error::other("Missing restore identifier"))?;
    fs::write(stage.path().join(TOKEN), token)?;
    fs::rename(stage.path(), parent.join(PENDING))
}

fn install_pending(data: &Path) -> io::Result<bool> {
    let parent = data_parent(data)?;
    let pending = parent.join(PENDING);
    if !pending.try_exists()? {
        return Ok(false);
    }
    let token = fs::read_to_string(pending.join(TOKEN))?;
    let marker = data.join(INSTALLED);
    if fs::read_to_string(&marker).as_deref().ok() != Some(&token) {
        let bundle = pending.join(BUNDLE);
        model::validate(&bundle).map_err(io::Error::other)?;
        match fs::remove_file(data.join(model::INCOMPLETE)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let replacement = Builder::new()
            .prefix(model::BEFORE_RESTORE_PREFIX)
            .tempdir_in(parent)?;
        fs::write(replacement.path().join(model::INCOMPLETE), "")?;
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
        model::prepare_install(&bundle, data, replacement.path()).map_err(io::Error::other)?;
        fs::write(replacement.path().join(INSTALLED), token)?;
        if exists {
            mac::swap_directories(replacement.path(), data)?;
            // The old data is now at the temporary path. Preserve it for recovery.
            let _ = replacement.keep();
        } else {
            fs::rename(replacement.path(), data)?;
        }
        let _ = fs::remove_file(data.join(model::INCOMPLETE));
    }
    // A restart interrupted after the swap sees the token and only retries cleanup.
    if let Err(error) = discard(parent, &pending) {
        eprintln!("Islandcast could not clear the finished restore: {error}");
    } else {
        let _ = fs::remove_file(marker);
    }
    Ok(true)
}

fn discard(parent: &Path, pending: &Path) -> io::Result<()> {
    let cleanup = tempfile::tempdir_in(parent)?;
    fs::rename(pending, cleanup.path().join(BUNDLE))
}

fn data_parent(data: &Path) -> io::Result<&Path> {
    data.parent()
        .ok_or_else(|| io::Error::other("Missing data folder"))
}

fn failure(operation: &str, error: impl std::fmt::Display) -> Status {
    Status::Failure(format!("{operation}. {error}").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_the_validated_archive_on_start_and_only_once() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("Islandcast");
        fs::create_dir(&data).unwrap();
        let settings = data.join("settings.json");
        fs::write(&settings, r#"{"favoriteApps":["example.test"]}"#).unwrap();
        let mut emoji = islandcast_core::emoji::Store::open(&data).unwrap();
        emoji.replace_pins(&["🐈".into()]).unwrap();
        let archive = temp.path().join("example.islandcast");
        export_to(&data, &archive).unwrap();

        fs::write(&settings, "{}").unwrap();
        emoji.replace_pins(&["🐕".into()]).unwrap();
        let (stage, count) = prepare(&data, &archive).unwrap();
        assert_eq!(count, 2);
        assert_eq!(fs::read_to_string(&settings).unwrap(), "{}");
        queue(&data, &stage).unwrap();
        assert_eq!(fs::read_to_string(&settings).unwrap(), "{}");
        assert_eq!(emoji.library().unwrap().pins, ["🐕"]);
        drop(emoji);
        assert!(install_pending(&data).unwrap());
        assert_eq!(
            fs::read_to_string(&settings).unwrap(),
            r#"{"favoriteApps":["example.test"]}"#
        );
        let mut restored = islandcast_core::emoji::Store::open(&data).unwrap();
        assert_eq!(restored.library().unwrap().pins, ["🐈"]);
        assert!(!install_pending(&data).unwrap());
        let previous: Vec<_> = fs::read_dir(temp.path())
            .unwrap()
            .map(|entry| entry.unwrap())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(model::BEFORE_RESTORE_PREFIX)
            })
            .collect();
        assert_eq!(previous.len(), 1);
        let previous = previous[0].path();
        assert_eq!(
            fs::read_to_string(previous.join("settings.json")).unwrap(),
            "{}"
        );
        let mut old_emoji = islandcast_core::emoji::Store::open(&previous).unwrap();
        assert_eq!(old_emoji.library().unwrap().pins, ["🐕"]);
    }

    #[test]
    fn damaged_staged_data_does_not_replace_current_settings() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("Islandcast");
        fs::create_dir(&data).unwrap();
        let settings = data.join("settings.json");
        fs::write(&settings, "{}").unwrap();
        let archive = temp.path().join("example.islandcast");
        export_to(&data, &archive).unwrap();

        let (stage, _) = prepare(&data, &archive).unwrap();
        fs::remove_file(stage.path().join(BUNDLE).join("settings.json")).unwrap();
        queue(&data, &stage).unwrap();
        assert!(install_pending(&data).is_err());
        assert_eq!(fs::read_to_string(&settings).unwrap(), "{}");
    }
}
