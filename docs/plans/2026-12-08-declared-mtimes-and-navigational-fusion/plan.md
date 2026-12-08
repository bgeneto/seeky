# Declared-mtime benchmark integrity and Navigational filename fusion weight

- **Status:** in progress
- **Owner:** claude-opus-5-5
- **Approved:** delegated: `llm:claude-opus-5-5@revision-unavailable`, 2026-12-08 (ADR-0029; second review after D1; same model family)
- **Updated:** 2026-12-08
- **Branch:** `plan/declared-mtimes-and-navigational-fusion`
- **Records:** `SPEC-0003` (new R40: `index` refuses an SDC tree whose files do not carry their declared `modified_at`); `ADR-0084` (new; pre-registers the `Navigational` class-weight sweep and, if a candidate passes, supersedes the `ADR-0054` `Navigational` row only); `SPEC-0010` (R42 text names ADR-0084)

## Current state

- **Next:** `S1.1`: `SPEC-0003-R40` (Open) and `python -m sdc_generator stamp-mtimes`, tests first in `tools/sdc-generator/tests/test_mtime.py`.
- **Work in progress:** none.
- **Verify before continuing:** `python tools/plan-status/plan_status.py --check`
- **Notes for the next agent:**
  - The gitignored `sdc-s` tree and every committed SDC tree carry their mtimes on disk only; git never records them. `python -m sdc_generator stamp-mtimes --output bench/corpora/sdc/<id>` (S1.1) restores them; until S1.1 lands, `tools/sdc-generator/sdc_generator/build.py::materialize_modified_at` is the function to call per `corpus.jsonl` row.
  - The CI smoke gate (`.github/workflows/smoke-gate.yml`, step "Pin corpus mtimes") deliberately stamps every corpus file to `2020-01-01T00:00:00Z`. Running that step's `find … touch` locally from the repository root rewrites the gitignored `sdc-s` tree too. That is how the local tree lost its dates on 2026-12-05 (directory times show a re-materialization at 01:33 that day).
  - Never read or tune on `test` (ADR-0047). Every arm config carries an explicit `ranking` object (D9 of the funnel plan): without one, `seeky-bench` evaluates the frozen v1 path.
  - A ranking-config change changes the engine config snapshot hash, so every arm needs its own `seeky-bench index` data directory (about 2 minutes for `sdc-s` on the dev machine).

## Context and goal

### 1. The benchmark measured date-filtered queries on a corpus with no dates

The engine answers date filters from the filesystem mtime it indexes. The SDC generator stamps each rendered file with its declared `metadata.modified_at` (decision D-0095), and its README warns that a tree copied without mtimes "makes every date-windowed query unanswerable".

On the development machine every file of `sdc-s` (10,000), `sdc-smoke` (200), `sdc-context-dev` (72), and `code-semantic-distill` (35) had the same mtime, `2020-01-01T00:00:00Z`, the instant the smoke-gate workflow pins (checked with `os.stat` against `corpus.jsonl`: 10,000 of 10,000 mismatched). Every benchmark of plan `2026-12-07-search-relevance-funnel-bottlenecks` (ADR-0083) ran on that tree.

Same binary (`main` at `260c52dc`), same shipped default ranking config, same index procedure; only the corpus mtimes differ:

| Set | Pinned mtimes (E0) | Declared mtimes (E1) | Paired Δ nDCG@10 [95% CI] |
|---|---:|---:|---|
| `sdc-v3` dev (168) | 70.48 | **80.09** | +9.61 [+5.72, +13.88] |
| — `mixed_semantic_metadata` (18) | 4.97 | **91.52** | +86.56 [+79.37, +93.14] |
| — `filename_partial` (11) | 21.74 | 24.47 | +2.73 [−1.32, +8.60] |
| — `known_item` (39) | 94.68 | 95.42 | +0.74 [+0.00, +1.93] |
| — every other category | — | — | 0 changed except 2 `cross_language` queries (−0.18) |
| `sdc-smoke-v1` dev (40) | 60.96 | **70.96** | +10.00 [+2.50, +20.00] |
| — `mixed_semantic_metadata` (5) | 20.00 | **100.00** | +80.00 |

