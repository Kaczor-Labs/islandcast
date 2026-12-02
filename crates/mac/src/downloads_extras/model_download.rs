// Ported from Tinycast, Tinycast/Features/Dictation/Service/DictationModelDownloader.swift,
// commit da2c4e44238b166f774bd3d63e37d12b0616af94, AGPL-3.0-or-later.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::Duration;

use islandcast_core::downloads_extras::Cancellation;
use islandcast_core::downloads_extras::speech::{
    COMPONENTS, DIRECTORY, Manifest, ManifestError, ModelDigest, ModelFile, ModelProgress,
};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{process, web};

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    #[error("model download was cancelled")]
    Cancelled,
    #[error("another model download is running")]
    Busy,
    #[error("invalid model tree")]
    Manifest(#[from] ManifestError),
    #[error("model download failed")]
    Network,
    #[error("model file failed verification: {0}")]
    Verification(String),
    #[error("could not write the model")]
    Io(#[from] io::Error),
}

trait Transfer {
    fn manifest(&mut self, cancellation: &Cancellation) -> Result<Vec<u8>, Error>;
    fn file(
        &mut self,
        file: &ModelFile,
        target: &Path,
        cancellation: &Cancellation,
        bytes: &mut dyn FnMut(u64),
    ) -> Result<(), Error>;
}

struct Network;

impl Transfer for Network {
    fn manifest(&mut self, cancellation: &Cancellation) -> Result<Vec<u8>, Error> {
        let reply = web::http(
            &Manifest::url(),
            Duration::from_secs(60),
            1024 * 1024,
            cancellation,
            &[],
        )
        .map_err(|_| {
            if cancellation.is_cancelled() {
                Error::Cancelled
            } else {
                Error::Network
            }
        })?;
        (reply.status == 200)
            .then_some(reply.body)
            .ok_or(Error::Network)
    }

    fn file(
        &mut self,
        file: &ModelFile,
        target: &Path,
        cancellation: &Cancellation,
        bytes: &mut dyn FnMut(u64),
    ) -> Result<(), Error> {
        let url = file.url();
        let size = file.size.to_string();
        let result = process::run(
            &mut file_request(&url, &size, target),
            Duration::MAX,
            cancellation,
            process::Capture::CombinedTail(8192),
            |_| {
                if let Ok(metadata) = target.metadata() {
                    bytes(metadata.len().min(file.size));
                }
            },
        );
        let status = result.status.map_err(|error| {
            if matches!(error, process::Error::Cancelled) {
                Error::Cancelled
            } else {
                Error::Network
            }
        })?;
        if status.success() && String::from_utf8_lossy(&result.stdout).contains("\nHTTP 200\n") {
            Ok(())
        } else {
            Err(Error::Network)
        }
    }
}

fn file_request(url: &str, size: &str, target: &Path) -> Command {
    let mut command = Command::new("/usr/bin/curl");
    command
        .args([
            "--disable",
            "--noproxy",
            "*",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--location",
            "--fail",
            "--progress-bar",
            "--show-error",
            "--connect-timeout",
            "15",
            "--speed-time",
            "60",
            "--speed-limit",
            "1",
            "--max-filesize",
            size,
            "--output",
        ])
        .arg(target)
        .args(["--write-out", "\nHTTP %{http_code}\n", "--", url]);
    command
}

#[derive(Clone, Copy)]
enum Installed {
    Complete,
    Cancelled,
    Failed,
}

struct Flight {
    outcome: Mutex<Option<Installed>>,
    finished: Condvar,
    cancellation: Cancellation,
}

static DOWNLOADS: LazyLock<Mutex<BTreeMap<PathBuf, Arc<Flight>>>> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));

struct DownloadOwner<'a> {
    root: &'a Path,
    flight: &'a Flight,
    outcome: Installed,
}

