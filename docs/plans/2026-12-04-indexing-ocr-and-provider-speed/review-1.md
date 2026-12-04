# Review 1 — acceptance review of the draft plan

- **Plan:** `docs/plans/2026-12-04-indexing-ocr-and-provider-speed/plan.md`
- **Reviewed revision:** `2ec1c841` (plan folder conversion, revision 2 of the design)
- **Reviewer:** `llm:claude-opus-5-5`, a separate session that wrote none of
  the plan (ADR-0029 delegated acceptance; AGENTS.md §4.3 step 2). The plan
  author is the same model family; ADR-0029 prefers another family but does
  not require it. The Wave 1 records (S1.6) should go to a reviewer of another
  family when one is available (Q1).
- **Date:** 2026-12-04
- **Verdict:** **Approved**, with the fixes below applied directly to the plan
  (each recorded as decision D7–D13). No hard stop (§4.5) was found.

## 1. What was checked

- Against `vision.md` P1–P8: no GPU requirement (CPU wins ties, P1); WebGPU
  only through ONNX Runtime providers with CPU fallback (P2, ADR-0019);
  probes are synthetic and `LaneActivity` is path-free (P3, SPEC-0017);
  every speed claim is gated on a `seeky-bench` report (P4, P7); en/pt
  strings (P5); nothing generative (P6); no hardcoded model detail (P8).
- Against Accepted ADRs: ADR-0019 (one inference engine), ADR-0022 (no new
  dependency; the bitmap font is the only asset, see N4), ADR-0023 (no vision
  encoder on the text path; untouched), ADR-0025/ADR-0053 item 7 (measured
  `Auto` selection, see B3), ADR-0029/ADR-0059 (process), ADR-0058 (OCR
  per-pass and resumable, see N1).
- Against the specs it amends (SPEC-0007, SPEC-0009, SPEC-0012, SPEC-0014)
  and SPEC-0017 (no paths or text in logs, events, metrics).
- AGENTS.md §4.1–§4.2 (public contracts), §6 (tests), and
  `docs/benchmarks/methodology.md` (reports, confidence intervals, no
  tuning on `test`).

## 2. Evidence spot-check (current tree vs baseline `716b0236`)

Line numbers have moved; every root cause still holds.

| Claim | Current location | Holds? |
|---|---|---|
| `reenqueue_ocr_candidates` enqueues with `CapabilityReady` (band 3, floor 0) | `crates/seeky-engine/src/indexing/scheduler.rs:432-473`; floors `crates/seeky-core/src/indexing.rs:212-221`; bands `:248-271` | Yes |
| Coalescing escalates a pending `BulkScan` row to `CapabilityReady`, keeps `enqueued_at`, takes `min(priority)`, and resets `attempts`/`not_before` | `crates/seeky-store/src/jobs.rs:59-80` | Yes |
| Ready window ordered by **stored** priority, aging only in memory | `jobs.rs` `ready` / `ready_semantic` `ORDER BY priority, enqueued_at, id LIMIT ?` (~:259, :303, :343); `claim()` `scheduler.rs:1413-1480`, `ready_window: 64` (`:60`) | Yes |
| `session_decision` always evaluates `Workload::Query`; `shared_policy()` returns CPU on a split | `crates/seeky-engine/src/provider.rs:331-388`, `:258-264` | Yes |
| OCR loads with `session_config_for(decision.shared_policy())` | `crates/seeky-engine/src/engine.rs:2617-2653` (now reports `shared_session_refusals()`) | Yes |
| Paused ⇒ `indexing_running = false` | `engine.rs:1102` | Yes |
| Blank white OCR probe | `crates/seeky-infer/src/benchmark.rs:337` | Yes |
| 8-sentence embedder probe, `time_mean_ms(warmup, …)` | `benchmark.rs:23`, `:106-120` | Yes |
| 500-page OCR pass | `crates/seeky-engine/src/indexing/ocr.rs:75` (`max_pages_per_pass: 500`); pass loop `OcrPass::run` `:679-960` | Yes |
| Reused pages are re-rasterized to hash them | `ocr.rs:842-851` | Yes |
| Scheduler never emits `index-progress` | only `engine.rs:3181, 3218` | Yes |