E0 reproduces the published ADR-0083 `prog-final` result (`70.48`; 0 of 168 queries differ in nDCG@10, one differs in `condensed_ndcg_10` only: `q-sdc-v1-000411`, 0.5024 vs 0.5008, so separately built indexes are not bit-identical on every secondary metric). The published `mixed_semantic_metadata` figure (`4.97`, described in the baseline report as "metadata that no arm here models") is an artifact of the tree, not of the engine: the five queries that scored before were exactly the five whose date window contains 2020-01-01. Ten more queries moved (5 `filename_partial`, 3 `known_item`, 2 `cross_language`); the `Scored` filename channel breaks score ties by `modified DESC` (`crates/seeky-store/src/db.rs`), so any order that rests on a tie depends on the dates.

Nothing in the harness detects this. `seeky-bench index` hashes the manifest and sidecars, never the mtimes, and a later `eval` reads the dates the index stored.

### 2. The Navigational class buries the file the user named

With the dates restored, the per-retriever rankings of `sdc-v3` dev (each retriever alone, same index procedure, document level) show where the 29 `Navigational` queries (11 `filename_partial` + 18 `mixed_semantic_metadata`, real analyzer) lose their target:

| Category (n) | Fused (shipped) | Filename only | Lexical only | Dense only |
|---|---:|---:|---:|---:|
| `filename_partial` (11) | 24.47 | **52.56** | 20.05 | 20.06 |
| `mixed_semantic_metadata` (18) | 91.52 | **98.73** | 67.13 | 89.20 |

In all 11 `filename_partial` queries (each is a complete file name, for example `Supply Agreement — solar energy (cópia idêntica 257).xlsx`), the `Scored` filename channel ranks the named file **first**. Fusion then places it at rank 4–57 (median 19): the named file is a byte copy, so lexical and dense rank it anywhere among dozens of documents with the same body (lexical rank 14–91 or absent, dense rank 28–71 or absent), while other renderings of the same title (`.epub`, `.eml`, `.html`) collect top lexical and dense ranks plus a mid filename rank (in `q-sdc-v1-000406` the fused #1 `.epub` is filename 6, lexical 6, dense 5). The `Navigational` row of ADR-0054 is `filename 1 : lexical 1 : dense 1` with `k = 60`, so a filename rank-1 hit is worth `1/61` while a lexical+dense rank-1 pair is worth `2/61`; RRF's `k` compresses filename ranks 1 and 6 to within 8 % of each other. For `q-sdc-v1-000406`, the named file outranks the top `.epub` only when the filename weight exceeds about 19.

This is the funnel plan's open follow-up ("a future class-scoped `Navigational` weight sweep", `S5.1` report §5). It could not be measured before, because the `Navigational` class is exactly `filename_partial` plus `mixed_semantic_metadata` on `sdc-v3`, and the second half of that class was unmeasurable until §1 is fixed: any `Navigational` weight change judged on the pinned tree would have been blind to the regression risk on content-intent, metadata-filtered queries.

### Goal

1. The harness refuses to index an SDC tree whose files do not carry their declared dates, the tooling restores them in one command, and CI pins the declared dates instead of a constant. A report records the corrected baseline.
2. A pre-registered sweep of the `Navigational` filename weight, decided on `sdc-v3` dev and confirmed on sets never tuned on; adopted as the progressive default only if every gate below passes.

## Scope and non-scope

- In scope: `tools/sdc-generator` (`stamp-mtimes`), `tools/seeky-bench` (`index` mtime check, test fixtures), `.github/workflows/smoke-gate.yml`, `SPEC-0003` R40; the `Navigational` row of `FusionConfig::default()` (`seeky-core`), `DEFAULT_CONFIG_HASH`, ADR-0084, SPEC-0010 R42 text; benchmark reports; `CHANGELOG.md`.
- Not in scope:
  - Any other class row (`Conceptual`, `Identifier`, `Mixed`), RRF `k`, candidate depths, the filename scorer, the analyzer's class rules, the document layer, dedupe, and reranking. The `cross_language` gap (27.44) stays a separate follow-up.
  - The frozen v1 path (`baseline_config`, SPEC-0010-R1): unchanged, so the SPEC-0002 goldens do not move.
  - Re-publishing the ADR-0083 reports. Their numbers stay as measured; each gets a dated erratum note that links the corrected baseline (§7 "never hand-edit benchmark numbers").
  - A per-retriever `k` or score-aware filename fusion (see rejected alternatives): only if the weight sweep fails.

## Approach and rejected alternatives

### Wave 1 — declared mtimes

- `python -m sdc_generator stamp-mtimes --output <tree>`: reads `corpus.jsonl`, stamps each file that exists with `materialize_modified_at` (the same function `build` uses), prints the count; a row whose file is missing is reported, never invented. Standard library only, like the rest of the generator.
- `seeky-bench index` for an SDC corpus compares, before opening the engine, each indexed root's files (rows of `corpus.jsonl` under the selected root labels) with their declared `modified_at`, in whole seconds with a 2-second tolerance (FAT-class filesystems). Any mismatch fails with `CORPUS_MTIME_MISMATCH: <n> of <m> files …; run python -m sdc_generator stamp-mtimes --output bench/corpora/sdc/<id>`. BEIR datasets have no declared dates and are untouched.
- The smoke gate stamps both checkouts with the candidate's `stamp-mtimes` instead of `touch -d 2020-01-01`. The declared dates come from the committed `corpus.jsonl`, so baseline and candidate still index identical signatures (the step's original purpose) and the date-filtered smoke queries become answerable.
- The `seeky-bench` test fixtures that write an SDC tree stamp the `modified_at` they declare.

