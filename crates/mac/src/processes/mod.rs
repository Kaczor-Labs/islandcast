//! Kill Process on macOS: a snapshot of what runs, read only when asked, and the signal that ends
//! one process.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::io;
use std::mem::{MaybeUninit, size_of};

use islandcast_core::processes::{Identity, Process, Signal, Target};
use objc2_app_kit::{NSApplicationActivationPolicy, NSWorkspace};

/// The running applications with a Dock icon, and every other process the user owns.
///
/// Both lists are read now and kept by nobody: nothing watches for changes.
pub fn snapshot() -> (Vec<Process>, Vec<Process>) {
    (applications(), user_processes())
}

fn applications() -> Vec<Process> {
    NSWorkspace::sharedWorkspace()
        .runningApplications()
        .iter()
        .filter(|app| app.activationPolicy() == NSApplicationActivationPolicy::Regular)
        .filter_map(|app| {
            let pid = app.processIdentifier();
            let listed = identity(pid);
            let name = app.localizedName()?.to_string();
            let process = Process {
                pid,
                name,
                path: app
                    .bundleURL()
                    .and_then(|url| url.path())
                    .map(|path| path.to_string()),
                bundle_id: app.bundleIdentifier().map(|id| id.to_string()),
                is_app: true,
                memory: resident_memory(pid),
                identity: listed,
            };
            (!app.isTerminated() && identity(pid) == listed).then_some(process)
        })
        .collect()
}

fn user_processes() -> Vec<Process> {
    // SAFETY: a null buffer asks only for the number of processes.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let Ok(count) = usize::try_from(count) else {
        return Vec::new();
    };
    // Room for processes started between the two calls.
    let mut pids: Vec<libc::pid_t> = vec![0; count + 64];
    let Ok(bytes) = c_int::try_from(pids.len() * size_of::<libc::pid_t>()) else {
        return Vec::new();
    };
    // SAFETY: `pids` holds `bytes` bytes of `pid_t`, and the call writes no more than that.
    let filled = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast::<c_void>(), bytes) };
    let Ok(filled) = usize::try_from(filled) else {
        return Vec::new();
    };
    pids.truncate(filled.min(pids.len()));
    // SAFETY: getuid cannot fail.
    let uid = unsafe { libc::getuid() };
    pids.into_iter()
        .filter(|&pid| pid > 0)
        .filter_map(|pid| {
            let info = bsd_info(pid).filter(|info| info.pbi_uid == uid)?;
            let path = executable_path(pid);
            let name = process_name(pid).or_else(|| {
                path.as_deref()
                    .and_then(|path| path.rsplit('/').next())
                    .map(str::to_owned)
            })?;
            let listed = identity_of(&info);
            let process = Process {
                pid,
                name,
                path,
                bundle_id: None,
                is_app: false,
                memory: resident_memory(pid),
                identity: Some(listed),
            };
            (identity(pid) == Some(listed)).then_some(process)
        })
        .collect()
}

/// Reads one `proc_pidinfo` flavour into `T`, or `None` when the process is gone or not ours.
fn pid_info<T>(pid: libc::pid_t, flavor: c_int) -> Option<T> {
    let size = c_int::try_from(size_of::<T>()).ok()?;
    let mut info = MaybeUninit::<T>::uninit();
    // SAFETY: `info` has room for `size` bytes, the most the call writes.
    let written = unsafe { libc::proc_pidinfo(pid, flavor, 0, info.as_mut_ptr().cast(), size) };
    // SAFETY: a full-size answer initialised every byte of `info`, and both flavours read here
    // are plain C structs of integers.
    (written == size).then(|| unsafe { info.assume_init() })
}

fn bsd_info(pid: libc::pid_t) -> Option<libc::proc_bsdinfo> {
    pid_info::<libc::proc_bsdinfo>(pid, libc::PROC_PIDTBSDINFO)
}

/// When `pid` started and its short name, or `None` when it is gone or not readable.
pub fn identity(pid: libc::pid_t) -> Option<Identity> {
    bsd_info(pid).map(|info| identity_of(&info))
}

fn identity_of(info: &libc::proc_bsdinfo) -> Identity {
    Identity {
        started: (info.pbi_start_tvsec, info.pbi_start_tvusec),
        comm: info.pbi_comm.map(c_char::cast_unsigned),
    }
}

fn resident_memory(pid: libc::pid_t) -> Option<u64> {
    pid_info::<libc::proc_taskinfo>(pid, libc::PROC_PIDTASKINFO).map(|info| info.pti_resident_size)
}

