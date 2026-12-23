# ADR-0098 — A delete does not merge the full-text index; idle steps do

- **Status:** Accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23, ADR-0029)
- **Date:** 2026-12-23
- **Related:** [ADR-0066](0066-compact-sqlite-v11-storage.md) (contentless FTS5 with `contentless_delete=1`), [ADR-0065](0065-embedding-cache-orphan-grace.md) (idle cache sweep), [ADR-0099](0099-an-exit-has-a-limit.md), SPEC-0006 R66 and R67, SPEC-0007 R65, plan `2026-12-23-bounded-fts-merge`

## Context

One writer transaction holds the store's only writer: while it commits, no
folder can be added, no setting saved, and the app cannot close. On a copy of a
real index with 1.23 million passages, removing one file of 27,114 passages held
it for 17.4 s, 16.7 s of them in `COMMIT`.

FTS5 merges its segments a little at each flush. The allowance is `(pages
written + rows deleted) × levels`, in units of 64 pages: one deleted row counts
as one written page. A large removal therefore both makes a merge due (at 10 %
deleted rows in a level) and allows all of it at once, whatever the size of the
index.

## Decision

1. **Deletes do not add to the merge allowance.** From the 65th row that a
   transaction deletes from a full-text table, the writer runs the deletes with
   that table's `automerge` at 0. It sets 4 again before the next insert into the
   table, and always before the commit. The first 64 rows keep FTS5's own
   behaviour, which is one unit of 64 pages per level (two while a merge is
   unfinished: FTS5 then counts a row in the input and in the output).
2. **The stored FTS5 settings stay at their defaults** (`automerge` 4,
   `deletemerge` 10, `usermerge` 4, `crisismerge` 16) after every commit. There is
   nothing to migrate, and an older version reads the index as before.
3. **The merge that is left runs in idle steps.** `MergeLexical` merges about 256
   pages (one term is never split) in a transaction of its own. The idle tick
   runs steps for up to 250 ms, then pauses for at least 1 s, and only while
   neither lane has work, no search and no folder walk runs, no store check is pending, and the engine is not
   stopping. A merge is looked for once after the store opens and after each
   transaction that deleted rows, until a step finds nothing to do.
4. **A merge step is not a commit for readers.** It changes no result and does not
   advance the commit sequence.
5. **Inserts are unchanged.** They pay for the pages they write, and that may go
   to a merge that waits.

It is forbidden to delete rows of a full-text table outside the writer's
counting, except where the whole table is emptied or dropped.

## Consequences

- The commit that took 15.9 s takes 1 ms, and the file does not grow by the size
  of the index during the merge (3 MB instead of 374 MB).
- The merge costs the same in total, about 15 s at this size, in 271 steps of
  43 ms (median) and 190 ms (longest). A user's command waits for one step at
  most.
- Until it has run, a full-text search has 20 % more latency at p95 with 11 %
  deleted rows (61 ms against 51 ms), and the pages of the deleted rows stay in
  the file. On an index that is never idle, only the inserts merge.
- A commit that inserts very much while a merge waits still takes seconds: 30,000
  passages took 5.8 s instead of 1.5 s.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| `deletemerge` = 0 for good, delete merges only in idle steps | The same allowance also pays ordinary merges, so a commit stays unbounded; every existing index has to be changed; an index that is never idle keeps its deleted rows |
| `automerge` = 0 for good, all merges by the writer | The writer would have to balance inserts and merges itself; when it lags, FTS5 merges 16 segments at once with no limit |
| Raise `deletemerge` | The same pause, later |
| Several transactions per file | A reader could see half a file, and the total is the same |

## Evidence

Measured with the bundled SQLite 3.54.1; the figures are in the plan and in the
report `docs/benchmarks/results/2026-12-23-bounded-fts-merge/report.md`. The
allowance is in `fts5FlushOneHash` and `fts5IndexAutomerge` of that version.