Rejected: (a) a warning in the run record instead of a failure — the defect was silent for three days and an ADR was decided over it; a warning in a JSON field is the same silence. (b) `seeky-bench index` stamping the tree itself — the harness would mutate its input; the generator owns the tree. (c) Keeping the constant and dropping date filters from the smoke set — it hides a category instead of measuring it.

### Wave 2 — `Navigational` filename weight

One factor: the `Navigational` row's `filename` weight `w`, with `lexical = 1`, `dense = 1`, `k = 60`, and every other knob at the shipped default. RRF order is invariant to a common scale, so this is the ratio that matters.

- **Grid (pre-registered):** `w ∈ {2, 4, 8, 16, 32}` against the shipped `w = 1`. 32 makes the filename channel decide the order with lexical and dense as tie-breakers, the regime the "filename only" column above suggests; 2 is the smallest change.
- **Class membership is pinned before any arm runs.** The class depends on the analyzer and on the index's extension registry (the known-item `<name> <ext>` rule). S2.1 builds the E1 index of every set, reads its distinct `files.ext`, runs `crates/seeky-search/examples/query-classes.rs` with that set, and commits one class TSV per set and configuration with ADR-0084. G1, G3, and G5 are defined by those TSVs, never recomputed after an arm runs. Counts measured with each corpus's indexed extensions (to be re-confirmed from the E1 indexes in S2.1): `sdc-v3` default 29 of 168, `sdc-v3` `code_enabled` 7 of 38, `sdc-smoke-v1` default 10 of 40 and `code_enabled` 3 of 5, `code-semantic-distill-v1` 4 of 28 (`gerar relatórios mensais e exportar em PDF` is `Navigational` only when `pdf` is in the registry, and that corpus has no `.pdf`), `sdc-context-dev` 0 of 48. The funnel plan's published smoke count (8) used a different extension list.
- **Tuning set:** `sdc-v3` dev, default configuration (168 queries).
- **Confirmation set, never tuned on:** `sdc-smoke-v1` dev, default configuration (40; 10 `Navigational`: 5 `filename_partial`, 5 `mixed_semantic_metadata`).
- **Guard sets (risk population; not independent confirmation):** the `code_enabled` configuration of `sdc-v3` dev (shares the tuning corpus and qrels), of `sdc-smoke-v1` dev, and `code-semantic-distill-v1` dev. Their `Navigational` queries are snake_case or camelCase code terms: `Navigational` by token shape, not by intent, exactly where a large filename weight can let weak name matches outrank strong content matches.
- **Invariance set:** `sdc-context-dev` (48; 0 `Navigational`), and every non-`Navigational` query of every set, must be identical in every metric, because the change is a class row.
- **Determinism control:** E1 runs twice from two fresh indexes (`e1`, `e1b`) before any arm. Every (query, metric) pair that differs between them is reported, and G3 excludes exactly those pairs when it compares an arm with `e1`. If nDCG@10 or Success@1 differs for any query between `e1` and `e1b`, S2.2 stops and the cause is investigated before any arm counts, because G1, G2, G4, and G5 rest on those metrics.
- **Selection rule:** among arms passing G1–G5, the smallest `w` whose `sdc-v3` dev `Navigational`-subset nDCG@10 is within 1.0 point of the best passing arm. G6 is then measured on the selected arm only; if it fails, the next arm by increasing `w` among those that pass G1–G5 **and** are within 1.0 point of the best passing arm is measured, and if none passes G6, nothing is adopted. If no arm passes G1–G5, nothing is adopted; the report says so, and the alternatives below become the next plan.