fn process_name(pid: libc::pid_t) -> Option<String> {
    let mut buffer = [0 as c_char; 256];
    let length = u32::try_from(buffer.len()).ok()?;
    // SAFETY: `buffer` holds `length` bytes and the call writes a terminated name within them.
    let written = unsafe { libc::proc_name(pid, buffer.as_mut_ptr().cast(), length) };
    (written > 0).then(|| text(&buffer)).flatten()
}

fn executable_path(pid: libc::pid_t) -> Option<String> {
    let mut buffer = vec![0 as c_char; usize::try_from(libc::PROC_PIDPATHINFO_MAXSIZE).ok()?];
    let length = u32::try_from(buffer.len()).ok()?;
    // SAFETY: `buffer` holds `length` bytes and the call writes a terminated path within them.
    let written = unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), length) };
    (written > 0).then(|| text(&buffer)).flatten()
}

fn text(buffer: &[c_char]) -> Option<String> {
    // SAFETY: c_char and u8 have the same size and alignment.
    let bytes = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), buffer.len()) };
    let text = CStr::from_bytes_until_nul(bytes).ok()?.to_string_lossy();
    (!text.is_empty()).then(|| text.into_owned())
}

/// Sends a signal only to a process whose identity still matches the listed row.
///
/// # Errors
/// Returns an error if the process identity is unknown, the PID was reused, the
/// target is this process, or the system refuses the signal.
pub fn send(target: Target, signal: Signal, expected: Option<Identity>) -> io::Result<()> {
    send_checked(
        target,
        signal,
        expected,
        std::process::id(),
        identity,
        |pid, signal| {
            // SAFETY: The checked target is neither a system process, this process nor a group.
            if unsafe { libc::kill(pid, signal) } == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        },
    )
}

fn send_checked(
    target: Target,
    signal: Signal,
    expected: Option<Identity>,
    own: u32,
    identity: impl FnOnce(i32) -> Option<Identity>,
    kill: impl FnOnce(i32, i32) -> io::Result<()>,
) -> io::Result<()> {
    let pid = target.pid();
    Target::new(pid, own)
        .map_err(|error| io::Error::new(io::ErrorKind::PermissionDenied, error))?;
    if expected.is_none_or(|expected| identity(pid) != Some(expected)) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "the listed process is no longer identifiable",
        ));
    }
    match kill(pid, signal.number()) {
        Err(error) if error.raw_os_error() != Some(libc::ESRCH) => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Stdio};

    use islandcast_core::processes::{Signal, Target};

    use super::{identity, send};

    #[test]
    fn fake_process_table_refuses_unsafe_targets_and_propagates_denial() {
        use islandcast_core::processes::Identity;

        let target = Target::new(42, 99).unwrap();
        let process = Identity {
            started: (1, 0),
            comm: [0; 16],
        };
        let current = |_| Some(process);
        let never = |_, _| panic!("the signal must not be sent");
        let run = |expected, own| {
            super::send_checked(target, Signal::Terminate, expected, own, current, never)
                .unwrap_err()
                .kind()
        };
        assert_eq!(
            run(
                Some(Identity {
                    started: (2, 0),
                    ..process
                }),
                99
            ),
            io::ErrorKind::NotFound
        );
        assert_eq!(run(None, 99), io::ErrorKind::NotFound);
        assert_eq!(run(Some(process), 42), io::ErrorKind::PermissionDenied);
        let refused = super::send_checked(
            target,
            Signal::Terminate,
            Some(process),
            99,
            current,
            |pid, signal| {
                assert_eq!((pid, signal), (42, Signal::Terminate.number()));
                Err(io::Error::from_raw_os_error(libc::EPERM))
            },
        );
        assert_eq!(refused.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn a_reused_pid_is_not_signalled() {
        let mut child = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .spawn()
            .expect("cat starts");
        let pid = i32::try_from(child.id()).expect("a pid fits");
        let target = Target::new(pid, std::process::id()).expect("a child is a target");
        let listed = identity(pid).expect("the child is readable");
        let mut stranger = listed;
        stranger.started.0 += 1;

        let refused = send(target, Signal::Terminate, Some(stranger));
        assert_eq!(
            refused.map_err(|error| error.kind()),
            Err(io::ErrorKind::NotFound)
        );
        assert!(
            child.try_wait().expect("the child is ours").is_none(),
            "a stranger was signalled"
        );

        send(target, Signal::Terminate, Some(listed)).expect("the listed process is signalled");
        assert_eq!(child.wait().expect("the child ends").signal(), Some(15));
    }
}
