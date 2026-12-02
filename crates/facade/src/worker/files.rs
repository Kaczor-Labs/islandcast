use std::fs;

use rustix::fs::{CWD, Mode, OFlags, RenameFlags, renameat_with};

use crate::{INTERNAL, INVALID_ARGUMENT, Status, boundary, frame, path_from_bytes};

/// # Safety
/// Both input ranges must remain readable for this synchronous call.
#[unsafe(no_mangle)]
unsafe extern "C" fn ic_worker_publish_file(
    stage: *const u8,
    stage_len: u32,
    destination: *const u8,
    destination_len: u32,
) -> Status {
    boundary(|| {
        // SAFETY: The caller provides both borrowed input ranges for this call.
        let (stage, destination) = unsafe {
            (
                path_from_bytes(frame(stage, stage_len)?)?,
                path_from_bytes(frame(destination, destination_len)?)?,
            )
        };
        let fd = rustix::fs::open(
            stage,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK,
            Mode::empty(),
        )
        .map_err(|_| INTERNAL)?;
        let file = fs::File::from(fd);
        if !file.metadata().map_err(|_| INTERNAL)?.is_file() {
            return Err(INVALID_ARGUMENT);
        }
        let parent = destination.parent().ok_or(INVALID_ARGUMENT)?;
        let parent = fs::File::open(parent).map_err(|_| INTERNAL)?;
        file.sync_all().map_err(|_| INTERNAL)?;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        renameat_with(CWD, stage, CWD, destination, RenameFlags::NOREPLACE)
            .map_err(|error| publish_status(error.into()))?;
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            fs::hard_link(stage, destination).map_err(publish_status)?;
            let _ = fs::remove_file(stage);
        }
        parent.sync_all().map_err(|_| INTERNAL)
    })
}

fn publish_status(error: std::io::Error) -> Status {
    if error.kind() == std::io::ErrorKind::AlreadyExists {
        super::DESTINATION_EXISTS
    } else {
        INTERNAL
    }
}

fn index_request(request: &[u8]) -> Result<&[u8], Status> {
    request.strip_prefix(b"ICJ1\n").ok_or(INVALID_ARGUMENT)
}

#[cfg(target_os = "macos")]
fn index_status(error: std::io::Error) -> Status {
    match error.kind() {
        std::io::ErrorKind::PermissionDenied => super::ACCESS_DENIED,
        std::io::ErrorKind::InvalidInput => INVALID_ARGUMENT,
        _ => INTERNAL,
    }
}

/// # Safety
/// The request range must remain readable for this synchronous call.
#[unsafe(no_mangle)]
unsafe extern "C" fn ic_worker_index_crawl(request: *const u8, len: u32) -> Status {
    boundary(|| {
        // SAFETY: The caller provides the borrowed request range for this call.
        let bytes = index_request(unsafe { frame(request, len)? })?;
        index_crawl(bytes)
    })
}

/// # Safety
/// Both input ranges must remain readable for this synchronous call.
#[unsafe(no_mangle)]
unsafe extern "C" fn ic_worker_index_commit(
    request: *const u8,
    len: u32,
    destination: *const u8,
    destination_len: u32,
) -> Status {
    boundary(|| {
        // SAFETY: The caller provides both borrowed input ranges for this call.
        let (bytes, destination) = unsafe {
            (
                index_request(frame(request, len)?)?,
                path_from_bytes(frame(destination, destination_len)?)?,
            )
        };
        index_commit(bytes, destination)
    })
}

#[cfg(target_os = "macos")]
fn index_crawl(bytes: &[u8]) -> Result<(), Status> {
    super::file_search::crawl(bytes).map_err(index_status)
}

#[cfg(not(target_os = "macos"))]
fn index_crawl(_: &[u8]) -> Result<(), Status> {
    Err(INTERNAL)
}

#[cfg(target_os = "macos")]
fn index_commit(bytes: &[u8], destination: &std::path::Path) -> Result<(), Status> {
    super::file_search::commit(bytes, destination).map_err(index_status)
}

#[cfg(not(target_os = "macos"))]
fn index_commit(_: &[u8], _: &std::path::Path) -> Result<(), Status> {
    Err(INTERNAL)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    #[test]
    fn abi_publishes_synced_staging_once_without_clobbering() {
        let scratch = tempfile::tempdir().unwrap();
        let stage = scratch.path().join("stage");
        let destination = scratch.path().join("destination");
        fs::write(&stage, b"complete").unwrap();
        fs::write(&destination, b"old").unwrap();
        let publish = || {
            let stage = stage.as_os_str().as_bytes();
            let dst = destination.as_os_str().as_bytes();
            // SAFETY: Both borrowed input ranges remain live for the call.
            unsafe {
                ic_worker_publish_file(
                    stage.as_ptr(),
                    stage.len() as u32,
                    dst.as_ptr(),
                    dst.len() as u32,
                )
            }
        };
        assert_eq!(publish(), super::super::DESTINATION_EXISTS);
        assert_eq!(fs::read(&destination).unwrap(), b"old");
        fs::remove_file(&destination).unwrap();
        assert_eq!(publish(), crate::OK);
        assert_eq!(fs::read(&destination).unwrap(), b"complete");
        assert!(!stage.exists());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn abi_app_crawl_and_index_commit_validate_before_replacing() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("scope");
        let stage = scratch.path().join("stage");
        let destination = scratch.path().join("index.bin");
        let probe = scratch
            .path()
            .join("Library/Application Support/com.apple.TCC/TCC.db");
        fs::create_dir(&root).unwrap();
        fs::create_dir_all(probe.parent().unwrap()).unwrap();
        fs::write(probe, b"").unwrap();
        fs::write(&destination, b"ICFILES2").unwrap();
        fs::write(&stage, b"bad").unwrap();
        let mut request = b"ICJ1\n".to_vec();
        request.extend_from_slice(
            &serde_json::to_vec(&serde_json::json!({
                "op": "snapshot", "stage": stage,
                "policy": {
                    "home": scratch.path(), "roots": [root], "ignores": [], "include_hidden": false
                }
            }))
            .unwrap(),
        );
        let commit = || {
            let path = destination.as_os_str().as_bytes();
            // SAFETY: Both borrowed input ranges remain live for the call.
            unsafe {
                ic_worker_index_commit(
                    request.as_ptr(),
                    request.len() as u32,
                    path.as_ptr(),
                    path.len() as u32,
                )
            }
        };
        assert_eq!(commit(), INTERNAL);
        assert_eq!(fs::read(&destination).unwrap(), b"ICFILES2");
        // SAFETY: The borrowed request range remains live for the call.
        assert_eq!(
            unsafe { ic_worker_index_crawl(request.as_ptr(), request.len() as u32) },
            crate::OK
        );
        assert_eq!(fs::read(&destination).unwrap(), b"ICFILES2");
        assert_eq!(commit(), crate::OK);
        assert!(fs::read(&destination).unwrap().starts_with(b"ICFILES3"));
        assert!(!stage.exists());
    }
}
