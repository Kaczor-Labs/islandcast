//! Hyprland's two sockets in `$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE`: requests on
//! `.socket.sock`, one per connection, and the event lines `EVENT>>DATA` on `.socket2.sock`.

use std::ffi::OsStr;
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde::de::DeserializeOwned;

/// How long a request may take to write and answer.
pub const REQUEST_DEADLINE: Duration = Duration::from_secs(1);
/// The largest answer read; `j/clients` with hundreds of windows stays far below it.
pub const MAX_ANSWER: u64 = 16 * 1024 * 1024;
/// The longest event line kept; a longer one is refused rather than grown without bound.
pub const MAX_EVENT_LINE: usize = 64 * 1024;

/// The instance folder, or `None` when the signature could leave `hypr`.
pub fn instance_dir(runtime_dir: &Path, signature: &OsStr) -> Option<PathBuf> {
    let bytes = signature.as_encoded_bytes();
    (!bytes.is_empty() && !bytes.contains(&b'/') && signature != "." && signature != "..")
        .then(|| runtime_dir.join("hypr").join(signature))
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct WorkspaceRef {
    pub id: i64,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Monitor {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub make: String,
    pub model: String,
    pub width: i32,
    pub height: i32,
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    pub transform: i32,
    pub focused: bool,
    pub disabled: bool,
    pub active_workspace: WorkspaceRef,
    /// Space that bars keep: left, top, right, bottom.
    pub reserved: [i32; 4],
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Client {
    pub address: String,
    pub mapped: bool,
    pub hidden: bool,
    pub at: [i32; 2],
    pub size: [i32; 2],
    pub workspace: WorkspaceRef,
    pub floating: bool,
    pub monitor: i64,
    pub class: String,
    pub title: String,
    pub initial_class: String,
    pub initial_title: String,
    pub pid: i64,
}

/// The `.socket.sock` client.
#[derive(Clone, Debug)]
pub struct Hyprland {
    socket: PathBuf,
}

impl Hyprland {
    pub fn new(instance_dir: &Path) -> Self {
        Self {
            socket: instance_dir.join(".socket.sock"),
        }
    }

    /// Sends one request, such as `j/monitors`, and returns the whole answer.
    ///
    /// # Errors
    ///
    /// A request with a newline or NUL, a socket that does not answer within
    /// `REQUEST_DEADLINE`, or an answer over `MAX_ANSWER`.
    pub fn request(&self, command: &str) -> io::Result<String> {
        if command.is_empty() || command.contains(['\n', '\0']) {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "a Hyprland request is one non-empty line",
            ));
        }
        let mut stream = UnixStream::connect(&self.socket)?;
        stream.set_write_timeout(Some(REQUEST_DEADLINE))?;
        stream.set_read_timeout(Some(REQUEST_DEADLINE))?;
        stream.write_all(command.as_bytes())?;
        let mut answer = Vec::new();
        stream.take(MAX_ANSWER + 1).read_to_end(&mut answer)?;
        if answer.len() as u64 > MAX_ANSWER {
            return Err(io::Error::new(ErrorKind::InvalidData, "answer too large"));
        }
        String::from_utf8(answer).map_err(|error| io::Error::new(ErrorKind::InvalidData, error))
    }

    fn json<T: DeserializeOwned>(&self, command: &str) -> io::Result<T> {
        serde_json::from_str(&self.request(command)?)
            .map_err(|error| io::Error::new(ErrorKind::InvalidData, error))
    }

    /// # Errors
    ///
    /// `request`'s errors and an answer that is not the monitors' JSON.
    pub fn monitors(&self) -> io::Result<Vec<Monitor>> {
        self.json("j/monitors")
    }

    /// # Errors
    ///
    /// `request`'s errors and an answer that is not the clients' JSON.
    pub fn clients(&self) -> io::Result<Vec<Client>> {
        self.json("j/clients")
    }

    /// The focused window; Hyprland answers `{}` when there is none.
    ///
    /// # Errors
    ///
    /// `request`'s errors and an answer that is not a client's JSON.
    pub fn active_window(&self) -> io::Result<Option<Client>> {
        let value: serde_json::Value = self.json("j/activewindow")?;
        if value.as_object().is_some_and(serde_json::Map::is_empty) {
            return Ok(None);
        }
        serde_json::from_value(value)
            .map(Some)
            .map_err(|error| io::Error::new(ErrorKind::InvalidData, error))
    }

    /// Runs `dispatch <dispatcher> <args>`, such as `("workspace", "2")`.
    ///
    /// # Errors
    ///
    /// `request`'s errors and any answer other than `ok`, as Hyprland worded it.
    pub fn dispatch(&self, dispatcher: &str, args: &str) -> io::Result<()> {
        if dispatcher.is_empty() || dispatcher.contains(char::is_whitespace) {
            return Err(io::Error::new(ErrorKind::InvalidInput, "bad dispatcher"));
        }
        let command = if args.is_empty() {
            format!("dispatch {dispatcher}")
        } else {
            format!("dispatch {dispatcher} {args}")
        };
        match self.request(&command)?.trim() {
            "ok" => Ok(()),
            refused => Err(io::Error::other(refused.to_owned())),
        }
    }
}

/// One event from `.socket2.sock`. Window addresses carry the `0x` that `j/clients` uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    MonitorAdded {
        name: String,
    },
    MonitorAddedV2 {
        id: i64,
        name: String,
        description: String,
    },
    MonitorRemoved {
        name: String,
    },
    MonitorRemovedV2 {
        id: i64,
        name: String,
        description: String,
    },
    FocusedMonitor {
        name: String,
        workspace: String,
    },
    ActiveWindow {
        class: String,
        title: String,
    },
    /// `None` when no window has focus.
    ActiveWindowV2 {
        address: Option<String>,
    },
    Workspace {
        name: String,
    },
    WorkspaceV2 {
        id: i64,
        name: String,
    },
    OpenWindow {
        address: String,
        workspace: String,
        class: String,
        title: String,
    },
    CloseWindow {
        address: String,
    },
    Fullscreen {
        on: bool,
    },
    /// An event this build does not name, kept whole.
    Other {
        name: String,
        data: String,
    },
}

