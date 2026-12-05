//! The island's socket on Linux. It takes the push frames of `islandcast_core::ipc` and control
//! frames, one line per connection, and answers `ok`, `ok <text>` or `error: <reason>`.
//!
//! Nothing here blocks or starts a thread. The host's event loop watches the listener's
//! descriptor and calls `Server::accept`, then watches each client's descriptor and calls
//! `Server::step` until it returns `None`. While a client is connected, one wake at
//! `Server::next_deadline` calls `Server::expire`; with no client there is no timer.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, Permissions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, RawFd};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::{Duration, Instant};

use islandcast_core::ipc::{self, FrameError, MAX_FRAME, PushEvent, VERSION};
use serde::{Deserialize, Serialize};

/// How long a client may stay connected to write its line and read the answer, and how long
/// `send` waits for each.
pub const CLIENT_DEADLINE: Duration = Duration::from_secs(2);
/// The longest answer line, newline included.
pub const MAX_ANSWER: usize = 64 * 1024;
/// Connections served at once; more are closed unanswered.
pub const MAX_CLIENTS: usize = 32;

/// `$XDG_RUNTIME_DIR/islandcast/island.sock`, else `$XDG_STATE_HOME/islandcast/island.sock`,
/// else `$HOME/.local/state/islandcast/island.sock`. Empty or relative values are skipped.
pub fn socket_path(
    runtime_dir: Option<&OsStr>,
    state_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Option<PathBuf> {
    fn absolute(value: Option<&OsStr>) -> Option<&Path> {
        value.map(Path::new).filter(|path| path.is_absolute())
    }
    let folder = match absolute(runtime_dir) {
        Some(runtime_dir) => runtime_dir.to_owned(),
        None => absolute(state_home)
            .map(Path::to_owned)
            .or_else(|| absolute(home).map(|home| home.join(".local/state")))?,
    };
    Some(folder.join("islandcast/island.sock"))
}

/// `socket_path` from this process's environment.
pub fn socket_path_from_env() -> Option<PathBuf> {
    let var = std::env::var_os;
    socket_path(
        var("XDG_RUNTIME_DIR").as_deref(),
        var("XDG_STATE_HOME").as_deref(),
        var("HOME").as_deref(),
    )
}

/// An island page or window a control frame names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum View {
    Launcher,
    Overview,
    Waiting,
    AiUsage,
    NowPlaying,
    Day,
    Timer,
    Alarm,
    System,
    Clipboard,
    Emoji,
    Settings,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("unknown view {0}")]
pub struct UnknownView(pub String);

impl FromStr for View {
    type Err = UnknownView;

    /// The view's wire name, such as `ai-usage`.
    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::deserialize(serde_json::Value::from(name)).map_err(|_| UnknownView(name.into()))
    }
}

/// What a keybinding asks the running island to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Control {
    Toggle { view: View },
    Open { view: View },
    // Empty struct variants, so `deny_unknown_fields` refuses a stray `view`.
    Close {},
    Status {},
}

/// One line on the socket.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Push(PushEvent),
    Control(Control),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlFrame {
    v: u32,
    control: Control,
}

/// Reads one line: `{"v":1,"control":{"kind":"toggle","view":"launcher"}}`, or a push frame as
/// `islandcast_core::ipc::decode` reads it.
///
/// # Errors
///
/// What `ipc::decode` refuses, for control frames as well: size, lines, another version (seen
/// before the payload) and unknown kinds, views or fields.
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
    let Some(object) = value
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .filter(|object| object.contains_key("control"))
    else {
        return ipc::decode(line).map(Request::Push);
    };
    if let Some(version) = object.get("v").and_then(serde_json::Value::as_u64)
        && version != u64::from(VERSION)
    {
        return Err(FrameError::Version(
            u32::try_from(version).unwrap_or(u32::MAX),
        ));
    }
    let frame = ControlFrame::deserialize(value.unwrap_or_default())
        .map_err(|error| FrameError::Malformed(error.to_string()))?;
    Ok(Request::Control(frame.control))
}

