# ADR-0096 — Verify the store behind the window, not in front of it

- **Status:** Accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23, ADR-0029; plan `2026-12-22-large-index-responsiveness`); decision 3 superseded in part by [ADR-0097](0097-status-is-read-not-computed.md); the consequence that nothing rebuilds an index with damaged pages superseded by [ADR-0122](0122-a-damaged-index-is-rebuilt-on-request.md)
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

On the same store, the page check is two different checks. Without the FTS5
module on the connection, `quick_check(1)` takes 9.6 s. The rest is the
integrity method of FTS5, which SQLite runs for every virtual table.

Two defects weigh on the decision:

- Damage that only touches the FTS5 index makes the whole store `Corrupt`, so
  Seeky does not open, although that index can be rebuilt from the passages.
- Nothing in the engine calls `rebuild_invalid_instances`. A vector instance
  that fails its checksum stays invalid, and semantic search stays off.

## Decision

1. **Opening does no work proportional to the index.** The engine opens the
   store with its checks deferred and runs them on one background thread. A
   caller that does not ask for this (tools, tests) keeps the open it has today:
   the full `quick_check(1)`, the checksums, and no rebuild of a damaged
   instance.
2. **After an unclean stop, search works while the pages are checked; indexing
   waits.** Until the page check passes, the engine starts no write of its own:
   the lanes are paused with the reason `verifying`, and every reconcile,
   watcher change, backfill, class sweep, and generation resume waits. User
   commands are not held; the jobs they queue wait like the others. The open
   itself keeps two small writes: it deletes expired history (SPEC-0002-R59) and
   marks a vector instance `invalid` when one of its files is missing or short.
   A shutdown still rewrites the small history table after a deletion, checked
   or not, because a deleted search must not stay readable in the file
   (SPEC-0002-R55). What still fails the open at once: a file that is not a
   database, an unknown or newer schema, and damage in a page that the open
   reads, reported as `Corrupt { Database }`. A file whose length does not match
   its header is checked before the open returns.
3. **A schema migration never runs on unchecked pages.** After an unclean stop,
   a store that needs one is checked before `Store::open` returns.
4. **The page check is `PRAGMA quick_check(1)` without the FTS5 method.** It runs
   on a read-only connection of its own whose virtual-table modules were removed
   (`sqlite3_drop_modules`), so SQLite still checks every B-tree, the shadow
   tables, the freelist, the pointer map, and unreferenced pages, and skips only
   the integrity method. That method runs after the page check, with the lanes
   working.
5. **Damaged pages end indexing for the run and are reported.** Damage is a
   report other than `ok`, the SQLite codes for a corrupt file or a file that is
   not a database, and an I/O error while a page is read. The engine's own writes
   stay stopped, health carries the typed issue `database_damaged` until the
   application closes, and a marker file makes the next open check every page
   before it returns, which then reports `Corrupt` as today. The checks repair,
   move, or delete nothing (R18). User commands are still accepted, except that a
   request to index is refused with `Corrupt { Database }` instead of waiting for
   lanes that will not run. Any other error, for example a lack of memory, says
   nothing about the pages: there is no marker, the lanes stay paused, and the
   engine checks again a minute later.
6. **A damaged FTS5 instance or vector instance is repaired by itself.** It is
   marked `invalid`, so only its retriever is unavailable, and it is rebuilt
   from the passages or from the embedding cache. An instance that an earlier
   run left invalid is rebuilt too.
7. **Vector segments are hashed in the background, once per open.** The open
   checks presence, size, sequence, and the manifest. The list of files comes
   from the component's own manifest, which is replaced atomically with them, and
   not from `GENERATION.json`, which is written after it, so a kill between the
   two writes does not count as damage. Until the hashes pass, commits add
   segments and merge none: a merge would copy damaged rows into a new file with
   a fresh checksum.
8. **The clean-shutdown stamp means "checked".** It is written only when no
   check of the pages or of FTS5 is pending, none has failed without a completed
   repair, and the recovery of decision 9 went through. Quitting early costs a
   new background check, never a skipped one.
9. **Recovery waits for the page check.** After an unclean stop, the outbox
   replay, garbage collection, and dead-row pruning run after it passes and
   before the lanes start. Until then the outbox keeps what a commit owes to the
   vector segments. A lexical table with the wrong number of rows is marked
   `invalid` there and rebuilt with the others (decision 6). A step that fails,
   also because the disk is full, does not keep indexing stopped.
10. **The cache sweep finds the distinct spaces with one index seek each** and
    deletes only stale ones, instead of reading every cache row.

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
  check: 10 s for 11.5 GB here, longer on a slow disk. Today the whole
  application waits for longer than that.
- Removing the modules needs one `unsafe` call into SQLite, in an audited module
  of its own.
- Each check holds one read snapshot, so the write-ahead log can grow meanwhile.
  During the page check the lanes are stopped, so it grows only by user commands.
  During the FTS5 method the lanes write; the log is truncated afterwards.
- A rebuild of a large instance holds the writer. It only happens when the
  instance is damaged, a state in which Seeky does not open or loses semantic
  search today. Closing the application ends the rebuild; the instance stays
  `invalid` and the next run starts it again.
- Nothing in the product rebuilds an index with damaged pages. The next open
  reports `Corrupt`, as it does today, and the user has to remove the index by
  hand. An action on the startup failure screen that rebuilds it is a follow-up.
- While the lanes work, a commit that touches a damaged FTS5 instance can fail
  until the instance is rebuilt, and its job can use up its attempts.
- An older build leaves an FTS5 instance `invalid` when a newer one marked it and
  was closed before the rebuild: text search is off there until the newer build
  runs again.
- Vector segments written before checksums were recorded are checked for presence
  only, until a merge rewrites them.
- Additive contracts: the pause reason `verifying`, the health issue kind
  `database_damaged`, and the marker file. An older build ignores the marker
  and, without a stamp, checks every page itself.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep the page check in the open, only without FTS5 | Still 10 s in front of the window on a fast disk |
| Block search as well until the check passes | The user waits the same time as today, in front of a window that does nothing |
| Drop the check and rely on the write-ahead log | It is the only guard against external truncation and bit rot (ADR-0095) |
| One full `quick_check` in the background | It cannot tell repairable FTS5 damage from page damage, and the lanes would wait for the FTS5 method as well |
| `quick_check("<table>")` per ordinary table | A partial check: it misses the freelist, unreferenced pages, and a page that two tables share; it also took 18.3 s against 9.6 s |
| Stamp the database during indexing | Needs a checkpoint with drained lanes, which a large backlog does not offer |
| Hash vector segments only after an unclean stop | Would lose the detection of damage that happens while Seeky is closed |

## Evidence

- Baseline: [report](../benchmarks/results/2026-12-23-large-index-baseline/report.md).
- `quick_check(1)` with the modules removed, warm cache: 9.6 s on the same store;
  0.6 s against 2.5 s with FTS5 on a store of 300,000 passages.
- After Waves 1 and 2:
  [report](../benchmarks/results/2026-12-23-large-index-waves-1-2/report.md).
  `Engine::open` on that store takes 48 to 56 ms, after a clean stop and after a
  kill; the lanes are released within 12 s of the open after a kill.
