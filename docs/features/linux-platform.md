# Linux platform

The Linux host for Hyprland reaches the system through `crates/linux` (`islandcast-linux`). The crate is pure Rust with no GTK or Wayland headers, so it builds and is tested on any Linux and on macOS. It starts no thread and no timer. Each reader is nonblocking and exposes its descriptor, so the host's event loop (for example GLib's `unix_fd_add_local`) wakes only when there is something to read.

Code: `crates/linux/src` (`desktop`, `hyprland`, `ipc`, `wayland_tools`, `omarchy`) and `crates/linux/src/bin/islandcast-ctl.rs`.

## Island socket

The socket is `$XDG_RUNTIME_DIR/islandcast/island.sock`. One connection carries one line and gets one answer line, then closes.

- A push is the frame from [Push](push-ipc.md), checked by `islandcast_core::ipc::decode`: `{"v":1,"event":{"kind":"clear","id":"pr-7"}}`.
- A command is `{"v":1,"command":"<name>"}`. The names are `toggle-launcher`, `toggle-overview`, `open-settings` and `status`.
- The answer is `ok`, `ok <text>` or `error: <reason>`. `status` puts its text after `ok`.

`islandcast-ctl <command>` sends a command and `islandcast-ctl push …` takes the flags of `islandcast push`. It prints the text after `ok`, if any. It exits 0 when the island took the line, 1 when it could not reach the island or the island refused, and 2 for bad arguments. A Hyprland binding calls it directly:

```ini
bind = SUPER, SPACE, exec, islandcast-ctl toggle-launcher
```

## Invariants

- Idle wake-ups are 0. Nothing in the crate polls, sleeps or starts a timer. The island socket and Hyprland's event socket are read only when their descriptors are readable.
- The socket's folder is `0700` and the socket `0600`. At bind a socket that answers belongs to a running island and is left alone, a socket that does not answer is replaced, and a file that is not a socket is never removed. Dropping the server removes the socket only while it is still the one it bound.
- Lines on the island socket follow the push frame's limits for commands too: at most 16 KB with the newline, one line, version 1 and no unknown fields. A refused line never reaches the handler. A client has 2 seconds to write its line.
- No shell runs anywhere. Desktop entries launch from an argv split by the Desktop Entry Specification's `Exec` quoting. `%f %F %u %U` and the deprecated codes are removed, `%i` becomes `--icon <Icon>`, `%c` the name, `%k` the entry's file and `%%` a percent sign. An unknown field code or an unterminated quote refuses the entry.
- A launch goes through `uwsm-app --` when `uwsm-app` is on `PATH`, else straight to the entry's argv. A terminal entry uses `uwsm-app -T --`, else `xdg-terminal-exec`.
- Desktop entries come from `$XDG_DATA_HOME/applications`, then each `$XDG_DATA_DIRS` entry's `applications`. The first file with a desktop ID wins, so a user's copy with `Hidden=true` hides the system's. A launcher lists an entry unless it has `NoDisplay=true`, is outside `OnlyShowIn` or inside `NotShowIn` for `XDG_CURRENT_DESKTOP`, or names a `TryExec` program that is not on `PATH`.
- Hyprland requests go to `$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/.socket.sock` with a 1-second deadline. A signature that could leave `hypr` is refused. Events come from `.socket2.sock` as `EVENT>>DATA` lines. A partial line waits for the rest, and a line over 64 KB is refused. Window addresses carry `0x` in events as in `j/clients`.
- The Wayland tools run with fixed argv: `wl-copy`, `wl-paste`, `slurp`, `grim -g <region> -`, `tesseract stdin stdout -l <language>` and `hyprpicker --format=hex`. A picked colour is `#RRGGBB`, formatted as core formats the macOS eyedropper's. A cancelled selection or pick and an empty clipboard read as nothing, not as an error.
- Omarchy state is read only. Colours come from `$HOME/.local/state/omarchy/current/theme/colors.toml` and disabled plugins from `disabledPlugins` in `$HOME/.config/omarchy/shell.json`. Without Omarchy both read as absent, and malformed lines or JSON are skipped.
