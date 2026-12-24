# Use the CPU when the graphics card is full or slow

- **Status:** done
- **Owner:** llm:claude-opus-5-6
- **Approved:** delegated review by llm:claude-opus-5-6@revision-unavailable, 2026-12-24 (ADR-0029; a separate agent of the same model family as the author); the maintainer approved the content
- **Updated:** 2026-12-24
- **Branch:** plan/2026-12-24-busy-gpu
- **Records:** ADR-0103 (new), SPEC-0012 (R67 to R70 new; R7, R8, §5.3 and §5.6 amended), SPEC-0014 (R130 new), SPEC-0007 (R68 amended), SPEC-0005 (§4.4 reasons)

## Current state

- **Next:** nothing; the checks on a card that another program fills wait in the
  maintainer queue.
- **Work in progress:** none
- **Verify before continuing:** `cargo test -p seeky-infer -p seeky-engine`
- **Notes for the next agent:** ADR-0102 (idle lanes sleep) is merged. A new idle task
  needs a deadline, and a new condition that holds a lane needs a wake-up at its end.

## Context and goal

Another program can use the graphics card fully: a game, or an AI model that fills its
memory. Seeky then has two gaps.

1. **A card without free memory does not fail.** Windows moves the memory of programs
   to system RAM, and every run becomes many times slower. Seeky changes to the CPU only
   after an error (SPEC-0012-R7), so it stays on the slow card.
2. **The user is not told.** After an error Seeky stays on the CPU until the next start
   (ADR-0100), and only Advanced diagnostics shows it.

A third point costs time in normal use. With the setting "WebGPU", the embedding of a
search also runs on the card. The speed test on one RTX 3090 desktop measured 2 to 4 ms
there and 0.6 ms on the CPU; for indexing the card was four times faster. `Auto` already
splits the two (SPEC-0012-R52), an explicit choice does not (R8).

**Goal:** a full or slow card never makes Seeky slower than its CPU for long, the user
sees when the CPU took over and how to go back, and an idle Seeky does nothing for it.

