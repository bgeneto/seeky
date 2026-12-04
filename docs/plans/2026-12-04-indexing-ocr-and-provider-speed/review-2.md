# Review 2 — acceptance review of the Wave 1 records (S1.7)

- **Plan:** `docs/plans/2026-12-04-indexing-ocr-and-provider-speed/plan.md`
- **Reviewed revision:** `5a22418c` (S1.1–S1.6: commits `812db2a0`,
  `50a63593`, `9cba4de0`, `4955a4b3`, `ae97b2a1`, `5a22418c`)
- **Reviewer:** `llm:claude-opus-5-5`, a separate session that wrote and
  edited none of the six records before this review (ADR-0029 decision 1,
  plan D12). The author is the same model family; ADR-0029 prefers another
  family "when one is available", and none was available to this session.
  The maintainer can revert any delegated acceptance (ADR-0029 decision 4).
- **Date:** 2026-12-04
- **Verdict:** **Accepted**, with six small fixes made at acceptance (F1–F6
  below, recorded as plan decision D20). No hard stop (AGENTS.md §4.5) was
  found; nothing was added to the maintainer queue.

## 1. Records reviewed

| Record | Content | Result |
|---|---|---|
| ADR-0060 | An OCR pass ends at a wall-clock budget; supersedes in part ADR-0058 decision 2 | Accepted (F5) |
| ADR-0061 | Speed tests measure a stable median; a tie keeps CPU; refines ADR-0053 decision 7, ADR-0025 decision 1 | Accepted (F5, F6) |
| SPEC-0012 v0.11 | R55–R60 Open; R49 Superseded by R55; R52's paused sentence superseded by R56 | Accepted (F4) |
| SPEC-0007 v0.13 | R46–R49 Open | Accepted (F1, F2) |
| SPEC-0009 v0.7 | R31–R34 Open; §4.5 key correction; Q9 resolved | Accepted (F3) |
| SPEC-0014 v0.18 | §3.7 R101–R102 Open | Accepted, no change |

## 2. What was checked

- **Vision P1–P8.** P1: CPU wins every tie (ADR-0061 decision 3, R58), a
  paused indexer builds no accelerator session (R56), and the downgrade
  paths fall back to CPU. P2: acceleration stays an ONNX Runtime provider
  with parity and fallback untouched. P3/SPEC-0017: probes are synthetic and
  generated in code (R59); `LaneActivity` carries counts only (SPEC-0007-R49,
  §5.9); the speed-test log and the OCR pass timing are counts and durations
  only (R57, ADR-0060 "Forbidden"); the status bar shows the root display
  name only and never a path (R101). P4/P7: the provisional values are tied
  to the S4.5 bench report and the S3.7 hardware check, each with a
  follow-up-ADR clause on a miss. P5: every new string has en and pt text
  (R101, R102). P6: nothing generative. P8: no model dimension, tensor name,
  or prompt is hardcoded; probe sizes are test parameters (see N4).
- **Accepted ADRs.** ADR-0018 (coverage grows in the background; kept),
  ADR-0019 (one engine; no new runtime), ADR-0022 (no new dependency; the
  glyph table is authored or verifiably public domain), ADR-0025 decision 1
  and ADR-0053 decision 7 (refined, not reversed: eligibility, power policy,
  parity, and fallback unchanged), ADR-0029 (process), ADR-0058 decisions 2
  and 7 (see F5), ADR-0059 (plan, steps, trailers).
- **The rest of each amended spec**: requirement numbering is contiguous and
  free (SPEC-0007 R46–R49 after R45; SPEC-0009 R31–R34 after R30; SPEC-0012
  R55–R60 after R54; SPEC-0014 R101–R102 after R100); cross-references
  resolve (SPEC-0012 R4, R9, R29, R43, R48, R52, R54; SPEC-0009 R14, R20,
  R22, R23, R25, R30; SPEC-0007 §5.2, §5.9, R43, R44; SPEC-0014 R6, R7, R32,
  R35).
- **EARS and tests.** Every new requirement is a "shall" statement with a
  trigger or state and names its tests in the row and in its spec's §6.1;
  the plan's wave test lists carry the same names. Every new requirement is
  `Open`; nothing claims Implemented. SPEC-0007-R48's "microbenchmark …
  shall be reported" is a verification clause, not behavior (N3).
- **Agreement between records and the plan.** Key names
  (`ocr.max_pass_ms`, `ocr.max_pages_per_pass`, `OcrBackfill`), the band
  and floor (5, floor 4), the clamp (1,000–120,000 ms, at least one page),
  the harness numbers (3 runs/250 ms/1,500 ms warmup; 5 samples/400 ms,
  2,500 ms/15 samples, never fewer than 3), the wait bound (2,000 ms), the
  10-line OCR probe floor, the pause/guard counted-partial rule (ADR-0060
  decision 3, ADR-0061 decision 5, SPEC-0009-R34, SPEC-0012-R60, plan D8),
  the tie rule (ADR-0061 decision 3, SPEC-0012-R58, plan WS-3 item 4), and
  R101's state order (plan WS-6 table, D19) all agree, except where F1–F5
  fixed them.
