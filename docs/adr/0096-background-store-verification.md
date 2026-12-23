# ADR-0096 — Verify the store behind the window, not in front of it

- **Status:** Proposed (plan `2026-12-22-large-index-responsiveness`, S2.1)
- **Date:** 2026-12-23
- **Related:** [ADR-0095](0095-startup-critical-path.md) (decision 3 superseded in part here), [ADR-0066](0066-compact-sqlite-v11-storage.md), [ADR-0092](0092-watcher-safety-and-typed-health-issues.md) (typed health issues), SPEC-0006 R18, R19 and R60, SPEC-0007 §4.4, SPEC-0014 R35 and R36, budget R5

## Context

R5 allows 1.5 s for a cold start. `Store::open` still does four things whose
cost grows with the index. On a synthetic store of 133,170 files, 4,588,446
passages and 11.5 GB, on a fast NVMe machine with a warm file cache
([baseline](../benchmarks/results/2026-12-23-large-index-baseline/report.md)):

| Work in `Store::open` | After a clean stop | After a kill |
|---|---:|---:|
| `PRAGMA quick_check(1)` | skipped | 45.6 s |
| Embedding-cache sweep in the garbage collection | 1.7 s | 2.1 s |
| Vector segment checksums | 0.5 s | 0.8 s |
| Dead index row pruning | skipped | 0.5 s |

ADR-0095 removed the page check from the normal shutdown path and kept it on the
window's critical path after a kill. A large index makes a kill likely: indexing
runs for hours, and the idle stamp is only written once the lanes are drained.

Timed table by table on the same store, the page check is two different checks.
The B-trees of all ordinary tables take 18.3 s. The other 31.1 s are the
integrity method of FTS5, which SQLite runs for every virtual table.

Two defects weigh on the decision:

- Damage that only touches the FTS5 index makes the whole store `Corrupt`, so
  Seeky does not open, although that index can be rebuilt from the passages.
- Nothing in the engine calls `rebuild_invalid_instances`. A vector instance
  that fails its checksum stays invalid, and semantic search stays off.

## Decision

1. **Opening does no work proportional to the index.** The engine opens the
   store with its checks deferred and runs them on one background thread. A
   caller that does not ask for this (tools, tests) gets every check before
   `Store::open` returns, as today.
2. **After an unclean stop, search works while the pages are checked; indexing
   waits.** The lanes and the startup reconcile stay stopped, with the pause
   reason `verifying`, until the page check passes. User commands are not held.
   What still fails the open at once: a file that is not a database, one that is
   shorter than its header says, and an unknown or newer schema.
3. **A schema migration never runs on unchecked pages.** After an unclean stop,
   a store that needs one is checked before `Store::open` returns.
4. **The page check runs per ordinary table**, shadow tables and
   `sqlite_schema` included, and not the integrity method of FTS5. That method
   runs after the page check, with the lanes working.
5. **Damaged pages end indexing for the run and are reported.** The lanes stay
   stopped, health carries the typed issue `database_damaged`, and a marker file
   makes the next open check every page before it returns, which then reports
   `Corrupt` as today. Nothing is repaired, moved, or deleted by itself (R18).
6. **A damaged FTS5 instance or vector instance is repaired by itself.** It is
   marked `invalid`, so only its retriever is unavailable, and it is rebuilt
   from the passages or from the embedding cache. An instance that an earlier
   run left invalid is rebuilt too.
7. **Vector segments are hashed in the background, once per open.** The open
   checks presence, size, sequence, and the manifest. A file that a compaction
   replaced meanwhile is not damage.
8. **The clean-shutdown stamp means "checked".** It is written only when no
   check of the pages or of FTS5 is pending or has failed. Quitting early costs
   a new background check, never a skipped one.
9. **Recovery that deletes rows waits for the page check.** After an unclean
   stop, garbage collection and dead-row pruning run after it passes.
10. **The cache sweep looks up the distinct spaces through the primary key** and
    deletes only stale ones, instead of reading every cached vector.

This supersedes the part of ADR-0095 decision 3 that forces the page check to
finish inside `Store::open`, and its rejection of a background check. The rest of
ADR-0095 stands, including the rule that the check is never removed.

## Consequences

- The time to a usable window no longer depends on the index size or on how the
  last run ended.
- After a kill, a search can read a page before the check reaches it. SQLite
  reports a malformed page as an error, which the engine returns as a typed
  failure. A page that is wrong and still well formed could give a wrong result
  until the check ends. The index is derived data and no user file is involved.
- Indexing after a kill starts later than the window, by the time of the page
  check: 18 s for 11.5 GB here, longer on a slow disk. Today the whole
  application waits for longer than that.
- A check per table cannot see a page that two tables share, unless its content
  breaks one of them. The freelist is checked through `sqlite_schema`.
- Each check holds a read snapshot, so the write-ahead log can grow meanwhile.
  One statement per table bounds this.
- A rebuild of a large instance holds the writer. It only happens when the
  instance is damaged, a state in which Seeky does not open or loses semantic
  search today.
- Additive contracts: the pause reason `verifying`, the health issue kind
  `database_damaged`, and the marker file. An older build ignores the marker
  and, without a stamp, checks every page itself.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep the page check in the open, only without FTS5 | Still 18 s in front of the window on a fast disk |
| Block search as well until the check passes | The user waits the same time as today, in front of a window that does nothing |
| Drop the check and rely on the write-ahead log | It is the only guard against external truncation and bit rot (ADR-0095) |
| One full `quick_check` in the background | Same coverage as today, but it cannot tell repairable FTS5 damage from page damage, and holds one read snapshot for its whole run |
| Stamp the database during indexing | Needs a checkpoint with drained lanes, which a large backlog does not offer |
| Hash vector segments only after an unclean stop | Would lose the detection of damage that happens while Seeky is closed |

## Evidence

- Baseline: [report](../benchmarks/results/2026-12-23-large-index-baseline/report.md).
- Per-table timing on the same store, warm cache: `passages` 10.0 s,
  `embedding_cache` 5.0 s, the FTS5 data table 2.1 s, `vector_entries` 0.6 s,
  all other ordinary tables 0.7 s; the FTS5 integrity method 31.1 s.
- The report after Waves 1 and 2 is committed with the plan before it lands.
