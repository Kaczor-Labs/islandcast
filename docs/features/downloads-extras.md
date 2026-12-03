# Downloads and launcher extras

The backend lives in `crates/core/src/downloads_extras` and `crates/mac/src/downloads_extras`. The app supplies its storage and worker directories. The desktop entry points run only on a user command, while scheduled work is active, or during backup recovery.

The [local transcription server](transcription-server.md) uses the same Parakeet Ultra cache and speech gate as download jobs.

## Invariants

- The native host checks whether the existing database can answer a read through the [C interface](core-facade.md). Health checks do not open a second writer.
- Downloads, Fast Downloads, Timestamps, Torrents, Wi-Fi plus iPhone, Small Tools, and Script Commands start off. Distill and [Island Timer](timer.md) start on. A hidden command retains its binding. A disabled feature blocks its command dispatch.
- The storage-enabled core owns a single SQLite file for Settings, script rows, calculator history and rates, separate regular and Distill queue records, and the backup journal. WAL lets readers keep a snapshot while the app writes. Lock contention has a 250 ms busy timeout. The platform crate also compiles with core storage disabled.
- A queue has one runtime owner. Regular downloads reserve at most three workers and one transcript slot. Distill releases held links into one worker. Exact source and kind are unique while unfinished. Progress is in memory. A cancelled worker keeps its slot until exit. Completed outcomes become visible immediately and stay in memory until the database accepts them. Waiting work survives quit, held work stays held, and interrupted workers cannot update newer attempts. Terminal rows expire after seven days.
- Distill lists unfinished work in queue order followed by failed and saved rows, newest first within each terminal group. Bulk removal checks that each displayed ID is still failed. Removing a row never removes its output.
- Video and audio use one source with yt-dlp configuration and browser cookies disabled. Each attempt writes to its own temporary directory inside Downloads. A successful attempt publishes its reported file under an unused name. Fast Downloads is captured at job start. A YouTube 403 on aria2 can switch once to the native downloader. Caption passes prefer original manual tracks and preserve genuinely repeated manual cues.
- Media transcription uses local Parakeet Ultra on mono 16 kHz WAV chunks. The first request installs the pinned model into an app-supplied cache. The downloader validates the manifest and checks every file's size and content using its Git blob ID or LFS SHA-256 digest before publishing the model. Cancellation leaves no partial installation. A file transfer fails if it cannot connect within 15 seconds or stays below one byte per second for 60 seconds.
- Missing or failed speech preparation holds the affected waiting work. Busy speech rejects a regular transcript and holds Distill. Starting a user speech action invalidates any overlapping download transcription and waits for it to release the engine. Each worker releases the engine and removes its scratch directory when done. App-written results are staged and published under an unused name.
- The publication owner writes worker output to a same-volume temporary file. It commits the file after the producer reports success and the staged data is synced. If the producer dies while writing, the owner discards the staged file and existing outputs stay intact.
- WebKit uses an offscreen view, a fresh nonpersistent store, and authenticated loopback SOCKS with fallback disabled. The proxy rejects unresolved or non-public DNS answers and connects to the checked addresses. Accept stays nonblocking, and each accepted socket uses blocking reads bounded by the proxy deadline. The renderer blocks raw IPs, local names and WebSockets. Each curl invocation uses its URL literally, including brackets in filenames. The optional social and PDF tools have execution and output limits. A PDF probe reads only the five signature bytes even when the server ignores the range request. At most 32 blocking DNS lookups can run across all pages and their proxies.
- A curl header dump over 64 KiB fails with a size error. Non-UTF-8 header values are accepted when extracting the response status.
- Torrent state and retry inputs live in memory. Active duplicates use the info hash, and metadata handoffs keep one row. The aria2 session stops when idle. RPC reuses a loopback connection verified against the child process before authentication. Polling applies the stall deadline when status is unavailable and releases engine results after a handoff or terminal status. Active bonded transfers share a one-second interface snapshot. Cancellation keeps partial files. aria2 never overwrites an existing file. A remote `.torrent` URL must pass the public-address check, is fetched from its checked addresses, and its redirects are not followed. Finder actions refer to existing files inside Downloads. Each default association saves its previous holder before claim, and turning off preserves external changes.
- Clean URL follows [URL cleaner](url-cleaner.md): it writes the clipboard only when the address changed.
- Password copies are marked concealed and the feature stores no password. TinyURL validates the outgoing link and the returned short link. Only the current Small Tools operation can copy a result, and its notice replaces the previous Small Tools notice. Finder selection and the system AirDrop sheet run on explicit dispatch. Disabling Small Tools releases an open share sheet.
- Script edits retain their row identity. Distinct rows may run together, with one run per row. Turning off or deleting a row cancels its group. Scripts prefer the environment shell and fall back to the user account shell. Output stays in memory and keeps only the last 262,144 bytes of combined output before terminal formatting is removed. The runtime and output view share the same immutable text.
- Calculator precedes color for an unpinned root query. The calculator handles expressions, compound units, phrases, dates, holidays, time zones, and cached currency rates. Callers supply the clock, time zone, calendar names, regional week rules and number convention. English uses decimal points and comma-separated arguments, while decimal-comma input uses semicolons. Cards retain both copy text and canonical history wording. History records accepted results only and keeps at most 200 rows. Color parsing has no screen dependency.
- Explicit Unix timestamps use seconds by default and accept a milliseconds unit. A bare number converted to a date uses milliseconds at magnitudes of 100 billion and above. Epoch inputs are limited to the Gregorian years 1 through 9999.
- The rate refresh schedule is exposed as data for the caller. A complete quote table includes a usable quote for a supported coin. A complete table is refreshed after 24 hours, and an unsuccessful attempt is retried after 30 minutes. A partial response can answer fiat queries for the current refresh and does not replace the complete cache.
- Enabling the iPhone backup toggle stages confirmation. Apply verifies a durable typed journal before writing Boolean true in the current user's any-host preference layer. Undo restores the previous type or absence only while the exact applied value remains. Failed restoration retains the journal, and a corrupt journal is preserved and reported once.