/// The line for `request`, newline included.
///
/// # Errors
///
/// What `ipc::encode` refuses.
pub fn encode(request: &Request) -> Result<String, FrameError> {
    match request {
        Request::Push(event) => ipc::encode(event),
        Request::Control(control) => serde_json::to_string(&ControlFrame {
            v: VERSION,
            control: *control,
        })
        .map(|line| line + "\n")
        .map_err(|error| FrameError::Malformed(error.to_string())),
    }
}

/// What a client's descriptor should be watched for next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interest {
    Read,
    Write,
}

/// The bound socket and its connected clients. Dropping it closes every client and removes
/// the socket file if it is still this one.
#[derive(Debug)]
pub struct Server {
    listener: UnixListener,
    path: PathBuf,
    inode: (u64, u64),
    clients: HashMap<RawFd, Client>,
}

#[derive(Debug)]
struct Client {
    stream: UnixStream,
    deadline: Instant,
    line: Vec<u8>,
    answer: Vec<u8>,
    written: usize,
}

fn same_socket(path: &Path, inode: (u64, u64)) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|meta| meta.file_type().is_socket() && (meta.dev(), meta.ino()) == inode)
}

impl Server {
    /// Binds `path`, making its folder `0700` and the socket `0600`. A socket nothing listens
    /// on is replaced; a live one, a symlink or another kind of file is left alone.
    ///
    /// # Errors
    ///
    /// `AddrInUse` while another island listens, `AlreadyExists` for a folder or file of the
    /// wrong kind, and failures to make the folder or socket.
    pub fn bind(path: &Path) -> io::Result<Self> {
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
        let server = Self {
            listener,
            path: path.to_owned(),
            inode: (meta.dev(), meta.ino()),
            clients: HashMap::new(),
        };
        // On error `server` drops here and removes the socket it made.
        fs::set_permissions(path, Permissions::from_mode(0o600))?;
        server.listener.set_nonblocking(true)?;
        Ok(server)
    }

    /// Takes every waiting connection and returns the new clients' descriptors, each to be
    /// watched for `Interest::Read`. Call it when the listener's descriptor is readable.
    ///
    /// # Errors
    ///
    /// An `accept` failure, such as running out of descriptors, before any client was taken.
    pub fn accept(&mut self) -> io::Result<Vec<RawFd>> {
        let mut accepted = Vec::new();
        loop {
            let stream = match self.listener.accept() {
                Ok((stream, _)) => stream,
                Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(accepted),
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::Interrupted | ErrorKind::ConnectionAborted
                    ) =>
                {
                    continue;
                }
                Err(error) if accepted.is_empty() => return Err(error),
                Err(_) => return Ok(accepted),
            };
            if self.clients.len() >= MAX_CLIENTS || stream.set_nonblocking(true).is_err() {
                continue;
            }
            let fd = stream.as_raw_fd();
            self.clients.insert(
                fd,
                Client {
                    stream,
                    deadline: Instant::now() + CLIENT_DEADLINE,
                    line: Vec::new(),
                    answer: Vec::new(),
                    written: 0,
                },
            );
            accepted.push(fd);
        }
    }

    /// A connected client's descriptor.
    pub fn client_fd(&self, fd: RawFd) -> Option<BorrowedFd<'_>> {
        self.clients.get(&fd).map(|client| client.stream.as_fd())
    }

    /// Moves the client `fd` on when its descriptor is ready, without blocking. Once its line
    /// is complete, `handler` gets the request and gives the text after `ok`, or the reason
    /// to refuse; a refused line never reaches it. Returns what to watch next, or `None` when
    /// the client is done and closed.
    pub fn step(
        &mut self,
        fd: RawFd,
        handler: impl FnOnce(Request) -> Result<Option<String>, String>,
    ) -> Option<Interest> {
        let client = self.clients.get_mut(&fd)?;
        let next = client.advance(handler);
        if next.is_none() {
            self.clients.remove(&fd);
        }
        next
    }

    /// The earliest client deadline, for the one wake while clients are connected.
    pub fn next_deadline(&self) -> Option<Instant> {
        self.clients.values().map(|client| client.deadline).min()
    }

    /// Closes the clients whose deadline is at or before `now` and returns their descriptors,
    /// which the host stops watching.
    pub fn expire(&mut self, now: Instant) -> Vec<RawFd> {
        let late: Vec<RawFd> = self
            .clients
            .iter()
            .filter(|(_, client)| client.deadline <= now)
            .map(|(fd, _)| *fd)
            .collect();
        for fd in &late {
            self.clients.remove(fd);
        }
        late
    }
}

