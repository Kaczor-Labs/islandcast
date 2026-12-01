# Clipboard history and files

`crates/core/src/clipboard` owns the history, saved preferences and command policies. `crates/mac/src/clipboard` supplies the native clipboard, keyboard, Finder, document, preview and recognition operations. `crates/ui/src/clipboard` draws the History screen and the notice, `crates/ui/src/settings/clipboard.rs` the two Settings pages, and `crates/app/src/clipboard.rs` owns the history in the running app and carries out what they ask.

## History

- History defaults on for a fresh store, keeps unpinned copies for 90 elapsed days and uses Paste as its default action. Indexed recognition defaults off. Exclusions replace the initial Keychain Access and Passwords list and affect only new copies. If saved preferences are unreadable, startup reports the error and leaves capture off.
- Capture compares the general pasteboard version before reading anything else. Start, restart and session activation establish a baseline. The optional native timer checks the version every 500 ms with 100 ms tolerance while enabled in the active session.
- Internal and sensitive markers and foreground bundle exclusions skip the whole copy. Quicklink selection reads and snippet transfers drain pending capture before borrowing the clipboard. Polling skips temporary content and the owned restore, and a newer user write can still enter history. A secret prompt suspends capture, invalidates image work and discards clipboard changes made during the prompt. Submitting additionally purges binary-exact matches with at most one trailing line ending, including pins and disk-only rows. A busy WAL truncate remains pending across reopen. The caller can retry it at the capture cadence.
- Durable files win over inline representations. At most 32 eligible paths enter history in clipboard order. A resolved scratch, cache or image-staging path is ineligible. Next come nonblank text, PNG or converted TIFF, then flattened rich text. Text preserves whitespace, counts graphemes and is rejected as a whole above 32,000 characters. HTML import is limited to 256 KiB. Only an identical consecutive text or single-file copy is suppressed.
- The storage feature owns its SQLite file and generated images and thumbnails. Pins survive age expiry and bulk clears from both the History screen and Settings. Clear history in Settings removes unpinned copies even while capture is off. Deleting, pruning or clearing a row removes its owned files. Referenced files stay where they were copied. The store can rebuild a corrupt database or open session-only history when the disk is unavailable.
- The resident window loads up to 1,000 unpinned copies and every pin. Live insertion trims the oldest resident unpinned copy when the total exceeds 1,000. Pins display oldest pin first. A short query searches residents. A query of three or more characters searches retained rows with a 200-row recency limit before applying the type filter and matches pins separately.
- Text, image, file, color, link and email filters are exclusive. Recognized text supplies additional results for All, Images or Files, respecting the remaining search budget and preserving pin order. Recognition metadata stays out of previews and paste payloads. Manual Copy Text works when indexed recognition is off and yields to a newer clipboard version.
- Copy and normal paste mark their writes internal and promote an unpinned row unless it is already newest. Paste while keeping the window open skips promotion. Automatic paste requires Accessibility, while an ordinary clipboard write does not. Missing referenced files are reported for file actions. Plain path reuse remains available.

- Paste Sequentially freezes retained copy IDs from newest to oldest, skips removed or unavailable copies, and never promotes an entry. A new copy or 60 seconds of inactivity begins a new walk. Invocations within 250 ms of a paste are dropped.

## Clipboard & Files

- The switches default off. Launcher visibility and assigned shortcuts are independent for enabled commands. Turning a switch off does not erase its command preferences.
- Paste Plain Text preserves native paste for file promises, file URLs and incidental media text. It tries the matching native menu equivalent outside Finder. The fallback snapshots every flavor and borrows plain text only while it owns the pasteboard. A newer copy wins before delivery and during restoration. A timed-out native press does not cause a second paste.
- Copy Path uses Finder selection order, the current browser address or the accessible document according to the foreground app. It accepts local file URLs and folds the home path. Browser links use the built-in tracking rules even with copied-link cleanup disabled. A replaced command cannot write its stale result.
- Clean Copied Links rewrites one eligible URL during capture. It preserves surviving query bytes, order, fragments and the native URL title. Explicit keep rules win over built-in, per-site and extra removals.
- Finder cut saves only the version created by Finder Copy. A matching later Finder paste becomes Move Item Here and consumes the cut. Native controls own rename, conflict handling and file moves. Text focus, stale versions and uncertain focus preserve or replay native input according to the action.
- [Taildrop](taildrop.md) sends Finder's current selection through the local Tailscale client.
- [Archives](archives.md) has its own section for extracting and compressing files.
- Finder image paste yields to file URLs and checks foreground and focused element before reading pixels. Both input and encoded PNG have a 64 MiB limit. It saves the first image frame without overwriting existing names and leaves the clipboard intact. Selection failure leaves the PNG in place.

## In the app

- One owner in `crates/app/src/clipboard.rs` holds the history. The History screen and the Settings pages hold none of it: the app pushes what they show and they report requests and changes.
- The History screen is a page inside the launcher's window. While it shows, the launcher's own keys do nothing; when the launcher is summoned again or the page is closed, the screen stops taking keys. Escape closes a menu, then clears the query, then leaves: back to the launcher's list from a launcher row, away with the launcher when the screen was summoned by its shortcut.
- The History header shares the launcher's back chevron and search field metrics. The preview formats character and word counts with the macOS region's separators.
- The target of a paste is the application in front when the screen opens. A paste that activates the target puts the launcher away at once, without its shrink, so the posted keys reach the target; a paste that keeps the window open leaves the launcher where it is.
- Delete All Entries and an edit ask in a dialog that owns the keyboard. An edit is saved with ⌘↵ and dropped with Escape.
- The five commands are launcher rows and may each have a global shortcut. A command whose switch is off, or either History command while history is off, has neither. A shortcut macOS refuses is said under the command's row in Settings. While a recorder records, every clipboard shortcut and the launcher's are out of macOS.
- A command run by its shortcut has no launcher to speak in, so a result or a failure is one line in a panel of its own under the island, under the Settings window while it is open, or under the launcher at its current height while it is open, gone after two seconds. It moves when the launcher opens, closes or changes height. It and the [Taildrop](taildrop.md) notice share one place: the newer shows, and the other returns when it ends. Its two seconds keep running while it is covered, while the pointer rests on it and while it cannot be seen, and VoiceOver does not announce it; Tinycast pauses the time in those cases and announces each notice.
- The Clipboard page groups History and Paste Sequentially under Commands. Clear history stays available while capture is off. The Clipboard & Files page shows a command or link rules only while its switch is on and shows one Grant Access notice for the enabled switches awaiting Accessibility.
- Capture, recognition and thumbnails never block the main thread: encoding an image, recognizing text, reading details and drawing a picture run on a background thread and report back.
- The key tap exists only while Finder cut and paste or Finder image paste is on and Accessibility access is granted. It answers before Finder's focus is read.

## Scope

- The backend exposes timers, commands, preview data and result states; the app wires them to the launcher, Settings, the shortcuts and the notice. Dragging a row out, playing audio or video in the preview and Quick Look thumbnails in file rows are not wired.
- Cloud sync and removed Finder launcher commands are excluded. Retained rows and owned paths are available for the app's backup integration.