The maintainer approved this content on 2026-12-24: a discreet notice, the comparison
during real indexing, the memory check only at a load, and the search embedding on the
CPU when it is faster there. No periodic test and no pause (2026-12-23: "CPU until the
next start").

## Scope and non-scope

- In scope: the text model; the memory check for the reranker and OCR too; the notice.
- Not in scope:
  - **A reranker that becomes slow** while nothing is indexed. The refine step already
    has a limit of 500 ms and is left out when it would take longer.
  - **OCR speed.** When the text model finds the card slow, OCR leaves the card too. A
    scan of image files alone does not compare: its text goes through the text model,
    but in small batches.
  - **A run that never returns.** Windows resets such a device, which is an error (R7).
  - **The memory check on Linux and macOS.** Point 2 covers them. macOS has shared memory.

## Approach and rejected alternatives

### A slow card (R67)

`ResilientRunner` already owns the accelerator session, the way to a CPU session, and
the change to the CPU. It gets a `Pace`, a pure state machine without a clock, only for
the indexing session of the text model and only after parity:

- It takes the speed (padded tokens per run time) of batches with at least 512 tokens.
  Smaller ones say little about large ones (see the table).
- The first 3 of them in a session, or its first 10 s if they come first, are warm-up. A
  session in warm-up adds nothing and starts nothing.
- The speed of the card is the median of a window of at least 10 s and 3 batches. One very
  long run, for example when a notebook sleeps in the middle of it, changes nothing. A
  judged window starts again, so an hour of fast batches does not hide a slow card.
- The window and the speed of the CPU live in the `ModelRegistry`, by model, variant, and
  number of threads. The runner is built again too often to hold them: after new limits,
  a rest, memory pressure, or a pause. A window without a batch for 5 minutes starts again.
- With a full window and no speed of the CPU, the next batches run on a CPU session, in
  parts of at most 32 passages and 8,192 tokens (the CPU's own batch size), over several calls if needed.
  This is real work: its vectors are kept. One part is warm-up and three are measured. The
  session has its own place, because the normal place is cleared before every call
  (`set_accelerator_allowed`).
- A part of fewer than 512 tokens, such as the rest of a split batch, is not measured.
- The CPU takes over when its median speed is at least 1.25 times that of the card. The
  change lasts until the next start, so a small difference is not enough.
- Otherwise the CPU session goes, and its speed is kept for the process. A new comparison
  starts only when a later window is so slow that the same rule would hold, or once after
  5 minutes of batches on the card, to confirm its first win (D4).
- Three comparisons in a row that end without a result (no memory for the CPU session, battery,
  the session goes) are the limit. A new speed test forgets everything above.

Speed on one desktop, one run each, median of 15, padded tokens per ms:

| Tokens in the batch | Integrated Intel | RTX 3090 | CPU |
|---:|---:|---:|---:|
| 18 | 3 | 5 | 17 |
| 196 | 10 | 44 | 35 |
| 392 | 12 | 68 | 39 |
| 776 | 11 | 88 | 44 |
| 1,552 | 11 | 113 | 44 |
| 3,104 | 11 | 107 | 39 |

From about 400 tokens the order of the providers no longer changes.

Known limit: while RAM is short, the indexing session goes after about one batch
(`governor.rs`), so it never leaves its warm-up, and nothing is compared. To count that
first batch would make each cold start look like a slow card. The check of the free memory
of the card (below) still runs at each new session.

The integrated card is a real example of an accelerator that is slower than its CPU.

The change is reported as `FallbackReason::SlowerThanCpu` and handled like a failure:
the provider is refused for the process, all its sessions go (ADR-0100), the CPU serves
until the next start or the speed test.

Cost on a healthy card: two comparisons per process, model, and number of CPU threads,
after 10 s and after 5 more minutes of card time: each one CPU session for one or two batches
([measurements](measurements.md)). Idle cost: none, because nothing
runs without a batch.

### A full card (R68)

Before a session is created on a separate card with at least 3 GiB, Seeky reads how much
of its memory other programs use. With less than 1.5 GiB left for Seeky, this load uses
the CPU (`FallbackReason::DeviceMemoryLow`). Nothing is refused: the next load checks
again. So that there is a next load, the idle release of SPEC-0007-R68 drops the whole
text model in this state.

Windows gives the numbers in microseconds: `D3DKMTQueryStatistics` for the segments of
the card, and `IDXGIAdapter3::QueryVideoMemoryInfo` for Seeky's own part, which does not
count as used. On one desktop the first returned 3,864 MB and `nvidia-smi` 3,860 MiB. The
`windows` crate already has both, so the product gets no new dependency (the tests of `seeky-infer` use `proptest`, which the workspace has). When a value is missing,
there is no check. The adapter is the one the user chose, or the only discrete one.

Not checked: cards below 3 GiB, whose sessions rely on shared memory today; AMD adapters,
because integrated ones can report several GiB of system memory as their own and
`is_discrete` cannot tell (`gpu_probe.rs`); the speed test, which has to measure the card.
DXCore could tell them apart, but nobody here can test it on such a machine.

### Searches on the CPU (R69)

With an explicit accelerator, the query session of the text model goes to the CPU when
valid records of both providers exist for `Query` and the median of the CPU is not
slower. Indexing stays on the accelerator. Without records nothing changes. The model is
then loaded by the existing path for two providers (R52), with the same graph and parity.

It also makes the idle release cheaper: searches keep their session, and the memory of
the card still goes, because no session is left on it ([measurements](measurements.md)).

### The notice (SPEC-0014-R130)

`Engine::cpu_stand_in()` says why the CPU replaces an accelerator (SPEC-0012-R70): failed
while serving, slower, or low memory for the text model. The registry keeps this next to
the refused providers, where it is decided; the events are reported only once per process
and cannot carry it. An accelerator that never loaded or failed parity gives no notice: a
restart would not help. Reading it takes neither the runtime nor the lock of the model,
which can be held for as long as a batch runs. `get_index_status` carries it as an additive field; the frozen v1
`get_status` does not change. The status bar shows one line at its right side, "Using the
CPU · restart Seeky to go back to the GPU", and the reason as its tooltip. A click opens
the settings, where the speed test also tries the card again.

"Restart" and not "reopen": closing the window leaves Seeky in the tray.

### Rejected

| Alternative | Why not |
|---|---|
| Pause indexing while the card is busy | Work stops without a reason that the user can see, and somebody has to notice the end |
| Try the card again from time to time | Needs work while idle or a second session on a full card; the maintainer rejected it |
| Compare with the speed test's records | They count passages of a fixed text; real batches have other lengths |
| Watch the memory of the card while indexing | A full card is not always slow, and a slow one not always full. Speed is what matters |
| Run each compared batch on both | Twice the work, and the result is the same |
| Limit each run by a timeout | A run cannot be cancelled in ONNX Runtime without losing the session |

## Waves

### Wave 1 — Rules

- [x] S1.1 Plan, ADR-0103, and spec amendments reviewed and accepted

**Acceptance:** a delegated reviewer accepts them.
**Tests:** `python tools/spec-tests/spec_tests.py --check`, `plan_status.py --check`.

### Wave 2 — Searches

- [x] S2.1 The query session of an explicit accelerator follows the records (R69)

**Acceptance:** with records like those above, an explicit WebGPU gives `Query` CPU and
`Indexing` WebGPU; without records, or with a faster card, both stay on WebGPU.
**Tests:** `explicit_accelerator_searches_on_a_faster_cpu`,
`explicit_accelerator_without_records_serves_both`.

### Wave 3 — A slow card

- [x] S3.1 `Pace`, pure, with property tests
- [x] S3.2 `Pace` in the registry and the indexing session, `SlowerThanCpu`, and the
  release of the sessions

**Acceptance:** a slow fake card is left after one comparison, all vectors are returned
in order, and a fast one is compared once per process.
**Tests:** `a_slow_accelerator_gives_way_to_the_cpu`,
`a_fast_accelerator_is_compared_twice`,
`a_busy_moment_of_the_cpu_does_not_decide_for_good`, `one_very_long_run_does_not_cause_a_change`,
`a_card_that_becomes_slow_later_is_compared_again`, `an_old_window_starts_again`,
`comparisons_without_a_result_are_limited`,
`a_rebuilt_session_keeps_the_measured_time`, `a_comparison_goes_on_over_several_calls`,
`small_batches_never_cause_a_change`,
`a_close_result_keeps_the_accelerator`, `a_failed_comparison_keeps_the_accelerator`,
property `the_cpu_takes_over_only_when_it_is_clearly_faster`,
`a_split_batch_keeps_its_rows`, `slower_than_the_cpu_is_a_loss`,
`a_result_forgets_the_comparisons_without_one`, `another_number_of_threads_is_compared_again`,
`the_cpu_is_timed_on_batches_of_its_own_size`, `a_comparison_obeys_memory_pressure`.

### Wave 4 — A full card

- [x] S4.1 The reading of the memory of a card, with its pure rule
- [x] S4.2 The check at each load and rebuild (R68)
- [x] S4.3 The idle drop of a text model that is on the CPU for lack of memory

**Acceptance:** with a full fake card no accelerator session is created, by a load or by
the rebuild of the indexing session; with room again, the next load uses it.
**Tests:** `a_full_card_is_not_loaded`, `the_next_load_checks_the_memory_again`,
`a_rebuild_on_a_full_card_uses_the_cpu`, `own_memory_does_not_count_as_used`,
`small_and_shared_memory_cards_are_not_checked`, `the_speed_test_ignores_the_memory_check`,
`an_idle_engine_drops_a_model_that_lacked_gpu_memory`.

### Wave 5 — The notice

- [x] S5.1 `Engine::cpu_stand_in` (R70)
- [x] S5.2 The field of `get_index_status`, and the status bar in en and pt
- [x] S5.3 Diagnostics do not hold the lock of the model while a batch runs, which would
  block a search on a slow card

**Acceptance:** each reason shows its text; no notice with the CPU policy or after a
speed test that brings the card back.
**Tests:** engine `cpu_stand_in_names_the_reason`,
`diagnostics_leave_the_model_to_a_search`; unit
`a_second_low_memory_load_is_still_known`, `a_failed_load_is_no_stand_in`,
`a_decision_for_the_cpu_asks_for_no_accelerator`; shell
`index_status_view_carries_the_stand_in`; UI `cpu_notice_names_the_reason`,
`no_cpu_notice_without_a_stand_in`, `cpu_notice_ignores_an_unknown_reason`,
`index_status_keeps_the_stand_in`.

### Wave 6 — Evidence

- [x] S6.1 Runs on the integrated Intel card, which is slower than the CPU of that machine:
  the change to the CPU, its time and memory; the memory of the card after the idle
  release with the query on the CPU; OCR on both, to decide whether `SlowerThanCpu` may
  take the card from the other models too
- [x] S6.2 Changelog, user docs, and the checks for the maintainer in the queue (a card
  filled by another program, for R67 and R68; the notice in both themes); close

**Acceptance:** the numbers are in this folder; no claim beyond them.
**Tests:** the whole of AGENTS.md §5.

## Affected files and modules

- `seeky-core`: `infer.rs` (two `FallbackReason` values, `CpuStandIn`)
- `seeky-infer`: `provider/{router,pace,device_memory}.rs`, `runtime.rs`, `webgpu_adapter/`
- `seeky-engine`: `provider.rs`, `engine.rs`, `text_model_use.rs`
- `apps/desktop`: `projections.rs`, `api/types.ts`, `indexing/status.ts`, `App.tsx`, `App.css`, locales
- docs: ADR-0103, SPEC-0005, 0007, 0012, 0014

**Public contracts (additive):** `FallbackReason` has two more values. It is not
persisted, and only the engine reads it. `Engine::cpu_stand_in` is new. `get_index_status`
has the new field `cpu_stand_in`, `null` in the normal case. No setting, no schema, and no
asset changes. Vectors of both providers were already mixed after a failure (parity group).

## Risks and rollback

- **The CPU takes over by mistake**, for example because the card was busy for only ten
  seconds. Indexing is then slower until the next start, but works, and the notice says
  how to go back. The factor 1.25 and four parts keep noise out.
- **The CPU itself is busy** during the comparison: the card stays. Correct at that moment.
- **More RAM during the comparison:** one CPU session for some seconds. S6.1 measures it.
- **The memory numbers are wrong** on some driver: with a dedicated card of at least 3 GiB
  Seeky would use the CPU, and the notice would show it.
- Rollback: each wave is one or two commits and can be reverted alone.

## Open questions

None.

## Decisions

### D1 — What the review changed (2026-12-24)

- By: llm:claude-opus-5-6
- The delegated review found six gaps in the first text: a single long run could cause the
  change, the window was lost with each session, the CPU session of a comparison was
  cleared between calls, the reason of the notice had no place, the notice would have
  followed failures that a restart cannot repair, and `is_discrete` counts AMD integrated
  graphics as a card. All are changed above. The limit of 2,048 tokens became 512 after
  the runs in the table.
- The second pass asked for two more rules: a judged window starts again, and a session in
  warm-up takes no part. It accepted the texts with them.

### D2 — The idle lanes of ADR-0102 (2026-12-24)

- By: llm:claude-opus-5-6
- PR 228 landed while this plan was in work. Checked against it: the comparison and the
  age of a window are looked at only inside a batch, so there is no new idle task. The
  idle drop of a model that lacked memory uses the time of R68 (`release_in_ms`), which the
  lanes already know. The change to the CPU uses the same mark as a failure, which the
  lane looks at again within a second. SPEC-0007 of this plan became v0.30.

### D3 — The comparison always measures three parts (2026-12-24)

- By: llm:claude-opus-5-6
- The early end after one slow part is gone. A usual batch has four parts anyway, and one
  long part, for example when a notebook sleeps in it, would have been kept as the speed
  of the CPU for the whole process. A window is also used once, whatever its result.

### D4 — The first win of the accelerator is confirmed once (2026-12-24)

- By: llm:claude-opus-5-6
- In one of six comparisons of S6.1 the CPU was busy with something else and looked seven
  times slower than it is. That result would have kept the slow card until the next
  start. A second comparison after 5 minutes of batches corrects it. Not a growing or
  endless series: the maintainer does not want periodic tests. It costs nothing while
  idle, and its work is kept. Changes R67 and decision 1 of ADR-0103 before they land.

### D5 — A slower text model still takes the card from all models (2026-12-24)

- By: llm:claude-opus-5-6
- S6.1 was to decide this. OCR was about as fast on the integrated card as on the CPU
  (five ties, three wins of the card, one of the CPU), so nothing is lost there. On a card
  on which the text model is only a little slower, OCR would lose some speed, but only
  with an explicit choice of the card: `Auto` chooses per model, and the notice says so.
  The other way round costs more: OCR and the reranker would stay on a card that a game
  fills, where they can be many times slower, and nothing times them.

### D6 — What the review of the branch changed (2026-12-24)

- By: llm:claude-opus-5-6
- The same delegated reviewer read the whole diff and found nothing blocking. Changed:
  the notice ends when `Auto` chose the CPU for the text model, as its own advice says;
  the CPU is timed on parts of at most 32 passages, as it would get them; a result
  forgets the comparisons without one; a CPU session of a comparison gives its scratch
  memory back while memory is short; the texts say that the limits hold for each model,
  variant, and number of threads.
- Known limit: when only batches of fewer than 512 tokens follow a started comparison, its
  CPU session stays until the idle release, two minutes after the last batch.

### D7 — The notice opens Performance (2026-12-24)

- By: llm:claude-opus-5-6
- Plan `2026-12-24-settings-tabs` landed first and split Settings into pages. The speed
  test and the backend, which the notice advises, are now on Performance, and Settings
  opens on General. R130 now names Performance. This is a consequence of the merge and had
  no review of its own.

## Log

- 2026-12-24 — llm:claude-opus-5-6 — plan written after the maintainer approved its content.
- 2026-12-24 — llm:claude-opus-5-6 — S1.1: two review passes; plan, ADR-0103, and specs accepted.
- 2026-12-24 — llm:claude-opus-5-6 — S2.1: searches of an explicit accelerator follow the records (R69).
- 2026-12-24 — llm:claude-opus-5-6 — S3.1: the comparison as a pure state machine, and the watch of one session.
- 2026-12-24 — llm:claude-opus-5-6 — S3.2: the indexing session leaves an accelerator that is slower than the CPU.
- 2026-12-24 — llm:claude-opus-5-6 — S4.1 to S4.3: a full card is not loaded, and the next load looks again. One commit: the reading has no use without the check.
- 2026-12-24 — llm:claude-opus-5-6 — S5.1: `Engine::cpu_stand_in` names why the CPU is used.
- 2026-12-24 — llm:claude-opus-5-6 — S5.3: the diagnostics read the providers without the lock of the model.
- 2026-12-24 — llm:claude-opus-5-6 — S5.2: the notice in the status bar, seen in a browser with sample data in both themes and languages.
- 2026-12-24 — llm:claude-opus-5-6 — S6.1: three runs on the integrated card; the first win of the accelerator is now confirmed once (D4), and the change still covers all models (D5).
- 2026-12-24 — llm:claude-opus-5-6 — S6.2: changelog, user docs, and the queue. The review of the branch found nothing blocking; its findings are in D6, and the reviewer accepted the amendment of D4 with the changes made there. `cargo test --workspace`: 2,836 passed, 0 failed. Not verified: a dedicated card that another program fills, the confirming comparison on hardware, and the notice in the native window.
- 2026-12-24 — llm:claude-opus-5-6 — merged `main` with the new pages of Settings; the notice opens Performance (D7).
