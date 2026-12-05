//! The island's socket on Linux, `$XDG_RUNTIME_DIR/islandcast/island.sock`. It takes the push
//! frames of `islandcast_core::ipc` and control commands, one line per connection, and answers
//! `ok`, `ok <text>` or `error: <reason>`. The listener is nonblocking and exposes its
//! descriptor, so the host's event loop wakes only when a client connects.

use std::ffi::OsStr;
use std::fs::{self, DirBuilder, Permissions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, RawFd};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use islandcast_core::ipc::{self, FrameError, MAX_FRAME, PushEvent, VERSION};
use serde::{Deserialize, Serialize};

/// How long a client may take to write its line, and a client to hear the answer.
pub const CLIENT_DEADLINE: Duration = Duration::from_secs(2);
/// The longest answer a client reads.
pub const MAX_ANSWER: u64 = 64 * 1024;

/// `<runtime_dir>/islandcast/island.sock`, for an absolute `$XDG_RUNTIME_DIR`.
pub fn socket_path(runtime_dir: Option<&OsStr>) -> Option<PathBuf> {
    let runtime_dir = Path::new(runtime_dir?);
    runtime_dir
        .is_absolute()
        .then(|| runtime_dir.join("islandcast/island.sock"))
}

/// What a keybinding asks the running island to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Command {
    ToggleLauncher,
    ToggleOverview,
    OpenSettings,
    Status,
}

impl Command {
    pub const ALL: [(&'static str, Self); 4] = [
        ("toggle-launcher", Self::ToggleLauncher),
        ("toggle-overview", Self::ToggleOverview),
        ("open-settings", Self::OpenSettings),
        ("status", Self::Status),
    ];

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .find(|(known, _)| *known == name)
            .map(|(_, command)| *command)
    }
}

/// One line on the socket.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Push(PushEvent),
    Command(Command),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CommandFrame {
    v: u32,
    command: Command,
}

/// Reads one line: `{"v":1,"command":"toggle-launcher"}`, or a push frame as
/// `islandcast_core::ipc::decode` reads it.
///
/// # Errors
///
/// What `ipc::decode` refuses, for commands as well: size, lines, version and unknown fields.
pub fn decode(line: &[u8]) -> Result<Request, FrameError> {
    if line.len() > MAX_FRAME {
        return Err(FrameError::TooLarge);
    }
    let body = line.strip_suffix(b"\n").unwrap_or(line);
    let body = body.strip_suffix(b"\r").unwrap_or(body);
    if body.contains(&b'\n') {
        return Err(FrameError::NotOneLine);
    }
    let value = serde_json::from_slice::<serde_json::Value>(body).ok();
    let Some(object) = value.as_ref().and_then(serde_json::Value::as_object) else {
        return ipc::decode(line).map(Request::Push);
    };
    if !object.contains_key("command") {
        return ipc::decode(line).map(Request::Push);
    }
    let frame = CommandFrame::deserialize(&value.unwrap_or_default())
        .map_err(|error| FrameError::Malformed(error.to_string()))?;
    if frame.v != VERSION {
        return Err(FrameError::Version(frame.v));
    }
    Ok(Request::Command(frame.command))
}

/// The line for `request`, newline included.
///
/// # Errors
///
/// What `ipc::encode` refuses.
pub fn encode(request: &Request) -> Result<String, FrameError> {
    match request {
        Request::Push(event) => ipc::encode(event),
        Request::Command(command) => {
            let frame = CommandFrame {
                v: VERSION,
                command: *command,
            };
            serde_json::to_string(&frame)
                .map(|line| line + "\n")
                .map_err(|error| FrameError::Malformed(error.to_string()))
        }
    }
}

/// The bound socket. Dropping it removes the socket file if it is still this one.
#[derive(Debug)]
pub struct Server {
    listener: UnixListener,
    path: PathBuf,
    inode: (u64, u64),
}

fn same_socket(path: &Path, inode: (u64, u64)) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|meta| meta.file_type().is_socket() && (meta.dev(), meta.ino()) == inode)
}

