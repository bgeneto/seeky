# Give idle memory back, and let code folders reach 100 %

- **Status:** done
- **Owner:** llm:claude-opus-5-6
- **Approved:** 2026-12-23, delegated: llm:claude-opus-5-6@revision-unavailable (ADR-0029), a separate session that did not write it (the same model; no other family was at hand)
- **Updated:** 2026-12-23
- **Branch:** plan/2026-12-23-idle-gpu-memory-and-code-coverage
- **Records:** ADR-0100 (new: indexing memory goes when the engine is idle), SPEC-0007 R68 (new) and R63 (amended), SPEC-0012 R7 (amended), SPEC-0013 R19 and SPEC-0006 R64 (amended)

## Current state

- **Next:** none. All steps are complete; the plan is `done`. The memory of an idle
  Seeky on a discrete GPU waits in the maintainer queue.
- **Work in progress:** none
- **Verify before continuing:** `cargo test -p seeky-store -p seeky-infer -p seeky-engine`
- **Notes for the next agent:** do not measure GPU memory on a GPU that another
  program fills: a lost device can disturb that program.

## Context and goal

A user with 28,840 files in five folders reported three things on 0.7.7 with nothing
left to index: 7.2 GB of memory, folders that stay "partly embedded", and CPU use.
Read-only measurements of that installation gave:

1. **Memory.** See ADR-0100: the text model's GPU memory is never released when idle,
   and stays also after the GPU device was lost.
2. **Coverage.** 19,833 of 561,170 passages have no vector. Running the distiller of
   ADR-0075 over a copy of the index explained every one: they are passages of source
   files without a comment or a declaration, which the semantic lane leaves out on
   purpose. ADR-0075 forbids calling such a file partial, and the per-file state
   obeys, but the sums per folder count those passages as missing. A folder with
   source code can therefore never reach 100 %.
3. **A lost batch of changes.** The log shows `watcher.batch_failed` with a storage error.
   The changes of such a batch were dropped, and nothing walked the folder until the
   next start.
4. **CPU.** Polling costs about 0.3 % of one core per lane. The rest came from real
   file changes in a watched temporary folder and from the idle vacuum after large
   removals. No defect to fix.

**Goal:** an idle engine holds no indexing memory, a finished folder says 100 %, and a
failed batch of changes is made up for.

## Scope and non-scope

- In scope: the release rules of ADR-0100, the sums per folder, the reconcile after a
  failed batch.
- Not in scope: the peak of GPU memory during indexing (needs a benchmark on a
  discrete GPU); a change that the intake accepts but cannot store (it is logged and
  found at the next start, as before); a second try of a walk that itself fails; a
  notice in the window that Seeky fell back to the CPU; a release.

## Approach and rejected alternatives

- **Release:** ADR-0100, with its alternatives. `TextModelUse` holds the rule as plain
  logic. It is also the event sink of the model runtime, so the engine hears of a
  runtime failure. The registry refuses the provider for later loads.
- **Coverage:** in the sums, a complete file counts the passages that have a vector.
  The rows per file do not change. The rules version becomes 2, so an existing store
  counts its files once more in the background (ADR-0097 decision 8). Rejected:
  making the new sums from the old rows (D2), changing the rows (a file that is
  queued again would need a recount), and counting left-out passages as embedded (the
  UI would show vectors that do not exist).
- **Failed batch:** a reconcile of the folders that the batch had messages of, with
  the backoff of ADR-0092, so a store that keeps failing causes no walk after walk.
  Rejected: applying the batch again, which can fail for the same reason and holds
  the messages in memory.

## Waves

### Wave 1 — Corrections

- [x] S1.1 Coverage per folder leaves out what the lane leaves out
- [x] S1.2 A runtime failure keeps later loads off the provider
- [x] S1.3 The engine releases indexing memory when idle and after a lost accelerator
- [x] S1.4 A failed watch batch reconciles its folders