impl Drop for DownloadOwner<'_> {
    fn drop(&mut self) {
        let mut states = DOWNLOADS
            .lock()
            .expect("model transfer registry lock poisoned");
        let mut outcome = self
            .flight
            .outcome
            .lock()
            .expect("model transfer outcome lock poisoned");
        states.remove(self.root);
        *outcome = Some(self.outcome);
        self.flight.finished.notify_all();
    }
}

pub(super) fn install(
    root: &Path,
    cancellation: &Cancellation,
    progress: impl FnMut(Option<ModelProgress>),
) -> Result<(), Error> {
    check(cancellation)?;
    fs::create_dir_all(root)?;
    let root = root.canonicalize()?;
    if installed(&root.join(DIRECTORY)) {
        return Ok(());
    }
    let (flight, owner) = {
        let mut flights = DOWNLOADS
            .lock()
            .expect("model transfer registry lock poisoned");
        if let Some(active) = flights.get(&root) {
            (active.clone(), false)
        } else {
            let active = Arc::new(Flight {
                outcome: Mutex::new(None),
                finished: Condvar::new(),
                cancellation: cancellation.clone(),
            });
            flights.insert(root.clone(), active.clone());
            (active, true)
        }
    };
    if owner {
        let mut owner = DownloadOwner {
            root: &root,
            flight: &flight,
            outcome: Installed::Failed,
        };
        let result = install_with(&root, cancellation, progress, &mut Network);
        owner.outcome = match result {
            Ok(()) => Installed::Complete,
            Err(Error::Cancelled) => Installed::Cancelled,
            Err(_) => Installed::Failed,
        };
        result
    } else {
        let mut outcome = flight
            .outcome
            .lock()
            .expect("model transfer outcome lock poisoned");
        loop {
            if cancellation.is_cancelled() {
                flight.cancellation.cancel();
                return Err(Error::Cancelled);
            }
            if let Some(result) = *outcome {
                return match result {
                    Installed::Complete => Ok(()),
                    Installed::Failed => Err(Error::Network),
                    Installed::Cancelled => Err(Error::Cancelled),
                };
            }
            outcome = flight
                .finished
                .wait_timeout(outcome, Duration::from_millis(100))
                .expect("model transfer outcome lock poisoned")
                .0;
        }
    }
}

fn install_with(
    root: &Path,
    cancellation: &Cancellation,
    mut progress: impl FnMut(Option<ModelProgress>),
    transfer: &mut impl Transfer,
) -> Result<(), Error> {
    check(cancellation)?;
    let destination = root.join(DIRECTORY);
    if installed(&destination) {
        return Ok(());
    }
    fs::create_dir_all(root)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(root.join(".download-lock"))?;
    lock.try_lock().map_err(|error| match error {
        TryLockError::WouldBlock => Error::Busy,
        TryLockError::Error(error) => Error::Io(error),
    })?;
    if installed(&destination) {
        return Ok(());
    }

    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        let stale = name
            .to_str()
            .and_then(|name| name.strip_prefix('.'))
            .is_some_and(|name| name.len() == 36 && Uuid::parse_str(name).is_ok());
        if stale && entry.file_type()?.is_dir() {
            fs::remove_dir_all(entry.path())?;
        }
    }

    let result = (|| {
        let stage = tempfile::Builder::new()
            .prefix(&format!(".{}", Uuid::new_v4()))
            .rand_bytes(0)
            .tempdir_in(root)?;
        progress(Some(ModelProgress {
            received: 0,
            total: 0,
        }));
        let Manifest { files, total } = Manifest::parse(&transfer.manifest(cancellation)?)?;
        let mut received = 0;
        progress(Some(ModelProgress { received, total }));
        for file in files {
            check(cancellation)?;
            let target = stage.path().join(&file.path);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut last = 0;
            transfer.file(&file, &target, cancellation, &mut |bytes| {
                last = last.max(bytes.min(file.size));
                progress(Some(ModelProgress {
                    received: received + last,
                    total,
                }));
            })?;
            verify(&target, &file, cancellation)?;
            received += file.size;
            progress(Some(ModelProgress { received, total }));
        }
        check(cancellation)?;
        if destination.symlink_metadata().is_ok() {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists).into());
        }
        fs::rename(stage.path(), destination)?;
        Ok(())
    })();
    progress(None);
    result
}