impl Server {
    /// Binds `path`, making its folder `0700` and the socket `0600`. A socket nothing listens
    /// on is replaced; a live one or a file that is not a socket is left alone.
    ///
    /// # Errors
    ///
    /// `AddrInUse` while another island listens, `AlreadyExists` for a file or folder of the
    /// wrong kind, and failures to make the folder or socket.
    pub fn bind(path: &Path) -> io::Result<Self> {
        if let Some(folder) = path.parent() {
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
        let server = Self {
            listener,
            path: path.to_owned(),
            inode: (meta.dev(), meta.ino()),
        };
        // On error `server` drops here and removes the socket it made.
        fs::set_permissions(path, Permissions::from_mode(0o600))?;
        server.listener.set_nonblocking(true)?;
        Ok(server)
    }

    /// Serves every connection waiting now and returns how many it served; call it when the
    /// descriptor is readable. `handler` gives the text after `ok`, or the reason to refuse.
    /// A client that writes slowly holds the call for at most `CLIENT_DEADLINE`.
    ///
    /// # Errors
    ///
    /// `accept` failures other than an interrupted call or an aborted connection.
    pub fn handle_pending(
        &self,
        mut handler: impl FnMut(Request) -> Result<Option<String>, String>,
    ) -> io::Result<usize> {
        let mut served = 0;
        loop {
            let mut stream = match self.listener.accept() {
                Ok((stream, _)) => stream,
                Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(served),
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::Interrupted | ErrorKind::ConnectionAborted
                    ) =>
                {
                    continue;
                }
                Err(error) => return Err(error),
            };
            served += 1;
            // BSD hands out accepted sockets with the listener's nonblocking flag.
            let blocking = stream
                .set_nonblocking(false)
                .map_err(|error| error.to_string());
            let answer = match blocking
                .and_then(|()| read_line(&mut stream))
                .and_then(|line| decode(&line).map_err(|error| error.to_string()))
            {
                Ok(request) => match handler(request) {
                    Ok(None) => "ok\n".to_owned(),
                    Ok(Some(text)) => format!("ok {}\n", text.replace(['\n', '\r'], " ")),
                    Err(reason) => format!("error: {}\n", reason.replace(['\n', '\r'], " ")),
                },
                Err(reason) => format!("error: {reason}\n"),
            };
            let _ = stream.set_nonblocking(false);
            let _ = stream.set_write_timeout(Some(CLIENT_DEADLINE));
            let _ = stream.write_all(answer.as_bytes());
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if same_socket(&self.path, self.inode) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

impl AsFd for Server {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.listener.as_fd()
    }
}

impl AsRawFd for Server {
    fn as_raw_fd(&self) -> RawFd {
        self.listener.as_raw_fd()
    }
}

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

/// One line within `CLIENT_DEADLINE`, at most `MAX_FRAME` bytes with its newline.
fn read_line(stream: &mut UnixStream) -> Result<Vec<u8>, String> {
    let started = Instant::now();
    let mut line = Vec::with_capacity(1024);
    let mut chunk = [0_u8; 4096];
    loop {
        let left = CLIENT_DEADLINE
            .checked_sub(started.elapsed())
            .filter(|left| !left.is_zero())
            .ok_or("timed out")?;
        // macOS refuses a timeout once the peer has hung up; a nonblocking read then ends at EOF.
        if let Err(error) = stream.set_read_timeout(Some(left)) {
            if error.kind() != ErrorKind::InvalidInput {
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
        line.extend_from_slice(&chunk[..end.unwrap_or(read)]);
        if line.len() + usize::from(end.is_some()) > MAX_FRAME {
            return Err(FrameError::TooLarge.to_string());
        }
        if read == 0 || end.is_some() {
            return Ok(line);
        }
    }
}

/// Sends `request` to the island at `path`. Returns the text after `ok`, if any.
///
/// # Errors
///
/// Nothing listens, the request is invalid, or the island refuses it with its reason.
pub fn send(path: &Path, request: &Request) -> io::Result<Option<String>> {
    let line = encode(request).map_err(|error| io::Error::new(ErrorKind::InvalidInput, error))?;
    let mut stream = UnixStream::connect(path)?;
    stream.set_write_timeout(Some(CLIENT_DEADLINE))?;
    stream.set_read_timeout(Some(CLIENT_DEADLINE))?;
    stream.write_all(line.as_bytes())?;
    let mut answer = String::new();
    stream.take(MAX_ANSWER).read_to_string(&mut answer)?;
    let answer = answer.trim_end_matches(['\n', '\r']);
    if answer == "ok" {
        return Ok(None);
    }
    if let Some(text) = answer.strip_prefix("ok ") {
        return Ok(Some(text.to_owned()));
    }
    Err(match answer.strip_prefix("error: ") {
        Some(reason) => io::Error::other(reason.to_owned()),
        None => io::Error::new(
            ErrorKind::InvalidData,
            format!("unexpected answer {answer:?}"),
        ),
    })
}

#[cfg(test)]
mod tests;
