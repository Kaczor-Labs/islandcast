# Clipboard history and files

`crates/core/src/clipboard` owns the history, saved preferences and command policies. `crates/mac/src/clipboard` supplies the native clipboard, keyboard, Finder, document, preview and recognition operations. Callers own the launcher lifecycle and command registration.

## History

- History defaults on, keeps unpinned copies for 90 elapsed days and uses Paste as its default action. Indexed recognition defaults off. Exclusions replace the initial Keychain Access and Passwords list and affect only new copies.
- Capture compares the general pasteboard version before reading anything else. Start, restart and session activation establish a baseline. The optional native timer checks the version every 500 ms with 100 ms tolerance while enabled in the active session.
- Internal and sensitive markers and foreground bundle exclusions skip the whole copy. A borrow drains pending capture first and ignores the owned restore while allowing newer user writes through. A secret prompt suspends capture, invalidates image work and discards clipboard changes made during the prompt. Submitting additionally purges binary-exact matches with at most one trailing line ending, including pins and disk-only rows. A busy WAL truncate remains pending across reopen. The caller can retry it at the capture cadence.
- Durable files win over inline representations. At most 32 eligible paths enter history in clipboard order. A resolved scratch, cache or image-staging path is ineligible. Next come nonblank text, PNG or converted TIFF, then flattened rich text. Text preserves whitespace, counts graphemes and is rejected as a whole above 32,000 characters. HTML import is limited to 256 KiB. Only an identical consecutive text or single-file copy is suppressed.
- The storage feature owns its SQLite file and generated images and thumbnails. Pins survive age expiry and bulk clear. Deleting, pruning or clearing a row removes its owned files. Referenced files stay where they were copied. The store can rebuild a corrupt database or open session-only history when the disk is unavailable.
- The resident window loads up to 1,000 unpinned copies and every pin. Live insertion trims the oldest resident unpinned copy when the total exceeds 1,000. Pins display oldest pin first. A short query searches residents. A query of three or more characters searches retained rows with a 200-row recency limit before applying the type filter and matches pins separately.
- Text, image, file, color, link and email filters are exclusive. Recognized text supplies additional results for All, Images or Files, respecting the remaining search budget and preserving pin order. Recognition metadata stays out of previews and paste payloads. Manual Copy Text works when indexed recognition is off and yields to a newer clipboard version.
- Copy and normal paste mark their writes internal and promote an unpinned row unless it is already newest. Paste while keeping the window open skips promotion. Automatic paste requires Accessibility, while an ordinary clipboard write does not. Missing referenced files are reported for file actions. Plain path reuse remains available.

## Clipboard & Files

- The six switches default off. Launcher visibility and assigned shortcuts are independent for enabled commands. Turning a switch off does not erase its command preferences.
- Paste Plain Text preserves native paste for file promises, file URLs and incidental media text. It tries the matching native menu equivalent outside Finder. The fallback snapshots every flavor and borrows plain text only while it owns the pasteboard. A newer copy wins before delivery and during restoration. A timed-out native press does not cause a second paste.
- Copy Path uses Finder selection order, the current browser address or the accessible document according to the foreground app. It accepts local file URLs and folds the home path. Browser links use the built-in tracking rules even with copied-link cleanup disabled. A replaced command cannot write its stale result.
- Clean Copied Links rewrites one eligible URL during capture. It preserves surviving query bytes, order, fragments and the native URL title. Explicit keep rules win over built-in, per-site and extra removals.
- Finder cut saves only the version created by Finder Copy. A matching later Finder paste becomes Move Item Here and consumes the cut. Native controls own rename, conflict handling and file moves. Text focus, stale versions and uncertain focus preserve or replay native input according to the action.
- Finder image paste yields to file URLs and checks foreground and focused element before reading pixels. Both input and encoded PNG have a 64 MiB limit. It saves the first image frame without overwriting existing names and leaves the clipboard intact. Selection failure leaves the PNG in place.

## Scope

- The backend exposes timers, commands, preview data and result states. Launcher views, Settings views, key registration, application or preview window management, playback and notices belong to integration.
- Sequential paste, cloud sync, sending files, archive features and removed Finder launcher commands are excluded. Retained rows and owned paths are available for the app's backup integration.