impl Client {
    fn advance(
        &mut self,
        handler: impl FnOnce(Request) -> Result<Option<String>, String>,
    ) -> Option<Interest> {
        if self.answer.is_empty() {
            let answer = match self.read_line() {
                Ok(None) => return Some(Interest::Read),
                Ok(Some(line)) => match decode(&line) {
                    Ok(request) => match handler(request) {
                        Ok(None) => "ok\n".to_owned(),
                        Ok(Some(text)) => format!("ok {}\n", text.replace(['\n', '\r'], " ")),
                        Err(reason) => format!("error: {}\n", reason.replace(['\n', '\r'], " ")),
                    },
                    Err(error) => format!("error: {error}\n"),
                },
                Err(reason) => format!("error: {reason}\n"),
            };
            self.answer = if answer.len() > MAX_ANSWER {
                b"error: the answer is too long\n".to_vec()
            } else {
                answer.into_bytes()
            };
        }
        while self.written < self.answer.len() {
            match self.stream.write(&self.answer[self.written..]) {
                Ok(0) => return None,
                Ok(written) => self.written += written,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    return Some(Interest::Write);
                }
                Err(_) => return None,
            }
        }
        None
    }

    /// The line once its newline or the end of input arrived, `None` while more may come.
    fn read_line(&mut self) -> Result<Option<Vec<u8>>, String> {
        let mut chunk = [0_u8; 4096];
        loop {
            let read = match self.stream.read(&mut chunk) {
                Ok(read) => read,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(None),
                Err(error) => return Err(error.to_string()),
            };
            let end = chunk[..read].iter().position(|byte| *byte == b'\n');
            self.line.extend_from_slice(&chunk[..end.unwrap_or(read)]);
            if self.line.len() + usize::from(end.is_some()) > MAX_FRAME {
                return Err(FrameError::TooLarge.to_string());
            }
            if read == 0 || end.is_some() {
                return Ok(Some(std::mem::take(&mut self.line)));
            }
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

/// Sends `request` to the island at `path`. Returns the text after `ok`, if any.
///
/// # Errors
///
/// Nothing listens, the request is invalid, the answer is over `MAX_ANSWER` or not an answer,
/// or the island refuses with its reason.
pub fn send(path: &Path, request: &Request) -> io::Result<Option<String>> {
    let line = encode(request).map_err(|error| io::Error::new(ErrorKind::InvalidInput, error))?;
    let mut stream = UnixStream::connect(path)?;
    stream.set_write_timeout(Some(CLIENT_DEADLINE))?;
    stream.set_read_timeout(Some(CLIENT_DEADLINE))?;
    stream.write_all(line.as_bytes())?;
    let mut answer = Vec::new();
    stream
        .take(MAX_ANSWER as u64 + 1)
        .read_to_end(&mut answer)?;
    if answer.len() > MAX_ANSWER {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "the answer is too long",
        ));
    }
    let answer =
        String::from_utf8(answer).map_err(|error| io::Error::new(ErrorKind::InvalidData, error))?;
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