- **AGENTS.md §4.2 compatibility**, against the code (§3).
- **Methodology**: a difference inside the measured spread is a tie;
  provisional values are confirmed by a committed report, never by tuning
  on `test`.

## 3. Code spot-check (tree at `5a22418c`)

| Claim in the records | Code | Holds? |
|---|---|---|
| A mid-pass pause returns `Deferred` and discards the pass | `crates/seeky-engine/src/indexing/ocr.rs:821-825` | Yes |
| The page cap reads `ocr.max_pages_per_pass`, falling back to `ocr.max_pages_per_file`, default 500 | `ocr.rs:75, 123-131` | Yes (SPEC-0009 §4.5 now matches) |
| The cap counts attempted pages (render failures and recognizer calls), and reused pages do not count | `ocr.rs:812-860` (`attempts`) | Yes; R32 said "transcribed" (F3) |
| A partial pass keeps its job pending in place, trigger and priority unchanged | `scheduler.rs:1552-1561` (`execution.partial` returns without completing); `lanes.rs:670, 812` (`commit_progress`) | Yes; ADR-0058 decision 7 says "at bulk priority" (F5) |
| Coalescing escalates by `band_for_change` and takes `min(priority)` | `crates/seeky-store/src/jobs.rs:59-80` | Yes; `OcrBackfill` must map to band 5 there for "weakest" to hold |
| The job row decoder is strict on an unknown trigger | `jobs.rs:208` | Yes |
| An older binary refuses a newer schema with `SchemaTooNew` | `crates/seeky-store/src/lib.rs:597-601` | Yes |
| Aging subtracts one band per `aging_ms`, floored by `JobTrigger::aging_floor` | `crates/seeky-core/src/indexing.rs:212-221, 275-291` | Yes; floor 4 ties with bulk rows younger than one step (F2) |
| `reocr_candidates` is the OCR candidate predicate | `crates/seeky-store/src/ocr.rs:177-207` takes the **active OCR identity** as a parameter | Yes, so a schema step cannot evaluate it (F1) |
| Measurement structs deny unknown fields | `crates/seeky-core/src/provider.rs:353, 384` | Yes |
| A corrupt or unparseable measurement file is "not measured", never an error | `crates/seeky-infer/src/provider/measurement.rs:72-86` (empty table) | Yes, today (see N1) |
| `LaneStatus` gains an optional field without breaking older readers | `indexing.rs:803-822` (no `deny_unknown_fields`; `Copy`) | Yes; `LaneActivity` must stay `Copy` |

## 4. Findings

### Fixed at acceptance (plan D20)

**F1 — SPEC-0007-R47's repair predicate could not be evaluated.** R47
rewrote rows "whose file is a current OCR candidate (the SPEC-0009-R14
candidate predicate)". That predicate (`reocr_candidates`) compares stored
provenance to the active OCR engine identity, which a schema step does not
know. *Fix:* the predicate is identity-free — the file has an OCR provenance
row or its fast-lane job recorded `image_only` — a superset of every row the
old builds escalated. Consequence stated in R47: a pending model-failure
retry of an OCR file is demoted with it and still runs, behind text.
Plan WS-4 item 3 updated to match.

**F2 — SPEC-0007-R46 overstated the order.** R46 said an `OcrBackfill` job
"never outranks a pending text job of bands 0–4 at any age". With floor 4,
an aged OCR row ties with a `BulkScan` row younger than one `aging_ms`, and
the `enqueued_at` tie-break puts the older OCR row first (review-1 N5; it is
also the no-starvation guarantee). *Fix:* R46 and the §5.2 note say it never
outranks text work below band 4 and at most ties fresh bulk text, ordered by
the §5.2 tie-break. The named tests are unchanged; S2.5 should assert the
order of jobs present at startup, as review-1 N5 said.

**F3 — SPEC-0009-R32 counted the wrong pages.** "once it has transcribed
`ocr.max_pages_per_pass` pages … always transcribe at least one page" —
the code counts attempted pages (a render failure counts; a reused page
does not), and ADR-0058/R30 say "OCR at most that many candidate pages".
*Fix:* "attempted", with reused or committed pages not counted.

**F4 — SPEC-0012-R48 contradicted R58.** R48 (Implemented) says
`NotFasterThanCpu` is used *only* when the improvement is below
`auto_min_improvement`; R58 also returns it for an IQR-overlap tie. ADR-0061
said R4, R43, and R48 "gain the IQR condition", while D16 kept their text.
*Fix:* their status cells note "refined by R58 (v0.11)"; their text stays
true of the code until R58 is implemented, and ADR-0061's bullet now says so.

