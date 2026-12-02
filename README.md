# Islandcast

A Dynamic Island for macOS that grows into a launcher, written in Rust with [GPUI Kit](https://github.com/longbridge/gpui-kit), which builds on [gpui](https://gpui.rs). It shows a frosted pill at the top centre of an external display.

Status: experimental.

## Run

Needs macOS 14 or newer, Apple's Command Line Tools (`xcode-select --install`) and [rustup](https://rustup.rs). Xcode is not needed.

```sh
cargo run --release
```

The pill sits at the top centre of the first external display, its bottom edge on the menu bar's bottom edge, on every Space. The app has no Dock icon and does not take keyboard focus. With no external display connected the pill is hidden.

Click the pill or press Control–Option–Command–Shift–Space to open the launcher. To quit, right-click the pill and choose Quit Islandcast, or run `pkill -x islandcast`.

## Map

- `crates/core`: pure logic with no OS calls, one folder per feature (`island`: where the pill goes).
- `crates/facade`: [the versioned C interface](docs/features/core-facade.md) and its C and Swift consumers.
- `crates/core/src/launcher`: the launcher's rules, ported from Tinycast: search, ranking, sections, keys, menus and system actions.
- `crates/core/src/settings` and `crates/ui/src/settings`: [the Settings window](docs/features/settings.md), its pages and the form they are built from (`crates/ui/src/form.rs`).
- `keyboard_mouse` in `crates/core` and `crates/mac`: input rules, preferences and macOS event delivery.
- `mac_tools` in `crates/core` and `crates/mac`: [Finder switches and Touch ID for sudo](docs/features/mac-tools.md).
- `crates/core/src/text_items`: quicklink and snippet libraries, search, activation rules and shared placeholders.
- `crates/core/src/emoji`: the offline emoji and symbols catalog, picker rules, and storage.
- `capture`: command preferences, selection, editing and output in core, with native services in mac.
- `downloads_extras` in core and mac holds download queues, launcher extras (the calculator among them) and iPhone backup preferences.
- `ipc` in core, mac and ui, with `crates/app/src/push.rs`: [pushes from local tools](docs/features/push-ipc.md) over a Unix socket, `islandcast push`, and the Waiting page.
- `crates/ui`: the gpui views, one folder per feature.
- `crates/mac`: everything that touches macOS, through objc2.
- `crates/app`: the `islandcast` binary, which wires the three together.
- `crates/app/examples/shots.rs`: renders the launcher's states and the Settings pages offscreen, for looking at a visible change.
- `crates/core/src/url_cleaner`: [the URL cleaner](docs/features/url-cleaner.md), which strips tracking parameters for the Clean URL command.
- `ai_usage` in core, ui and app: [the island's Agents page](docs/features/ai-usage.md), with each AI account's quota read through its own CLI.
- `crates/core/src/clipboard` and `crates/mac/src/clipboard`: [clipboard history and file commands](docs/features/clipboard.md).
- `system_notices` in `core`, `mac` and `ui`: [low disk space and low battery notices](docs/features/system-notices.md) in the pill.
- `bluetooth` in core, mac, ui and app: [Bluetooth accessories](docs/features/bluetooth.md), the low-battery notice and headphone noise control.
- `system_monitor` in core, mac, ui and app: [the System page and the pill's warning](docs/features/system-monitor.md).
- `timer` in core, ui and mac, wired in `crates/app/src/timer.rs`: [the island's countdown timer](docs/features/timer.md).
- `alarm` in core, ui and mac, wired in `crates/app/src/alarm.rs`: [alarms on the island](docs/features/alarms.md).
- `scripts/idle-measure.py`: measures idle CPU, wake-ups and memory of a release build ([how](docs/features/island.md#measuring-idle-cost)).
- `docs/features`: one document per feature, with the rules that must not break.
- `crates/core/src/window_management` and `crates/mac/src/window_management`: [window placement and shortcuts](docs/features/window-management.md).
- `processes` in core, mac and ui: [Kill Process](docs/features/processes.md), the launcher command that ends a running process.
- `script_commands` in `crates/core`, `crates/mac`, `crates/ui` and `crates/app`: [Raycast-compatible script commands](docs/features/script-commands.md) read from `~/.config/islandcast/commands/`.
- `music` in core, mac and ui: [the Now Playing page and the closed island's playing line](docs/features/music-player.md).
- `day` in `crates/core`, `crates/ui` and `crates/mac`: [the Day page](docs/features/day.md) with the weather, market quotes and today's events, off by default.
- `docs/not-planned.md`: what this project has decided not to build.
- `.agents/skills`: guidance that coding agents load, with its sources and licences.
- `.github/workflows/ci.yml`: the checks.

## Develop

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

After a visible change, render the launcher's states and the Settings pages and look at them:

```sh
cargo run -p islandcast --example shots -- target/shots
```

`AGENTS.md` holds the rules for changes.

## Licence

AGPL-3.0-or-later. `NOTICE.md` lists the projects Islandcast ports code from.
