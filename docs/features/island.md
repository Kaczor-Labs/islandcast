# Island

A small frosted pill at the top centre of the first external display. Its bottom edge sits on the menu bar's bottom edge. It stays there on every Space, has no Dock icon and never takes the keyboard. The bare pill lets clicks through to what lies below it; the [launcher](launcher.md) opens from its shortcut. While the pill shows an activity, a click goes to that activity and a right-click offers to quit. With no external display connected it is hidden.

## Appearance

The Island settings page stores `islandAppearance` in settings.json. Unknown or missing values fall back to the defaults, which match the original pill.

- **Display placement**: External displays only (default) shows the pill on the first external display and hides it without one. External, else built-in falls back to the primary display when no external display is connected. Primary display always uses the first display the system lists, built-in or external.
- **Resting pill size**: Compact 96 × 24 points (default), Standard 116 × 26, Wide 140 × 28.
- **Resting pill opacity**: the tint's alpha. Subtle 0.45, Balanced 0.60 (default), Solid 0.82.
- **Reset to Defaults** restores all three.

On Linux the default display placement is Primary display (`Appearance::linux_default`), so a laptop alone shows the pill at first start. Linux writes all three fields, so the placement never reads back as the macOS default. Linux does not apply resting pill opacity: the glass pill uses the finish's `glass-bar` tint as exported so contrast meets 4.5:1 over bright backdrops, and the solid fallback uses `glass-bar-solid` and `glass-pane-solid`.

On a built-in display the pill hangs just below the menu bar, clear of the camera housing. Activity can widen the pill but never narrow it below the chosen size. A change moves the pill at once, from a task of its own.

The native shell uses the display placement and size from core and responds to AppKit display changes. One nonactivating panel provides the resting pill and the launcher. Settings can become key in its own titled window. The pill uses native glass on macOS 26 and newer. It uses a solid surface on older systems and when Reduce Transparency or Increase Contrast is on.

Code: `native/Islandcast/Island` (native panel and event handlers), `crates/linux-ui/src/island` (GTK4 + `gtk4-layer-shell` envelope, input region, focus grab, spring morph and glass/solid surface selection), `crates/core/src/island` (placement, activity priority, the `Esc` stack in `nav.rs` and the morph curve in `spring.rs`).

`Nav` is the open panel's `Esc` stack for every host. One `Esc` closes an open action menu, else clears the Launcher's search, else folds its list into the bar, else returns a full page to the Overview or Launcher that opened it, else closes the panel. A page opened straight from the pill or a command closes on `Esc`. Returning to the Launcher brings back the search that opened the page. Jumping between pages keeps the first origin. Opening the Overview or the Launcher starts it at rest.

`spring::Morph` is the grow and shrink curve: OBSIDIAN's spring (response 0.44, damping fraction 0.86) up to its first peak, divided by that peak and stretched over 0.18 s or 0.12 s. It starts at 0, ends at exactly 1 and never goes back or past 1.

## Invariants

- Idle CPU is 0.0%. React to events (`islandcast_mac::on_displays_changed`); add no timers or polling. After a change that could wake the app, measure a release build of the native app left alone (see Measuring idle cost). Measure a release build of `main` the same way on the same Mac with the same displays, and put the CPU and idle wake-ups of both in the pull request.
- The resting pill never takes the keyboard or activates the app. The non-activating [launcher panel](launcher.md) can become key while it is open and gives the keyboard back when dismissed.
- The blur is the system's (`NSVisualEffectView` behind the window). Use public AppKit API only, and nothing that needs a privacy permission, such as screen capture.
- A placement rule covers every display layout: none, one, several, built-in only. Test it in `crates/core/src/island`.
- A surface that opens from the island grows out of the pill and shrinks back into it: 0.18 s out, 0.12 s back, or at once when the system reduces motion or General’s Show animations switch is off. A shrink that is turned around keeps growing from where it was.
- The native panel grows around the launcher content, which keeps its layout while the outline moves. The resting pill returns when the shrink ends.
- The surface follows the outline frame by frame. The native panel requests display-link frames only while it moves.
- The resting pill shows one thing at a time, in this order: a level being shown, a ringing alarm, an archive notice, a low disk or low battery notice, a low Bluetooth battery notice, a script command's card, Dictation's recording or transcribing state, the countdown, the push badge, a download, the playing track, the System Monitor's warning. A click goes to what the pill shows. The visible activity widens the pill when its label needs more space. The native panel shows live alarm, system notice, script card, countdown, push, music and System Monitor activities. It tells the timer when the countdown becomes visible or covered, and stops page work when closing starts.
- Interactive changes to the pill and its panel follow the end-to-end test rule in the [launcher](launcher.md) document.
- The resting pill's button carries the accessibility identifier `island.pill`. The [launcher](launcher.md) document holds the identifier rule.
- The Island settings page controls AppKit window sharing for the pill and every panel. Supported capture tools honor the preference.
- The open surface's window shows nothing outside the outline.

