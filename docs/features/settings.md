# Settings

Choose "Islandcast Settings" or "About Islandcast" in the launcher, pick Settings or About in the launcher's menu at the bottom left, or press Command–comma while the launcher is open. The launcher makes way and the pill grows into the Settings window. The red button at the top left or Command–W shrinks it back into the pill.

The window is a port of [Tinycast](https://github.com/abue-ammar/tinycast)'s Settings: 900 by 700 points, a sidebar with a search field over grouped pages with their icons, a toolbar with back, forward and the page's title, and pages built as grouped forms. One thing differs: Tinycast's is an ordinary window, and this one grows out of the island pill and shrinks back into it.

Search: type in the field at the top of the sidebar, or press Command–F to put the caret there. The pages give way to a list of results, each a page, a section or a single setting, with the page and section under its name. Click a result, or walk the list with the Down and Up arrows from the field: the result's page opens, the setting scrolls to the middle and its name is lit for two seconds. Escape in the field clears the query and brings the pages back. Reopening Settings starts with an empty query.

Pages:

- **General**: the launcher shortcut, launch at login, pop-to-root delay, Escape behavior, animation, calculator number format, search sensitivity and learned ranking.
- **Applications** and **System Actions**: a switch for the whole category, then every item with an alias field, a hot key recorder and a checkbox that hides it from the launcher. The field at the top narrows the list. A feature's own page lists that feature's commands the same way.
- **Backup**: export settings and local feature data, or validate and restore an Islandcast backup. See [Backup](backup.md).
- **Island**: choose whether Islandcast makes its windows available to capture tools. The island has a fixed appearance and position.
- **About**: the name, the version, and links to the source and to Tinycast.

Code: `crates/core/src/settings` (pages, groups, back and forward, the window's frame, and what the search finds: `search.rs` and `anchor.rs`), `crates/core/src/chord.rs` (what a recorder takes), `crates/ui/src/settings` (the window, General and About), `crates/ui/src/launcher/settings.rs` (the two item pages, which belong to the launcher), `crates/ui/src/form.rs` (the grouped form every page is built from), `crates/mac/src/shortcut.rs` (the hot key and the recorder's key monitor), `crates/app` (the panel, the wiring and what is stored).

## Invariants

- The rules are ports. Each file names its Tinycast source and what the port changed.
- A page holds no setting. General shows the values the app hands it and reports a `Change`; the app applies it, stores it and hands the new values back. The item pages change the launcher's own `Palette` and emit its `Effect::Save`. So every page is tested in a headless window and nothing is stored by a test.
- A new page is one variant of `Tab` in `crates/core/src/settings/tab.rs`, placed in a `Section`, and one `(Tab, AnyView)` the app hands to `Settings::new`. The page's view lives in its own feature's folder in `ui`; `ui/src/settings` holds only the window and the pages no feature owns.
- Every page is built from `crates/ui/src/form.rs`: `page`, `section`, `Row`, `switch`, `checkbox`, `field_well`. A new control goes there once, not into a page.
- One surface grows out of the pill at a time. Opening Settings puts the launcher away at once, and summoning the launcher puts Settings away at once; the one that was opened grows from the pill.
- The window is a non-activating panel, like the launcher's. Islandcast never becomes the active application. A click in the window gives it the keyboard back after the user has been elsewhere.
- Settings stays open when the user clicks another application, and Escape does not close it. Only the close button and Command–W do.
- While the recorder records, the launcher's hot key is unregistered, so the chord in force can be recorded again, and every key pressed in the window goes to the recorder. Bare Escape keeps the binding, bare Delete removes it, and a chord needs Command, Option or Control unless it is a function key. A click elsewhere or the window losing the keyboard ends the recording.
- Launch at login uses the signed application bundle's macOS login item. The row reads macOS's registration state and reports when registration failed. A bare Cargo executable has no login item. To package a debug build without launching it, run `sh crates/app/bundle-debug.sh target/debug/islandcast target/debug/Islandcast.app`.
- The recorded chord is kept in `settings.json` under Tinycast's key, `hotkey.togglePalette`. A missing key means the default chord; a stored empty one means the user removed it.
- The sidebar scrolls: the pages no longer fit the window's height. Opening a page brings its sidebar row into view once, so a later scroll by hand is left alone.
- A setting is searchable only once `ENTRIES` in `crates/core/src/settings/search.rs` lists it, under an `Anchor` whose title is the header its page draws. A row entry's title is the title the page gives `Row::new` (or `form::row_title`); a section entry lights the header. A page names nothing itself: `form` finds the header or title in the one mark the window shows. Add or rename a row and its entry in the same change.
- In Display & Sound, the dependent play-key resume switch contributes its terms to the Apple Music launch blocker's search result. That result opens the page and highlights the parent control.
- Search results are ranked as in Tinycast: every word of the query must match the title, a keyword or the breadcrumb; a title match outranks the others; a page outranks its own rows; equal scores keep the catalog's order.
- A row Tinycast's fork keeps from its user is not listed, and neither is a row Islandcast does not draw.
- The pulse is the one timer in the window: two seconds lit, then a 0.6 second fade. Any other navigation puts it out at once. The page scrolls to the lit name once and leaves later scrolling alone.
- The application list builds only the rows in view. Keep it that way: every row draws an icon.
- A command's row is the same on every page: its alias, its hot key recorder, then the checkbox that shows it in the launcher. The checkbox only hides the row from the launcher. The hot key stays registered and still runs the command. A hot key goes away when its category or its feature is switched off, never when one row is hidden.
- An application's hot key brings the application forward, opens it when it is not running, and hides it when it is already in front. It is kept by bundle identifier in `settings.json` under `hotkey.app`, so it is part of a backup. An application that is deleted loses its hot key at the next scan.
- A system action's hot key does what its launcher row does. An action that asks first brings the launcher up with the question. Settings search can find the added system actions by name and land on their rows.
- An application's recorder refuses a chord that is taken and says who holds it for a second and a half: the launcher, a window command or another application by name, any other command as "another shortcut". While it waits, the launcher's shortcut, the window commands and the applications' hot keys are unregistered so the chord in force can be pressed again.
- Changing Include Shift of the Hyper Key moves the launcher's and applications' Hyper hot keys to the new chord when it is available.
- An alias is stored on Return, on Tab (which goes on to the item below) and on a click anywhere else. Escape puts the stored one back. A blank alias removes it.
- Nothing else runs on a timer. Frames are drawn for the grow, the shrink and a search result's fade and then stop. A hidden Settings window draws nothing.
- The capture setting applies the same AppKit sharing type to the pill, launcher and Settings panels. macOS and capture tools may ignore the legacy exclusion flag.
- After a visible change, render the pages offscreen and look at them: `cargo run -p islandcast --example shots -- <folder>`.

## Differences from Tinycast

- The window has no title bar of its own, so its close button is drawn. The two buttons beside it are dimmed: a window that grows out of the pill is neither minimized nor zoomed.
- The recorder has no callout. Its field's edge brightens while it waits, and a chord macOS refuses is explained under the row's title.
- The Globe key is not recorded as a modifier, and a key is named by the ANSI layout, not the current one.
- A category switched off shows no list.
- Switches, checkboxes, the picker and buttons are GPUI Kit's, in its dark theme, where Tinycast's are the system's.
- The General page leaves out the source's hidden rows, update delivery, welcome guide and allowed deep links. Permissions and System Settings are hidden in the source.
- The search field is GPUI Kit's and always shown, where Tinycast's is the system's. The jump to a result is made in one frame, not animated. A breadcrumb too long for its row is cut at its end, not in its middle. The pill is the theme's primary colour, where Tinycast's is the system accent.
- Each feature registers its own hot keys, where Tinycast has one manager. So a recorder names the holder of a taken chord only for the launcher, the window commands and the applications, and the other features' recorders say only that macOS refused it.
- A hot key is a chord. Tinycast's double-tapped and single-modifier hot keys are not ported.
- Islandcast Settings, About Islandcast and Quit Islandcast have no row: the source's fork hides the page that lists them, and Quit never takes a hot key.
- iCloud and search scopes are outside this port.