**Gates** (paired bootstrap, 10,000 resamples, seed `20261208`, against E1 with declared mtimes):

| Gate | Set | Criterion |
|---|---|---|
| G1 | `sdc-v3` dev `Navigational` subset (29) | Δ nDCG@10 > 0 with the 95% CI lower bound > 0 |
| G2 | `sdc-v3` dev, all 168 | Δ macro nDCG@10 ≥ 0; no category **or language slice** drops more than 2.0 points (methodology §5.5 Q2, as applied in ADR-0083 §4) |
| G3 | every set and configuration | 0 non-`Navigational` queries change (any metric, after the determinism control) |
| G4 | `sdc-smoke-v1` dev, default | Δ macro nDCG@10 ≥ 0; `filename_partial` and `mixed_semantic_metadata` each drop at most 2.0 (5 queries each: deliberately stricter than ADR-0083, which only reported smoke deltas; ADR-0084 states the departure) |
| G5 | `Navigational` subset of each guard set (`sdc-v3` `code_enabled` 7, `sdc-smoke-v1` `code_enabled` 3, `code-semantic-distill-v1` 4) | per set, subset Δ nDCG@10 ≥ −2.0; and per query, no subset query loses Success@1 or more than 0.10 nDCG@10 |
| G6 | `sdc-s` Hybrid latency, CPU, cold query cache, selected arm only | p95 not worse than E1 by more than 10 % (dev-machine run-to-run noise; the change adds no work, this checks that) |

G1 is a subset gate, unlike ADR-0083's tuning-lever rule (CI lower bound on the overall score), because the lever acts on 29 of 168 queries by construction and G3 holds the other 139 fixed: the overall Δ is the subset Δ scaled by 29/168, so an overall CI would mostly measure the untouched queries. The report still gives the overall paired CI and the weighted primary score (methodology §5.3) for every arm.

Small samples: 29, 10, 7, 3, and 4 `Navigational` queries. Per-query results are reported for every `Navigational` query and the numbers are labeled exploratory. Disclosure (ADR-0047): decided on `dev` only; no held-out confirmation (ADR-0047).

Rejected for now: (a) a separate RRF `k` per retriever (small `k` for filename in `Navigational`) — new config field and fusion code for an effect the weight can show first; (b) pinning an exact-stem filename hit to rank 1 — helps only complete-name queries, adds a rule outside fusion, and bypasses the content check that `mixed_semantic_metadata` needs; (c) ordering non-reranked emissions by `document.score` — measured and rejected by the funnel plan (D18: `sdc-context-dev` −4.88); (d) re-tuning `Conceptual` or `Mixed` rows in the same sweep — confounds the attribution and touches the cross-lingual queries the funnel plan already protected.

## Waves

### Wave 1 — Declared-mtime integrity (no product change)

- [ ] S1.1 `stamp-mtimes`: add `SPEC-0003-R40` (status `Open`, plan link) and the SPEC-0003 0.7 changelog row; implement `python -m sdc_generator stamp-mtimes --output <tree>` and document it in `tools/sdc-generator/README.md` and `bench/corpora/sdc/README.md`. Tests first in `tools/sdc-generator/tests/test_mtime.py`: `test_stamp_mtimes_restores_declared_dates_after_a_pin`, `test_stamp_mtimes_is_idempotent`, `test_stamp_mtimes_reports_missing_files_without_creating_them`, `test_stamp_mtimes_rejects_missing_or_unparseable_modified_at` (typed `SdcError`, no file touched). The amendment cites decision D-0095 (SPEC-0004 has no requirement that the generator stamps mtimes) and is reviewed under ADR-0029 like an ADR.
- [ ] S1.2 `seeky-bench index` check and fixtures: tests first in `tools/seeky-bench/tests/eval_fixture.rs` — `index_rejects_sdc_tree_without_declared_mtimes` (names the count and the restamp command, creates no data directory content), `index_accepts_sdc_tree_with_declared_mtimes`, `index_does_not_check_mtimes_for_beir_datasets`, `index_rejects_sdc_row_with_missing_or_unparseable_modified_at` (typed dataset error, no panic); the SDC test fixture stamps its declared `modified_at`; flip R40 to `Implemented` with these test names.
- [ ] S1.3 Smoke gate: replace "Pin corpus mtimes" in `.github/workflows/smoke-gate.yml` with `stamp-mtimes` from the candidate checkout over both trees; record the workflow's reasoning in its comment.
- [ ] S1.4 Report `docs/benchmarks/results/2026-12-08-declared-mtime-baseline/report.md`: E0 against E1 (tables above, per-category, per-language-slice, per-query for changed queries), the per-retriever table, the retroactive Q2 check of Open question 2, raw JSON and configs; a dated erratum note (text only, no number edited) in the four ADR-0083-era reports that mention `mixed_semantic_metadata`, linking it; `CHANGELOG.md` entry.

