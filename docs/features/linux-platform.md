# Linux platform

The Linux host for Hyprland reaches the system through `crates/linux` (`islandcast-linux`). The crate is pure Rust with no GTK or Wayland headers, so it builds and is tested on any Linux and on macOS. It starts no background thread and no timer. Each reader is nonblocking and exposes its descriptor, so the host's event loop (for example GLib's `unix_fd_add_local`) wakes only when there is something to read.

Code: `crates/linux/src` (`desktop`, `hyprland`, `ipc`, `wayland_tools`, `omarchy`) and `crates/linux/src/bin/islandcast.rs`.

## Island socket

The socket is `$XDG_RUNTIME_DIR/islandcast/island.sock`. Without `XDG_RUNTIME_DIR` it is `${XDG_STATE_HOME:-$HOME/.local/state}/islandcast/island.sock`. One connection carries one line and gets one answer line, then closes.

- A push is the frame from [Push](push-ipc.md), checked by `islandcast_core::ipc::decode`: `{"v":1,"event":{"kind":"clear","id":"pr-7"}}`.
- A control frame is `{"v":1,"control":{"kind":"toggle","view":"launcher"}}`. The kinds are `toggle` and `open`, which take a `view`, and `close` and `status`, which take none. The views are `launcher`, `overview`, `waiting`, `ai-usage`, `now-playing`, `day`, `timer`, `alarm`, `system`, `clipboard`, `emoji` and `settings`.
- The answer is `ok`, `ok <text>` or `error: <reason>`, at most 64 KB with its newline. `status` puts its text after `ok`.

The `islandcast` command is the same on Linux as on macOS for pushes: `islandcast push …` takes the flags in [Push](push-ipc.md). It also sends `islandcast toggle <view>`, `islandcast open <view>`, `islandcast close` and `islandcast status`. It prints the text after `ok`, if any. It exits 0 when the island took the line, 1 when it could not reach the island or the island refused, and 2 for bad arguments. A Hyprland binding calls it directly:

```ini
bind = SUPER CTRL, SPACE, exec, islandcast toggle launcher
```

The host drives the server without blocking. When the listener's descriptor is readable it calls `Server::accept` and watches each new client's descriptor. When a client's descriptor is ready it calls `Server::step` until it returns `None`. While any client is connected the host keeps one wake at `Server::next_deadline` and calls `Server::expire` there.

## Invariants

- Idle wake-ups are 0. Nothing in the crate polls, sleeps or starts a background thread or a timer. The island socket, its clients and Hyprland's event socket are read only when their descriptors are ready. The only wake is the deadline of a connected client, and with no client there is none.
- A slow or silent client never holds the host: every client read and write is nonblocking. A client has 2 seconds from connecting to write its line and read the answer, then it is closed. At most 32 clients are served at once, and more are closed unanswered.
- The socket's folder is `0700` and the socket `0600`. At bind a socket that answers belongs to a running island and is left alone, a socket that does not answer is replaced, and a symlink or a file that is not a socket is never removed. A folder that is a symlink is refused. Dropping the server removes the socket only while it is still the one it bound.
- Lines on the island socket follow the push frame's limits for control frames too: at most 16 KB with the newline, one line and no unknown kinds, views or fields. The version is checked before the payload, so a future frame reads as an unsupported version. A refused line never reaches the handler. `send` refuses an answer over 64 KB rather than cut it.
- No shell runs anywhere. Desktop entries launch from an argv split by the Desktop Entry Specification's `Exec` quoting. `%f %F %u %U` and the deprecated codes are removed, `%i` becomes `--icon <Icon>`, `%c` the name, `%k` the entry's file and `%%` a percent sign. An unknown field code or an unterminated quote refuses the entry.
- A launch goes through `uwsm-app --` when `uwsm-app` is on `PATH`, else straight to the entry's argv. A terminal entry uses `uwsm-app -T --`, else `xdg-terminal-exec`.
- Desktop entries come from `$XDG_DATA_HOME/applications`, then each `$XDG_DATA_DIRS` entry's `applications`. The first file with a desktop ID wins, so a user's copy with `Hidden=true` hides the system's. A launcher lists an entry unless it has `NoDisplay=true`, is outside `OnlyShowIn` or inside `NotShowIn` for `XDG_CURRENT_DESKTOP`, or names a `TryExec` program that is not on `PATH`.
- Hyprland requests go to `$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/.socket.sock` with a 1-second deadline. A signature that could leave `hypr` is refused. `blur_enabled` reads `decoration:blur:enabled` through `j/getoption`, and the host reads it again on `configreloaded`.
- Events come from `.socket2.sock` as `EVENT>>DATA` lines. A partial line waits for the rest. A line over 64 KB, complete or not, is refused with `InvalidData` and dropped, and reading goes on after it. Window addresses carry `0x` in events as in `j/clients`.
- The Wayland tools run with fixed argv: `wl-copy`, `wl-paste`, `slurp`, `grim -g <region> -`, `tesseract stdin stdout -l <language>` and `hyprpicker --format=hex`. Input goes to a tool while its output is read, so payloads larger than a pipe buffer cannot deadlock. A picked colour is `#RRGGBB`, formatted as core formats the macOS eyedropper's. A cancelled selection or pick and an empty clipboard read as nothing, not as an error.
- Omarchy state is read only, and without Omarchy it reads as absent. Colours come from `$HOME/.local/state/omarchy/current/theme/colors.toml`. A line counts only with a closing quote and a six-digit colour. `$HOME/.config/omarchy/shell.json` says what Omarchy runs. `disabledPlugins` turns off only the shell plugins `omarchy.clipboard`, `omarchy.emojis`, `omarchy.osd` and `omarchy.reminders`. The bar widgets `omarchy.agents`, `omarchy.bluetooth`, `omarchy.audio`, `omarchy.monitor`, `omarchy.power`, `omarchy.clock` and `omarchy.weather` run only while a `bar.layout` section (`left`, `centerBegin`, `center`, `centerEnd`, `tray`, `right`) lists them. Without `bar.layout` the widgets' state is unknown. An `omarchy-software-rendering` file in Hyprland's instance folder means Omarchy fell back to software rendering.