Run `ViewSnapshotTests` with `TEST_RUNNER_ISLANDCAST_SNAPSHOTS=<folder>`, as the [README](../../README.md#develop) shows, to render the pill and its surfaces offscreen.

## Measuring idle cost

Use this release measurement of the native app as the idle regression check. Review changes that schedule work against the event-driven rule above and record measured wake-ups when the change could affect idle behavior.

`scripts/idle-measure.py` launches a release build once per config, waits a minute, then reads the kernel's per-process counters once a second for three one-minute runs. It prints one JSON line per config: CPU (mean and the highest one-second value), idle wake-ups per minute (times the app woke the CPU from idle, `top`'s IDLEW, which is a running total and needs the difference), all wake-ups per minute, physical footprint, and the macOS version, model, chip and RAM. It needs Python 3, no privacy permission and no `sudo`.

```sh
xcodebuild -project native/Islandcast.xcodeproj -scheme Islandcast -configuration Release \
  -destination "platform=macOS,arch=$(uname -m)" ONLY_ACTIVE_ARCH=YES -derivedDataPath target/xcode build
scripts/idle-measure.py --binary target/xcode/Build/Products/Release/Islandcast.app/Contents/MacOS/Islandcast \
  --config history-off --config history-on
scripts/idle-measure.py --app tinycast --config history-on --config history-off   # the source app, for comparison
```

- Islandcast runs with `HOME` and `TMPDIR` in a fresh folder that is removed afterwards, so it never touches the real data, and with no launcher shortcut. Its pill still shows on an external display, and with History on it reads the clipboard into that folder.
- Stock Tinycast cannot be isolated: it runs on its real data, and its History switch is set with `defaults` and put back afterwards.
- Leave the Mac alone for the whole run (about four minutes per config). A result is `"valid": false` when input arrived after launch, another copy of the app was running, or the Mac's CPU was under 70% idle before or after a run (`top`'s whole-Mac figure; an untouched Mac reads about 80%, a build under 30%).
- Results from every Mac go into the comment that starts with `<!-- idle-measurements -->` on issue #87.

On Linux, `--linux` measures the GTK island (`--binary` defaults to `/usr/lib/islandcast/islandcast-ui`) through `/proc`, with no permission and no `sudo`:

```sh
scripts/idle-measure.py --linux --binary target/release/islandcast-ui --enforce-budgets
```

- One bare config, with `HOME`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME`, `XDG_CACHE_HOME` and `XDG_RUNTIME_DIR` in a fresh folder. The session's Wayland display stays reachable.
- CPU is `utime + stime` from `/proc/<pid>/stat`, in clock ticks (`SC_CLK_TCK`, usually 100 Hz, so 10 ms is the smallest step). Wake-ups are voluntary plus nonvoluntary context switches summed over `/proc/<pid>/task/*/status`. A thread that exits takes its count with it. Memory is the highest `Rss` and `Pss` from `/proc/<pid>/smaps_rollup`, in MB of 2^20 bytes.
- `--enforce-budgets` checks every run: G-idle-cpu (mean and highest second at most 0.0%), G-wake (at most 0 context switches a minute) and G-rss (highest `Rss` under 100 MB). The limit flags loosen them.
- Linux has no idle wake-up counter and no portable input reading under Wayland, so `input_checked` is false. The machine's idle share comes from `/proc/stat`.

## Native host

The native panel gives the captured local responder or foreground app a chance to take the paste key before scheduling delivery. The text host can collapse the launcher immediately for a paste and still refuses to dispatch if focus or the clipboard changes.