## Native workers

- The [Tools worker](workers.md) stages one video or audio download. The Web worker stages a webpage with the offscreen renderer or validates a torrent handoff. A handoff works independently of the launcher and returns a magnet or an app-owned staged metadata file for the torrent session.
- The queue owner supplies a fresh staging directory on the destination volume. It can publish only after Done and a successful worker exit. Publication synchronizes the output and uses a no-overwrite rename. A worker killed during staging cannot modify the destination.
- The speech lease remains app-owned. Native transcript and Distill scheduling, torrent session wiring, and signed WebKit attribution checks are tracked in #207 and #208.

## Application wiring

- The launcher indexes enabled, visible commands with their search terms and aliases. Carbon bindings stay registered while the corresponding row is hidden. Dispatch checks the current feature and script switches before it reads the clipboard, runs a shell or starts a worker.
- Settings lists the queues and previous results, controls app-owned retries and removal, and exposes the speech cache in the Downloads page’s Transcription Model section. A failed or held transcription can jump to that section. The island displays active transfer progress and queued results. Clicking a result with an existing Finder target reveals it. Each result has one expiry timer that runs only while the result is on the visible pill.
- Core recovers both SQLite queues and saves pending completions before it reserves more work. The app starts the workers that core reserves and waits 1, 2 and 4 seconds between retries of a failed completion write. Startup also reconciles the Finder backup journal and schedules the next exchange-rate fetch from the stored stamp. User model preparation requests the speech handoff before it proceeds.
- Positional script values go to the process as individual arguments. The script output panel can copy the bounded local log and stop the process group. Script output and operation results remain in memory.

## Torrent app bundle

The debug executable supports the launcher torrent commands on its own. For Finder and browser associations, build the executable and put it in a macOS app bundle with the supplied `Info.plist`:

```sh
DEVELOPER_DIR=/Library/Developer/CommandLineTools cargo build
mkdir -p Islandcast.app/Contents/MacOS
cp crates/app/Info.plist Islandcast.app/Contents/Info.plist
cp target/debug/islandcast Islandcast.app/Contents/MacOS/islandcast
```

Open the bundle on the Mac that should own the association. Turning off Torrents restores the previous handler when Launch Services still points to Islandcast.

## Native host

The native calculator records accepted results in the same Downloads and Extras store used by the legacy interface. The calculator history page reads that store through the serial storage handle.
