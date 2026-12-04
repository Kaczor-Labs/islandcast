# Settings

Choose "Islandcast Settings" or "About Islandcast" in the launcher, or press Command–comma while the launcher is open. The launcher returns to the pill and Settings opens as a regular window. Close it with the red button or Command–W.

Settings opens at 900 by 700 points and can grow from that size. The sidebar is 232 points wide and groups pages below a search field. The toolbar places Back and Forward beside the page title. The forms stay centred at wide window sizes. The sidebar has Tinycast's four sections in its order: General (General, Island, AI Usage), Launcher (Applications, System Actions, Script Commands, Quicklinks), Features (Clipboard, Clipboard & Files, Snippets, File Search, Window Management, Keyboard & Mouse, Display & Sound, Emoji & Symbols, Capture, Downloads, Transcription, Small Tools, Mac Tools) and Advanced (Backup, About).

Search: type in the field at the top of the sidebar, or press Command–F to put the caret there. The pages give way to a list of results, each a page, a section or a single setting, with the page and section under its name. Click a result, or walk the list with the Down and Up arrows from the field: the result's page opens, the setting scrolls to the middle and its name is lit for two seconds. Escape in the field clears the query and brings the pages back. Reopening Settings starts with an empty query.

Pages:

- **General**: the launcher shortcut, launch at login, pop-to-root delay, Escape behavior, animation, calculator number format, suggestions, search sensitivity, learned ranking and the [script commands](script-commands.md) folder.
- **Applications** and **System Actions**: a switch for the whole category, then every item with an alias field, a hot key recorder and a checkbox that hides it from the launcher. The filter narrows the list. Applications also has Search Scopes for adding or removing folders or individual application bundles and restoring defaults. Changes rescan only the application entries. Missing-location warnings refresh when Settings regains focus. A feature's own page lists that feature's commands the same way.
- **Backup**: export settings and local feature data, or validate and restore an Islandcast backup. See [Backup](backup.md).
- **Small Tools**: the Small Tools switch and its commands: Generate Password, Shorten Link, AirDrop Selected Files and [Clean URL](url-cleaner.md), then Calculator History, and the Island Timer switch with its commands. See [Timer](timer.md). Copied links are cleaned by Clean Copied Links on the Clipboard & Files page.
- **Island**: choose whether Islandcast makes its windows available to capture tools, the resting pill's display placement, size and opacity, the [System Monitor](system-monitor.md) and [Music Player](music-player.md) switches, the [low disk space and low battery notices](system-notices.md), the [low Bluetooth battery notice](bluetooth.md), the [Day page](day.md), and the Island Alarms and Play a sound switches ([Alarms](alarms.md)). See [Island](island.md#appearance).
- **AI Usage**: the accounts the island's Agents page shows. See [AI Usage](ai-usage.md).
- **About**: the application name, version and links to the source and to Tinycast.

Code: `crates/core/src/settings` (pages, groups, back and forward, the window's frame, and what the search finds: `search.rs` and `anchor.rs`), `crates/core/src/chord.rs` (what a recorder takes), `crates/ui/src/settings` (the window, General and About), `crates/ui/src/launcher/settings.rs` (the two item pages, which belong to the launcher), `crates/ui/src/form.rs` (the grouped form every page is built from), `crates/mac/src/shortcut.rs` (the hot key and the recorder's key monitor), `crates/app` (the Settings window, the wiring and what is stored).

The native Settings window is created on demand and released on close. It exposes 10 consolidated panes: General, Island, Applications, System Actions, Quicklinks, Clipboard (including Clean Copied Links), Snippets, Small Tools, Backup and About, styled as flat dark section cards with 1 px hairline borders, 8 pt spacing/radius, and monochrome white accents. Island includes System Monitor, Music Player, Day, Alarms and System Notices. Small Tools contains the Timer switch. Search uses the core catalog and shows entries that have a page or row in the native window. A result opens its page, scrolls to the matching row and highlights it. The launcher shortcut is unregistered during recording. A rejected chord keeps the previous shortcut. The other feature pages and per-item recorders remain part of the cutover.

## Invariants