**Acceptance:** `seeky-bench index` on a pinned copy of `sdc-smoke` fails with `CORPUS_MTIME_MISMATCH`; after `stamp-mtimes` it indexes; E1 is reproduced from the committed configs.
**Tests:** the eight named tests above; `python -m unittest discover -s tools/sdc-generator/tests`; `cargo test -p seeky-bench`; `python tools/spec-tests/spec_tests.py --check`.

### Wave 2 — `Navigational` filename weight

- [ ] S2.1 Pre-registration: ADR-0084 (`Proposed`) with the grid, sets, gates, and selection rule above, copied verbatim; build the E1 indexes of every set and configuration, derive each index's extension set, and commit the class TSVs (`docs/benchmarks/results/2026-12-08-navigational-filename-weight/classes/`) and the arm configs with the ADR, before any arm runs; SPEC-0010 R42 text names ADR-0084 as the ADR that pre-registers the `Navigational` row sweep (amendment reviewed under ADR-0029). No code.
- [ ] S2.2 Run E1 twice (determinism control) and the five arms under the same binary, mtime-stamped trees, and procedure (`seeky-bench index` + `eval` per set and configuration; `perf --stage hybrid --query-cache cold` on `sdc-s` for E1 and the selected arm, by the selection rule). Report `docs/benchmarks/results/2026-12-08-navigational-filename-weight/report.md` with every gate, per-category and per-language-slice tables, and per-query results for every `Navigational` query; record the selection in **Decisions**. No default changes in this step.
- [ ] S2.3 Only if an arm passes: set the `Navigational` row in `FusionConfig::default()` (`crates/seeky-core/src/ranking.rs`) with an ADR-0084 citation; update `DEFAULT_CONFIG_HASH` and `defaults_match_the_spec_initial_values`; test first in `seeky-core` `navigational_class_weights_emphasize_filename` and in `seeky-search` `fuse` tests `navigational_filename_rank_one_outranks_lexical_dense_pair_at_default_weights` (a hermetic rank fixture derived from the selected `w`: a filename rank-1 unit absent from lexical and dense against a unit at filename, lexical, and dense ranks the selected `w` provably overturns; the `q-sdc-v1-000406` pattern needs `w` above about 19, so it is used only if `w = 32` is selected) and `baseline_config_keeps_equal_navigational_weights`; ADR-0084 decision section filled and sent for delegated acceptance (ADR-0029); `CHANGELOG.md`. If no arm passes: ADR-0084 records "not adopted", status `Accepted` with the evidence, and the plan closes with the alternatives as follow-ups.
- [ ] S2.4 Full §5 green suite, PR from `plan/declared-mtimes-and-navigational-fusion`, shared index rows (ADR index, spec index, maintainer queue: physical-T1 S2 confirmation) proposed in the PR description; if S2.3 adopted a weight, the PR carries the `smoke-rebaseline` label and a `smoke-rebaseline: ADR-0084` line (the smoke gate's config-hash change, as in ADR-0083's PR).

**Acceptance:** the S2.2 report shows G1–G5 for every arm, G6 for the measured arm(s), and the selected arm (or none); if adopted, the shipped default reproduces the selected arm's `sdc-v3` dev result from a fresh index.
**Tests:** the three named S2.3 tests; `cargo test --workspace`; quality evidence only from `seeky-bench`.

## Affected files and modules