pub(super) fn installed(directory: &Path) -> bool {
    COMPONENTS.iter().all(|component| {
        let path = directory.join(component);
        if component.ends_with(".mlmodelc") {
            path.is_dir()
        } else {
            path.is_file()
        }
    })
}

fn check(cancellation: &Cancellation) -> Result<(), Error> {
    if cancellation.is_cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

fn verify(
    target: &Path,
    description: &ModelFile,
    cancellation: &Cancellation,
) -> Result<(), Error> {
    check(cancellation)?;
    let file = File::open(target)?;
    if file.metadata()?.len() != description.size {
        return Err(Error::Verification(description.path.clone()));
    }
    let (actual, expected) = match &description.digest {
        ModelDigest::LfsSha256(expected) => {
            let actual = hash_file(file, Sha256::new(), cancellation)?;
            (lower_hex(&actual), expected)
        }
        ModelDigest::GitBlob(expected) => {
            let mut digest = Sha1::new();
            digest.update(format!("blob {}\0", description.size));
            let actual = hash_file(file, digest, cancellation)?;
            (lower_hex(&actual), expected)
        }
    };
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(Error::Verification(description.path.clone()));
    }
    Ok(())
}

fn lower_hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut hex, byte| {
            hex.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
            hex.push(char::from(b"0123456789abcdef"[usize::from(byte & 15)]));
            hex
        })
}

