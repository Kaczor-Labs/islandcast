# Islandcast

A Dynamic Island for macOS that grows into a launcher. The native shell uses SwiftUI and AppKit with rules from the Rust core. It shows a pill at the top centre of an external display.

Status: experimental. The native shell shows the pill, the launcher that grows out of it with the Waiting page, and the Settings window.

## Run

The native app runs on macOS 14 or newer. Building it requires Xcode with the macOS 26 SDK or newer and [rustup](https://rustup.rs). Build on the current Mac and launch the app through LaunchServices:

```sh
rustup target add "$(rustc -vV | sed -n 's/^host: //p')"
xcodebuild -project native/Islandcast.xcodeproj -scheme Islandcast \
  -destination "platform=macOS,arch=$(uname -m)" ONLY_ACTIVE_ARCH=YES \
  -derivedDataPath target/xcode build
open target/xcode/Build/Products/Debug/Islandcast.app
```

The pill sits at the top centre of the first external display, with its bottom edge on the menu bar's bottom edge. It has no Dock icon and does not take keyboard focus. With no external display connected the pill is hidden.

## Map

- `crates/core`: pure logic with no OS calls, one folder per feature (`island`: where the pill goes).
- `native`: the Xcode app and hostless Swift tests. The app links the Rust facade.
- `crates/facade`: [the versioned C interface](docs/features/core-facade.md) and its C and Swift consumers.
- `crates/core/src/launcher`: the launcher's rules, ported from Tinycast: search, ranking, sections, keys, menus and system actions.
- `crates/core/src/settings` and `native/Islandcast/Settings`: [the Settings window](docs/features/settings.md) and its pages.
- `keyboard_mouse` in `crates/core` and `crates/mac`: input rules, preferences and macOS event delivery.
- `mac_tools` in `crates/core` and `crates/mac`: [Finder switches and Touch ID for sudo](docs/features/mac-tools.md).
- `crates/core/src/text_items`: quicklink and snippet libraries, search, activation rules and shared placeholders.
- `crates/core/src/emoji`: the offline emoji and symbols catalog, picker rules, and storage.
- `capture`: command preferences, selection, editing and output in core, with native services in mac.
- `downloads_extras` in core and mac holds download queues, launcher extras (the calculator among them) and iPhone backup preferences.
- `ipc` in core and mac, with the native app's `PushBoard`: [pushes from local tools](docs/features/push-ipc.md) over a Unix socket, `islandcast push`, and the Waiting page.
- `crates/mac`: everything that touches macOS, through objc2.
- `crates/linux`: [the Linux platform](docs/features/linux-platform.md) for Hyprland: desktop entries, Hyprland IPC, the island socket and the `islandcast` command, Wayland tools and Omarchy state.
- `crates/linux-ui`: the GTK4 + `gtk4-layer-shell` Linux island (`islandcast-ui`, built with `--features gtk`): collapsed pill, 2x2 Overview, Launcher, Waiting page and offscreen 2x snapshot harness (`examples/shots.rs`).
- `design/gtk`: OBSIDIAN GTK4 stylesheet generator (`generate-gtk-css.py`) producing `obsidian-gtk.css` and `crates/linux-ui/src/style_tokens.rs`.
- `native/HotReload`: [dev-only hot reload](docs/hot-reload.md) of Swift edits in a separate Debug build; the standard app never uses it.
- `native/Tests/ViewSnapshot.swift`: renders the native pill, launcher and Settings offscreen as 2x PNG files, for looking at a visible change.
- `crates/core/src/url_cleaner`: [the URL cleaner](docs/features/url-cleaner.md), which strips tracking parameters for the Clean URL command.
- `ai_usage` in core and `native/Islandcast/AIUsage`: [the island's Agents page](docs/features/ai-usage.md), with each AI account's quota read through its own CLI.
- `crates/core/src/clipboard` and `crates/mac/src/clipboard`: [clipboard history and file commands](docs/features/clipboard.md).
- `system_notices` in `core`, `mac` and the native app: [low disk space and low battery notices](docs/features/system-notices.md) in the pill.
- `bluetooth` in core and mac: [Bluetooth accessories](docs/features/bluetooth.md), the low-battery notice and headphone noise control.
- `system_monitor` in core, mac and the native app: [the System page and the pill's warning](docs/features/system-monitor.md).
- `timer` in core, mac and the native app: [the island's countdown timer](docs/features/timer.md).
- `alarm` in core, mac and the native app: [alarms on the island](docs/features/alarms.md).
- `packaging/linux`: [the Linux session files](docs/features/linux-platform.md#packaging): the systemd user unit, the Hyprland Lua file and bindings, and the Omarchy setup script.
- `scripts/idle-measure.py`: measures idle CPU, wake-ups and memory of a release build, on macOS or with `--linux` ([how](docs/features/island.md#measuring-idle-cost)).
- `docs/features`: one document per feature, with the rules that must not break.
- `crates/core/src/window_management` and `crates/mac/src/window_management`: [window placement and shortcuts](docs/features/window-management.md).
- `processes` in core and mac: [Kill Process](docs/features/processes.md), the launcher command that ends a running process.
- `script_commands` in `crates/core`, `crates/mac` and the native launcher: [Raycast-compatible script commands](docs/features/script-commands.md) read from `~/.config/islandcast/commands/`.
- `music` in core, mac and the native app: [the Now Playing page and the closed island's playing line](docs/features/music-player.md).
- `day` in `crates/core`, `crates/mac` and the native app: [the Day page](docs/features/day.md) with the weather, market quotes and today's events, off by default.
- `docs/not-planned.md`: what this project has decided not to build.
- `.agents/skills`: guidance that coding agents load, with its sources and licences.
- `.github/workflows/ci.yml`: the checks.

## Develop

macOS CI runs the `islandcast-facade` suite, the `islandcast-mac` library and `romanization` tests, and the `islandcast-mac-backup` library tests. The `panel_keyboard` test in the local workspace suite needs an AppKit window session.

```sh
python3 -B scripts/test-release-qualify.py
cargo fmt --all --check
python3 -B -m unittest scripts/test-ci-runner.py
python3 -B -m unittest scripts/test-paired-bench.py
python3 -B -m unittest scripts/test-repo-guards.py
python3 -B -m unittest scripts/test-hot-reload.py
python3 -B -m unittest scripts/test-require-skills.py
python3 -B packaging/linux/test-packaging.py
python3 -B scripts/repo-guards.py
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 -B -m unittest design/gtk/test-generate-gtk-css.py
python3 -B design/gtk/generate-gtk-css.py --check
# On Linux with GTK4 and gtk4-layer-shell headers installed:
cargo clippy -p islandcast-linux-ui --features gtk --all-targets --locked -- -D warnings
bash crates/linux-ui/tests/with-weston.sh cargo test -p islandcast-linux-ui --features gtk --locked
cargo build --release --locked -p islandcast-linux-ui --features gtk
bash crates/linux-ui/tests/check-linkage.sh target/release/islandcast-ui
python3 native/Islandcast/Design/check-tokens.py
python3 -B -m unittest native/Islandcast/Design/test-check-tokens.py
xcodebuild -project native/Islandcast.xcodeproj -scheme Islandcast \
  -destination "platform=macOS,arch=$(uname -m)" ONLY_ACTIVE_ARCH=YES \
  -derivedDataPath target/xcode build
python3 native/check-bundle.py target/xcode/Build/Products/Debug/Islandcast.app
bash native/check-linkage.sh target/xcode/Build/Products/Debug/Islandcast.app \
  target/xcode/Build/Intermediates.noindex/Islandcast.build/Debug/Islandcast.build/Islandcast
xcodebuild -project native/Islandcast.xcodeproj -scheme Islandcast \
  -destination "platform=macOS,arch=$(uname -m)" ONLY_ACTIVE_ARCH=YES \
  -derivedDataPath target/xcode-tests test
```

To reload SwiftUI edits in a running dev build, see [hot reload](docs/hot-reload.md).

Run the opt-in [release latency check](docs/features/launcher.md#core-latency) alone on a quiet machine.

```sh
cargo test --release -p islandcast-core --test adversarial_invariants --locked \
  -- --ignored --exact search_and_calculator_stay_within_latency_budget --nocapture
```

To compare a release build before and after a change, run the two commands in alternating pairs.
`--help` explains the report and its sign test.

```sh
python3 scripts/paired-bench.py --pairs 20 --before "$OLD_COMMAND" --after "$NEW_COMMAND"
```

The Linux source guard scans tracked files for local paths and looks for known wake APIs
in production code. Review changes to `scripts/repo-guards.allow` for when the call can wake
an idle app. Each entry covers one matching call site. Remove its entry when you remove the call.

For signed archives and the G1–G9 report, see [release qualification](docs/cutover/qualification.md).

After a visible change to the native app, render the pill, the launcher and Settings offscreen at 2x and look at the PNG files in `$captures`, a folder outside the checkout:

```sh
captures=$(mktemp -d)
TEST_RUNNER_ISLANDCAST_SNAPSHOTS="$captures" xcodebuild -project native/Islandcast.xcodeproj -scheme Islandcast \
  -destination "platform=macOS,arch=$(uname -m)" ONLY_ACTIVE_ARCH=YES \
  -derivedDataPath target/xcode-tests test -only-testing:IslandcastTests/ViewSnapshotTests
```

`AGENTS.md` holds the rules for changes.

## Licence

AGPL-3.0-or-later. `NOTICE.md` lists the projects Islandcast ports code from.