New facts found during the check that change the plan (fixed below):

- `ocr.rs:821-825`: a pause **mid-pass** returns `OcrOutcome::Deferred`
  and discards every page OCR'd in that pass. It is not a counted partial,
  so the plan's "defers with a counted partial (as for `Paused`)" was wrong.
- `jobs.rs:208`: the job row decoder is strict; an unknown trigger string is
  an `InvalidColumnType` error, and `claim()` turns a read error into `None`
  (`scheduler.rs:1414-1420`, `.ok()?`), i.e. a silent lane stall.
- `crates/seeky-store/src/lib.rs:597-601`: a database whose `user_version`
  is newer than the binary is refused with `SchemaTooNew`.
- `crates/seeky-core/src/provider.rs:354, 385`: `WorkloadMeasurement` and
  `MeasurementTable` are `#[serde(deny_unknown_fields)]`.
- A partial OCR pass keeps the job row pending in place
  (`indexing/mod.rs:365-375`), so an `OcrBackfill` continuation keeps its
  trigger and never re-escalates. Good; no change needed.

## 3. Findings

Blocking findings were small enough to fix in the plan; with those fixes the
plan is approved.

### Blocking (fixed in the plan)

**B1 — Downgrade compatibility statement was false.** The plan said a
downgraded binary "would meet an unknown trigger string" and that S2.1 would
make an unknown trigger "fall back to a safe band". In fact the repair step
bumps `user_version`, so an older binary refuses the database with
`SchemaTooNew` before it reads a row; and a fallback in the *new* binary's
parser cannot help an older binary. The real risk is the opposite ordering:
if any commit writes `'OcrBackfill'` rows **before** the schema step bumps the
version, an older build opening that database decodes the row as an error
and the lane stalls silently.
*Fix applied (D7):* compatibility text rewritten; Wave 2 reordered so the
schema step (version bump + repair) lands before the first writer of
`OcrBackfill`; the row decoder stays strict; the "safe band fallback" is
dropped. The existing `SchemaTooNew` handling covers the downgrade; S2.2
names the upgrade and idempotence tests explicitly.

**B2 — Pause and the quiesce guard discard a pass.** See §2. The quiesce
guard (S3.5) "as for `Paused`" would throw away up to `max_pages_per_pass`
pages every time a speed test starts, the opposite of its intent.
*Fix applied (D8):* the guard stops before the next page through the
counted-partial path (commit the pages done, `pages_deferred > 0`), and the
same change is made for a user pause (SPEC-0009 R22, amended in S1.4).
Cancellation keeps `Deferred` (a cancelled scope must not commit). New test
`ocr_pass_paused_mid_pass_commits_completed_pages` (S4.2).

**B3 — The tie rule changes an Accepted ADR rule without an ADR.** ADR-0053
item 7 (after ADR-0025 item 1) says `Auto` picks WebGPU when the measured
metric "beats CPU by `providers.auto_min_improvement`". Adding "and the IQRs
do not overlap" narrows that rule; AGENTS.md §4.4 requires an ADR for a
changed rule, and a spec amendment alone is below the ADR in precedence.
*Fix applied (D9):* new step S1.2 writes ADR-0061 "Speed-test methodology
and the `Auto` tie rule" (refines ADR-0053 item 7: median of a time-bounded
sample, IQR-overlap tie, CPU wins ties); S1.7 (was S1.6) reviews it with the
rest. ADR numbers are claimed when written; if 0060/0061 are taken by then,
use the next free numbers and update this plan.

