# ADR-0065 — Embedding-cache rows of deleted units are reclaimed after a 24-hour grace

- **Status:** Accepted (maintainer, 2026-12-05; plan approved "as-is")
- **Date:** 2026-12-05
- **Related:** SPEC-0006 §4.2 schema step 10, SPEC-0007-R22, R24, R28, R51;
  plan [`2026-12-05-deleted-file-cache-and-rename-reuse`](../plans/2026-12-05-deleted-file-cache-and-rename-reuse/plan.md)

## Context

The `embedding_cache` holds one vector per `(space_key, embed_key)`. Vector
entries reference it by `embed_key`; nothing references a vector entry from
the cache. Until now cache rows were collected only by whole space (a retired
generation) and by `RemoveRoot`. Deleting a file, re-chunking a modified one,
or replacing an OCR page left every cache row it used on disk forever, so the
store grew with churn.

Pruning at the moment of deletion is wrong for Seeky: a rename or move the
watcher cannot pair arrives as a delete followed by a create, and the create
gets its embeddings for free only because the cache still holds them
(SPEC-0007-R28, gate I5 = 0 passages). The delete commits first.

## Decision

1. Every deletion of a vector entry, except inside `RemoveRoot`, records its
   `(space_key, embed_key)` in `embedding_cache_orphans` with
   `orphaned_at` = now (Unix seconds), in the same transaction.
2. A sweep deletes a cache row only when its orphan record is at least the
   **grace period, 24 hours**, old **and** no vector entry of an instance in
   that space still carries the `embed_key` at sweep time. The orphan record
   is dropped either way. A row referenced again is never deleted.
3. The sweep runs inside the single writer in batches of at most **1,000**
   orphan records per transaction; it is issued when the semantic lane is
   idle, after a reconcile, and at most once per hour otherwise.
4. `RemoveRoot` keeps its immediate prune (the whole root is gone on purpose),
   using the same indexed reference check, and clears matching orphan rows.
5. On a store upgraded from schema 9, a one-time backfill records every cache
   row no vector entry references as an orphan with `orphaned_at` = the
   backfill time, so the grace period also protects rows orphaned just before
   the upgrade.
6. The grace period and batch size are provisional defaults; changing them
   needs a superseding ADR.

## Consequences

- Store size after churn returns to what live units need, one grace period
  later; nothing about search results changes (search never reads orphaned
  cache rows).
- An unpaired rename, a cut-and-paste done in two steps, or a move out of an
  indexed folder and back within 24 hours still embeds nothing.
- Each vector-entry delete costs one extra indexed upsert; re-committed files
  also write orphan rows for passages that are immediately referenced again.
  The sweep discards those without deleting anything.
- Database file size does not shrink by itself: freed pages are reused by
  SQLite; returning them to the OS (VACUUM) is out of scope.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Prune immediately on delete | A delete-then-create move would re-embed every passage (breaks I5 and R28). |
| Reference count on `embedding_cache` | Every commit, re-chunk, and generation path must keep it exact; one missed path leaks or drops a live row. |
| Periodic full anti-join only | `created_at` is not the time a row lost its last reference, so freshly orphaned old rows would be swept at once; a full scan on a timer costs I/O for nothing. |
| 1 hour or 7 days grace | 1 hour is shorter than an app restart between a cut and a paste; 7 days keeps more dead data for no observed benefit. Revisit with the plan's churn report. |