fn address(raw: &str) -> String {
    if raw.starts_with("0x") {
        raw.to_owned()
    } else {
        format!("0x{raw}")
    }
}

/// Reads one `EVENT>>DATA` line. Later fields keep any commas, as window titles may have them.
pub fn parse_event(line: &str) -> Option<Event> {
    let (name, data) = line.split_once(">>")?;
    let fields = |count| -> Vec<String> { data.splitn(count, ',').map(str::to_owned).collect() };
    let id_name_description = || -> Option<(i64, String, String)> {
        let [id, name, description] = <[String; 3]>::try_from(fields(3)).ok()?;
        Some((id.parse().ok()?, name, description))
    };
    let event = match name {
        "monitoradded" => Event::MonitorAdded { name: data.into() },
        "monitorremoved" => Event::MonitorRemoved { name: data.into() },
        "monitoraddedv2" => {
            let (id, name, description) = id_name_description()?;
            Event::MonitorAddedV2 {
                id,
                name,
                description,
            }
        }
        "monitorremovedv2" => {
            let (id, name, description) = id_name_description()?;
            Event::MonitorRemovedV2 {
                id,
                name,
                description,
            }
        }
        "focusedmon" => {
            let [name, workspace] = <[String; 2]>::try_from(fields(2)).ok()?;
            Event::FocusedMonitor { name, workspace }
        }
        "activewindow" => {
            let [class, title] = <[String; 2]>::try_from(fields(2)).ok()?;
            Event::ActiveWindow { class, title }
        }
        "activewindowv2" => Event::ActiveWindowV2 {
            address: (!data.is_empty() && data != ",").then(|| address(data)),
        },
        "workspace" => Event::Workspace { name: data.into() },
        "workspacev2" => {
            let (id, name) = data.split_once(',')?;
            Event::WorkspaceV2 {
                id: id.parse().ok()?,
                name: name.into(),
            }
        }
        "openwindow" => {
            let [raw, workspace, class, title] = <[String; 4]>::try_from(fields(4)).ok()?;
            Event::OpenWindow {
                address: address(&raw),
                workspace,
                class,
                title,
            }
        }
        "closewindow" => Event::CloseWindow {
            address: address(data),
        },
        "fullscreen" => Event::Fullscreen { on: data == "1" },
        _ => Event::Other {
            name: name.into(),
            data: data.into(),
        },
    };
    Some(event)
}

/// The `.socket2.sock` subscription, nonblocking: read it when its descriptor is readable.
#[derive(Debug)]
pub struct Events {
    stream: UnixStream,
    pending: Vec<u8>,
}

impl Events {
    /// # Errors
    ///
    /// The socket cannot be reached.
    pub fn connect(instance_dir: &Path) -> io::Result<Self> {
        let stream = UnixStream::connect(instance_dir.join(".socket2.sock"))?;
        stream.set_nonblocking(true)?;
        Ok(Self {
            stream,
            pending: Vec::new(),
        })
    }

    /// The events whose lines are complete now, without waiting. A partial line waits for the
    /// next call. Lines that are not `EVENT>>DATA` are skipped.
    ///
    /// # Errors
    ///
    /// `UnexpectedEof` once Hyprland closes the socket, `InvalidData` for a line over
    /// `MAX_EVENT_LINE`, and read errors.
    pub fn drain(&mut self) -> io::Result<Vec<Event>> {
        let mut chunk = [0_u8; 8192];
        let mut closed = false;
        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => {
                    closed = true;
                    break;
                }
                Ok(read) => self.pending.extend_from_slice(&chunk[..read]),
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) => return Err(error),
            }
        }
        let complete = self.pending.iter().rposition(|byte| *byte == b'\n');
        let rest = complete.map_or(0, |end| end + 1);
        let events: Vec<Event> = self.pending[..rest]
            .split(|byte| *byte == b'\n')
            .filter_map(|line| parse_event(&String::from_utf8_lossy(line)))
            .collect();
        self.pending.drain(..rest);
        if self.pending.len() > MAX_EVENT_LINE {
            self.pending.clear();
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "event line too long",
            ));
        }
        // Events read with the close go out first; the next call reports the close.
        if closed && events.is_empty() {
            return Err(io::Error::new(
                ErrorKind::UnexpectedEof,
                "Hyprland closed its events",
            ));
        }
        Ok(events)
    }
}

impl AsFd for Events {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.stream.as_fd()
    }
}

impl AsRawFd for Events {
    fn as_raw_fd(&self) -> RawFd {
        self.stream.as_raw_fd()
    }
}

#[cfg(test)]
mod tests;