**Acceptance:** the named tests pass; on a copy of the reporter's index every folder
reads 100 % after the background count; a run of the engine on a GPU shows
its GPU memory returned after the idle time.
**Tests:** `a_folder_of_finished_code_is_fully_covered`,
`file_semantic_matches_a_full_recount`, `rows_of_other_rules_are_counted_again` (R64, R19); `a_runtime_failure_keeps_later_loads_off_the_provider` (SPEC-0012-R7);
`indexing_memory_goes_after_the_idle_time`, `a_model_that_only_searches_stays`,
`an_idle_engine_gives_the_accelerator_back`, `a_model_that_a_job_loaded_goes_again`,
`a_lost_accelerator_is_released_at_once`, `a_job_loads_the_model_again_after_a_loss` (R68);
`a_failed_watch_batch_reconciles_its_folder`,
`a_lost_batch_owes_one_walk_and_then_waits` (R63). Budgets that can move: R1 (better).

## Evidence

Single runs of a throwaway program with the engine of this branch and the shipped
model. They show that the memory goes; they are not a benchmark.

| Integrated GPU, 60 text files | Resident MB | GPU MB |
|---|---:|---:|
| Queue empty after indexing | 2,399 | 2,001 |
| Idle for 110 s | 2,391 | 2,001 |
| Idle for 125 s | 462 | 9 |
| One new file indexed | 779 | 493 |
| Idle for two minutes again | 418 | 9 |
| After three searches (1,396 ms, 7 ms, 7 ms) | 663 | 315 |
| 13 minutes later, no indexing | 624 | 315 |

An earlier run held 3,173 MB of GPU memory after indexing and 12 MB after the release.
The release after a lost accelerator was tested with a reported failure, not with a
device that was really lost.

A copy of the reporter's index (26,014 files with text): the background count took
5.8 s after the open, and all five folders then read 100 % (541,343 of 541,343
passages; before, 541,343 of 561,176).

## Affected files and modules

- `crates/seeky-store/src/status_rows.rs` and its tests
- `crates/seeky-infer/src/runtime.rs`, `src/provider/router.rs`
- `crates/seeky-core/src/{indexing,provision}.rs` (comments of the counts)
- `crates/seeky-engine/src/{engine,text_model_use,watcher,lib}.rs`,
  `src/indexing/{lanes,scheduler}.rs`, `tests/watcher_safety.rs`
- The ADR and specs under **Records**, `CHANGELOG.md`

Public contracts: `RootCoverage.passages_total` and `ChannelCoverage.passages_total`
keep their shape and now leave out the passages that a finished source file does not
embed. Schema v15 does not change. An older build that opens the store sees rules it
does not know and counts again, as SPEC-0006-R64 says.

## Risks and rollback

- The first search after a rest waits about a second for semantic results. Each step
  reverts on its own; reverting S1.1 makes the next open count the files again.
- A GPU that failed once stays unused until the next start or a speed test, also if
  the cause has gone. That is what SPEC-0012 §5.6 asks.

## Open questions

None.

## Decisions

### D1 — One plan for three corrections (2026-12-23)

- By: llm:claude-opus-5-6
- Options: three direct fixes; one short plan
- Chosen: one plan, because the release is a new default (ADR) and the coverage
  counts are a public contract (AGENTS.md §4.1, §4.2)
- Revert: revert single steps

### D2 — An existing store counts again (2026-12-23)

- By: llm:claude-opus-5-6, after the acceptance review
- Options: make the new sums from the rows of rules version 1; count the files again
- Chosen: count again. Until the upgrade runs, a build with other rules does not keep
  the old rows, and it can run late (page check pending, full disk). Rows of files
  that went in between would stay for good. ADR-0097 decision 8 says the same.
- Revert: not needed

### D3 — No automatic return to the GPU (2026-12-23)

- By: the maintainer
- Options: probe the GPU with growing pauses; CPU until the next start
- Chosen: CPU until the next start (or a speed test), because probes are work in the
  background of an idle application
- Revert: a new ADR

## Log

- 2026-12-23 — llm:claude-opus-5-6 — plan written, with the code drafted on the branch.
- 2026-12-23 — llm:claude-opus-5-6 — accepted after two reviews; the findings are corrected in the drafted
  code.
- 2026-12-23 — llm:claude-opus-5-6 — S1.1 done: `a_folder_of_finished_code_is_fully_covered`; five folders of a real index
  read 100 % after the count.
- 2026-12-23 — llm:claude-opus-5-6 — S1.2 done.
- 2026-12-23 — llm:claude-opus-5-6 — S1.3 done: the GPU memory of an idle engine fell from 2,001 MB to 9 MB
  (**Evidence**).
- 2026-12-23 — llm:claude-opus-5-6 — S1.4 done: the test fails without the owed walk. Plan done; it ships in 0.7.8.