**B4 — Scheduling-order change without property tests.** AGENTS.md §6
requires property tests for ranking/scheduling order and a microbenchmark for
a hot-path change that risks speed. The aged-priority window changes both.
*Fix applied (D10):* S2.4 adds the property test
`ready_window_top_k_equals_full_aged_sort` (random priorities, triggers,
ages, window sizes) and a `claim()` microbenchmark at 100k pending rows,
before/after, next to the code.

### Non-blocking (fixed or recorded)

**N1 — The resume cursor is an ADR-0058 conformance fix.** ADR-0058 item 7
already says a pass "excludes pages that already have valid provenance"; the
code rasterizes them first (`ocr.rs:842-851`). S4.1 needs no ADR of its
own; ADR-0060 covers only the wall-clock pass budget. Recorded (D11).

**N2 — Exact SQL window.** Aging is monotone in age only among rows with the
same stored priority **and** the same aging floor; a per-band `UNION ALL`
fallback must partition by (stored priority, floor class), each part ordered
by `enqueued_at, id` with the window limit, so the union provably contains
the full aged top-k. Recommended as the first design if `EXPLAIN QUERY PLAN`
shows a temp B-tree sort over the whole pending set for the computed order
(index `idx_jobs_ready` is `(lane, state, generation_id, priority,
enqueued_at, id)`). Recorded (D10).

**N3 — Measurement-file downgrade.** Because the measurement structs deny
unknown fields, an older build cannot read a file written with `samples`,
`capped`, and IQR fields. That is safe (no measurement ⇒ `NotMeasured` ⇒ CPU,
P1) but must be stated, and S3.3 must confirm the older build treats a
parse failure as "not measured", not as a startup error. Compatibility text
updated (D7).

**N4 — Bitmap font provenance.** The 5×7 glyph table must be authored for
Seeky (or taken from a source that is verifiably public domain, named in the
commit), never copied from a licensed font (ADR-0022). Added to S3.4.

**N5 — Bulk tie with fresh `BulkScan` rows.** `OcrBackfill` ages to 4, which
ties with `BulkScan` rows younger than one `aging_ms` (60 s); the tie-break by
`enqueued_at` then lets older OCR rows interleave with a brand-new root's
first minute of bulk text. That is acceptable (it is also the no-starvation
guarantee) but the S2.5 integration test should assert the intended order
for jobs present at startup, not for an arbitrary later burst. No change.

**N6 — Step size.** S4.3 spanned core, engine, TypeScript, and both catalogs;
split into S4.3 (engine `LaneActivity`) and S4.4 (TypeScript, Folders line,
en/pt). Other steps are one green commit each.

**N7 — Paused hybrid on power changes.** The re-decision on resume should
also run on an AC→battery transition while running, which already re-decides
today for the embedder; S3.2's test list is enough if it includes the
existing power-transition tests unchanged. No change.

## 4. Open questions

- **Q1 — who accepts ADR-0060/0061 and the amendments?** A delegated reviewer
  (ADR-0029): none of it is a hard stop (no dependency, license, money,
  account, release, or vision change). Prefer another model family; a
  separate session that wrote none of the records is the minimum.
- **Q2 — keep Wave 6?** **Split it out.** Batched `rec` and the `DEFAULT`
  thread ceiling are independent of the defects this plan fixes, each needs
  its own bake-off and possibly its own ADR, and keeping them would hold this
  plan `in progress` after its user-visible goal is met. Wave 6 is removed
  from the waves; WS-7 stays as the input for a follow-up plan written after
  Wave 5 lands.
- **Q3 — is `ocr.max_pass_ms` user-visible?** **Hidden**, with bounds
  (clamped to 1,000–120,000 ms; at least one page always runs) documented in
  ADR-0060, until the S4.5 report shows one default does not fit.

## 5. Not checked

- No code was built or run; the review is a reading of the plan and the
  current tree.
- Hardware claims (RTX 3090 numbers, field log figures) are taken from the
  plan's evidence and are re-measured by S3.7 and S4.5.
