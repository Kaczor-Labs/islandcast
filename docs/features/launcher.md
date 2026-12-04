# Launcher

Click the pill or press Control–Option–Command–Shift–Space and the pill grows into the launcher. Type to expand the bar and search applications, commands and enabled items, or to calculate. Down on the empty bar opens the full list. Up and Down select from the full list. Control–N, Control–P, Control–F and Control–B act as Down, Up, Right and Left. Return runs the selection, Command–K lists its actions, Command–1 to Command–0 open favourites and Command–W closes the launcher from any screen. Escape first clears or closes an action menu, then clears the search, then folds the list back into the bar, then closes the launcher. The General page sets how long an ordinary close preserves the search.

The launcher is based on Tinycast, with a window that grows out of the island pill and shrinks back into it. [Tinycast source](https://github.com/abue-ammar/tinycast)

Code: `crates/core/src/launcher` (the rules), `crates/core/src/fuzzy.rs` (the matcher every search shares), `crates/ui/src/launcher` (the view), `crates/ui/src/island` (the grow and shrink), `crates/ui/src/theme.rs` (Tinycast's sizes and colours), `crates/mac/src/applications.rs`, `symbols.rs`, `system_actions.rs` and `shortcut.rs` (macOS), `crates/app` (wiring and stored settings).

The native launcher uses the core palette for rows, keys and effects. The IME owns marked text and its keys while a composition is active. Search and action-menu filtering keep the last committed query during composition. Committing inserts or replaces the marked range and publishes the resulting query once. A key that commits an IME candidate never activates a launcher result. Dismissing the panel discards pending composition.

The native launcher routes text and island page commands through the core palette. Text features handle their own commands. Other commands in the same route go to the island pages with the current query, including countdown and alarm commands. Back and Escape leave a page and return to the search that opened it.

## Invariants

- The rules are ports. Each file names its Tinycast source and what the port changed. Change a rule by porting the source's change, and keep the source's tests passing.
- `core` never performs anything. `Palette` answers a key or a click with `Effect`s and the app performs them, so every rule is tested without a screen and without touching the Mac.
- No test runs a system action, opens an application or quits one. Tests read the `Effect` instead. `islandcast_mac::run_system_action` is called only by the app.
- Restart, Shut Down, Log Out, Empty Trash and Quit All Applications ask first, by the source's rules. A failure is shown in the launcher with the reason, and with a button to the System Settings page when a permission is missing.
- The launcher asks for no permission itself. Restart, Shut Down, Log Out, Toggle System Appearance and Empty Trash send Apple events, so macOS may ask for Automation. Toggle Bluetooth uses IOBluetooth and reports a missing controller or an unconfirmed state with a link to Bluetooth privacy settings. Dismiss Notifications needs Accessibility and reports that it is missing.
- Sleep calls `pmset sleepnow`. Show Desktop launches Mission Control through NSWorkspace with argument `1`. Show Screen Saver launches ScreenSaverEngine through NSWorkspace.
- Hide All Apps Except Frontmost preserves the app that was frontmost when the launcher opened, or the one frontmost at a direct hotkey press. It hides other regular applications and brings the preserved app forward. Unhide All Hidden Apps unhides every hidden running application.
- Toggle Hidden Files and Toggle Stage Manager write their Boolean defaults and check the new value. Toggle Hidden Files also relaunches Finder. Toggle Microphone Mute changes the input device's software mute and waits for CoreAudio to report the new value. A repeat press during that wait is ignored.
- Actions with a message show it on the island for 2.4 seconds. A checkmark marks a change and an info icon marks an action with nothing to do.
- A fresh or reset launcher opens as the compact bar, which has no shortcut slots. Reopening before the Pop to Root Search delay passes keeps a non-empty query in the expanded launcher. Suggestions is on by default and persisted. A `settings.json` that still holds `compactMode` or `compactBarCommands` loads without error, the keys change nothing and the next save drops them. The blank compact root is 750 by 56 points. The expanded launcher and its subviews are 750 by 475 points. Both stay centred on the pill and keep their top edge fixed while resizing.
- Confine the scrolling results to the space between the header and footer. Action menus keep the search field fixed under their scrollable rows. The panel takes the keyboard without activating Islandcast and hands it back when it closes.
- When the shortcut opens the launcher, the search field is in the panel's window and has keyboard focus. SwiftUI can build more than one host for the field and free one later, so the one search editor moves to a host that is still mounted, one in the window first. A new host outside the window never takes it from one inside, and the editor keeps no host alive.
- A change to how a person opens, types into, moves through or closes the launcher, an island page or Settings needs a passing end-to-end test in `native/Tests/InteractionTests.swift`. These tests mount the real panel and Settings window on temporary storage through `LiveIsland` and drive them with real key and mouse events. Only actions that leave the app are recorded stubs, and a test waits on state, never on time.
- Five native controls carry a stable accessibility identifier for VoiceOver and UI automation: the pill `island.pill`, the search field `launcher.search`, a launcher row `launcher.row.<item>` with the row's item id (`launcher.row.command:settings`), a Settings sidebar item `settings.sidebar.<page>` with the `SettingsPage` case name (`settings.sidebar.island`), and a Settings toggle that stores one top-level setting `settings.toggle.<key>` with its `settings.json` key (`settings.toggle.animationsEnabled`). An identifier is never built from display text or a list position, and a row without an item id gets none. Every identifier comes from `native/Islandcast/AccessibilityID.swift`, which the app and the tests both compile. An end-to-end test finds each pattern in the window's accessibility tree and drives it there. An identifier changes no label, layout or look.
- The shortcut is registered with `RegisterEventHotKey`, which needs no permission. It is recorded on the General page of [Settings](settings.md) and stored with the other settings.
- The launcher's own commands include Islandcast Settings, About Islandcast, Quit Islandcast and [Kill Process](processes.md). Choosing one emits `Effect::RunCommand` and the app carries it out. Command–comma opens Settings. The launcher omits the footer's app menu.
- Nothing runs on a timer, except that holding Command alone while the launcher is open starts one 0.4 s reveal of the favourites' digits. Frames are drawn for the 0.18 s grow and the 0.12 s shrink and then stop. The search field's caret is steady. Applications are scanned again after each hide, off the main thread. A newer close supersedes a scan already in flight. Running applications come from the workspace's launch and quit notifications; a hidden launcher ignores them and reads the list when it is next shown.
- When the launcher finishes hiding, it drops its page, gives back every decoded picture (`Images::clear`, `FileIcons::clear`) and then asks malloc to return the freed pages (`islandcast_mac::release_memory`). Draw a picture as an `Arc<RenderImage>` from `crates/ui/src/images.rs` (`decode_png`, given back with `release`), never as an `Arc<Image>` in `img`: gpui's asset cache never lets go of one.
- When enabled, [File Search](file-search.md) supplies a fallback row. It can also include file hits and favourites in the expanded results.
- The application scan uses the Search Scopes configured on the Applications page in Settings. Scopes can be folders or individual app bundles. The pill and the saved shortcut are set up before the first scan runs in the background. Changing the scopes starts a new scan and supersedes any pending result. A saved empty list leaves no locations to scan.
- Rows are told apart by bundle path. Two installed bundles with the same name are both listed, each with its version and folder. Ranking uses the bundle identifier when available, so apps with the same name and different identifiers learn independently.
- Application icons come from `NSWorkspace`, so they follow the system's icon style, tinted and clear styles included.
- Symbol tiles follow the same style, read from the global defaults System Settings writes when the app starts: colourful tiles under the default style, dark tiles with coloured glyphs under dark, grey tiles under clear, the tint colour under tinted. Their glyphs are drawn in the light appearance, which keeps `.inverse` symbols filled.
- A tile in a list row is the size of an app icon's body there, 824/1024 of the row's icon frame; a Settings page icon and a feature switch fill their frame. Settings tabs and the launcher's commands use the symbol and tint Tinycast v0.17.0 gives them, held by a test in `crates/core/src/tint.rs`.
- A row spells the hot key of its entry after the alias, and an entry with a hot key is never suggested. Show suggestions defaults to on and honors the value saved in General. An application's hot key lives in the palette (`app_hotkeys`). Every other feature keeps its own and reports the key caps with `Palette::replace_hotkey_caps` whenever they change; a window command's ride on its entry.
- Favourites, hidden entries, aliases, the applications' hot keys, the launcher settings and the shortcut are kept in `settings.json`, and what ranking learned in `launcher-ranking.json`, both in `~/Library/Application Support/Islandcast`. Each save replaces its JSON file atomically. The keys are Tinycast's.
- The calculator reads and writes numbers in the Mac’s Language & Region format by default. Choose English in General to use a decimal dot and comma grouping.
- After a visible change, render the pill, the launcher and Settings offscreen and look at them: run `ViewSnapshotTests` with `TEST_RUNNER_ISLANDCAST_SNAPSHOTS=<folder>`, as the [README](../../README.md#develop) shows. `ViewSnapshot` in `native/Tests/ViewSnapshot.swift` renders each surface's real root view at 2x, dark, on the fixed data of `LiveIsland` and without animation, and the same input gives byte-identical PNG files on one Mac. The folder lies outside the checkout. A capture shows the solid surface, so glass is judged in the running app.

## Core latency

The [opt-in release check](../../README.md#develop) warms each fixed query once and times
1,000 individual calls per workload. The 990th sorted wall-clock sample is the p99.
Setup and warm-up are outside the timed interval. The calculator uses a fixed date
and exchange rates.

The calculator and search over 500 pre-indexed entries each have a 1 ms budget.
The dense 2,000-entry stress workload has a 4 ms budget. During review, three
isolated runs on a loaded Linux host took 4.89 to 20.02 ms at p99 for 500 entries.
Scheduler delays make wall-clock p99 unsuitable for the shared CI gate.

## Differences from Tinycast

- A menu and a confirmation are drawn inside the launcher's window. Tinycast gives each a window of its own.
- The panel's blur is `NSVisualEffectView`. The bar's buttons, key caps and menus are tinted fills where Tinycast uses glass.
- The caret in the search field does not blink, so an open launcher does no periodic work.
- There is no Window mode and there are no Compact Shortcuts, which Tinycast 0.17.0 has: a fresh or reset launcher opens as the compact bar, and the bar holds only the search field. See [Not planned](../not-planned.md).
- Calculator History shows recorded expressions and answers. It uses the existing history records, which have no timestamps.
- Root search answers with the calculator, including units, currency, dates and worded phrases; its invariants are in [Downloads and extras](downloads-extras.md). The app uninstaller remains outside the launcher.

## Native host

The native launcher sends accepted calculator results to the core history store and shows them in Calculator History. Chaining updates the query without copying. Reset Ranking clears learned entries through core and persists the resulting ranking file. Native clipboard, emoji and text item views share the launcher editor and keep the original paste target while they are open.

- Clipboard History, File History, Quicklinks and Snippets show a list beside a detail pane with the selected item's full text, its kind (OCR Text for an image) and Copy and Paste or Open. Emoji & Symbols is a six-column grid: Left and Right move one glyph, Up and Down one row. Calculator History aligns digits.
- The four inline forms (arguments, quicklink, snippet, password) sit in one framed card with Cancel on Escape and Save or Continue on Return.
- Selection is a white fill with a hairline outline. The launcher and Settings never use the system accent colour; colour marks only status icons and destructive buttons.
- Capture commands appear as launcher rows while Capture is available; see [Capture](capture.md).
