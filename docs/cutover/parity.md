# Native cutover parity

The GPUI baseline is `c151138e8432464b9c5f979a3456a5cd6083857f`, the merge of main into the `8c0822a` cutover base. The [first cutover epic](https://github.com/Kaczor-Labs/islandcast/issues/195) defines the 34 feature contracts. Each owning issue supplies the named fixture and records the result against its pass condition. The [release gates](https://github.com/Kaczor-Labs/islandcast/issues/198) require all 34 contracts to pass before promotion.

## Merge order

1. [Freeze parity contracts and data fixtures](https://github.com/Kaczor-Labs/islandcast/issues/199)
2. [Move reusable rules from mac and app into core](https://github.com/Kaczor-Labs/islandcast/issues/200)
3. [Add the C facade and the storage gate](https://github.com/Kaczor-Labs/islandcast/issues/201)
4. [Replace the GPUI app with the native Xcode target](https://github.com/Kaczor-Labs/islandcast/issues/202)
5. [Add worker supervision and signed privacy gates](https://github.com/Kaczor-Labs/islandcast/issues/203)
6. [Build the island panel, launcher and Settings](https://github.com/Kaczor-Labs/islandcast/issues/204)
7. [Restore clipboard, text items and backup](https://github.com/Kaczor-Labs/islandcast/issues/205)
8. [Restore system actions and island pages](https://github.com/Kaczor-Labs/islandcast/issues/206)
9. [Restore file search, downloads and capture](https://github.com/Kaczor-Labs/islandcast/issues/207)
10. [Unify speech arbitration and benchmark Dictation](https://github.com/Kaczor-Labs/islandcast/issues/208)
11. [Qualify the signed release candidate](https://github.com/Kaczor-Labs/islandcast/issues/209)
12. [Rehearse rollback and promote the native release](https://github.com/Kaczor-Labs/islandcast/issues/210)

The first eleven positions target `native-cutover`. Position 12 adds the [rollback rehearsal](rollback-rehearsal.md) there and uses a separate [promotion pull request](promotion.md) to `main` after approval. The launcher occupies one ledger row. Position 6 owns its shell, input and effects and position 7 owns its calculator, history and ranking.

## Feature contract ledger

| # | Contract | Owner | Split | Fixture | Pass condition |
|---:|---|---|---|---|---|
| 1 | [AI Usage](../features/ai-usage.md) | [#206](https://github.com/Kaczor-Labs/islandcast/issues/206) | Host page, `tools` worker (wired) | Cached usage, fake clock and a fake CLI in a worker process. | Show cached values on open. Refresh accounts after 60 seconds of staleness. A hidden page starts no refresh. Cap output from a fake CLI and end a stalled CLI at a one-shot deadline. |
| 2 | [Alarms](../features/alarms.md) | [#206](https://github.com/Kaczor-Labs/islandcast/issues/206) | Core time rules, host sound and one wake | Clock and sleep/wake events. | Move skipped local times forward by the clock jump. Snooze for five minutes. Ring overdue alarms on wake. Disabling the last alarm clears the pending wake. |
| 3 | [Archives](../features/archives.md) | [#207](https://github.com/Kaczor-Labs/islandcast/issues/207) | Host pickers and questions, `tools` worker | Archive with resource forks and existing output. See [staged job](#baseline-data). | Cancel while waiting for an answer or writing. Preserve existing output and resource forks. |
| 4 | [Backup](../features/backup.md) | [#205](https://github.com/Kaczor-Labs/islandcast/issues/205) | Core format 2, host UI | Baseline format 2 archive with live WAL. See [format 2 backup](#baseline-data). | Killing before the swap leaves the previous data intact. Restart after the swap applies the backup only once. The prior release reopens the fixture. |
| 5 | [Bluetooth](../features/bluetooth.md) | [#206](https://github.com/Kaczor-Labs/islandcast/issues/206) | Host | Accessory event replay. | Report connected accessory levels, preserve threshold hysteresis across reconnects and schedule no repeating poll. |
| 6 | [Capture](../features/capture.md) | [#207](https://github.com/Kaczor-Labs/islandcast/issues/207) | Host grants, overlays, editor. `media` worker | Scaled multi-display captures and pending movie. See [capture fixtures](#capture-fixtures). | Map Retina and cross-display crops at native scale, respect capture exclusions, undo 60 steps and recover the pending movie. |
| 7 | [Clipboard History polling](../features/clipboard-history.md) | [#204](https://github.com/Kaczor-Labs/islandcast/issues/204) | Host monitor | Active and inactive clipboard sessions. | Keep fallback polling in an active session when monitors are unavailable, without an Accessibility prompt. Stop all timers in an inactive session. |
| 8 | [Clipboard and Files](../features/clipboard.md) | [#205](https://github.com/Kaczor-Labs/islandcast/issues/205) | Core store and purge, host paste | Legacy clipboard store with pending WAL and OCR queue. See [clipboard store and WAL](#baseline-data). | Suspend capture and prevent stale image work from saving when the secret prompt opens during OCR. Purge disk-only matches. Retry a busy WAL checkpoint after reopening. |
| 9 | [Day](../features/day.md) | [#206](https://github.com/Kaczor-Labs/islandcast/issues/206) | Core feeds, host EventKit | Calendar denial and delayed city feed. | Show calendar denial without blocking the page. Drop a feed result for the old city. Closing the page cancels its minute wake. |
| 10 | [Dictation](../features/dictation.md) | [#208](https://github.com/Kaczor-Labs/islandcast/issues/208) | Host capture and paste, `speech` worker | In-memory audio and competing speech jobs. | Recover a lost release, preempt a competing download, drop late completion and restore volume after a crash. Audio below 1,600 samples returns no text. Headless tests cover the host and worker. The microphone shortcut and pill still need native UI wiring. |
| 11 | [Display and Sound](../features/display-sound.md) | [#206](https://github.com/Kaczor-Labs/islandcast/issues/206) | Host hardware, core policy | Mock display, output devices and removal events. | Fall back from DDC when needed, stop a volume step after the output UID changes and restore owned settings on disable and quit. |
| 12 | [Downloads and Extras](../features/downloads-extras.md) | [#207](https://github.com/Kaczor-Labs/islandcast/issues/207) | Core queue owner, `web` and `tools` workers | Queued download, torrent handoff and publish staging. See [downloads store](#baseline-data). | Survive a worker kill during publish without overwriting existing output. Accept a torrent handoff with the launcher closed. Busy speech rejects a regular transcript request and holds Distill work. A user speech action cancels the overlapping download transcription and waits for it to release the engine. |
| 13 | [Emoji](../features/emoji.md) | [#205](https://github.com/Kaczor-Labs/islandcast/issues/205) | Core catalogue, host rows | Multi-scalar glyphs and delayed paste target. | Paste the whole multi-scalar glyph. Respect clipboard changes before delayed paste and count each use once. |
| 14 | [File Search](../features/file-search.md) | [#207](https://github.com/Kaczor-Labs/islandcast/issues/207) | Host FDA gate and previews, `index` worker | Legacy snapshot and unmount event. | Block access when disabled, rebuild an old snapshot, drop unmounted results and preserve the last valid snapshot if the helper dies before rename. |
| 15 | [Hyper Key](../features/hyper-key.md) | [#206](https://github.com/Kaczor-Labs/islandcast/issues/206) | Host HID tap, core recovery | Secure Input and pending recovery journal. | Respect Secure Input, recover a lost modifier release and restore a journal-owned mapping after an interrupted write. |
| 16 | [Island](../features/island.md) | [#204](https://github.com/Kaczor-Labs/islandcast/issues/204) | Host panel, core placement | Display, focus and transition event matrix. | Show all twelve priorities in order. Reverse an animation in place, honor external-only placement and restore prior focus. |
| 17 | [Keyboard and Mouse](../features/keyboard-mouse.md) | [#206](https://github.com/Kaczor-Labs/islandcast/issues/206) | Host tap, core decisions | Input and lost-tap replay. | Reinstall a lost tap, resolve optional Dock and MultitouchSupport entry points at runtime without direct imports, replay a confirmed quit and release a held middle button on teardown. |
| 18 | [Launcher](../features/launcher.md) | [#204](https://github.com/Kaczor-Labs/islandcast/issues/204), [#205](https://github.com/Kaczor-Labs/islandcast/issues/205) | Core rank and effects, host input | Same-name bundle catalogue, cancelled action and IME input. | Keep same-named bundles distinct, discard a cancelled destructive action and preserve the existing hotkey on collision. Marked text stays with the IME. Commit updates the query once and never activates the selected result. [#204](https://github.com/Kaczor-Labs/islandcast/issues/204) covers host input. The full row also needs the ranking and clipboard work in [#205](https://github.com/Kaczor-Labs/islandcast/issues/205). |
| 19 | [Mac Tools](../features/mac-tools.md) | [#206](https://github.com/Kaczor-Labs/islandcast/issues/206) | Host adapters, core journal | Managed defaults and recovery journal variants. | Refuse managed preference writes and writes with a corrupt journal. Preserve a later user edit during undo. |
| 20 | [Music Player](../features/music-player.md) | [#206](https://github.com/Kaczor-Labs/islandcast/issues/206) | Host | Music and Spotify permission and timeout matrix. | Keep Spotify usable when Music access is denied, bound the permission wait and perform no idle reads. |
| 21 | [Placeholders](../features/placeholders.md) | [#205](https://github.com/Kaczor-Labs/islandcast/issues/205) | Core parser | Template syntax and Unicode graphemes. | Preserve literal token syntax, encode URL values and place the cursor at the expanded grapheme offset. |
| 22 | [Processes](../features/processes.md) | [#206](https://github.com/Kaczor-Labs/islandcast/issues/206) | Host | Synthetic process table and signal results. | Refuse a reused PID, the app's own process and a denied signal. Perform no idle sampling. |
| 23 | [Push IPC](../features/push-ipc.md) | [#204](https://github.com/Kaczor-Labs/islandcast/issues/204) | CLI before AppKit, host listener | Socket, slow client and expiry fixtures. | Leave an existing listener or a regular file alone, time out a slow writer and expire entries at their TTL. |
| 24 | [Quicklinks](../features/quicklinks.md) | [#205](https://github.com/Kaczor-Labs/islandcast/issues/205) | Core expansion, host open | Quicklink argument and import/export fixtures. | Drop cancelled arguments without opening a link, export atomically and distinguish duplicate imports. |
| 25 | [Script Commands](../features/script-commands.md) | [#206](https://github.com/Kaczor-Labs/islandcast/issues/206) | Core parser, native launcher and `tools` worker (wired) | Valid and invalid scripts, a descendant and two chatty streams in a worker process. | Reject an invalid header, terminate the child group on cancellation, reap the direct child and cap retained output per stream. |
| 26 | [Settings](../features/settings.md) | [#204](https://github.com/Kaczor-Labs/islandcast/issues/204) | Host lazy window | Settings search, hotkey recorder and window lifecycle. See [legacy settings](#baseline-data). | Search and reveal the matching row, suspend hotkeys during recording, and reopen safely after destroying the window. |
| 27 | [Snippets](../features/snippets.md) | [#205](https://github.com/Kaczor-Labs/islandcast/issues/205) | Core library, host tap and paste | Snippet library, secure field and concurrent edit. | Preserve a concurrent edit, refuse delivery into a secure field and replace emoji triggers as graphemes. |
| 28 | [System Monitor](../features/system-monitor.md) | [#206](https://github.com/Kaczor-Labs/islandcast/issues/206) | Host | Visible and hidden page lifecycle with delayed read. | Read only while visible. Closing during a read drops its result and schedules no further reads. |
| 29 | [System Notices](../features/system-notices.md) | [#206](https://github.com/Kaczor-Labs/islandcast/issues/206) | Host events, core thresholds | Power and disk event replay. | Apply charging transitions, suppress battery notices when no battery exists and check expiry without a timer. |
| 30 | [Taildrop](../features/taildrop.md) | [#207](https://github.com/Kaczor-Labs/islandcast/issues/207) | Host Finder selection, `tools` worker | Finder denial and matching device-name fixtures. | Reject a same-name replacement with a different address, report Finder denial and honor cancellation. |
| 31 | [Timer](../features/timer.md) | [#206](https://github.com/Kaczor-Labs/islandcast/issues/206) | Core countdown, host next deadline | Clock jumps and sleep/wake event replay. | Account for sleep, preserve the paused remainder on resume and finish while hidden. |
| 32 | [Transcription Server](../features/transcription-server.md) | [#208](https://github.com/Kaczor-Labs/islandcast/issues/208) | Host listener and token, `speech` worker | Loopback client and rotated test token. | Accept a half-close, cancel decoding on disconnect, reject the old token after rotation and cancel active work on disable. Headless tests cover these paths in the native listener. |
| 33 | [URL Cleaner](../features/url-cleaner.md) | [#205](https://github.com/Kaczor-Labs/islandcast/issues/205) | Core rules, host pasteboard | URL test corpus and pasteboard echo. | Keep functional parameters, produce the same output on repeated cleaning and avoid a clipboard echo loop. |
| 34 | [Window Management](../features/window-management.md) | [#206](https://github.com/Kaczor-Labs/islandcast/issues/206) | Core placement, host AX | Display geometry and stale window targets. | Place windows on negative-origin displays, reject stale targets and preserve the existing binding after a refused hotkey. |

For row 17, the owner requires runtime lookup of the Dock and MultitouchSupport entry points. The link check rejects direct symbol imports and private framework dependencies.

The system adapter slice covers the host for rows 5, 11, 15, 17, 19, 22 and 34. Row 25 connects the launcher and core argument parser to a Tools worker. Headless fixtures cover capped output, mode presentation, cancellation, reaping and attempt directory removal. The island pages, live consent and hardware checks, and signed idle measurements have their own acceptance runs.

## Native clipboard, text items and backup fixtures

The native clipboard, text items and backup slice covers rows 4, 8, 13, 18, 21, 24, 27 and 33. Headless fixtures cover staged and interrupted restore, a retired OCR completion, changed paste targets and versions, accepted calculator results, literal and encoded substitutions, duplicate imports, concurrent snippet edits and clipboard echo. The row 7 fallback runs only when History is enabled in an active session without a keyboard monitor. Installing the keyboard monitor or resigning the session cancels the fallback.

## Native island page fixtures

The #206 pages slice covers rows 1, 2, 9, 20, 28, 29 and 31, plus the Waiting page and push badge from row 23. The host tests exercise a cached account, a delayed monitor read, Calendar denial, independent music permission and timeout results, timer and alarm deadlines, and power and disk events. The C ABI test also rejects weather for a previously selected city. The native host also checks row 1 through a Tools worker with a fake CLI, including hidden-page gating, the freshness boundary and Refresh. System adapter contracts, signed consent checks and signed idle measurements remain separate.

## File worker coverage

- Row 3 exercises question and write cancellation through a headless Tools worker. The existing output and its resource fork survive.
- Row 12 exercises staging, worker loss, retry, no-overwrite publication, and torrent handoff with the launcher closed. Signed offscreen WebKit and the app's queue, torrent session and speech wiring still need their integration checks.
- Row 14 exercises staged replacement, helper loss before commit, legacy-format rollback, the authorized app crawler and unmount filtering. Signed Full Disk Access attribution and the native search UI still need their integration checks.
- Row 30 exercises target validation, the host selection question and send cancellation. Finder consent and UI remain in the host slice.
- G8 and the signed G4 checks remain release gates.

## Capture fixtures

The hostless Xcode suite uses a display with a negative origin and 2× backing scale, a drag that ends on the adjacent display, and window IDs from both the app and other processes. The C facade and native editor tests exercise 60 undo steps on a fake Retina still. The worker tests start the real `--worker` executable with generated RGBA and movie frames. They check density, cancellation at the publication prompt, a filename collision, and recovery of a pending movie from an exited owner. Rust tests check cancellation during writing, both sides of the commit point, live-owner rejection, and staging-directory validation. Signed capture, live surfaces and output under real display configurations still need verification.

## Baseline data

[Fixtures](../../crates/core/tests/fixtures/cutover) hold synthetic data written in the baseline checkout:

- Clipboard database and pending WAL with 1,001 unpinned text rows. The last row is in the WAL. One older row is outside the 1,000-row resident window and must still match indexed search.
- Downloads database with one waiting video and one held Distill job.
- Archives journal with one stopped job, its source archive and a staged text file. The journal and staging layout are the storage fixture. The Archives contract adds the resource-fork and cancellation scenarios.
- Backup format 2 as a portable payload and a sealed AppleArchive with LZFSE compression. The payload contains the clipboard and downloads databases and legacy settings. Core takes its clipboard snapshot while the final commit is still in the WAL.
- Legacy launcher settings with one synthetic favorite, a command alias, disabled suggestions and a cleared shortcut.

The fixture test copies writable stores into temporary directories. It checks WAL recovery, persistent indexed mode, counts, indexed search outside the resident window and restoration from the portable format 2 payload. macOS also checks that the shipping archive reader accepts the sealed copy.

Regenerate from a fresh checkout of `c151138e8432464b9c5f979a3456a5cd6083857f` on macOS. Copy [the fixture test](../../crates/core/tests/cutover_fixtures.rs) and [its generator](../../crates/core/tests/cutover_fixtures/generate.rs) to their matching paths in that checkout. Point the generator at a new directory. It creates the AppleArchive envelope with the same `aa` options as the GPUI adapter.

```sh
set -o pipefail
export ISLANDCAST_FIXTURE_OUTPUT="$PWD/target/generated-cutover-fixtures"
cargo test --locked -p islandcast-core --test cutover_fixtures generate_baseline_fixtures -- --ignored
```

Preserve the macOS 14.0 deployment floor in Cargo and the shipping app. When position 4 replaces the GPUI bundle, move the bundle assertion to the native Xcode target.

The [command ID snapshot](../../crates/core/tests/fixtures/cutover/command-ids.txt) freezes baseline IDs. Keep saved aliases, bindings and commands on those IDs throughout the cutover. The GPUI app tests also pin its alarm and timer command IDs and the archive journal filename.
