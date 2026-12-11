# ADR-0095 — Keep first paint and store open independent of database size

- **Status:** Accepted (maintainer direction, 2026-12-11; plan `2026-12-11-startup-critical-path`)
- **Date:** 2026-12-11
- **Related:** [ADR-0049](0049-cpu-ocr-default-ppocrv6-tiny.md) (post-paint model activation), [ADR-0070](0070-query-time-high-df-lexical-pruning.md) (decision 5 superseded here), SPEC-0006 R18 and R44, SPEC-0014 §4.5 and R13, plan `2026-12-11-startup-critical-path`

## Context

A 0.7.5 first window paint on a field store took 2.17 s; a launch-at-login run
after an unclean system shutdown took 9.36 s. The store was 10,413 files,
251,754 passages, 851,811 FTS terms, and 625,827,840 bytes (76,395 × 8 KiB
pages). Startup must stay useful as the index grows; it must not be dominated
by work proportional to the page count or the FTS vocabulary.

A release-build reproduction on a copy of the store (`Store::open` +
`Store::shutdown`) measured:

- `Store::open` 1.649 s on a clean stamp; 4.564 s without one.
- `PRAGMA quick_check(1)` 2.892 s when the previous run did not leave the
  clean-shutdown stamp.
- `store.snapshots_and_total` 1.474 s, essentially all of it
  `high_df::refresh_active`; with `SEEKY_HIGH_DF_RATIO=1.0` the same open took
  0.177 s (verify 63 ms, garbage collection 107 ms).
- The high-DF set at the 50 % threshold contained **one** term for the whole
  851,811-term vocabulary.
- After a full reindex the FTS index had 16 segments; an `optimize` on a copy
  reduced the scan from 2.84 s to 0.84 s (two passes) with the same term
  count. The 0.7.5 code did not add the scan; the corpus state made it worse.

Tauri creates configuration windows before the `setup()` hook, but the
frontend's `window.show()` and the engine state registration run after
`Engine::open`. The webview is hidden until `setup()` returns, so both scans
are on the first-paint critical path.

## Decision

1. **First paint does not wait for the engine.** The shell registers a
   `StartupGate` before any blocking work, returns from `setup()`, and opens
   the provisioner and engine on a background thread. The window shows a
   localized startup surface immediately; the frontend mounts the application
   only after the new `await_engine_ready` command resolves. `--autostart`
   still suppresses the show (SPEC-0014-R110), and a failed open surfaces the
   failure in the startup surface instead of leaving a hidden or blank window.
   Installed models are still activated only after the window is visible
   (ADR-0049).
2. **The high-DF set is a validated, persisted memo, not an open-time scan.**
   ADR-0070 decision 5's "never persisted ... refreshed at startup" is
   superseded. The store keeps one small `store_meta` row per in-SQLite
   lexical instance (`high_df_v1:<instance_id>`) holding the folded terms and
   the unit count they were built from. `Store::open` loads a row only when
   the instance still exists and its current unit count is inside the existing
   20 % refresh band; a missing, unparseable, or stale row starts empty and
   never fails the open. The writer refreshes the set on the same schedule as
   before and rewrites the row; `Engine::open` queues a cold or stale row for
   an asynchronous warm through `WriteCommand::WarmHighDf`. Searches that arrive before
   the warm completes run unpruned: exact, with no change to matches, only a
   slower `OR` walk for high-DF terms. The search path still performs no SQL
   to decide what to prune, and the ratio, threshold, minimum corpus size, and
   20 % band are unchanged.
3. **A verified idle checkpoint refreshes the clean-shutdown stamp.** The
   store writes the stamp on an explicit shutdown today. It shall also write
   it after a successful `PRAGMA wal_checkpoint(TRUNCATE)` on the writer
   connection while the indexer lanes are drained and no query or reconcile
   walk is active, at most once per 5 minutes. The stamp is unchanged in
   format; `Store::open` skips `quick_check(1)` only when the WAL is empty and
   the file length, mtime, change counter, and schema version match. A crash
   with a non-empty WAL, an external edit, a truncation, or a nonzero
   `wal_checkpoint` result still forces `quick_check(1)`. The check is never
   removed; it is removed from the normal idle-shutdown path.

## Consequences

- A normal launch reaches the splash without any database-proportional work;
  the application mounts after the store opens. On the measured field store,
  a clean open falls from 1.649 s to ≤ 0.25 s once the memo exists, and an
  idle-shutdown launch no longer pays the 2.9–6.7 s `quick_check`.
- The first launch after an upgrade, a generation switch, a >20 % corpus
  change, or a corrupted memo warms the set asynchronously; searches during
  that window are correct but may walk more postings. This is the same
  conservative behavior ADR-0070 already accepts between refreshes.
- The memo is derived data: deleting it is always safe and only costs one
  warm. It holds folded tokens already present in the FTS index; it holds no
  paths, document text, or user identifiers, and it is written only inside
  the data directory.
- A process killed while indexing still pays `quick_check` on the next open;
  that is the recovery path, not the steady state. A process killed after an
  idle checkpoint does not.
- The `await_engine_ready` command is additive to the Tauri surface. Existing
  commands keep their names, arguments, and results, but they are only
  registered as usable to the UI after the gate resolves; the typed API and
  its inventory test are updated with the new command.
- No schema version changes. Older builds ignore the new `store_meta` keys and
  the unchanged `.clean-shutdown` file format. Rolling back the code leaves a
  harmless memo behind.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep the high-DF scan at open and only move it off the main thread | Every launch still spends 1.5 s (5–10 s at 1 M passages) on the writer thread; the memo removes the recurring cost entirely |
| Persist the high-DF set without instance/unit validation | A stale set could prune a term that has become informative; validation against the existing 20 % band keeps the accepted tolerance |
| Run `quick_check` in the background on every open and show the shell immediately | Search would be available before the database is trusted, and a corrupt file could be read; the idle stamp avoids the scan only when the file is provably checkpointed |
| Drop `quick_check` entirely and rely on WAL recovery | It is the only guard against external truncation/bit rot that the size/mtime/change-counter check misses; the hardening tests require it |
| Show the window at the top of `setup()` before the theme is applied | White or wrong-theme flash, forbidden by SPEC-0014-R13; the gate preserves the theme/render/show contract |
| Poll a startup status command from the splash | Adds needless IPC and a polling loop; a blocking `spawn_blocking` command resolves once |

## Evidence

- Plan `2026-12-11-startup-critical-path` Context and Wave 1/5 report:
  `docs/benchmarks/results/2026-12-11-startup-critical-path/report.md`.
- Field log phases: `setup.enter` → `setup.engine_open` 1.54–1.69 s,
  `setup.done` → `window.became_visible` ~100 ms, launch-at-login total
  9.36 s; `store.quick_check` 2.9 s in the harness and 3.5–6.7 s in the field.
- FTS fragmentation experiment: 2.84 s → 0.84 s on a copy after `optimize`,
  851,811 terms before and after.
