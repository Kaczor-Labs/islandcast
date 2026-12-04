# C interface to the core

Cargo builds `libislandcast_core.a` from `crates/facade`. The [C header](../../crates/facade/include/islandcast_core.h) is the calling contract. The module map imports it as `CIslandcast` in Swift.

## Invariants

- The ABI is at version 13. The palette JSON envelope, the push socket frame and the [worker protocol](workers.md) each use version 1. An ABI change raises the version in the Rust facade and C header and updates the checked header and module map hashes.
- Each palette has one serial owner. Submit a storage request on the host's serial storage executor. Schedule a drain when the wake flag is 1, then apply effects on the main actor. A full queue rejects the next call without advancing the revision. The boundary has no callbacks, timers or polling.
- Discard effects for a palette generation that has closed or been replaced. Revisions increase for the lifetime of a handle. Request and generation IDs come from the caller.
- Inputs are borrowed byte ranges. JSON is UTF-8. Directory paths use Unix filesystem bytes. The buffer returned by a drain belongs to the caller until it uses `ic_buf_free`. Close a poisoned handle and open a fresh one.
- The scalar chord and gesture calls share the core's rules. Device identity stays with the host. A future audio or pixel operation uses a binary path.

ABI 13 uses native schema 5. The Xcode app builds the facade for each requested architecture and links the resulting archive into its executable. The native shell uses `ic_native_update` for panel placement, clipboard polling, push dispatch, the launcher, Settings, the island pages, the system adapters, clipboard history, emoji, text items, URL cleaning and backup. The call accepts a UTF-8 JSON object of up to 9 MiB with `version: 5` and `kind` and returns a snapshot for that schema. Both `ic_call` and `ic_native_update` reject input that is not a JSON object. The native call rejects missing and unknown versions before dispatch. The clipboard preference reads `Clipboard/clipboard.sqlite3` in the data directory. A missing database uses the default preference, and a database that cannot be read reports history off. Changes to the native request or snapshot schema raise both the schema and ABI versions. The host owns the timers, platform observers, socket and windows. Native page requests return snapshots, jobs or the next deadline, with no callbacks across the ABI. AI Usage returns the configurations for accounts due for a check. Script Commands accepts capped output bytes and exit metadata and returns the presentation for the selected mode. The CLI uses `ic_push_frame` to encode the socket frame with core's argument and frame rules. The headless entry point uses `ic_worker_run_media` to serve its inherited socket without opening the app interface. Native workers use the macOS adapter through the same static archive.

## Native system adapters

The macOS request `kind: "system"` takes `feature` and `event` fields. The app starts the observers through `lifecycle/start`, refreshes permissions on activation, and sends `lifecycle/stop` before closing. A handle with active platform observers stays on the main thread. The Rust archive links the macOS crate for these adapters. The facade and Swift exchange plain JSON or C data.

Use `bluetooth/snapshot`, `display_sound/snapshot`, `hyper_key/snapshot`, `keyboard_mouse/snapshot` and `window_management/snapshot` to read state. `IslandcastBluetoothChanged`, `IslandcastDisplaySoundChanged` and `IslandcastHyperKeyChanged` announce state changes on the main queue. `IslandcastHyperKeySummon` requests the launcher. `IslandcastHyperKeyProblem` and `IslandcastDisplaySoundProblem` carry a diagnostic string as the notification object. Explicit audio commands return an ID and publish the completion with the same ID in the display snapshot. Use a serial handle without live observers for Mac Tools, processes and script requests. A handle with active observers returns `IC_INVALID_ARGUMENT` for those requests. The script host exposes `scan` and `prepare` for the worker handoff. No request in that feature executes the plan.

## Store health request

Send one object with envelope `version` 1, unsigned 64-bit `request_id` and `generation_id`, and `kind: "store_health"`. Each drain returns an object with envelope `version` 1 and effects in revision order. Each effect contains the request and generation IDs, an unsigned 64-bit `revision`, the effect `kind` and `storage`.

The `storage` payload reports `clipboard` and `downloads` separately. Each state is `ready`, `missing`, `busy` or `unavailable`. The `indexed` flag is true when both Clipboard History FTS tables accept a search. The host can show unavailable indexing while the base store remains readable. A health read leaves repair, migration and writes to the store owner.

## Storage and backup matrix

The core test runs on rusqlite 0.43.0, libsqlite3-sys 0.40.0 and bundled SQLite 3.54.1. It checks read-only health, a locked writer, broken data, indexed search past the resident window, format 2 snapshot and restore with a live WAL, settings and download records. The existing clipboard tests cover secret purge and WAL retry. The macOS archive tests cover the AppleArchive container.

The baseline rows are **pending #199**. Set `IC_BASELINE_FIXTURES` to a fixture root or place it at `crates/core/tests/fixtures/native-cutover`. Put the baseline clipboard database and pending WAL, downloads database and legacy settings under `data/`, in their app data layout. Put the extracted format 2 archive under `backup-payload/`. The matrix copies both trees to scratch before opening them. The signed-process rows use the signed app and reference release.

## Run the consumers

From the repository root:

```sh
cargo build -p islandcast-facade --locked
bash crates/facade/tests/check-contract.sh
bash crates/facade/tests/check-symbols.sh
bash crates/facade/tests/check-symbol-mutations.sh
bash crates/facade/tests/run-c.sh
swift test --package-path crates/facade --scratch-path "$PWD/target/swift-facade" -Xlinker "-L$PWD/target/debug"
cargo test -p islandcast-core --test storage_matrix --locked -- --nocapture
```

On macOS, the native host opens one speech handle. It owns the listener, Dictation sessions and worker arbitration. Swift can send bounded Dictation PCM and request delivery from the main thread. The Rust macOS crate is statically linked into the facade for Core ML inference and host services. Download transcripts can return up to 1 MiB. Successful empty transcripts return null data and length zero.
