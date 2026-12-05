//! Hyprland's two sockets in `$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE`: requests on
//! `.socket.sock`, one per connection, and the event lines `EVENT>>DATA` on `.socket2.sock`.
//!
//! Under a Lua configuration (`hyprland.lua`, as Omarchy 4.6 ships with Hyprland 0.57),
//! `.socket.sock` reads `dispatch <expr>` as `return hl.dispatch(<expr>)`, so the legacy
//! `dispatch focuswindow address:0x…` is a Lua syntax error there. `dispatch_mode` asks which
//! of the two Hyprland speaks, and window commands are worded for it.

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

    /// The integer value of a configuration option, such as `decoration:blur:enabled`.
    /// Boolean options read as 0 or 1.
    ///
    /// # Errors
    ///
    /// `request`'s errors, a name with whitespace, and an answer without an integer, which is
    /// how Hyprland answers an unknown option.
    pub fn get_option_int(&self, name: &str) -> io::Result<i64> {
        if name.is_empty() || name.contains(char::is_whitespace) {
            return Err(io::Error::new(ErrorKind::InvalidInput, "bad option name"));
        }
        let value: serde_json::Value = self.json(&format!("j/getoption {name}"))?;
        value
            .get("int")
            .and_then(serde_json::Value::as_i64)
            .or_else(|| value.get("bool")?.as_bool().map(i64::from))
            .ok_or_else(|| {
                io::Error::new(
                    ErrorKind::InvalidData,
                    format!("{name} has no integer value"),
                )
            })
    }

    /// Whether Hyprland blurs behind translucent surfaces, which decides glass or solid.
    ///
    /// # Errors
    ///
    /// As for `get_option_int`.
    pub fn blur_enabled(&self) -> io::Result<bool> {
        self.get_option_int("decoration:blur:enabled")
            .map(|value| value != 0)
    }

    /// Runs `dispatch <dispatcher> <args>`, such as `("workspace", "2")`, word for word. Under
    /// a Lua configuration Hyprland evaluates the line as Lua, so both are trusted constants
    /// such as `o.universal_paste`, never outside input. Window commands go through
    /// `focus_window` and `run_plan`, which check the address and word it for the mode.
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
        self.send(&command)
    }

    /// `Lua` when `dispatch hl.dsp.no_op()` answers `ok`, which only a Lua configuration does;
    /// a legacy one answers `Invalid dispatcher`.
    ///
    /// # Errors
    ///
    /// `request`'s errors.
    pub fn dispatch_mode(&self) -> io::Result<DispatchMode> {
        Ok(if self.request("dispatch hl.dsp.no_op()")?.trim() == "ok" {
            DispatchMode::Lua
        } else {
            DispatchMode::Legacy
        })
    }

    fn send(&self, command: &str) -> io::Result<()> {
        match self.request(command)?.trim() {
            "ok" => Ok(()),
            refused => Err(io::Error::other(refused.to_owned())),
        }
    }

    /// Focuses the window at `address`, such as `0x5a1`, in the mode Hyprland speaks.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an address that is not `0x` and 1 to 64 hex digits, checked before
    /// anything is sent, then as for `dispatch_mode` and `dispatch`.
    pub fn focus_window(&self, address: &str) -> io::Result<()> {
        let plan = WindowPlan {
            address: address.to_owned(),
            steps: vec![WindowStep::Focus],
        };
        self.run_plan(&plan)
    }

    /// Runs a `window_plan` in the mode Hyprland speaks, in order, stopping at the first
    /// refusal.
    ///
    /// # Errors
    ///
    /// As for `WindowPlan::commands`, checked before anything is sent, then as for
    /// `dispatch_mode` and `dispatch`.
    pub fn run_plan(&self, plan: &WindowPlan) -> io::Result<()> {
        window_selector(&plan.address)?;
        let commands = plan.commands(self.dispatch_mode()?)?;
        commands.iter().try_for_each(|command| self.send(command))
    }
}

/// How `.socket.sock` reads `dispatch`: Hyprland's own words, or a Lua expression under a Lua
/// configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DispatchMode {
    Legacy,
    Lua,
}

/// `address:0x…` for a window address of `0x` and 1 to 64 hex digits. Anything else could
/// break out of a Lua string or add a legacy argument, so it is refused.
fn window_selector(address: &str) -> io::Result<String> {
    address
        .strip_prefix("0x")
        .filter(|hex| (1..=64).contains(&hex.len()) && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(|_| format!("address:{address}"))
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "bad window address"))
}

/// One dispatch against a plan's window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowStep {
    Focus,
    /// The top-left corner in layout coordinates.
    MoveTo {
        x: i32,
        y: i32,
    },
    ResizeTo {
        width: i32,
        height: i32,
    },
    /// Swaps the focused tiled window with its neighbour.
    Move(Direction),
    /// Toggles fullscreen on the focused window.
    Fullscreen,
    Close,
    ToggleFloating,
}

