# Bound the full-text merge and the exit wait

- **Status:** done
- **Owner:** llm:claude-opus-5-6
- **Approved:** 2026-12-23, delegated: llm:claude-opus-5-6@revision-unavailable (ADR-0029), a separate session that did not write it
- **Updated:** 2026-12-23
- **Branch:** plan/2026-12-23-bounded-fts-merge
- **Records:** ADR-0098 (new: a delete does not merge the full-text index), ADR-0099 (new: an exit has a limit), SPEC-0006 R66 to R69, SPEC-0007 R38 (amended) and R65 to R67, SPEC-0002 R14, R48 and R55 (amended)

## Current state

- **Next:** none. All waves are complete; the plan is `done`. The new build of
  0.7.7 belongs to `2026-12-23-release-0-7-7`.
- **Work in progress:** none
- **Verify before continuing:** `cargo test -p seeky-store -p seeky-engine`
- **Notes for the next agent:** the branch starts from
  `main` with PR 224 merged (D1). The figures under **Measurements** came from a throwaway program that
  runs SQL on a copy of a real index with the bundled SQLite 3.54.1.

## Context and goal

A user closed the app and waited almost a minute. Three commits on `main`
removed most of that. What is left has two causes, and neither has a limit:

1. **One commit can rewrite the full-text index.** Removing four files of 27,000
   to 33,000 passages took 1.4 s each, except the fourth: 17.4 s, 16.7 s of
   them in `COMMIT`.
2. **The exit waits for the writer however long it takes.** `Store::shutdown`
   joins the writer thread without a limit, and `Engine::shutdown` joins the
   watch worker and the preview worker without one. SPEC-0007-R38 already asks
   to "finish or abandon the in-flight batch within the configured budget".

**Goal:** what a commit spends on merging does not depend on the size of the
index because rows were deleted, and `Engine::shutdown` returns within a stated
limit without losing committed data or anything the user asked for.

### Root cause of 1

FTS5 merges segments at each flush, and the amount is
`(pages written + rows deleted) × levels`, in units of 64 pages
(`fts5FlushOneHash` calls `fts5IndexAutomerge(p, &pStruct, pgnoLast +
p->nContentlessDelete)`). A deleted row counts as a written page. Removing
27,114 passages from an index of 8 levels allows a merge of about 217,000
pages, twice the whole index. Nothing happens until a merge is due, which a
large delete causes as well: at 10 % deleted rows in a level (`deletemerge`).
The allowance also serves ordinary merges, so turning `deletemerge` off does
not bound it.

### Measurements

Copy of a real index: 34,606 files, 1.23 million passages, 103,579 full-text
pages (423 MB) in the largest level. Workstation with NVMe. The four largest
files, one transaction each, full-text rows only:

| | Commit of the 4th removal | Database after |
|---|---:|---:|
| FTS5 as it is | 15.9 s | 2,703 MB (+374) |
| Deletes not counted (this plan) | 1 ms | 2,329 MB |

The merge that is left waiting, in steps of one transaction each:

| Deleted rows | Pages per step | Steps | Total | Median | p95 | Longest |
|---|---:|---:|---:|---:|---:|---:|
| 11 % | 64 | 873 | 15.9 s | 10 ms | 58 ms | 709 ms |
| 11 % | 256 | 271 | 15.4 s | 43 ms | 142 ms | 190 ms |
| 11 % | 1,024 | 81 | 15.5 s | 177 ms | 263 ms | 817 ms |
| 36 % | 256 | 196 | 8.2 s | 37 ms | 76 ms | 116 ms |
| 95 % | 256 | 26 | 2.9 s | 121 ms | 193 ms | 218 ms |

Full-text search over six queries, five rounds: before the removal 10 ms median
and 51 ms p95; with 11 % deleted rows waiting, 10 ms and 61 ms; after the merge,
6 ms and 23 ms. The database grows by 3 MB when the merge runs in steps.

- The switch that keeps deletes out of the count costs 0.01 ms per command.
- A progress handler stopped a `COMMIT` in the middle of a merge 2.1 ms after
  the flag; the transaction was rolled back and FTS5's integrity check passed.
