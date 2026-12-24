# Use the CPU when the graphics card is full or slow

- **Status:** draft
- **Owner:** llm:claude-opus-5-6
- **Approved:**
- **Updated:** 2026-12-24
- **Branch:** plan/2026-12-24-busy-gpu
- **Records:** ADR-0103 (new), SPEC-0012 (R67 to R69 new; R7, R8, §5.3 and §5.6 amended), SPEC-0014 (R130 new), SPEC-0007 (R68 amended), SPEC-0005 (§4.4 reasons)

## Current state

- **Next:** S1.1, the review of this plan, of ADR-0103, and of the spec amendments.
- **Work in progress:** none
- **Verify before continuing:** `cargo test -p seeky-infer -p seeky-engine`
- **Notes for the next agent:** `plan/2026-12-23-event-driven-lanes` (ADR-0102) also
  edits `engine.rs`, `text_model_use.rs`, and SPEC-0007. Keep edits there small.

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

- It counts padded tokens and run time of batches with at least 2,048 tokens. Small
  batches are slower on any card, and they say nothing about large ones.
- The first 3 counted runs of a session, or its first 10 s, are warm-up.
- After 10 s of counted run time without a CPU speed for this model, the next batch runs
  on a CPU session instead, in parts of at most 8,192 tokens (the CPU's own batch size).
  This is real work: its vectors are kept. One part is warm-up and three are measured. If
  the first measured part has less than half the speed of the card, it ends there.
- The CPU is used from then on when its speed is at least 1.25 times that of the card in
  those 10 s. The change lasts until the next start, so a small difference is not enough.
- Otherwise the CPU session goes, and its speed is kept for the process. A new comparison
  starts only when 10 s of card time are so slow that the same rule would hold.

The change is reported as `FallbackReason::SlowerThanCpu` and handled like a failure:
the provider is refused for the process, all its sessions go (ADR-0100), the CPU serves
until the next start or the speed test.

Cost on a healthy card: one comparison per process and model, after 10 s of card time:
one CPU session for one or two parts. S6.1 measures it. Idle cost: none, because nothing
runs without a batch.

### A full card (R68)

Before a session is created on a dedicated card with at least 3 GiB, Seeky reads how much
of its memory other programs use. With less than 1.5 GiB left for Seeky, this load uses
the CPU (`FallbackReason::DeviceMemoryLow`). Nothing is refused: the next load checks
again. So that there is a next load, the idle release of SPEC-0007-R68 drops the whole
text model in this state.

Windows gives the numbers in microseconds: `D3DKMTQueryStatistics` for the segments of
the card, and `IDXGIAdapter3::QueryVideoMemoryInfo` for Seeky's own part, which does not
count as used. On one desktop the first returned 3,864 MB and `nvidia-smi` 3,860 MiB. The
`windows` crate already has both, so there is no new dependency. When a value is missing,
there is no check. The adapter is the one the user chose, or the only dedicated one.

Not checked: cards below 3 GiB, whose sessions rely on shared memory today; integrated
graphics, whose memory is the system's; the speed test, which has to measure the card.

### Searches on the CPU (R69)

With an explicit accelerator, the query session of the text model goes to the CPU when
valid records of both providers exist for `Query` and the median of the CPU is not
slower. Indexing stays on the accelerator. Without records nothing changes. The model is
then loaded by the existing path for two providers (R52), with the same graph and parity.

It also makes the idle release cheaper: searches keep their session, and the memory of
the card still goes, because no session is left on it. S6.1 checks this.

### The notice (SPEC-0014-R130)

`Engine::cpu_stand_in()` says why the CPU replaces a chosen accelerator: failed, slower,
or low memory. `get_index_status` carries it as an additive field; the frozen v1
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

- [ ] S1.1 Plan, ADR-0103, and spec amendments reviewed and accepted

**Acceptance:** a delegated reviewer accepts them.
**Tests:** `python tools/spec-tests/spec_tests.py --check`, `plan_status.py --check`.

### Wave 2 — Searches

- [ ] S2.1 The query session of an explicit accelerator follows the records (R69)

**Acceptance:** with records like those above, an explicit WebGPU gives `Query` CPU and
`Indexing` WebGPU; without records, or with a faster card, both stay on WebGPU.
**Tests:** `explicit_accelerator_searches_on_a_faster_cpu`,
`explicit_accelerator_without_records_serves_both`.

### Wave 3 — A slow card

- [ ] S3.1 `Pace`, pure, with property tests
- [ ] S3.2 `Pace` in the indexing session, `SlowerThanCpu`, and the release of the sessions

**Acceptance:** a slow fake card is left after one comparison, all vectors are returned
in order, and a fast one is compared once per process.
**Tests:** `a_slow_accelerator_gives_way_to_the_cpu`,
`a_fast_accelerator_is_compared_once`, `small_batches_never_cause_a_change`,
`a_close_result_keeps_the_accelerator`, `a_failed_comparison_keeps_the_accelerator`,
property `the_cpu_takes_over_only_when_it_is_clearly_faster`,
`a_split_batch_keeps_its_rows`, `slower_than_the_cpu_is_a_loss`.

### Wave 4 — A full card

- [ ] S4.1 The memory check at each load (R68), and the idle drop of a model that is on the CPU for it

**Acceptance:** with a full fake card no accelerator session is created, by a load or by
the rebuild of the indexing session; with room again, the next load uses it.
**Tests:** `a_full_card_is_not_loaded`, `the_next_load_checks_the_memory_again`,
`a_rebuild_on_a_full_card_uses_the_cpu`, `own_memory_does_not_count_as_used`,
`small_and_shared_memory_cards_are_not_checked`, `the_speed_test_ignores_the_memory_check`,
`an_idle_engine_drops_a_model_that_lacked_gpu_memory`.

### Wave 5 — The notice

- [ ] S5.1 `Engine::cpu_stand_in`, the field of `get_index_status`, and the status bar in en and pt

**Acceptance:** each reason shows its text; no notice with the CPU policy or after a
speed test that brings the card back.
**Tests:** engine `cpu_stand_in_names_the_reason`; shell
`index_status_view_carries_the_stand_in`; UI `cpu_notice_names_the_reason`,
`no_cpu_notice_without_a_stand_in`, `cpu_notice_ignores_an_unknown_reason`.

### Wave 6 — Evidence

- [ ] S6.1 Runs on a real card (integrated Intel): the comparison on a healthy card, its
  time and memory; the memory of the card after the idle release with the query on the CPU
- [ ] S6.2 Changelog, user docs, the manual check in the queue, close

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

## Log

- 2026-12-24 — llm:claude-opus-5-6 — plan written after the maintainer approved its content.
