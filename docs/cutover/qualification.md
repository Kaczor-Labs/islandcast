# Qualify a signed release

[Issue #209](https://github.com/Kaczor-Labs/islandcast/issues/209) and [the release epic](https://github.com/Kaczor-Labs/islandcast/issues/198) define G1–G9. Use one signed universal archive for all gates. A failed or unverified gate blocks qualification.

## Create and inspect an archive

Use a clean checkout on a Mac with Xcode and both Rust Darwin targets. Set `ISLANDCAST_SIGN_IDENTITY` and `ISLANDCAST_SIGN_KEYCHAIN` in the environment. Unlock that keychain before archiving. Signing requests a secure timestamp. For an approved development identity, set `ISLANDCAST_SIGN_TIMESTAMP=none` if it cannot request one.

Choose a new output directory and a private evidence directory outside the checkout. The archive command builds with Xcode, signs the archived app in place and stores the two Cargo graphs, link maps and their digests alongside it. Keep the output directory private. Build logs and maps can contain local paths. DerivedData can be removed after the checks.

```sh
export ISLANDCAST_RELEASE_EVIDENCE="$HOME/release-evidence/islandcast"
release_dir="$ISLANDCAST_RELEASE_EVIDENCE/build-1"
python3 scripts/release-qualify.py archive "$release_dir"
python3 scripts/release-qualify.py verify "$release_dir" --static-only
```

The verifier reads the archive and prints a JSON report. It checks the ledger, both code signatures and their designated requirements, the exact entitlements, the export trie, dynamic linkage, link maps and Cargo graphs. A Cargo graph fails when it holds GPUI or when any path from `islandcast-facade` reaches an `objc2` crate without passing through `islandcast-mac`. It checks both Mach-O slices for the bundled SQLite version and source ID without running the executable. G3 still requires the signed-process observation and the storage matrix in the release epic.

The report records the signing team and secure timestamp for each architecture. Verification requires a secure timestamp by default. For an approved development archive signed with `ISLANDCAST_SIGN_TIMESTAMP=none`, pass `--allow-untimestamped` to `verify`. For certificates with a leaf-pinned designated requirement, keep the approved certificate's SHA-1 in `ISLANDCAST_SIGN_IDENTITY` during verification too.

Run `verify` without `--static-only` for the promotion decision. Exit 0 means every gate passed, exit 1 means a failure, and exit 2 means at least one gate remains unverified. In static-only mode the exit code covers the static checks. Every gate and its reason still appears in the report.

## Record private evidence

Use one `G1.json` through `G9.json` per gate in `ISLANDCAST_RELEASE_EVIDENCE`. Copy `candidate_sha256` from the verify report. Each check needs a status and a reason that names the fixture, run or observation and points to its private evidence. The allowed statuses are `pass`, `fail` and `Not verified`. A missing file or an earlier candidate's digest gives `Not verified`. Each contract in the [parity ledger](parity.md) has its own check under G1.

List the exact keys for each gate before recording the results.

```sh
python3 scripts/release-qualify.py evidence-keys
```

For example, G7 records the sampler results and the interaction and comparison checks.

```json
{
  "candidate_sha256": "<candidate_sha256 from verify>",
  "checks": {
    "sequential-idle-measurements": {"status": "Not verified", "reason": "Awaiting the two signed runs."},
    "hotkey-quiet-wake-settings": {"status": "Not verified", "reason": "Awaiting the guest interaction log."},
    "cpu-wakeups-and-footprint": {"status": "Not verified", "reason": "Awaiting the comparison."}
  }
}
```

G2 takes the Linux, Swift and sanitizer results for the archived commit. The guest supplies G4. The owner supplies G6 acceptance and the named interface checks. G8 takes the host footprint, separate worker peaks and Dictation latency for the cold and repeated short and long fixtures. Use the complete acceptance conditions in the epic when recording any check.

## Run the G7 sampler in the measurement environment

[scripts/idle-measure.py](../../scripts/idle-measure.py) is the G7 measurement entry point. Run these commands on the same Mac, OS build, displays and power state. Supply absolute paths to the signed previous release and candidate executables. Capture the old release first and the candidate second.

```sh
(
  set -e
  for executable in "$old_executable" "$candidate_executable"; do
    if [ "$executable" = "$old_executable" ]; then
      sample=old
    else
      sample=candidate
    fi
    python3 scripts/idle-measure.py --app islandcast --binary "$executable" \
      --config history-off --config history-on --config history-on-index \
      --settle 60 --duration 60 --runs 3 > "$ISLANDCAST_RELEASE_EVIDENCE/G7-$sample.jsonl"
  done
)
```

Keep three valid runs in each mode per release. Record the real hotkey, active-to-quiet-to-wake transition and Settings close with the other G7 evidence. Compare CPU, idle wake-ups and physical footprint according to the epic before recording G7 as passed.

## Test the harness

```sh
python3 -B scripts/test-release-qualify.py
```
