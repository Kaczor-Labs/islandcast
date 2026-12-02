# Rehearse rollback in both directions

This runbook covers the rehearsal in [#210](https://github.com/Kaczor-Labs/islandcast/issues/210). Run the signed app checks in a disposable macOS guest. The [promotion checklist](promotion.md) uses the evidence from this run.

## Check the data on Linux

The core test uses the synthetic stores from the [parity ledger](parity.md#baseline-data). It replays the baseline clipboard WAL, then writes new clipboard rows, pins, a queued download and a Settings change through core. It exports the format 2 payload with the candidate clipboard writer still open and committed data in WAL. Each reader opens the live data and restores the payload into separate scratch data. It checks retained row contents and order, indexed search past the resident window, pin order, both queues, all settings and both SQLite schemas and schema versions.

A regular storage-enabled test does the write and read using the current core. To independently verify the older reader, run the same test against the frozen GPUI core in a separate checkout. From the candidate repository root, set `REHEARSAL_SCRATCH` to a new, absolute scratch directory outside the repo.

```bash
set -euo pipefail
scratch="${REHEARSAL_SCRATCH:?set a new scratch path}"
candidate="$PWD"
slot="$HOME/.config/agents/bin/build-slot"
mkdir "$scratch"
git worktree add --detach "$scratch/gpui" c151138e8432464b9c5f979a3456a5cd6083857f
cp crates/core/tests/rollback_rehearsal.rs "$scratch/gpui/crates/core/tests/"
mkdir "$scratch/exchange"
export ISLANDCAST_REHEARSAL_EXCHANGE="$scratch/exchange"

phase() {
    local label="$1" revision="$2" mode="$3" status=0
    (
        cd "$revision" || exit
        if command -v cargo-gc >/dev/null; then
            "$slot" -- cargo gc test --no-run --locked -p islandcast-core \
                --test rollback_rehearsal || exit
        fi
        ISLANDCAST_REHEARSAL_PHASE="$mode" "$slot" -- cargo test --locked \
            -p islandcast-core --test rollback_rehearsal
    ) || status=$?
    printf '%s exit %s\n' "$label" "$status"
    return "$status"
}

phase "Native write" "$candidate" write
phase "GPUI read" "$scratch/gpui" read
phase "Native read" "$candidate" read
```

Keep the same exchange directory across all three phases. The GPUI read compiles the test against the old checkout's library and lockfile. The portable payload covers core's backup format. The next section covers the sealed AppleArchive and LaunchServices.

## Prepare the guest

1. Take a guest snapshot with a disposable user. Use the signed GPUI reference from the parity freeze and the exact signed native archive that passed G1–G8. Record both source revisions, archive hashes and designated requirements. Verify the shipping bundle identifier and that the signatures use the approved signing identity.
2. Quit Islandcast and its jobs. Set `ISLANDCAST_REHEARSAL_OLD_APP` and `ISLANDCAST_REHEARSAL_NEW_APP` to the two source bundles. Set `ISLANDCAST_REHEARSAL_SHIPPING_APP` to the release path, `ISLANDCAST_REHEARSAL_DATA_DIR` to the current guest user's `Library/Application Support/Islandcast` folder, and `ISLANDCAST_REHEARSAL_WORK_DIR` to a new directory in an existing writable folder. Keep all five paths separate. The script uses the real data directory both apps already open. The guest user must be able to write to the shipping folder.
3. Seed the committed fixtures before the first launch. Copy the staged archive job's source and partial output to a separate synthetic job workspace. If using that journal during the run, point its archive path at the copied input so the app can resolve it in the guest. Use fixtures and controlled test content for every job.
4. Plan the run before enabling writes. The options `--old-app`, `--new-app`, `--shipping-app`, `--data-dir` and `--work-dir` override the corresponding variables. The dry-run works with paths that do not exist.

```bash
set -euo pipefail
data="${ISLANDCAST_REHEARSAL_DATA_DIR:?set guest data path}"
fixtures="$PWD/crates/core/tests/fixtures/cutover"
mkdir "$data"
mkdir "$data/Clipboard"
cp "$fixtures/clipboard.sqlite3" "$fixtures/clipboard.sqlite3-wal" "$data/Clipboard/"
cp "$fixtures/downloads-extras.sqlite3" "$fixtures/settings.json" "$data/"
python3 scripts/rollback-rehearsal.py --dry-run
```

## Run the four launches

From the repository root in the guest, retain the exit code and keep the transcript with the private evidence.

```bash
set -o pipefail
umask 077
transcript="${REHEARSAL_TRANSCRIPT:?set private transcript path}"
python3 scripts/rollback-rehearsal.py --real 2>&1 | tee "$transcript"
statuses=("${PIPESTATUS[@]}")
printf 'Rehearsal exit %s, transcript exit %s\n' "${statuses[@]}"
if (( statuses[0] != 0 )); then exit "${statuses[0]}"; fi
exit "${statuses[1]}"
```

The script saves the original data, stages and verifies each signed bundle beside the shipping path, keeps every replaced bundle, and launches each stage through LaunchServices at the shipping path. Keep the app data in place across all stages. Type `PASS` only after the checks pass, the app quits, and its child processes exit. Exit 0 records all four operator confirmations.

1. **Seed GPUI reference.** Confirm Clipboard and Downloads open, Clipboard reports `indexed == true`, and search finds `oldest synthetic needle` and `pending synthetic marker`. Record the initial pin and rank order and legacy Settings values. In Settings → Backup choose and validate the sealed format 2 fixture from the ledger, then cancel. Grant Screen Recording, Microphone, Accessibility and Apple Events, and exercise real operations for the four services and each Apple Events target qualified in G4.
2. **Upgrade to native.** Verify both stores and the seeded data, including deep indexed search. Reuse the four grants by repeating the same operations. Create a uniquely named clipboard row, pin two rows, record pin order and recency, change one Settings value, and make a controlled download. Verify the result and queue state. Export `native.islandcast` in the work directory. For [G9](https://github.com/Kaczor-Labs/islandcast/issues/198), cancel mid-job, check stale completion, kill a worker during publication, kill the host, start conflicting jobs and interrupt partial output. Record each existing output and stage before and after.
3. **Roll back to GPUI.** Confirm `indexed == true` and find the candidate row and deep history through indexed search. Compare pin order, rank, Settings and download state with the previous record. Choose and validate `native.islandcast` in Settings → Backup, then cancel to keep exercising the live stores. Test the four existing grants, magnet links and Finder's torrent and archive handlers. Create a distinct GPUI clipboard row and export `gpui.islandcast` in the work directory.
4. **Roll forward to native.** Repeat the rollback checks, look for both new markers and validate `gpui.islandcast` in Settings → Backup. Compare settings, pin and rank order, queue state and outputs against the recorded state. Repeat the real operations for all four grants. Verify that no step asked to regrant an existing permission.
5. **At each quit.** Await job cancellation and process reap. Check the app and worker PIDs and their children, including external download or archive helpers. Every staged output is fully published or the pre-existing output is untouched. Check the login launch at the shipping path on both versions in guest checkpoints, preserving the main guest's uninterrupted data sequence. Validate a full restore of the other release's sealed export on separate guest checkpoints, then verify that the restored data opens.

Record each step's result, the guest OS build, the archive hashes and outstanding failures in one rehearsal PR comment. Retain recordings, raw transcripts and private evidence separately. The Mac run provides the signed UI, privacy, handlers, AppleArchive and process checks. The Linux run provides the data compatibility check.

## Stop or recover

A failed check stops the rehearsal. Press Enter at a confirmation or interrupt the script. Record the last completed stage and preserve the working data and recovery directories. The script attempts to put back the previous bundle if the staged rename fails. It leaves completed swaps and data available for diagnosis.

Quit Islandcast and all its helpers before recovering. Restore the guest snapshot to retry from the beginning. For inspection in place, move the shipping bundle aside and reinstall the signed reference at the same path. Verify its signature before launching it. Keep the current data, including WAL and shared memory files. If data recovery is needed, set the whole current data directory aside while the app is stopped and restore the `before-rehearsal` directory as a unit.
