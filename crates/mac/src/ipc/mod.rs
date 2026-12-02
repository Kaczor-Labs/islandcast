//! The island's Unix socket: one blocking listener thread that reads one push frame per
//! connection, and the client the `islandcast push` command uses. Nothing here wakes while no
//! client writes.

use std::fs::{self, DirBuilder, Permissions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use islandcast_core::ipc::{self, MAX_FRAME, PushEvent};

/// How long one client may take to write its frame, and the push command to hear the answer.
pub const CLIENT_DEADLINE: Duration = Duration::from_secs(2);

const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);

/// `~/.local/state/islandcast/island.sock`.
pub fn socket_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".local/state/islandcast/island.sock"))
}

/// The listening socket. Dropping it stops taking pushes and removes the socket file.
#[derive(Debug)]
pub struct Listener {
    path: PathBuf,
    inode: (u64, u64),
    stopped: Arc<AtomicBool>,
}

fn same_socket(path: &Path, inode: (u64, u64)) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|meta| meta.file_type().is_socket() && (meta.dev(), meta.ino()) == inode)
}

/// Binds `path` and hands each valid frame to `on_event` on the listener's own thread.
///
/// # Errors
///
/// Fails when another live process listens at `path`, when something other than a socket is
/// there, or when the folder or socket cannot be made.
pub fn listen(path: &Path, on_event: impl Fn(PushEvent) + Send + 'static) -> io::Result<Listener> {
    if let Some(folder) = path.parent() {
        if let Some(parent) = folder.parent() {
            fs::create_dir_all(parent)?;
        }
        match DirBuilder::new().mode(0o700).create(folder) {
            Err(error) if error.kind() != ErrorKind::AlreadyExists => return Err(error),
            _ => {
                if !fs::symlink_metadata(folder)?.file_type().is_dir() {
                    return Err(io::Error::new(
                        ErrorKind::AlreadyExists,
                        format!("{} is not a directory", folder.display()),
                    ));
                }
                fs::set_permissions(folder, Permissions::from_mode(0o700))?;
            }
        }
    }
    remove_stale(path)?;
    let listener = UnixListener::bind(path)?;
    let meta = fs::symlink_metadata(path)?;
    let inode = (meta.dev(), meta.ino());
    let cleanup_on_err = || {
        if same_socket(path, inode) {
            let _ = fs::remove_file(path);
        }
    };
    if let Err(error) = fs::set_permissions(path, Permissions::from_mode(0o600)) {
        cleanup_on_err();
        return Err(error);
    }
    let stopped = Arc::new(AtomicBool::new(false));
    let running = stopped.clone();
    if let Err(error) = thread::Builder::new()
        .name("islandcast-ipc".into())
        .spawn(move || {
            for stream in listener.incoming() {
                if running.load(Ordering::Acquire) {
                    break;
                }
                let Ok(mut stream) = stream else {
                    // Out of descriptors and the like: back off rather than spin on `accept`.
                    thread::sleep(ACCEPT_BACKOFF);
                    continue;
                };
                let answer = match read_frame(&mut stream, CLIENT_DEADLINE) {
                    Ok(event) => {
                        on_event(event);
                        "ok\n".to_owned()
                    }
                    Err(error) => format!("error: {error}\n"),
                };
                let _ = stream.set_write_timeout(Some(CLIENT_DEADLINE));
                let _ = stream.write_all(answer.as_bytes());
            }
        })
    {
        cleanup_on_err();
        return Err(error);
    }
    Ok(Listener {
        path: path.to_owned(),
        inode,
        stopped,
    })
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        if same_socket(&self.path, self.inode) {
            // Wakes the blocked accept so the thread sees the flag and ends.
            let _ = UnixStream::connect(&self.path);
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Removes a socket file no process listens on. A live socket or a file that is not a socket
/// is left alone.
fn remove_stale(path: &Path) -> io::Result<()> {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return Ok(());
    };
    if !metadata.file_type().is_socket() {
        return Err(io::Error::new(
            ErrorKind::AlreadyExists,
            format!("{} is not a socket", path.display()),
        ));
    }
    match UnixStream::connect(path) {
        Ok(_) => Err(io::Error::new(
            ErrorKind::AddrInUse,
            "another Islandcast is listening",
        )),
        Err(error) if error.kind() == ErrorKind::ConnectionRefused => fs::remove_file(path),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Reads one newline-terminated frame within `deadline`, so a slow writer cannot hold the
/// listener.
fn read_frame(stream: &mut UnixStream, deadline: Duration) -> Result<PushEvent, String> {
    let started = Instant::now();
    let mut frame = Vec::with_capacity(1024);
    let mut chunk = [0_u8; 4096];
    loop {
        let left = deadline
            .checked_sub(started.elapsed())
            .filter(|left| !left.is_zero())
            .ok_or("timed out")?;
        // macOS refuses a timeout once the peer has hung up; a nonblocking read then ends at EOF.
        if let Err(error) = stream.set_read_timeout(Some(left)) {
            if error.raw_os_error() != Some(libc::EINVAL) {
                return Err(error.to_string());
            }
            let _ = stream.set_nonblocking(true);
        }
        let read = match stream.read(&mut chunk) {
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.to_string()),
        };
        let end = chunk[..read].iter().position(|byte| *byte == b'\n');
        frame.extend_from_slice(&chunk[..end.unwrap_or(read)]);
        if frame.len() + usize::from(end.is_some()) > MAX_FRAME {
            return Err(ipc::FrameError::TooLarge.to_string());
        }
        if read == 0 || end.is_some() {
            break;
        }
    }
    ipc::decode(&frame).map_err(|error| error.to_string())
}

/// Sends `event` to the island listening at `path` and returns its answer.
///
/// # Errors
///
/// Fails when nothing listens there, the frame is invalid, or the island refuses it.
pub fn send(path: &Path, event: &PushEvent) -> io::Result<()> {
    let line =
        ipc::encode(event).map_err(|error| io::Error::new(ErrorKind::InvalidInput, error))?;
    let mut stream = UnixStream::connect(path)?;
    stream.set_write_timeout(Some(CLIENT_DEADLINE))?;
    stream.set_read_timeout(Some(CLIENT_DEADLINE))?;
    stream.write_all(line.as_bytes())?;
    let mut answer = String::new();
    stream.take(1024).read_to_string(&mut answer)?;
    match answer.trim_end() {
        "ok" => Ok(()),
        refused => Err(io::Error::other(
            refused
                .strip_prefix("error: ")
                .unwrap_or(refused)
                .to_owned(),
        )),
    }
}

#[cfg(test)]
mod tests;
