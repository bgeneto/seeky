# ADR-0099 — An exit has a limit, and keeps what the user asked for

- **Status:** Accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23, ADR-0029)
- **Date:** 2026-12-23
- **Related:** [ADR-0095](0095-startup-critical-path.md) (clean-shutdown stamp), [ADR-0096](0096-background-store-verification.md), [ADR-0098](0098-a-delete-does-not-merge-the-full-text-index.md), SPEC-0002 R14 and R48, SPEC-0006 R68 and R69, SPEC-0007 R38, R66 and R67, plan `2026-12-23-bounded-fts-merge`

## Context

SPEC-0007-R38 asks the exit to finish or abandon the batch in flight within
`indexing.shutdown_budget_ms` (2 s). As built, each step of `Engine::shutdown`
has that budget for itself, the watch and preview workers are joined without a
limit, and `Store::shutdown` waits until the writer has done all it was given. A
large batch then keeps the process alive after the user chose Exit: 49.9 s in one
measured case. A user who sees that ends the process, which loses the clean
stamp and makes the next start check the whole database.

Almost all of the writer's work can be done again: a job stays pending until the
transaction that completes it. A few commands cannot, because only the user can
repeat them.

## Decision

1. **One deadline.** All steps of `Engine::shutdown` share the budget. A step that
   starts after the deadline waits at most 100 ms. No step waits without a limit
   or blocks on a full queue, and a step that fails does not end the exit early.
   A worker that does not end is left behind, as a session worker is today.
2. **The writer is stopped, not waited for.** The store waits for what is left of
   the budget, and at least 500 ms. Then it raises a flag that a progress handler on
   the writer's connection reads. SQLite ends the statement and the transaction is
   rolled back. The writer also reads the flag before each command, before a
   commit, and before what follows a commit (high-DF refresh, external applier,
   vacuum). A transaction that is already committed stays.
3. **Every write command belongs to a class**, in one exhaustive `match`:
   - *finish*: `Settings`, `AddRoot`, `SetRootWatching`, `InvalidateInstance`,
     `EnqueueJobs` of at most 512 jobs, and the search history. They are short. After
     a stopped batch they are applied again without the others, and the flag does
     not stop them.
   - *record*: `RemoveRoot` (decision 4).
   - *abandon*: all others. They are rolled back and answered with `WriterClosed`.
     Their job stays pending, or the next reconcile, build resume, sweep, or open
     does the work.

   Finish and record commands keep the order in which they were submitted, so that
   removing a folder and adding it again ends with the folder.
4. **A folder removal that was stopped is recorded and finished by the next
   start.** The record is a `store_meta` row, `root_removal:<root id>`; the same
   transaction deletes the folder's queued jobs. From then on the store does not
   list the folder, so nothing walks, watches, or shows it, and refuses files
   for it. The totals of files and passages include it until its files are gone.
   After the next open, and after a pending page check, the engine removes it in
   transactions of about 4,096 passages; an exit loses at most the one in
   flight. Then it walks all folders once, because a folder inside the removed
   one may have files that the removed one held. Adding the folder again deletes
   the record, turns watching on as for a new folder, and keeps the files that
   are left; the same transaction queues the files that were only partly read,
   and the engine queues missing vectors. A removal that fails for another
   reason is not recorded: the user sees the error, as today.
5. **The store returns no later than 5 s after the flag**, including its last
   checkpoint, which does not wait for readers then. If the writer still runs, the
   store writes no clean stamp, and the engine keeps the instance lock until the
   process ends, so that no other process opens a store with a live writer. When
   the exit cannot finish the rebuild that removes deleted searches from the file
   (SPEC-0002-R55), or the checkpoint after it, because the writer still runs or a
   reader holds the WAL, that work is owed: the deleting transaction has noted it in
   `store_meta`, and the next exit does it.
6. **`Store::shutdown` without a limit stays** for tools and tests that need every
   command applied.

With the budget of 2 s the limit is 8 s: 2 s, at most 0.5 s for steps after the
deadline, 0.5 s for the writer, and 5 s if the disk does not answer. Without that
last case it is 3 s plus the time of the user's own short writes.

A new write command must be classified. It is forbidden to abandon a command that
only the user can repeat, and to answer it as done.

## Consequences

- Up to one batch of indexing work is done again after an exit that stopped it. The
  embedding cache keeps what earlier batches committed.
- Between the next start and the end of a recorded removal, searches can still find
  files of that folder, but not open or preview them, because the folder is no
  longer listed. A folder of 908,000 passages took two and a half minutes. If a
  page check is due, it comes first.
- Switching a file class off removes its files in batches. An exit drops the
  batches that are left, as today, and the next walk removes the rest. A folder
  that is not reachable (a drive that is unplugged) is not walked, so its files stay
  until it is back.
- An older version does not know the record: it lists the folder again. If the user
  keeps it there and later returns to a newer version, the folder is removed and
  has to be added again.
- The progress handler runs every 1,000 virtual machine steps of the writer. Its cost
  is measured in the report.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| `sqlite3_interrupt` from the exiting thread | It can fall between two statements and be lost, or hit a user's write that just began |
| Record each folder removal before it starts | An ordinary failure would have to take the record back, or the folder would vanish later although the user saw an error |
| Make every folder removal run in steps | Changes what a removal promises while the app runs (all or nothing); can follow later on the same code |
| End the process without waiting | Loses a setting saved just before, and every start would check the whole database |
| A longer budget | Only moves the limit; the work is not lost by stopping |

## Evidence

Plan `2026-12-23-bounded-fts-merge` and the report
`docs/benchmarks/results/2026-12-23-bounded-fts-merge/report.md`. A progress handler
stopped a commit in the middle of a full-text merge 2.1 ms after the flag, and
FTS5's integrity check passed afterwards.
