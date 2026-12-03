use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
};

use core_rules::backup;
use islandcast_mac::backup as mac;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub(super) enum Input {
    Startup,
    Name,
    Export { path: PathBuf },
    Validate { path: PathBuf },
    Confirm { token: String },
    Cancel { token: String },
}

#[derive(Default)]
pub(super) struct Restore {
    lock: Option<File>,
}

impl Restore {
    pub(super) fn update(&mut self, input: Input, data: &Path) -> Value {
        self.apply(input, data)
            .unwrap_or_else(|error| json!({"error": error.to_string()}))
    }

    fn apply(&mut self, input: Input, data: &Path) -> Result<Value, Box<dyn std::error::Error>> {
        let parent = data
            .parent()
            .ok_or_else(|| io::Error::other("Missing data folder."))?;
        Ok(match input {
            Input::Startup => {
                if self.lock.is_some() {
                    return Ok(json!({"ready": true}));
                }
                fs::create_dir_all(parent)?;
                let lock = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(parent.join(".islandcast-data.lock"))?;
                lock.try_lock()?;
                self.lock = Some(lock);
                match backup::install_pending(data, mac::swap_directories) {
                    Ok(restored) => json!({"ready": true, "restored": restored}),
                    Err(error) => json!({"ready": true, "error": error.to_string()}),
                }
            }
            Input::Name => json!({"name": backup::suggested_name()}),
            Input::Export { path } => {
                if path.extension().and_then(|ext| ext.to_str()) != Some(backup::EXTENSION) {
                    return Ok(json!({"error": "Save the backup with the .islandcast extension."}));
                }
                let stage = tempfile::tempdir()?;
                let skipped = backup::compose(data, stage.path(), env!("CARGO_PKG_VERSION"))?;
                backup::validate(stage.path())?;
                mac::seal(stage.path(), &path)?;
                json!({"skipped": skipped})
            }
            Input::Validate { path } => {
                let stage = tempfile::Builder::new()
                    .prefix(backup::STAGE_PREFIX)
                    .tempdir_in(parent)?;
                let bundle = stage.path().join(backup::RESTORE_PAYLOAD);
                fs::create_dir(&bundle)?;
                mac::open(&path, &bundle, backup::allows).map_err(|error| {
                    if error.kind() == io::ErrorKind::InvalidData {
                        io::Error::other(backup::Error::Damaged)
                    } else {
                        error
                    }
                })?;
                let count = backup::validate(&bundle)?;
                let token = stage
                    .path()
                    .file_name()
                    .and_then(|name| name.to_str())
                    .ok_or_else(|| io::Error::other("Missing restore identifier."))?
                    .to_owned();
                let _ = stage.keep();
                json!({"token": token, "count": count})
            }
            Input::Confirm { token } => {
                if self.lock.is_none() {
                    return Ok(json!({"error": "Restore needs the data lock."}));
                }
                let stage = validated_stage(parent, &token)?;
                backup::queue_restore(data, &stage)?;
                json!({"queued": true})
            }
            Input::Cancel { token } => {
                let stage = validated_stage(parent, &token)?;
                fs::remove_dir_all(stage)?;
                json!({"cancelled": true})
            }
        })
    }
}

impl Drop for Restore {
    fn drop(&mut self) {
        if let Some(lock) = &self.lock {
            // A child forked before its exec shares this open file description; closing alone leaves it locked.
            let _ = lock.unlock();
        }
    }
}

fn validated_stage(parent: &Path, token: &str) -> io::Result<PathBuf> {
    let path = Path::new(token);
    if !token.starts_with(backup::STAGE_PREFIX)
        || path.file_name().and_then(|name| name.to_str()) != Some(token)
    {
        return Err(io::Error::other("Invalid restore identifier."));
    }
    let stage = parent.join(path);
    if !fs::symlink_metadata(&stage)?.is_dir() {
        return Err(io::Error::other("Invalid restore stage."));
    }
    Ok(stage)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Input, Restore};

    #[cfg(target_os = "macos")]
    #[test]
    fn closing_restore_releases_the_lock_a_duplicate_descriptor_shares() {
        let directory = tempfile::tempdir().unwrap();
        let data = directory.path().join("Data");
        std::fs::create_dir(&data).unwrap();
        let mut first = Restore::default();
        assert_eq!(
            first.update(Input::Startup, &data),
            json!({"ready": true, "restored": false})
        );
        let inherited = first.lock.as_ref().unwrap().try_clone().unwrap();
        drop(first);
        assert_eq!(
            Restore::default().update(Input::Startup, &data),
            json!({"ready": true, "restored": false})
        );
        drop(inherited);
    }
}
