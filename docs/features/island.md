# Island

A small frosted pill at the top centre of the first external display. Its bottom edge sits on the menu bar's bottom edge. It stays there on every Space, has no Dock icon and never takes the keyboard. Click it and it grows into the [launcher](launcher.md); right-click it to quit. With no external display connected it is hidden.

Code: `crates/core/src/island` (where the pill goes), `crates/ui/src/island` (the pill and the surface that grows out of it), the panels in `crates/mac`.

## Invariants

- Idle CPU is 0.0%. React to events (`islandcast_mac::on_displays_changed`); add no timers or polling. After a change that could wake the app, and after every GPUI Kit update, measure a release build left alone for a minute: `top -l 61 -s 1 -pid <pid> -stats cpu,idlew`. Measure a release build of `main` the same way on the same Mac with the same displays, and put the CPU and idle wake-ups of both in the pull request.
- The app never becomes active and the resting pill never takes the keyboard. The non-activating [launcher panel](launcher.md) can become key while it is open and gives the keyboard back when dismissed.
- The blur is the system's (`NSVisualEffectView` behind the window). Use public AppKit API only, and nothing that needs a privacy permission, such as screen capture.
- A placement rule covers every display layout: none, one, several, built-in only. Test it in `crates/core/src/island`.
- Move the panel from a task of its own, never while gpui's app state is borrowed: gpui drops the scale update that a move to another display causes.
- A surface that opens from the island grows out of the pill and shrinks back into it: 0.18 s out, 0.12 s back, or at once when the system reduces motion or General’s Show animations switch is off. A shrink that is turned around keeps growing from where it was.
- The pill and the open surface are two panels. The open one is the surface's full size from the first frame, and only its outline moves, so its content never reflows while it grows. The pill hides while the surface shows and returns when the shrink ends.
- The open surface's blur follows the outline frame by frame (`Panel::set_outline`). Frames are requested only while the outline moves.
- The Island settings page controls AppKit window sharing for the pill and every panel. Supported capture tools honor the preference.
- The open surface's window shows nothing outside the outline. Open it with `island::open_clear_window`: the Kit root otherwise fills the whole window with the theme background, which also hides the blur. gpui cuts a surface's children off at a rectangle, not at its rounded corners, so a fill that reaches the surface's corners rounds them itself.
