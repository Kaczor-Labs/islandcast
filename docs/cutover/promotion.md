# Promote the qualified native release

[Release gates](https://github.com/Kaczor-Labs/islandcast/issues/198) for [qualification](https://github.com/Kaczor-Labs/islandcast/issues/209) and the [rollback rehearsal](rollback-rehearsal.md) apply to one signed candidate archive. Record the clean source SHA, signed archive hash, version and exact shipping path in the release evidence.

## Check the gates

| Gate | Required evidence |
| --- | --- |
| G1 | All 34 rows in the [parity ledger](parity.md) pass with an owner, fixture and pass condition. |
| G2 | ABI and consumers pass, including Linux with storage disabled, Swift strict concurrency, teardown, cancellation, malformed input and the sanitizer soak. The final signed binary passes the linkage check. |
| G3 | The bundled SQLite version and source ID match. Fresh and legacy stores open indexed. Secure-delete, trigram search beyond the resident window, WAL recovery, backup format 2 and the legacy read all pass. |
| G4 | All four privacy services pass the signed same-path upgrade, deny, grant and revoke cases. Real operations succeed with existing grants. |
| G5 | Speech uses one lease authority. Preemption, busy response, cancellation, worker reap and host death all pass. |
| G6 | The owner accepts the visible behavior on the signed candidate. Focus, IME, VoiceOver, motion, display, Spaces and full-screen checks pass. |
| G7 | On the matching Mac, the candidate matches or improves idle CPU and wake-ups and reduces physical memory across all three modes. |
| G8 | The host stays below 100 MB during jobs and returns to its starting footprint. Worker peaks and the Dictation p50 and p95 comparisons are recorded. |
| G9 | Failure injection preserves existing outputs and leaves no stale completion or orphan. Both directions of the signed rollback rehearsal pass. A format change needs a tested reversible migration before rehearsal. |

## Obtain approval and promote

1. Confirm all cutover work is integrated into `native-cutover`. Confirm the promotion head still matches the qualified source and that required checks and reviews pass. Repeat qualification on any replacement candidate.
2. Show the actual signed candidate to the owner. Obtain approval of the visible change and explicit approval to promote that exact source SHA and archive hash. Keep the signed GPUI reference and its matching source revision available for recovery.
3. After approval, use a single pull request from `native-cutover` to `main` with the gate results and the rehearsal evidence reference. Use a merge commit so the promotion has a single source revert. Release the qualified archive through the normal release process after the merge. Record the promotion merge SHA, the previous release and the promoted release.
4. When retiring `crates/ui` and `crates/app` in the cutover cleanup pull request, remove `.agents/skills/gpui-kit`, `.agents/skills/gpui-kit-design-guides`, their rows and crate-version note in `.agents/skills/README.md`, the legacy `gpui-kit` row in `AGENTS.md`, `.claude/rules/ui.md`, and the legacy `gpui-kit` branch in `.agents/hooks/require-skills.py` and `scripts/test-require-skills.py`.

## Undo a promotion

1. Stop the rollout and record the failing gate or regression. Quit the candidate and reap its jobs. Preserve the data and its sidecars. Follow the rehearsed rollback to put the signed GPUI release back at the shipping path. Check indexed history, downloads, settings, backups, handlers and privacy grants with the data the candidate left behind.
2. Use the rehearsed reverse migration if the shipped change requires one. Preserve a full copy of the current data before a migration or restore. Recover from a pre-promotion backup only if necessary and account for writes since it was taken.
3. Open a revert pull request against `main`. Revert the promotion merge with its first parent as the mainline and publish the retained GPUI release through the same release process with the owner's approval. Preserve main's history and record the revert SHA and restored release.

```bash
git revert -m 1 "${PROMOTION_MERGE_SHA:?set the recorded promotion merge SHA}"
```