fn hash_file<D: Digest>(
    mut file: File,
    mut digest: D,
    cancellation: &Cancellation,
) -> Result<sha2::digest::Output<D>, Error> {
    let mut bytes = vec![0; 1024 * 1024];
    loop {
        check(cancellation)?;
        let count = file.read(&mut bytes)?;
        if count == 0 {
            break;
        }
        digest.update(&bytes[..count]);
    }
    Ok(digest.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_file_transfer_bounds_connection_and_inactivity() {
        let request = file_request("https://example.com/model", "1024", Path::new("model"));
        let args: Vec<_> = request.get_args().collect();
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--connect-timeout", "15"])
        );
        assert!(args.windows(2).any(|pair| pair == ["--speed-time", "60"]));
        assert!(args.windows(2).any(|pair| pair == ["--speed-limit", "1"]));
    }

    struct Fixture {
        mismatch: bool,
        unsafe_path: bool,
        cancel_after_bytes: bool,
        calls: usize,
    }

    impl Transfer for Fixture {
        fn manifest(&mut self, _: &Cancellation) -> Result<Vec<u8>, Error> {
            let entries: Vec<_> = COMPONENTS.iter().map(|component| {
                let path = if component.ends_with(".mlmodelc") {
                    let leaf = if self.unsafe_path { "../invalid" } else { "model" };
                    format!("{component}/{leaf}")
                } else {
                    (*component).into()
                };
                if path.ends_with(".json") {
                    serde_json::json!({"path": path, "type": "file", "size": 3,
                        "oid": "f2ba8f84ab5c1bce84a7b441cb1959cfc7093b7f"})
                } else {
                    serde_json::json!({"path": path, "type": "file", "size": 3,
                        "lfs": {"oid": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"}})
                }
            }).collect();
            Ok(serde_json::to_vec(&entries).unwrap())
        }
        fn file(
            &mut self,
            _: &ModelFile,
            target: &Path,
            cancellation: &Cancellation,
            bytes: &mut dyn FnMut(u64),
        ) -> Result<(), Error> {
            self.calls += 1;
            fs::write(target, if self.mismatch { b"bad" } else { b"abc" })?;
            bytes(1);
            if self.cancel_after_bytes {
                cancellation.cancel();
            }
            bytes(3);
            Ok(())
        }
    }

    #[test]
    fn commits_only_a_verified_model_and_clears_progress() {
        let root = tempfile::tempdir().unwrap();
        let cancel = Cancellation::default();
        let mut fixture = Fixture {
            mismatch: false,
            unsafe_path: false,
            cancel_after_bytes: false,
            calls: 0,
        };
        let mut progress = Vec::new();
        install_with(
            root.path(),
            &cancel,
            |event| progress.push(event),
            &mut fixture,
        )
        .unwrap();
        assert!(installed(&root.path().join(DIRECTORY)));
        assert_eq!(progress.last(), Some(&None));
        assert_eq!(
            progress.iter().flatten().last().unwrap().fraction(),
            Some(1.0)
        );
        assert_eq!(fixture.calls, COMPONENTS.len());
    }

    #[test]
    fn rejects_a_corrupt_git_blob_with_the_expected_size() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("parakeet_vocab.json");
        let description = ModelFile {
            path: "parakeet_vocab.json".into(),
            size: 3,
            digest: ModelDigest::GitBlob("f2ba8f84ab5c1bce84a7b441cb1959cfc7093b7f".into()),
        };
        fs::write(&target, b"abc").unwrap();
        verify(&target, &description, &Cancellation::default()).unwrap();
        fs::write(&target, b"bad").unwrap();
        assert!(matches!(
            verify(&target, &description, &Cancellation::default()),
            Err(Error::Verification(_))
        ));
    }

    #[test]
    fn cancellation_cleans_own_staging_and_keeps_same_root_exclusive() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let stale = root.join(".0b01de34-876b-412f-878d-f04b20d7e80f");
        fs::create_dir(&stale).unwrap();
        let kept = root.join(".b81471c9-de11-44d5-9601-e3cda9c0d8c0");
        fs::write(&kept, b"keep").unwrap();
        let link = root.join(".7ff2fd51-9c9b-40ef-a707-a7a832b431ac");
        std::os::unix::fs::symlink(&kept, &link).unwrap();
        let cancel = Cancellation::default();
        let mut fixture = Fixture {
            mismatch: false,
            unsafe_path: false,
            cancel_after_bytes: true,
            calls: 0,
        };
        let mut competitor = Fixture {
            cancel_after_bytes: false,
            ..fixture
        };
        let mut progress = Vec::new();
        let result = install_with(
            root,
            &cancel,
            |event| {
                if event.is_some_and(|value| value.received == 1) {
                    assert!(matches!(
                        install_with(root, &Cancellation::default(), |_| {}, &mut competitor),
                        Err(Error::Busy)
                    ));
                }
                progress.push(event);
            },
            &mut fixture,
        );
        assert!(matches!(result, Err(Error::Cancelled)));
        assert_eq!(fixture.calls, 1);
        assert_eq!(competitor.calls, 0);
        assert_eq!(progress.last(), Some(&None));
        assert!(!stale.exists());
        assert_eq!(fs::read(&kept).unwrap(), b"keep");
        assert!(link.symlink_metadata().unwrap().is_symlink());
        assert_eq!(fs::read_dir(root).unwrap().count(), 3);
    }

    #[test]
    fn invalid_paths_and_hashes_never_publish() {
        for (mismatch, unsafe_path, files) in [(true, false, 1), (false, true, 0)] {
            let root = tempfile::tempdir().unwrap();
            let mut fixture = Fixture {
                mismatch,
                unsafe_path,
                cancel_after_bytes: false,
                calls: 0,
            };
            assert!(
                install_with(root.path(), &Cancellation::default(), |_| {}, &mut fixture).is_err()
            );
            assert!(!root.path().join(DIRECTORY).exists());
            assert_eq!(fixture.calls, files);
        }
    }
}