- The rules are ports. Each file names its Tinycast source and what the port changed.
- A page holds no setting. General shows the values the app hands it and reports a `Change`; the app applies it, stores it and hands the new values back. The item pages change the launcher's own `Palette` and emit its `Effect::Save`. So every page is tested in a headless window and nothing is stored by a test.
- A new page is one variant of `Tab` in `crates/core/src/settings/tab.rs`, placed in the `Section` whose pages are of the same kind, and one `(Tab, AnyView)` the app hands to `Settings::new`. The page's view lives in its own feature's folder in `ui`; `ui/src/settings` holds only the window and the pages no feature owns.
- Every page is built from `crates/ui/src/form.rs`: `page`, `section`, `Row`, `switch`, `checkbox`, `field_well`. A new control goes there once, not into a page.
- A switch that is off leaves every control it governs on the page, dimmed and taking no click, as Tinycast's `settingsEnabled` does: `form::gated`. Only the switch itself stays live. Dependent switches use GPUI Kit’s disabled appearance at full opacity. Its "Show in launcher" switch, options, commands, lists and folders count as governed. A notice that reports the feature's state while it runs (a missing permission, a failure) shows only while the switch is on, and a control that exists only for one choice of a picker (Quick Press for Caps Lock) stays hidden for the others. `settings::switches_off` walks every feature switch.
- Only the launcher morphs out of the pill. Settings opens as an ordinary titled, resizable, minimizable window at the normal level. macOS remembers its frame.
- Interactive changes to the Settings window follow the end-to-end test rule in the [launcher](launcher.md) document.
- A sidebar item carries the accessibility identifier `settings.sidebar.<page>`, and a toggle that stores one top-level setting carries `settings.toggle.<key>`. The [launcher](launcher.md) document holds the identifier rule.
- Settings activates Islandcast while it has keyboard focus. The launcher retains its non-activating panel.
- Settings stays open when the user clicks another application, and Escape does not close it. Only the close button and Command–W do.
- While the recorder records, the launcher's hot key is unregistered, so the chord in force can be recorded again, and every key pressed in the window goes to the recorder. Bare Escape keeps the binding, bare Delete removes it, and a chord needs Command, Option or Control unless it is a function key. A click elsewhere, a change of page or the window losing the keyboard ends every recording on every page.
- Launch at login uses the signed application bundle's macOS login item. The row reads macOS's registration state and reports when registration failed. A bare Cargo executable has no login item. To package a debug build without launching it, run `sh crates/app/bundle-debug.sh target/debug/islandcast target/debug/Islandcast.app`. The script signs with Hardened Runtime and `crates/app/entitlements.plist`, which grants only Automation, microphone input and calendars. The native app signs with `native/Islandcast/Islandcast.entitlements`, which grants the same three. Set `ISLANDCAST_SIGN_IDENTITY` to sign with a certificate instead of ad hoc.
- Save only JSON files whose contents changed. When replacing damaged settings or ranking JSON, keep the original bytes next to the file with a `.corrupt` suffix. Keep an earlier copy if the file is damaged again.
- The recorded chord is kept in `settings.json` under Tinycast's key, `hotkey.togglePalette`. A missing key means the default chord; a stored empty one means the user removed it.
- The sidebar scrolls: the pages no longer fit the window's height. Opening a page brings its sidebar row into view once, so a later scroll by hand is left alone.
- A setting is searchable only once `ENTRIES` in `crates/core/src/settings/search.rs` lists it, under an `Anchor` whose title is the header its page draws. A row entry's title is the title the page gives `Row::new` (or `form::row_title`); a section entry lights the header. A page names nothing itself: `form` finds the header or title in the one mark the window shows. Add or rename a row and its entry in the same change.
- In Display & Sound, the dependent play-key resume switch contributes its terms to the Apple Music launch blocker's search result. That result opens the page and highlights the parent control.
- Search results are ranked as in Tinycast: every word of the query must match the title, a keyword or the breadcrumb; a title match outranks the others; a page outranks its own rows; equal scores keep the catalog's order.
- List only searchable rows Islandcast draws and point each moved row at its current page.
- The pulse is the one timer in the window: two seconds lit, then a 0.6 second fade. Any other navigation puts it out at once. The page scrolls to the lit name once and leaves later scrolling alone.
- The application list builds only the rows in view. Keep it that way: every row draws an icon.
- A command's row is the same on every page: its alias, its hot key recorder, then the checkbox that shows it in the launcher. The checkbox only hides the row from the launcher. The hot key stays registered and still runs the command. A hot key goes away when its category or its feature is switched off, never when one row is hidden.
- An application's hot key brings the application forward, opens it when it is not running, and hides it when it is already in front. It is kept by bundle identifier in `settings.json` under `hotkey.app`, so it is part of a backup. An application that is deleted loses its hot key at the next scan.
- A system action's hot key does what its launcher row does. An action that asks first brings the launcher up with the question. Settings search can find the added system actions by name and land on their rows.
- An application's recorder refuses a chord that is taken and says who holds it for a second and a half: the launcher, a window command or another application by name, any other command as "another shortcut". While it waits, the launcher's shortcut, the window commands and the applications' hot keys are unregistered so the chord in force can be pressed again.
- Changing Include Shift of the Hyper Key moves the launcher's and applications' Hyper hot keys to the new chord when it is available.
- An alias is stored on Return, on Tab (which goes on to the item below) and on a click anywhere else. Escape puts the stored one back. A blank alias removes it.
- The Settings window has no idle animation or timer. A hidden Settings window draws nothing. Closing it asks malloc to return the freed pages (`islandcast_mac::release_memory`).
- The capture setting applies the same AppKit sharing type to the pill, launcher and Settings windows. macOS and capture tools may ignore the legacy exclusion flag.
- After a visible change, render the pages offscreen and look at them: `cargo run -p islandcast --example shots -- <folder>`.

## Differences from Tinycast

- AppKit supplies the three traffic lights. GPUI draws the navigation capsule and title and retains the page entities when the window closes.
- The recorder has no callout. Its field's edge brightens while it waits, and a chord macOS refuses is explained under the row's title.
- The Globe key is not recorded as a modifier, and a key is named by the ANSI layout, not the current one.
- A category switched off shows no list.
- Switches, checkboxes, the picker and buttons are GPUI Kit's, in its dark theme, where Tinycast's are the system's. General has no Window mode row and no Compact Shortcuts section, which Tinycast 0.17.0 has; see [Not planned](../not-planned.md).
- General includes the Islandcast launcher and calculator preferences. Language selection, menu bar visibility, input-source switching, updates, the welcome guide and allowed deep links fall outside the current app scope.
- The search field is GPUI Kit's and always shown, where Tinycast's is the system's. The jump to a result is made in one frame, not animated. A breadcrumb too long for its row is cut at its end, not in its middle. The pill is the theme's primary colour, where Tinycast's is the system accent.
- Each feature registers its own hot keys, where Tinycast has one manager. So a recorder names the holder of a taken chord only for the launcher, the window commands and the applications, and the other features' recorders say only that macOS refused it.
- A hot key is a chord. Tinycast's double-tapped and single-modifier hot keys are not ported.
- iCloud sync is outside the release scope. Search Scopes uses a native file picker and shows the resulting applications list after the scan.