- An insert still pays for its own pages, and that may go to a waiting merge.
  512 passages right after the removal: 0.9 s. 30,000 passages: 5.8 s, against
  1.5 s with delete merges off.

## Scope and non-scope

- In scope: what a delete costs in FTS5; the merge that this leaves; the limit
  of `Engine::shutdown` and `Store` shutdown; keeping the user's writes when a
  batch is stopped.
- Not in scope: what an insert pays for its own pages (unchanged); a folder
  removal while the app keeps running, which stays one transaction in proportion
  to the folder; making the exit faster when nothing is slow.

## Approach and rejected alternatives

### Wave 1: a delete does not merge (ADR-0098)

The writer counts the rows it deletes from a full-text table in a transaction.
From the 65th on, it sets that table's `automerge` to 0, which makes FTS5 leave
the merge out, and sets it back to 4 before the next insert or before the
commit. Both are in the same transaction, so no commit stores another value.
The first 64 rows keep FTS5's own behaviour: one unit of 64 pages per level, or
two while a merge is unfinished.

The waiting merge runs as `WriteCommand::MergeLexical { pages }` in the idle
ticks that already sweep the cache and vacuum: steps of 256 pages, each its own
transaction, for up to 250 ms per tick and at least 1 s apart, while neither lane
has work, no search and no folder walk runs, and no store check is pending. It
ends when a step finds nothing to do.

| Alternative | Why not |
|---|---|
| `deletemerge` = 0 for good | Does not bound the ordinary merges that the same allowance pays; needs a change in every existing index; an index that is never idle would keep its deleted rows forever |
| `automerge` = 0 for good, all merges by the writer | Reimplements FTS5's balance between inserts and merges; if it lags, FTS5 merges 16 segments at once with no limit |
| Split a removal into several transactions | A file would be half removed for a reader; the merge would cost the same in total |
| Raise `deletemerge` | Moves the same pause to a later commit |

### Wave 2: the exit has a limit (ADR-0099)

- **One deadline.** The steps of `Engine::shutdown` share the budget of
  `indexing.shutdown_budget_ms` (2 s) instead of having one each. A step that
  starts after the deadline gets 100 ms. No step waits without a limit, blocks on a
  full queue, or ends the exit early when it fails.
- **The writer stops.** `Store::shutdown_within(grace)` waits, then raises a flag.
  A SQLite progress handler on the writer's connection reads it and stops the
  statement; the transaction is rolled back. The writer reads it as well before
  each command and before the commit.
- **Each command says what an exit does with it.** An exhaustive `match`, so a new
  command does not compile until it is classified:

  | Class | Commands | On a stopped batch |
  |---|---|---|
  | Finish | `Settings`, `AddRoot`, `SetRootWatching`, `InvalidateInstance`, `EnqueueJobs` of at most 512 jobs, search history | Applied again without the others, in the order submitted, and not stopped |
  | Record | `RemoveRoot` | A `store_meta` row says that the folder is to be removed; the next start finishes it |
  | Abandon | everything else | Rolled back and answered with `WriterClosed`; the job stays pending, or the next reconcile, resume, or sweep does it again |

- **A recorded removal** hides the folder, so nothing lists, counts, walks, or
  watches it, and deletes its queued jobs. The next start finishes it in steps of
  about 4,096 passages and then walks all folders once: a folder inside the
  removed one may have files that the removed one held. Adding the folder again
  deletes the record; that transaction queues the files that were only partly read,
  and the engine queues missing vectors.
- **The rest of the exit counts too.** The last checkpoint, the rebuild of the
  history table, and the stamp are inside the 5 s. A held reader cannot make the
  checkpoint wait once the flag is up. The rebuild that an unfinished exit leaves
  out is noted by the deleting transaction and done by the next exit.
- **If the writer still does not end** (a disk that does not answer), the engine
  returns 5 s after the flag, writes no clean stamp, and keeps the instance lock
  until the process ends. Committed data is safe in the WAL.

