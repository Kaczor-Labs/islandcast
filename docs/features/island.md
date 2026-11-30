# Island

A small frosted pill at the top centre of the first external display. Its bottom edge sits on the menu bar's bottom edge. It stays there on every Space, has no Dock icon and never takes the keyboard. Right-click it to quit. With no external display connected it is hidden.

Code: `crates/core/src/island` (where the pill goes), `crates/ui/src/island` (the pill view), the panel in `crates/mac`.

## Invariants

- Idle CPU is 0.0%. React to events (`islandcast_mac::on_displays_changed`); add no timers or polling. After a change that could wake the app, and after every GPUI Kit update, measure a release build left alone for a minute: `top -l 61 -s 1 -pid <pid> -stats cpu,idlew`. Measure a release build of `main` the same way on the same Mac with the same displays, and put the CPU and idle wake-ups of both in the pull request.
- The app never becomes active and its panel never takes the keyboard on a click. Keep the window a non-activating panel that becomes key only when it needs typing.
- The blur is the system's (`NSVisualEffectView` behind the window). Use public AppKit API only, and nothing that needs a privacy permission, such as screen capture.
- A placement rule covers every display layout: none, one, several, built-in only. Test it in `crates/core/src/island`.
- Move the panel from a task of its own, never while gpui's app state is borrowed: gpui drops the scale update that a move to another display causes.

## Gallery

- The gallery's idle state uses the existing 96×24 pill. Live activity and the launcher share a single centered outline with a visible inset from the top of the display.
- Launcher motion changes size and corner radius together, can reverse from the current frame and follows the kit's reduced-motion preference.
- Gallery activities use fixed data. Their keyboard focus and transfer completion are local to the development binary.
