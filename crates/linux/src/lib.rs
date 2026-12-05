//! Linux adapters for a Hyprland host: desktop entries, Hyprland IPC, the island's socket,
//! Wayland command-line tools and Omarchy's state. Pure Rust: no GTK or Wayland headers.
//! Nothing here starts a background thread or a timer; every reader is nonblocking and
//! exposes its descriptor for the host's event loop.

pub mod data_control;
pub mod dbus_model;
pub mod desktop;
pub mod hyprland;
pub mod ipc;
pub mod omarchy;
#[cfg(target_os = "linux")]
pub mod process;
pub mod system_monitor;
#[cfg(target_os = "linux")]
pub mod watch;
pub mod wayland_tools;

use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// The first executable regular file named `name` in the `PATH`-style list `path`. A name with
/// a slash is checked as given.
pub fn which(name: &OsStr, path: Option<&OsStr>) -> Option<PathBuf> {
    let executable = |candidate: &Path| {
        candidate
            .metadata()
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    };
    if name.is_empty() {
        return None;
    }
    if name.as_encoded_bytes().contains(&b'/') {
        let candidate = Path::new(name);
        return executable(candidate).then(|| candidate.to_owned());
    }
    std::env::split_paths(path?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|candidate| executable(candidate))
}

#[cfg(test)]
mod tests {
    use super::which;

    /// Blocks until `fd` is readable, as the host's event loop would.
    pub(crate) fn wait_readable(fd: &impl std::os::fd::AsFd) {
        use rustix::event::{PollFd, PollFlags, poll};
        poll(&mut [PollFd::new(fd, PollFlags::IN)], None).unwrap();
    }

    #[cfg(target_os = "linux")]
    /// True when `fd` becomes readable within `millis`, so a broken test fails instead of hanging.
    pub(crate) fn readable_within(fd: &impl std::os::fd::AsFd, millis: i64) -> bool {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        let timeout = Timespec {
            tv_sec: millis / 1000,
            tv_nsec: (millis % 1000) * 1_000_000,
        };
        poll(&mut [PollFd::new(fd, PollFlags::IN)], Some(&timeout)).unwrap() > 0
    }
    use std::ffi::OsStr;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn which_skips_relative_entries_and_files_without_exec_bits() {
        let dir = tempfile::tempdir().unwrap();
        let (plain, exec) = (dir.path().join("plain"), dir.path().join("exec"));
        fs::create_dir_all(&plain).unwrap();
        fs::create_dir_all(&exec).unwrap();
        fs::write(plain.join("tool"), "").unwrap();
        fs::write(exec.join("tool"), "").unwrap();
        fs::set_permissions(exec.join("tool"), fs::Permissions::from_mode(0o755)).unwrap();
        let path =
            std::env::join_paths(["relative".as_ref(), plain.as_path(), exec.as_path()]).unwrap();
        assert_eq!(
            which(OsStr::new("tool"), Some(&path)),
            Some(exec.join("tool"))
        );
        assert_eq!(which(OsStr::new("missing"), Some(&path)), None);
        assert_eq!(which(OsStr::new("tool"), None), None);
    }
}