**F5 — ADR-0060 and ADR-0058 decision 7.** ADR-0060 said ADR-0058 decision
7 stays in force, but decision 7 says a pass "enqueues the next page range
at bulk priority", while ADR-0060 decision 3 (and the code) keep the job
pending in place with its own trigger and priority — for an `OcrBackfill`
job that is band 5, not bulk. *Fix:* ADR-0060's "Supersedes in part" names
that clause too; ADR-0058's status line and index row say so. Also: ADR-0060
decision 3 listed cancellation as "shutdown, file removed, generation
change", now aligned with SPEC-0009-R25 ("shutdown, a user reindex, or a
stale job"); the "Specs to amend on acceptance" bullets of both ADRs now name
the amendments actually made.

**F6 — ADR-0025 had no note.** ADR-0061 refines ADR-0025 decision 1, but
only ADR-0053 carried a note. *Fix:* ADR-0025's status line and index row
note the refinement.

### Non-blocking (for the implementation waves; no record change)

**N1 — Do not bump `MEASUREMENT_SCHEMA_VERSION` (S3.3).** `load()` drops a
table or record whose `schema_version` differs. If S3.3 bumps it for the new
fields, old files are discarded, contradicting R57 ("a file written by an
older build still loads"). Add the fields with `#[serde(default)]` and keep
the version, or R57's `measurement_file_without_spread_still_loads` fails.

**N2 — Activity with more than one in-flight job (S4.3).** `LaneStatus`
has one `activity` while a lane may run several jobs. R49 says "the lane's
in-flight job"; the implementation should pick one deterministically (for
example the most recently updated) and the test should cover two in-flight
jobs.

**N3 — Verification clauses inside requirements.** SPEC-0007-R48's
"microbenchmark … shall be reported before and after" is a verification
duty, not behavior. Acceptable as written (the spec-tests check ignores it);
S2.4 must still commit the before/after numbers.

**N4 — Probe batch versus the governor (S3.4).** R59's 32 × 160–220-word
batch (~8–10k tokens) sits inside today's `indexing_max_batch_size` (128)
and `indexing_max_batch_tokens` (32,768) hint (`lanes.rs:1660-1661`), but a
smaller hint on a constrained machine would make the probe unrepresentative.
Cap the probe at the active hint rather than exceed it.

**N5 — `CapabilityReady` still escalates an `OcrBackfill` row.** By
`band_for_change`, a model-failure retry (band 3, floor 0) on a file with a
pending `OcrBackfill` row escalates it to floor 0, reopening the inversion
for that file. It needs both a model failure and a pending OCR row, so it is
rare; S2.3 should add the case to `coalescing_never_escalates_with_ocr_backfill`'s
neighbours or document it.

**N6 — Shared index files.** AGENTS.md §4.6 lists the ADR index as a shared
file; S1.1, S1.2, and this review edited it on the plan branch, as the plan
asked. Whoever merges the Wave 1 PR should check it for conflicts with
`main`. The specs index (`docs/specs/README.md`) and `CHANGELOG.md` were not
edited (§5).

## 5. Rows to propose in the Wave 1 PR (shared files, not edited here)

`docs/specs/README.md` — update these four rows' Version and Status cells:

| Spec | Version | Append to Status |
|---|---|---|
| SPEC-0007 | 0.13 | `; v0.13 R46–R49 (OCR backfill trigger, its repair, aged-priority ready window, lane activity) Accepted (delegated: llm:claude-opus-5-5@5a22418c, 2026-12-04, ADR-0029), Open` — and the count becomes `(44/49 implemented; R34 and R46–R49 open)` |
| SPEC-0009 | 0.7 | `; v0.7 R31–R34 (ADR-0060: idempotent re-enqueue, wall-clock pass budget, resume cursor, pause as a counted partial) Accepted (delegated: llm:claude-opus-5-5@5a22418c, 2026-12-04, ADR-0029), Open` |
| SPEC-0012 | 0.11 | `; v0.11 R55–R60 (ADR-0061: component workloads, paused selection, speed-test harness, tie rule, probes, lane guard) Accepted (delegated: llm:claude-opus-5-5@5a22418c, 2026-12-04, ADR-0029), Open; R49 superseded by R55` — and recount the active/implemented figure (R49 leaves the implemented set; R55–R60 join as open) |
| SPEC-0014 | 0.18 | `; v0.18 status bar and lane activity (R101–R102) Accepted (delegated: llm:claude-opus-5-5@5a22418c, 2026-12-04, ADR-0029), Open` |

`CHANGELOG.md` under `Unreleased` (one line, for agents and contributors):
"ADR-0060 (wall-clock OCR pass budget) and ADR-0061 (stable speed-test
median; a tie keeps CPU) accepted, with SPEC-0007 v0.13, SPEC-0009 v0.7,
SPEC-0012 v0.11, and SPEC-0014 v0.18; implementation follows in Waves 2–5."

## 6. Not checked

- No code was built or run; the review reads the records and the current
  tree. Hardware claims stay with S3.7 and S4.5.
- `python tools/spec-tests/spec_tests.py --check` and
  `python tools/plan-status/plan_status.py --check` pass on the accepted
  records.
