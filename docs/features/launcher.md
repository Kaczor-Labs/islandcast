# Launcher

Click the pill or press Control–Option–Command–Shift–Space and the pill grows into the launcher. Type to search installed applications, system actions and Islandcast's own commands, or to calculate. Up and Down select, Return opens, Command–K lists the actions for the selected row, Command–1 to Command–0 open the favourites. Escape closes the menu, then clears the field, then shrinks the launcher back into the pill, as does a click outside or the shortcut. The General page sets how long an ordinary close preserves the search. Escape can also close and reset immediately.

The launcher is a port of [Tinycast](https://github.com/abue-ammar/tinycast)'s. Its look and its rules are Tinycast's, with one difference: Tinycast's panel fades in at the centre of the screen, and this one grows out of the island pill and shrinks back into it.

Code: `crates/core/src/launcher` (the rules), `crates/core/src/fuzzy.rs` (the matcher every search shares), `crates/ui/src/launcher` (the view), `crates/ui/src/island` (the grow and shrink), `crates/ui/src/theme.rs` (Tinycast's sizes and colours), `crates/mac/src/applications.rs`, `symbols.rs`, `system_actions.rs` and `shortcut.rs` (macOS), `crates/app` (wiring and stored settings).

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
- The panel is 750 by 475 points, centred on the pill with its top edge on the pill's top edge. It is a non-activating panel: it takes the keyboard while open and gives it back when it hides. Its view, not the window, is the first responder, so typed text reaches the search field and not only the shortcuts. Islandcast stays out of the Dock and never becomes the active application.
- The shortcut is registered with `RegisterEventHotKey`, which needs no permission. It is recorded on the General page of [Settings](settings.md) and stored with the other settings.
- The launcher's own commands are `Command` in `crates/core/src/launcher/command.rs`: Islandcast Settings, About Islandcast and Quit Islandcast. Choosing one emits `Effect::RunCommand` and the app carries it out. The menu at the bottom left lists About, Settings and Quit, and Command–comma opens Settings.
- Nothing runs on a timer. Frames are drawn for the 0.18 s grow and the 0.12 s shrink and then stop. The search field's caret is steady. Applications are scanned again after each hide, off the main thread. A newer close supersedes a scan already in flight. Running applications come from the workspace's launch and quit notifications.
- The application scan uses the Search Scopes configured on the Applications page in Settings. Scopes can be folders or individual app bundles. Changing them rescans applications, and a saved empty list leaves no locations to scan.
- Rows are told apart by bundle path. Two installed bundles with the same name are both listed, each with its version and folder.
- Application icons come from `NSWorkspace`, so they follow the system's icon style, tinted and clear styles included.
- A row spells the hot key of its entry after the alias, and an entry with a hot key is never suggested. Show suggestions defaults to on and honors the value saved in General. An application's hot key lives in the palette (`app_hotkeys`). Every other feature keeps its own and reports the key caps with `Palette::replace_hotkey_caps` whenever they change; a window command's ride on its entry.
- Favourites, hidden entries, aliases, the applications' hot keys, the launcher settings and the shortcut are kept in `settings.json`, and what ranking learned in `launcher-ranking.json`, both in `~/Library/Application Support/Islandcast`. Each save replaces its JSON file atomically. The keys are Tinycast's.
- The calculator reads and writes numbers in the Mac’s Language & Region format by default. Choose English in General to use a decimal dot and comma grouping.
- After a visible change, render the states offscreen and look at them: `cargo run -p islandcast --example shots -- <folder>`.

## Differences from Tinycast

- A menu and a confirmation are drawn inside the launcher's window. Tinycast gives each a window of its own.
- The panel's blur is `NSVisualEffectView`. The bar's buttons, key caps and menus are tinted fills where Tinycast uses glass.
- The caret in the search field does not blink, so an open launcher does no periodic work.
- Not ported: the calculator's units, currency, dates and worded phrases, and its history; file search and file favourites; uninstalling.
