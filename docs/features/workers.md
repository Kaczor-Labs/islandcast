# Worker jobs

The app starts its own executable in headless mode for one job. Each worker exits after its job drains. No worker process or process observer stays active between jobs. The app owns the opt-in HTTP listener.

## Protocol v1

- Each frame starts with a 32-bit big-endian body length. The body contains a one-byte version, a one-byte message type, a 64-bit job ID, a 64-bit sequence and up to 65,536 payload bytes. IDs and sequences are nonzero. The numeric fields use big-endian order.
- The host starts with Start (2), sequence 1. Its first payload byte selects Index (1), Speech (2), Web (3), Media (4) or Tools (5). The worker replies with Hello (1), sequence 1, for the same job. Each direction advances independently by one per transmitted frame. Both peers reject a wrong job, duplicate, gap or invalid message order.
- The worker sends Progress (3), Question (4), Done (7) or Error (8). It keeps only the latest unsent progress and drains that slot before its single Done or Error. There can be one outstanding question. The host's Answer (5) starts with the question's worker sequence, then its binary answer. Cancel (6) has no payload.
- An empty read at a frame boundary means EOF. EOF before a terminal reply fails the host job and cancels worker work, including a job waiting for an answer. If the host dies during speech inference, the worker group exits even while a model prediction is in progress. Truncation fails the conversation. The handshake, a partial frame and a blocked frame write each have a two-second deadline. An active job can be quiet between frames.
- The C facade transports bounded byte slices. Speech starts with its grant, then requests bounded blocks of mono 16 kHz Float32 little-endian PCM and returns the transcript. A large transcript is transferred in acknowledged frames and is available only after Done. Media accepts big-endian dimensions followed by straight-alpha RGBA and returns a bounded PNG. Capture acquisition and full-size media remain feature work in #207. The plain name-mask, URL-cleaning and absolute-tool requests from the supervisor remain supported.

## File jobs

File jobs start with the ASCII bytes `ICJ1\n` followed by one UTF-8 JSON object. The `op` selects the operation. Request paths are absolute. The host owns the attempt paths and removes an abandoned attempt after reaping the worker. Large results stay in files, and progress, questions and terminal replies fit in protocol v1 frames.

| Kind and operation | Start fields apart from `op` | Done |
| --- | --- | --- |
| Index `snapshot` | `stage` and `policy` with `home`, `roots`, `ignores` and `include_hidden` | Empty. Progress is an ASCII item count. The worker never sees the live path. |
| Tools `extract` | `archive`, optional journal `job` and `resume`, optional `tools` | `output` and `in_place`. Error can include recovery fields `failure`, `salvaged`, `stopped_size` and `in_place` |
| Tools `compress` | `format` (`zip`, `7z`, `tar.zst`), `selection`, optional `tools` | `output` |
| Tools `taildrop` | `device` (one raw target-list row), optional `cli` | `sent`. Progress also includes `total`. |
| Tools `download` | `kind` (`video` or `audio`), `url`, fresh `stage` directory, optional queue `options` and `tools` | Relative `output` filename |
| Web `webpage` | `url`, fresh `stage` directory, optional `tools` | Relative `output` filename |
| Web `torrent` | `input` and, for local or remote metadata, fresh `stage` directory | `hash`, `name` and either `magnet` or relative `output` filename |

Tool overrides are app-supplied absolute paths keyed by executable name. A cancelled extraction with a checkpoint returns the recovery fields in Error. Archives Question JSON has `question` and `detail`. The question is `password` with a `wrong` flag, `in_place` with the plan text, or `in_place_changed` with the new Boolean. The host answers with a JSON string or null. For an in-place change, acknowledge with a string only after saving the journal. Taildrop asks `finder_selection` after refreshing and verifying the device. The host answers with an array of local selection URLs or null for Finder denial.

A worker that cannot open the Full Disk Access probe returns Error with `permission_denied`. The app checks its grant again before invoking the same crawler on a background executor. The fallback reads the app's cancellation flag between directories. After Done and a successful worker exit, or a successful app crawl, the app validates and renames the staged snapshot and synchronizes its parent directory. Cancellation returns without waiting for worker startup. If cancellation wins before the commit starts, the app discards the staged snapshot. Once the commit starts, cancellation waits for it to finish so the app can safely delete the live snapshot after cancellation returns.

## Script Commands and AI Usage

These Tools jobs use the same `ICJ1\n` JSON envelope as file jobs.

