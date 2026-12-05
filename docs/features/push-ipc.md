# Push

Local tools tell the island what is going on: a notice, the progress of some work, or an alert that waits for the user. They write one line of JSON to a Unix socket, or run `islandcast push`. The closed pill shows how many alerts wait, or else the newest progress or notice. A click on an alert count opens the Waiting page in the launcher, which lists everything pushed, newest first, with Open for a web link and Dismiss. The shared Island header has a back arrow with a Back tooltip and no divider.

Code: `crates/core/src/ipc` (the frame, the command line and the board), `crates/mac/src/ipc` (the socket), `native/Islandcast/PushClient.swift` (`islandcast push`), `native/Islandcast/Island` (the macOS Waiting page and the pill's badge). On Linux, `crates/linux/src/ipc.rs` holds the socket, `crates/linux/src/bin/islandcast.rs` the same `islandcast push`, and `crates/linux-ui/src/pages/waiting.rs` + `crates/linux-ui/src/sources.rs` drive the live board, single expiry timer and Waiting page ([Linux platform](linux-platform.md)).

The native executable dispatches `push` before AppKit, encodes the frame through the C facade and sends it to the same socket. The native panel binds the same socket, dispatches valid frames to the core board, and shows its badge and Waiting page. It schedules a single wake for the next expiry.

The native Waiting page shares the island pages’ Back and Escape navigation. The push badge opens Waiting when it wins the core activity priority. The launcher also lists Waiting so it remains reachable when a higher-priority badge is showing.

## Sending

```sh
islandcast push --kind alert --id pr-7 --source ci --title "Review requested" --url https://example.com/pr/7
islandcast push --kind progress --id upload --title Upload --fraction 0.4
islandcast push --kind notice --id build --title "Build finished" --tone success --ttl 10
islandcast push --kind clear --id pr-7
islandcast push --kind clear-all
```

Each kind takes only its own flags. `--id` names the entry: a second push with the same id updates it in place. Tones are `neutral`, `success`, `warning` and `danger`. The command exits 0 when the island took the push, 1 when it could not reach the island or the island refused the frame, and 2 for bad arguments.

The frame on the socket is one line: `{"v":1,"event":{"kind":"alert","id":"pr-7","source":"ci","title":"Review requested","target_url":"https://example.com/pr/7"}}`. The other kinds are `notice` (`id`, `title`, optional `detail`, `tone`, `ttl_secs`), `progress` (`id`, `title`, `fraction`, optional `detail`), `clear` (`id`) and `clear_all`. The island answers `ok` or `error: <reason>` on the same connection and closes it.

## Invariants

- Idle CPU stays 0.0%. The native listener uses a dispatch read source for the listening socket and reads each client on its serial queue. On Linux the host's event loop watches the listener and each client without blocking. Nothing polls. The only timer is one wake for the next entry whose `ttl_secs` runs out, set again after every change; with no such entry there is none. Time to live runs on `CLOCK_MONOTONIC`, so time asleep counts.
- `islandcast push` runs before anything starts AppKit: it opens no window and no Dock icon, writes one frame and exits.
- The native listener, its startup probe, accepted connections, and the push client mark their descriptors close-on-exec immediately after opening or accepting them.
- On macOS the socket is `~/.local/state/islandcast/island.sock`. On Linux it is `$XDG_RUNTIME_DIR/islandcast/island.sock`, or `${XDG_STATE_HOME:-$HOME/.local/state}/islandcast/island.sock` without `XDG_RUNTIME_DIR`. Its folder is `0700` and the socket `0600`. At start a socket that answers a connection belongs to another running island and is left alone, a socket that does not is removed, and a file that is not a socket is never removed. Quitting removes the socket.
- A frame is at most 16 KB with its newline, one line, version 1, with no unknown kinds or fields. Ids are at most 128 characters, sources 64, titles 200, details 2,000 and links 2,048. `ttl_secs` is 1 to 604,800. A progress `fraction` is clamped to 0 through 1 and NaN is refused. Anything else is refused whole.
- A client has 2 seconds in total to write its frame, so a slow writer cannot hold the listener.
- The board holds at most 32 entries, one per id. A new id beyond that takes the oldest entry's place. Expiry is checked against the time passed in, when an event arrives and at the one wake.
- Open only opens `http` and `https` links that have a host. Any other scheme gets no Open button and is refused again before it reaches macOS.
- The push badge follows the countdown and comes before a download in the [pill order](island.md#invariants). It shows the alerts count first, then the newest progress, then the newest notice.
