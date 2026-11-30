# 2026-11-30 — H1: the full 72-hour watcher-churn soak

| Field | Value |
|---|---|
| Work package / spec | WP-8.2 / SPEC-0007-R42, SPEC-0006-R16 |
| Area | hardening (accelerated soak) |
| Hypothesis | 72 simulated hours of watcher churn converge to the live set, never resurrect a removed path, and survive a restart |
| Gate(s) | none (WP-8.2 evidence, not a budget gate) |
| Decision | pass after the removal fix below |
| Commit | the commit that adds this report (`git log --grep "72-hour watcher-churn"`) |
| Hardware | Windows, x86_64, 20 logical cores; no GPU, no NPU |

## 1. What ran

```powershell
$env:SEEKY_SOAK_MINUTES = "4320"
cargo test -p seeky-engine --test soak_watcher_churn `
  watcher_churn_soak_keeps_the_store_consistent -- --test-threads=1
```

`watch_churn_soak_keeps_the_store_consistent` simulates one watcher minute per
cycle: one create, one modify, one rename, one remove, and a duplicate modify
that must coalesce. The full run is 4,320 cycles = 21,600 change events = 72 h.
It asserts, at every minute, that the lexical index's distinct file names equal
the live set, that the removed marker has no hit, that no lane failed, and that
search still serves; after shutdown it reopens the store, reconciles, and
checks the same live set.

## 2. Result

| Run | Result | Time |
|---|---|---|
| first full run, before the fix | **failed at simulated minute 510**: 9 index names vs 8 live, removed marker hits 1 | 125.5 s |
| second full run, after the fix | **passed** | 61.9 s |

The failure was deterministic and reproduced at minute 510 on a second run, so
it is a real event-order defect, not a flaky timeout.

## 3. Root cause and fix

`remove_path` read a pinned snapshot, finished the path's jobs, and deleted the
file rows in separate writer commands. A fast-lane `CommitFile` for the same
path could therefore commit after the snapshot but before the delete: the row
was not in the snapshot's file list, so the delete missed it, and the lane's
commit overwrote the job's `skipped` outcome with `done`.

The fix makes removal one transaction and makes a late commit refuse:

- `WriteCommand::RemovePath { root_id, rel_path }` finishes every job and
  deletes every file row for the path inside one savepoint.
- `CommitFile` and `CommitEmbeddings` call `require_pending_jobs`: a job that a
  removal (or another owner) already finished yields `StoreError::StaleJob`,
  the transaction rolls back, and the lane records `Skipped { Vanished }`.
- The scheduler's `remove_path` submits that one command instead of the
  snapshot-driven loop.

Regression tests: `removal_cannot_be_undone_by_a_late_commit`
(`crates/seeky-store/tests/hardening.rs`) and the full 4,320-minute run above.
The default 12-minute CI slice and the 40-minute local slice stay green.

## 4. Scope

This is the **accelerated** harness: it simulates the churn pattern in bounded
time, not a wall-clock 72-hour process. The real wall-clock run remains a PERF
QUEUE item if the maintainer wants the calendar-time evidence; it adds no
different code path. No `test` split is touched and no ranking number is
produced.