| Alternative | Why not |
|---|---|
| `sqlite3_interrupt` from the exiting thread | It can arrive between two statements and be lost, or hit the user's write that just began; the handler runs on the writer's own thread |
| Record every removal before it starts | An ordinary failure (disk full) would have to take the record back, or the folder would vanish later although the user saw an error |
| End the process without waiting | Loses a setting saved just before, and every start would check the whole database |

## Waves

### Wave 0 — Decisions

- [x] S0.1 ADR-0098, ADR-0099, the spec amendments, and their indexes, accepted

**Acceptance:** a delegated reviewer accepts both ADRs and the amendments
(ADR-0029). **Tests:** `spec_tests.py --check`, `plan_status.py --check`.

### Wave 1 — A delete does not merge

- [x] S1.1 Keep deletes out of FTS5's merge allowance
- [x] S1.2 `MergeLexical` steps in the idle ticks

**Acceptance:** the commit of a large removal merges at most one unit of 64 pages
per level (two while a merge is unfinished) at any index size; the idle steps finish the merge; search results
do not change.
**Tests (first):** store `large_delete_commits_without_merging`,
`many_small_deletes_in_one_transaction_do_not_merge`,
`merge_setting_is_restored_after_each_transaction`,
`failed_command_restores_the_merge_setting`,
`insert_after_a_large_delete_still_merges`,
`merge_steps_are_bounded_and_finish`,
`merge_step_changes_no_result_and_no_commit_seq`,
`merge_waits_for_the_store_checks`; engine
`idle_merge_runs_only_when_idle_and_stops_when_nothing_is_due`.
`large_delete_commits_without_merging` first shows that the same delete merges
without the change. `failed_command_restores_the_merge_setting` covers a command
that leaves 0, one that sets 4 and fails, and one that then inserts.
**Budgets:** R1, R3, S1, S2, I1, I2 must hold; the store benchmark covers the
removal and the search latency.

### Wave 2 — The exit has a limit

- [x] S2.1 Record, hide, cancel, and finish a folder removal in steps
- [x] S2.2 `Store::shutdown_within`: stop the batch, keep the user's writes
- [x] S2.3 One deadline for `Engine::shutdown`; finish recorded removals after open

**Acceptance:** with a statement that never ends in flight, shutdown returns; what
was committed is there, a setting submitted before the exit is there, and a
folder removal that was stopped is finished by the next start.
**Tests (first):** store `recorded_removal_hides_the_folder`,
`recorded_removal_is_finished_in_steps`,
`adding_the_folder_again_cancels_its_removal`,
`folder_added_again_finishes_its_partial_files`,
`shutdown_stops_a_statement_that_never_ends`,
`stopped_batch_loses_no_committed_data`,
`user_writes_survive_a_stopped_batch`,
`stopped_folder_removal_is_recorded`,
`recorded_removal_leaves_no_job`,
`exit_commands_are_applied_in_order`,
`short_batch_is_finished_not_stopped`,
`stop_during_a_savepoint_flush_commits_nothing`,
`queued_search_history_is_kept_at_an_exit`,
`shutdown_does_not_block_on_a_full_queue`,
`shutdown_with_a_held_reader_is_bounded`,
`history_rebuild_is_owed_until_it_is_done`,
`commit_with_a_long_outbox_is_never_half_applied`,
`shutdown_returns_when_the_writer_does_not_end`; engine
`engine_shutdown_has_one_deadline`,
`failed_step_does_not_end_the_exit`,
`shutdown_does_not_block_on_a_full_intake`,
`stopped_folder_removal_is_finished_after_reopen`,
`folder_inside_a_recorded_removal_is_indexed`,
`finished_removal_lets_the_new_generation_take_over`,
`folder_added_again_gets_its_missing_vectors`,
`lock_is_kept_when_the_writer_does_not_end`.
The 5 s are a parameter of the test hooks, so that no test waits for them.

### Wave 3 — Evidence

- [x] S3.1 Report with before and after figures; changelog; plan closed

