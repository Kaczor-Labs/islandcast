# Island

A small frosted pill at the top centre of the first external display. Its bottom edge sits on the menu bar's bottom edge. It stays there on every Space, has no Dock icon and never takes the keyboard. Click it and it grows into the [launcher](launcher.md); right-click it to quit. With no external display connected it is hidden.

## Appearance

The Island settings page stores `islandAppearance` in settings.json. Unknown or missing values fall back to the defaults, which match the original pill.

- **Display placement**: External displays only (default) shows the pill on the first external display and hides it without one. External, else built-in falls back to the primary display when no external display is connected. Primary display always uses the first display the system lists, built-in or external.
- **Resting pill size**: Compact 96 × 24 points (default), Standard 116 × 26, Wide 140 × 28.
- **Resting pill opacity**: the tint's alpha. Subtle 0.45, Balanced 0.60 (default), Solid 0.82.
- **Reset to Defaults** restores all three.

On a built-in display the pill hangs just below the menu bar, clear of the camera housing. Activity can widen the pill but never narrow it below the chosen size. A change moves the pill at once, from a task of its own.

The native shell uses the default placement and size from core and responds to AppKit display changes. Its resting pill uses system glass on macOS 26 and a solid surface on older systems. Display preferences, interaction and the other island roles still live in the legacy app until the native island port.

Code: `native/Islandcast/Island.swift` (native resting pill), `crates/core/src/island` (where the pill goes), `crates/ui/src/island` (the pill and the surface that grows out of it), the panels in `crates/mac`.

## Invariants

- Idle CPU is 0.0%. React to events (`islandcast_mac::on_displays_changed`); add no timers or polling. After a change that could wake the app, and after every GPUI Kit update, measure a release build left alone (see Measuring idle cost). Measure a release build of `main` the same way on the same Mac with the same displays, and put the CPU and idle wake-ups of both in the pull request.
- The app never becomes active and the resting pill never takes the keyboard. The non-activating [launcher panel](launcher.md) can become key while it is open and gives the keyboard back when dismissed.
- The blur is the system's (`NSVisualEffectView` behind the window). Use public AppKit API only, and nothing that needs a privacy permission, such as screen capture.
- A placement rule covers every display layout: none, one, several, built-in only. Test it in `crates/core/src/island`.
- Move the panel from a task of its own, never while gpui's app state is borrowed: gpui drops the scale update that a move to another display causes.
- A surface that opens from the island grows out of the pill and shrinks back into it: 0.18 s out, 0.12 s back, or at once when the system reduces motion or General’s Show animations switch is off. A shrink that is turned around keeps growing from where it was.
- The pill and the open surface are two panels. The open one is the surface's full size from the first frame, and only its outline moves, so its content never reflows while it grows. The pill hides while the surface shows and returns when the shrink ends.
- The open surface's blur follows the outline frame by frame (`Panel::set_outline`). Frames are requested only while the outline moves.
- The resting pill shows one thing at a time, in this order: a level being shown, a ringing alarm, an archive notice, a low disk or low battery notice, a low Bluetooth battery notice, a script command's card, Dictation's recording or transcribing state, the countdown, the push badge, a download, the playing track, the System Monitor's warning. A click goes to what the pill shows. The first of them that is wider than the chosen size widens the pill.
- The Island settings page controls AppKit window sharing for the pill and every panel. Supported capture tools honor the preference.
- The open surface's window shows nothing outside the outline. Open it with `island::open_clear_window` so the Kit root leaves the blur visible. `Panel::set_outline` clips the GPUI layer, including fills and dialog scrims, to the rounded outline on every frame.

Run `cargo run -p islandcast --example shots -- <folder> --island-pages` to render the island's pages (Agents, System, Music, Day, Timer, Alarms, Waiting) and the countdown, alarm and push badge pills from fixed fixtures.

## Measuring idle cost

Use this release measurement as the idle regression check for GPUI and its native successor. Review changes that schedule work against the event-driven rule above and record measured wake-ups when the change could affect idle behavior.

`scripts/idle-measure.py` launches a release build once per config, waits a minute, then reads the kernel's per-process counters once a second for three one-minute runs. It prints one JSON line per config: CPU (mean and the highest one-second value), idle wake-ups per minute (times the app woke the CPU from idle, `top`'s IDLEW, which is a running total and needs the difference), all wake-ups per minute, physical footprint, and the macOS version, model, chip and RAM. It needs Python 3 from the Command Line Tools, no privacy permission and no `sudo`.

```sh
DEVELOPER_DIR=/Library/Developer/CommandLineTools cargo build --release -p islandcast
scripts/idle-measure.py --binary target/release/islandcast --config history-off --config history-on
scripts/idle-measure.py --app tinycast --config history-on --config history-off   # the source app, for comparison
```

- Islandcast runs with `HOME` and `TMPDIR` in a fresh folder that is removed afterwards, so it never touches the real data, and with no launcher shortcut. Its pill still shows on an external display, and with History on it reads the clipboard into that folder.
- Stock Tinycast cannot be isolated: it runs on its real data, and its History switch is set with `defaults` and put back afterwards.
- Leave the Mac alone for the whole run (about four minutes per config). A result is `"valid": false` when input arrived after launch, another copy of the app was running, or the Mac's CPU was under 70% idle before or after a run (`top`'s whole-Mac figure; an untouched Mac reads about 80%, a build under 30%).
- Results from every Mac go into the comment that starts with `<!-- idle-measurements -->` on issue #87.
