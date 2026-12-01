# Window Management

The backend places the last-used window using an ordinary global shortcut, a modifier tap or a deeplink. The active catalogue contains Left Half, Right Half, the five thirds commands, Maximize, Center, Center Half and Center Two Thirds. The custom size library starts empty.

## Invariants

- The feature starts disabled with zero gap. Disabling it gates invocation and removes the active registration list while keeping authored sizes and bindings. Settings can list and search rows while disabled.
- A saved size has a stable UUID, a trimmed, case-insensitively unique name, integer point or percent dimensions, one of nine anchors and bounded offsets. Library order is case-insensitive name, then UUID. Deleting a size also removes its shortcut. The returned action ID identifies references for the shared launcher to remove.
- Each action has at most one shortcut. A conflict keeps its existing binding. Ordinary chords store a physical key code, require Command, Option, Control, Globe/Fn or a function key, and register through Carbon. Modifier-only shortcuts distinguish the sides of each key and use a listen-only session tap. A stored binding and a system registration have independent lifetimes.
- Outside links require authorization before any target lookup or Accessibility request. The shared link handler owns the consent prompt and remembered authorization. The runner resolves the ID and checks the enable flag again when the handler returns. One-off sizes validate their bounds and run without changing the library.
- Capture the key window and frontmost app before showing an overlay. A visible, movable, main-capable app window or its immediate parent takes priority. For a live external app, choose the first eligible window from its focused window, main window and ordered window list. Eligibility requires the window role and readable position and size. Explicitly minimized windows are skipped.
- Window placement uses global points with Y down. All AppKit display rectangles flip through the same primary-display height. Full-frame overlap chooses the host, with input order breaking ties and containment of the window center as the zero-overlap fallback. The host's system-visible rectangle defines the usable area.
- An outer tile edge takes the full gap and an interior edge takes half. The gap is capped at ten percent of the shorter visible dimension. Relative tiles run top-to-bottom on portrait displays. Left Half and Right Half keep their literal directions. Round tile edges independently to the nearest point and tile the same slot on repeated presses. Maximize uses the gap-inset canvas, including fractional coordinates.
- Custom percentages use the gap-inset work area. Apply the offset before clamping. Read-only position leaves the window alone. A fixed-size window keeps its size and moves to the slot's anchor. An oversized window pins to the leading edge of each affected axis.
- AppKit writes the local frame directly. Accessibility writes size, position, then size, with a size rollback attempt when position fails. A position correction and an anchor correction are each bounded to one write. AX uses the requested frame when the first resize readback fails, the original frame for a fixed-size move without readback, and the last read frame when a correction cannot be read back. Enhanced Accessibility mode is restored after resizing, and stays intact while VoiceOver is active.
- External placement requests Accessibility at invocation. Same-process placement uses AppKit and ordinary chords use Carbon. No app is launched to obtain a target. Feature settings and focus capture are free of permission prompts.
- A valid placement on a fullscreen window requests exit and waits for it to settle before rereading displays and geometry. An ambiguous AX write has a bounded confirmation phase. A newer placement on the same window supersedes its continuation. The caller schedules only the wakeups returned for a running command.
- Authored preferences, sizes and bindings live in one bundled SQLite database in the supplied directory. The store and dispatcher build behind the shared `storage` feature, while the platform adapter builds without SQLite. The backup carries those values, cleans imported records and treats an older missing offset as zero. Window geometry and pending actions live only in memory.

## Boundaries

The backend exposes the active catalogue, Settings data and window actions. Launcher visibility and aliases, cycling, presets, layouts, Rooms, Space switching, display moves and the other inactive built-ins are outside this implementation. The app supplies focus restoration, shortcut registration lifecycle, the Settings recorder, link consent and continuation scheduling.

## App integration

- When enabled, Window Management publishes its built-ins and custom sizes as one launcher category. The category switch and per-row visibility leave shortcuts active. Aliases, visibility, favorites and ranking use the stable action ID. Deleting a custom size removes those references.
- The Settings page offers the gap, the custom size editor and a recorder for each action. Editing a binding pauses the active registrations. Escape cancels, Delete clears the binding, and a conflicting binding leaves the previous one in place.
- The launcher snapshots the previous focus before showing either panel. Running a placement from the launcher closes the panel and restores that focus. A global shortcut with no panel showing resolves the current window.