**Acceptance:** `docs/benchmarks/results/2026-12-23-bounded-fts-merge/report.md`
has the removal, the merge steps, the search latency, the database size, and
the exit time, before and after, on the same index copy. The full §5 suite is
green. A pull request is open. Merging and releasing are not steps of this plan; the
maintainer asked for a new build of 0.7.7 once everything is green.

## Affected files and modules

- `crates/seeky-store/src/`: `writer.rs`, `generations.rs`, `lexical_merge.rs` (new), `exit.rs`
  (new), `root_removal.rs` (new), `ocr.rs`, `db.rs`, `jobs.rs`, `reader.rs`,
  `status_rows.rs`, `lib.rs`, `checks.rs`, `history.rs`; `Cargo.toml` (feature `hooks` of `rusqlite`, already used by its
  tests; no new dependency); `tests/shutdown.rs` (new).
- `crates/seeky-engine/src/`: `engine.rs`, `engine/exit_tests.rs` (new),
  `shutdown.rs` (new), `preview.rs`,
  `indexing/scheduler.rs`, `indexing/reconcile.rs`.
- Docs: ADR-0098, ADR-0099, SPEC-0002, SPEC-0006, SPEC-0007, the indexes,
  `CHANGELOG.md`, the report.

**Public contracts (AGENTS.md §4.2)**

- *Engine and store API:* added `Store::shutdown_within` with its result
  `StoreShutdown`, `Store::lexical_merge_due`, `WriteCommand::MergeLexical`,
  `WriteCommand::FinishRootRemovals`, and the scheduler settings
  `indexing.merge.*` (compiled in, not stored).
  `Store::shutdown` keeps its meaning: it drains the queue however long that
  takes; tools and tests use it. `Engine::shutdown` keeps its signature.
- *Persisted:* a `store_meta` row `root_removal:<root id>`, present only after an
  exit stopped a removal, and a row `history_rebuild_due` from the deletion of a
  search to the end of the next exit. Older versions ignore both. No schema change, no FTS5 setting changed, no upgrade
  step. An older version lists the folder of the first row again. If that
  version removes the folder, the next newer start finds nothing to remove and
  deletes the row; if the user keeps the folder there and later goes back to the
  newer version, the folder is removed and has to be added again.
- *Log:* `index.shutdown` keeps its steps and fields.
- *Settings, commands, events, UI:* unchanged.

## Risks and rollback

| Risk | How it would show | Answer |
|---|---|---|
| `automerge` stays 0 | Segments pile up, searches slow down | Set back in the same transaction; a rollback restores it; tested for success, failure, and stop |
| Deleted rows wait long on an index that is never idle | p95 of search +20 % at 11 % deleted rows | Inserts still merge as before and clean up as they go |
| The stop hits a user's write | A setting is lost | The handler acts only while a stoppable batch runs; the user's commands run again alone |
| A command is in the wrong class | Work is lost at exit | Exhaustive `match`; the review checks the table |
| A search runs during a merge step | It waits | Readers never wait for the writer (WAL); a tick ends when a search begins |

Rollback: revert the commits of the wave. Wave 1 stores nothing. After a revert
of Wave 2, a recorded removal is ignored and the folder shows again.

## Open questions

None.

## Decisions

### D4 — What the review asked for (2026-12-23)

- By: llm:claude-opus-5-6, after the delegated review
- The review accepted the approach and asked for five changes before S1.1: every
  wait of the exit inside the limit; the jobs, coverage, and lookups of a recorded
  folder; folders inside a removed one; the order of the commands that an exit
  applies; and the rebuild owed for deleted searches. All five are in the ADRs, the
  requirements, and the tests above, and so are its smaller points.
- Left as it is and stated in ADR-0099: files of a switched-off class in a folder
  that is not reachable at the exit.

### D3 — Delete merges stay on for inserts (2026-12-23)

- By: llm:claude-opus-5-6
- Options: also turn delete merges off while rows are inserted; leave inserts as
  they are
- Chosen: leave them. It costs up to 4.3 s more in one rare case (30,000 passages
  written while a merge waits), and it is what cleans an index that is never
  idle. The cost is in proportion to what the commit writes, as today.