/// The dispatches for one Launcher window command, against the window at `address`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowPlan {
    pub address: String,
    pub steps: Vec<WindowStep>,
}

impl WindowPlan {
    /// The `.socket.sock` lines for `mode`, in order.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an address that is not `0x` and 1 to 64 hex digits.
    pub fn commands(&self, mode: DispatchMode) -> io::Result<Vec<String>> {
        let target = window_selector(&self.address)?;
        let window = format!(r#"window = "{target}""#);
        let side = |direction| match direction {
            Direction::Left => ("l", "left"),
            Direction::Right => ("r", "right"),
            Direction::Up => ("u", "up"),
            Direction::Down => ("d", "down"),
        };
        let line = |step: &WindowStep| match (mode, *step) {
            (DispatchMode::Legacy, WindowStep::Focus) => format!("focuswindow {target}"),
            (DispatchMode::Legacy, WindowStep::MoveTo { x, y }) => {
                format!("movewindowpixel exact {x} {y},{target}")
            }
            (DispatchMode::Legacy, WindowStep::ResizeTo { width, height }) => {
                format!("resizewindowpixel exact {width} {height},{target}")
            }
            (DispatchMode::Legacy, WindowStep::Move(direction)) => {
                format!("movewindow {}", side(direction).0)
            }
            (DispatchMode::Legacy, WindowStep::Fullscreen) => "fullscreen 0".to_owned(),
            (DispatchMode::Legacy, WindowStep::Close) => format!("closewindow {target}"),
            (DispatchMode::Legacy, WindowStep::ToggleFloating) => {
                format!("togglefloating {target}")
            }
            (DispatchMode::Lua, WindowStep::Focus) => format!("hl.dsp.focus({{ {window} }})"),
            (DispatchMode::Lua, WindowStep::MoveTo { x, y }) => {
                format!("hl.dsp.window.move({{ {window}, x = {x}, y = {y} }})")
            }
            (DispatchMode::Lua, WindowStep::ResizeTo { width, height }) => {
                format!("hl.dsp.window.resize({{ {window}, x = {width}, y = {height} }})")
            }
            (DispatchMode::Lua, WindowStep::Move(direction)) => format!(
                r#"hl.dsp.window.move({{ {window}, direction = "{}" }})"#,
                side(direction).1
            ),
            (DispatchMode::Lua, WindowStep::Fullscreen) => format!(
                r#"hl.dsp.window.fullscreen({{ {window}, mode = "fullscreen", action = "toggle" }})"#
            ),
            (DispatchMode::Lua, WindowStep::Close) => {
                format!("hl.dsp.window.close({{ {window} }})")
            }
            (DispatchMode::Lua, WindowStep::ToggleFloating) => {
                format!(r#"hl.dsp.window.float({{ {window}, action = "toggle" }})"#)
            }
        };
        Ok(self
            .steps
            .iter()
            .map(|step| format!("dispatch {}", line(step)))
            .collect())
    }
}

/// A Launcher window command against one captured window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowCommand {
    /// Floating only: the top-left corner in layout coordinates.
    MoveTo {
        x: i32,
        y: i32,
    },
    /// Floating only: the size in logical pixels.
    ResizeTo {
        width: i32,
        height: i32,
    },
    /// Floating only: a share of the monitor's area outside the bars.
    Region(Region),
    /// Floating only: centred in that area at its current size.
    Center,
    Focus,
    /// Tiled layouts: swaps with the neighbour in that direction.
    Move(Direction),
    Fullscreen,
    Close,
    ToggleFloating,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    LeftHalf,
    RightHalf,
    TopHalf,
    BottomHalf,
    /// The first, second or third column: 0, 1 or 2.
    Third(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// The monitor's area outside the reserved bar space, in layout coordinates: x, y, width,
/// height. Width and height are the mode divided by the scale, swapped for a quarter turn.
pub fn usable_area(monitor: &Monitor) -> (i32, i32, i32, i32) {
    let scale = if monitor.scale.is_finite() && monitor.scale > 0.0 {
        monitor.scale
    } else {
        1.0
    };
    let logical = |pixels: i32| (f64::from(pixels) / scale).round() as i32;
    let (mut width, mut height) = (logical(monitor.width), logical(monitor.height));
    if monitor.transform % 2 == 1 {
        (width, height) = (height, width);
    }
    let [left, top, right, bottom] = monitor.reserved;
    (
        monitor.x.saturating_add(left),
        monitor.y.saturating_add(top),
        width.saturating_sub(left).saturating_sub(right).max(1),
        height.saturating_sub(top).saturating_sub(bottom).max(1),
    )
}

/// The dispatches for `command` on `window`, which sits on `monitor`, in order. `None` for a
/// window without an address, an exact geometry command on a tiled window, or a fourth third.
/// The address is checked when the plan is worded, by `WindowPlan::commands`.
pub fn window_plan(
    command: WindowCommand,
    window: &Client,
    monitor: &Monitor,
) -> Option<WindowPlan> {
    if window.address.is_empty() {
        return None;
    }
    let resize = |width, height| WindowStep::ResizeTo { width, height };
    let shift = |x, y| WindowStep::MoveTo { x, y };
    let (ax, ay, aw, ah) = usable_area(monitor);
    let floating = |plan: Vec<WindowStep>| window.floating.then_some(plan);
    let steps = match command {
        WindowCommand::MoveTo { x, y } => floating(vec![shift(x, y)]),
        WindowCommand::ResizeTo { width, height } if width > 0 && height > 0 => {
            floating(vec![resize(width, height)])
        }
        WindowCommand::ResizeTo { .. } => None,
        WindowCommand::Center => floating(vec![shift(
            ax.saturating_add(aw.saturating_sub(window.size[0]) / 2),
            ay.saturating_add(ah.saturating_sub(window.size[1]) / 2),
        )]),
        WindowCommand::Region(region) => {
            let (x, y, w, h) = match region {
                Region::LeftHalf => (ax, ay, aw / 2, ah),
                Region::RightHalf => (ax.saturating_add(aw / 2), ay, aw - aw / 2, ah),
                Region::TopHalf => (ax, ay, aw, ah / 2),
                Region::BottomHalf => (ax, ay.saturating_add(ah / 2), aw, ah - ah / 2),
                Region::Third(index @ 0..=2) => {
                    let edge = |i: i32| (i64::from(aw) * i64::from(i) / 3) as i32;
                    let i = i32::from(index);
                    (ax.saturating_add(edge(i)), ay, edge(i + 1) - edge(i), ah)
                }
                Region::Third(_) => return None,
            };
            floating(vec![resize(w, h), shift(x, y)])
        }
        WindowCommand::Focus => Some(vec![WindowStep::Focus]),
        WindowCommand::Move(direction) => {
            Some(vec![WindowStep::Focus, WindowStep::Move(direction)])
        }
        WindowCommand::Fullscreen => Some(vec![WindowStep::Focus, WindowStep::Fullscreen]),
        WindowCommand::Close => Some(vec![WindowStep::Close]),
        WindowCommand::ToggleFloating => Some(vec![WindowStep::ToggleFloating]),
    }?;
    Some(WindowPlan {
        address: window.address.clone(),
        steps,
    })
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
    /// Hyprland read its configuration again; options such as blur may have changed.
    ConfigReloaded,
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
        "configreloaded" => Event::ConfigReloaded,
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
    /// The current line so far, never over `MAX_EVENT_LINE`.
    pending: Vec<u8>,
    /// Inside a line already refused, until its newline.
    skipping: bool,
    /// Events parsed before a refusal, handed out by the next call.
    ready: Vec<Event>,
}

/// The most bytes one `drain` reads, so a flood cannot hold the caller. The descriptor stays
/// readable and the event loop calls again.
const DRAIN_BUDGET: usize = 1024 * 1024;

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
            skipping: false,
            ready: Vec::new(),
        })
    }

    /// The events whose lines are complete now, without waiting. A partial line waits for the
    /// next call. Lines that are not `EVENT>>DATA` are skipped.
    ///
    /// # Errors
    ///
    /// `InvalidData` for a line over `MAX_EVENT_LINE`, complete or not; that line is dropped
    /// and the next call goes on after it. `UnexpectedEof` once Hyprland closes the socket and
    /// every event before the close was handed out. Read errors.
    pub fn drain(&mut self) -> io::Result<Vec<Event>> {
        let mut chunk = [0_u8; 8192];
        let mut budget = DRAIN_BUDGET;
        while budget > 0 {
            let read = match self.stream.read(&mut chunk) {
                Ok(0) if self.ready.is_empty() => {
                    return Err(io::Error::new(
                        ErrorKind::UnexpectedEof,
                        "Hyprland closed its events",
                    ));
                }
                Ok(0) => break,
                Ok(read) => read,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) => return Err(error),
            };
            budget = budget.saturating_sub(read);
            if self.take(&chunk[..read]) {
                return Err(io::Error::new(
                    ErrorKind::InvalidData,
                    "event line too long",
                ));
            }
        }
        Ok(std::mem::take(&mut self.ready))
    }

    /// Splits `bytes` into lines and parses the complete ones. True when a line was too long.
    fn take(&mut self, bytes: &[u8]) -> bool {
        let mut too_long = false;
        for piece in bytes.split_inclusive(|byte| *byte == b'\n') {
            let (body, ends) = match piece.split_last() {
                Some((b'\n', body)) => (body, true),
                _ => (piece, false),
            };
            if self.skipping {
                self.skipping = !ends;
                continue;
            }
            if self.pending.len() + body.len() > MAX_EVENT_LINE {
                self.pending.clear();
                self.skipping = !ends;
                too_long = true;
                continue;
            }
            self.pending.extend_from_slice(body);
            if ends {
                self.ready
                    .extend(parse_event(&String::from_utf8_lossy(&self.pending)));
                self.pending.clear();
            }
        }
        too_long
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