- `tools/sdc-generator/sdc_generator/{cli.py,build.py}`, `tools/sdc-generator/tests/test_mtime.py`, `tools/sdc-generator/README.md`, `bench/corpora/sdc/README.md`.
- `tools/seeky-bench/src/{corpus.rs,lib.rs}`, `tools/seeky-bench/tests/{eval_fixture.rs,support/sdc.rs}`.
- `.github/workflows/smoke-gate.yml`.
- `crates/seeky-core/src/ranking.rs` (`Navigational` row, hash test), `crates/seeky-search/src/fuse.rs` (tests).
- `docs/specs/SPEC-0003-evaluation-harness.md` (R40, changelog, §6.1), `docs/specs/SPEC-0010-ranking-pipeline.md` (R42 text, changelog), `docs/adr/0084-*.md`, `docs/benchmarks/results/2026-12-08-*`, erratum notes in `docs/benchmarks/results/2026-12-07-{relevance-funnel-baseline,scored-filename,identifier-clause,relevance-funnel-bakeoff}/report.md`, `CHANGELOG.md`.
- **Public contracts (§4.2):** the `seeky-bench index` CLI gains one failure mode (`CORPUS_MTIME_MISMATCH`) for SDC corpora; callers that index an SDC tree must stamp it first (CI: S1.3; local scripts: the README command). `sdc_generator` gains one subcommand. If S2.3 adopts, the `RankingConfig` default (a persisted-format-adjacent value hashed into run records) changes one row: existing settings files carry no ranking config, so an install sees the new default; committed bench configs carry explicit `ranking` objects and are unaffected; the v1 path is unchanged.

## Risks and rollback

- An agent or script that indexes a pinned or copied SDC tree now fails instead of producing wrong numbers. That is the intent; the error names the one-line fix.
- The smoke gate's baseline checkout (`main`) has no `stamp-mtimes` until this merges: S1.3 runs the candidate's tool over both trees.
- A large `w` makes weak partial filename matches outrank strong content matches for queries that are `Navigational` only by token shape. G5 measures exactly that population; the selection rule prefers the smallest sufficient `w`.
- Rollback: Wave 1 is tooling only (revert the commits; the workflow returns to the constant). Wave 2 is one row of `FusionConfig::default()` (revert S2.3; ADR-0084 is then superseded by a reverting ADR).

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | Physical-T1 confirmation of G6 | run on T1 / accept T1-emulated | queue it in `maintainer-queue.md` with the funnel plan's T1 item | nothing (S2.4 queues it) |
| 2 | ADR-0083's adopted defaults were also judged with no valid dates on `mixed_semantic_metadata` | retroactive Q2 check of the pre-ADR-0083 `prog` config against the shipped default on the declared-date tree / leave as is | S1.4 runs it (one extra index and eval) and reports it; a regression found there becomes its own follow-up plan, not part of this one | nothing |

## Decisions

### D2 — Approval and its non-blocking clarifications (2026-12-08)

- By: claude-opus-5-5
- Options: approve as resubmitted; approve with the reviewer's four clarifications
- Chosen: with them: the determinism exclusion is per (query, metric) pair and an nDCG@10 or Success@1 difference between `e1` and `e1b` stops S2.2; the G6 fallback stays inside the 1.0-point band; Context cites D-0095 only; G4's departure from ADR-0083 is stated.
- Revert: n/a

### D1 — Acceptance review findings (2026-12-08)

- By: claude-opus-5-5 (author), after review by `llm:claude-opus-5-5@revision-unavailable` (separate session, ADR-0029; same model family, no other family available)
- Options: keep the draft gates; adopt the four blocking fixes and the non-blocking suggestions
- Chosen: adopt them. G5 now gates the `Navigational` subset of each code set with a per-query rule, because a whole-set −2.0 would allow about −11 points on 7 of 38 queries; selection uses G1–G5 and G6 runs on the selected arm with a fallback; G2 adds language slices (methodology §5.5); class membership is pinned by committed TSVs from each index's extension set (code-semantic-distill is 4, not 5); E1 runs twice as a determinism control; malformed `modified_at` tests in Python and Rust; ADR-0047 disclosure wording; `sdc-v3` `code_enabled` is a guard set, not a confirmation set; `smoke-rebaseline` label if a weight is adopted; retroactive Q2 check of ADR-0083 in S1.4.
- Revert: n/a (pre-approval change)

## Log

- 2026-12-08 — claude-opus-5-5 — plan written from the E0/E1 and per-retriever measurements in §Context (raw runs on the dev machine; committed with S1.4).
- 2026-12-08 — claude-opus-5-5 — acceptance review 1 rejected the draft (4 blocking findings); all applied (D1), resubmitted.
- 2026-12-08 — claude-opus-5-5 — approved by delegated review 2 (`llm:claude-opus-5-5@revision-unavailable`, ADR-0029); clarifications applied (D2); status `in progress`, starting S1.1.