- Revert: set `deletemerge` to 0 in the same place as `automerge`.

### D2 — Two ADRs (2026-12-23)

- By: llm:claude-opus-5-6
- Options: one ADR for both; one each
- Chosen: one each. They can be reverted apart, and `docs/adr/README.md` asks for
  one decision per file.
- Revert: none needed.

### D1 — Start from the branch of PR 224 (2026-12-23)

- By: llm:claude-opus-5-6
- Options: start from `main` and merge later; start from
  `plan/2026-12-22-large-index-wave-3`
- Chosen: the branch, because both plans change `writer.rs`, `lib.rs`, and the
  same spec tables. The maintainer merged PR 224 before the first commit of this
  plan, so the branch was moved to `main` and its pull request targets `main`.
- Revert: none needed.

## Log

- 2026-12-23 — llm:claude-opus-5-6 — plan written.
- 2026-12-23 — llm:claude-opus-5-6 — delegated review: accept with changes; the
  changes are made (D4).
- 2026-12-23 — llm:claude-opus-5-6 — S0.1: a second look accepted the plan, ADR-0098,
  ADR-0099, and the spec amendments, with five wordings that are in.
- 2026-12-23 — llm:claude-opus-5-6 — S1.1: deletes are counted per transaction
  in `lexical_merge.rs`, at all three places that delete rows. The tests fail
  when one of them is left out.
- 2026-12-23 — llm:claude-opus-5-6 — S1.2: the idle merge runs in steps of 256
  pages; `cargo test -p seeky-store -p seeky-engine` passes (416 and 781 tests),
  clippy clean. A due merge is not reported while a store check is owed (R67
  says so now).
- 2026-12-23 — llm:claude-opus-5-6 — S2.1: `RecordRootRemoval` and
  `FinishRootRemovals`; a recorded folder is hidden, takes no file and no job,
  and comes back when it is added again. `cargo test -p seeky-store` passes (421
  tests). R69 stays open until an exit records a removal (S2.2).
- 2026-12-23 — llm:claude-opus-5-6 — S2.2: `Store::shutdown_within` stops the
  writer after the grace through a progress handler and keeps settings, added
  folders, small job batches, and search history; a stopped folder removal is
  recorded. A stop inside the FTS5 flush of a savepoint left the transaction
  open; the writer now rolls back there too. The rebuild that removes deleted
  searches is owed in `store_meta` until it is done. `cargo test` of the store
  (433) and the engine (781) pass.
- 2026-12-23 — llm:claude-opus-5-6 — S2.3: all steps of `Engine::shutdown` share
  one deadline, and the store gets what is left of it, at least 500 ms. A folder
  on a drive that does not answer could still hold the exit through the lock of
  the watchers; stopping them is under the deadline too. Recorded removals are
  finished after an open, and a folder that is added again gets its missing
  vectors. `cargo test -p seeky-engine` passes (788).
- 2026-12-23 — llm:claude-opus-5-6 — review of `cd0937f4` by a separate session:
  nothing blocking, five minor findings, all fixed. A stop could make the next
  open skip the rest of a long vector update; a finished removal did not let a
  waiting generation take over; a folder that was added again stayed unwatched;
  a test could fail on a slow machine; ADR-0099 said that the totals leave the
  folder out.
- 2026-12-23 — llm:claude-opus-5-6 — S3.1: the report has the figures of
  `1243b119` and `cd0937f4` on copies of one real index: the removal of the
  fourth large file 16.6 to 17.0 s before and 1.4 to 1.5 s after, an exit during
  the removal of a folder of 908,000 passages 48.0 and 50.4 s before and 2.4 s
  after, ordinary writes a tie. The full §5 suite is green at `4a3c5193`; only
  documents follow it. Plan done.
- 2026-12-23 — llm:claude-opus-5-6 — the same reviewer checked the fixes at
  `f62bdaa0`: nothing blocking, and the ADR and spec text is accepted. One more
  minor finding is fixed: a vector index that caught up after an exit stayed
  behind the later commits, so a new model could not take over until the next
  file was indexed.