| Operation | Start fields apart from `op` | Done |
| --- | --- | --- |
| `script_command` | Absolute `program` and `directory`, prepared `arguments` array, and a fresh absolute `stage` directory | `exit` and `truncated`. The worker writes raw `stdout` and `stderr` files in `stage`. |
| `ai_usage` | `account` using the account store format, and `now` in Unix seconds | The core `Report` as JSON. |

When the host connects Script Commands, it must prepare the script arguments, including percent encoding, and own the attempt directory. The worker writes each stream to a new file and retains at most 256 KiB per stream. `exit` is `{"code":4}`, `{"signal":9}`, `"timed_out"` or `{"start":"reason"}`. Nonzero script exits still return Done so the host can show the output with the exit status. The host must read the files after Done and a successful worker exit, then remove the attempt directory. It must also remove the directory after failure or cancellation.

When the host connects AI Usage, it must start jobs only while the page is visible. The worker resolves the CLI, runs it once and returns a parsed report or a UTF-8 Error. The host must manage visibility, freshness and the cache. An AI Usage job has one 30-second deadline and no retry. An oversized report fails with the protocol's frame limit error.

## Supervision and publication

- The app keeps a close-on-exec host socket and passes the peer of the unnamed Unix stream socketpair to the worker on descriptor 3. Spawn closes all other inherited descriptors and redirects standard streams to `/dev/null`. The worker verifies its parent and process group before accepting descriptor 3 and marks it close-on-exec before taking work.
- The host opens the connection and drains replies on a background executor. The worker starts no subsequent job. The host owns the worker's process group and reaps it on exit, including if replies stop being drained. Cancel sends a protocol request and escalates if the group stays alive. Archive extraction gets thirty seconds to save its checkpoint and restore or salvage files. Other jobs get one second. Reaping clears the deadline. The app drops a successful reply when cancellation won the race.
- File-job tools inherit the worker group and must stay in it. The worker kills and reaps a raw tool on cancellation or EOF, including when a stop arrives before the worker registers the tool. The worker entry point kills the group on host loss when a Tools or Web job returns. The app signals the group before releasing its leader PID.
- On host loss, speech stops immediately, archive extraction gets up to thirty seconds to recover, and other jobs get one second to finish. These limits also apply when the host sent Cancel first. If the job is still running at the deadline, the worker kills its process group.
- Script Commands and AI Usage launch a separate child process group. The worker kills that group on cancellation or EOF before it reaps the direct child. For these jobs, the worker waits for readiness and process exit instead of checking them on a timer.
- When the host connects these jobs, it must send Cancel or close the socket and let the worker exit before sending SIGKILL to any group. The scripts and CLIs run in their own process group.
- The app publishes staged downloads after Done and a successful worker exit. It synchronizes the staged file and renames it without overwriting an existing file. An existing destination returns the collision status. The parent directory is synchronized after publication. If that sync fails, the completed file can already be visible. A retry uses a fresh directory on the destination volume. Archive tools use their feature's keep-mode staging and exclusive placement, including the archive journal for in-place recovery.
- The publication code opens the staged download file with close-on-exec.

Capture uses a codec callback in the headless worker entry point. Its media jobs stage output until the host confirms publication. Cancellation before the commit prevents publishing. A completed publication still returns DONE after a late cancel.

The separate text worker uses pipes for one request and one reply. The host rejects replies larger than `IC_MAX_FRAME_BYTES` and waits for every started text worker to exit, including after a broken input pipe. Cancellation, timeout and pipe failures send SIGTERM and send SIGKILL after 100 ms if the worker remains alive.

## Privacy leases

- App features request a lease after an explicit user action. The service is Screen Recording, Microphone, Accessibility or Apple Events to Finder. Consent checks and calls that use these grants execute in the app process. The Finder consent prompt, permission checks and reply wait run on a dedicated serial dispatch queue. If a waiting task is cancelled, its turn ends before it checks permission or sends an event. The worker receives only data from the granted operation, such as PCM or pixels.
- A lease belongs to one app job and one service and can start one protected operation. Starting a newer request for that pair replaces its token. The app rechecks the grant without prompting and consumes the token before starting the protected call. The feature revokes the job's leases on cancellation or completion, including while consent is pending.
- Headless tests use injected authorization handlers without requesting system consent. G4 is a follow-up in disposable guests with the signed build and the signed GPUI upgrade. It records OS build, designated requirement, launch method, prompt requester and owner, prompt text and count, System Settings entry and the real operation result. Keep that evidence private.
