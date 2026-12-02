//! Kill Process on macOS: a snapshot of what runs, read only when asked, and the signal that ends
//! one process.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::io;
use std::mem::{MaybeUninit, size_of};

use islandcast_core::processes::{Process, Signal, Target};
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
            let name = app.localizedName()?.to_string();
            Some(Process {
                pid,
                name,
                path: app
                    .bundleURL()
                    .and_then(|url| url.path())
                    .map(|path| path.to_string()),
                bundle_id: app.bundleIdentifier().map(|id| id.to_string()),
                is_app: true,
                memory: resident_memory(pid),
            })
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
        .filter(|&pid| pid > 0 && owner(pid) == Some(uid))
        .filter_map(|pid| {
            let path = executable_path(pid);
            let name = process_name(pid).or_else(|| {
                path.as_deref()
                    .and_then(|path| path.rsplit('/').next())
                    .map(str::to_owned)
            })?;
            Some(Process {
                pid,
                name,
                path,
                bundle_id: None,
                is_app: false,
                memory: resident_memory(pid),
            })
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

fn owner(pid: libc::pid_t) -> Option<libc::uid_t> {
    pid_info::<libc::proc_bsdinfo>(pid, libc::PROC_PIDTBSDINFO).map(|info| info.pbi_uid)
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

/// Sends `signal` to `target`. A process that already ended counts as ended.
///
/// # Errors
///
/// The system's error, such as `PermissionDenied` for a process another user owns.
pub fn send(target: Target, signal: Signal) -> io::Result<()> {
    // SAFETY: kill takes plain integers, and `Target` never holds 0, 1 or a negative group id.
    if unsafe { libc::kill(target.pid(), signal.number()) } == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        Ok(())
    } else {
        Err(error)
    }
}
