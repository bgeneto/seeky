# Declared-mtime benchmark integrity and Navigational filename fusion weight

- **Status:** done
- **Owner:** claude-opus-5-5
- **Approved:** maintainer, 2026-12-08 (after external review 1 and D3; no second round)
- **Updated:** 2026-12-08
- **Branch:** `plan/declared-mtimes-and-navigational-fusion`
- **Records:** `SPEC-0003` v0.8 (new R40: `index` refuses an SDC tree whose files do not carry their declared `modified_at`); `SPEC-0004` v0.9 (§4.1 and R14 list the offline `stamp-mtimes` command); `ADR-0085` (new; pre-registers the `Navigational` class-weight sweep and, if a candidate passes, supersedes the `ADR-0054` `Navigational` row only); `SPEC-0010` (R42 text names ADR-0085)

## Current state

- **Next:** none in this plan. The PR from `plan/declared-mtimes-and-navigational-fusion` waits for review and merge; whoever merges applies the shared-file edits in `pr-description.md`. Follow-ups for new plans: filename scoring of numbers embedded in code identifiers (ADR-0085 consequences), D4, and the `cross_language` fusion gap.
- **Work in progress:** none.
- **Verify before continuing:** `cargo test -p seeky-bench`, `python -m unittest discover -s tools/sdc-generator/tests`, and `python tools/spec-tests/spec_tests.py --check`
- **Notes for the next agent:**
  - The gitignored `sdc-s` tree and every committed SDC tree carry their mtimes on disk only; git never records them. `PYTHONPATH=tools/sdc-generator python -m sdc_generator stamp-mtimes --output bench/corpora/sdc/<id>` (S1.1; in PowerShell set `$env:PYTHONPATH = "tools/sdc-generator"` first) restores them; until S1.1 lands, `tools/sdc-generator/sdc_generator/build.py::materialize_modified_at` is the function to call per `corpus.jsonl` row.
  - The CI smoke gate (`.github/workflows/smoke-gate.yml`, step "Pin corpus mtimes") deliberately stamps every corpus file to `2020-01-01T00:00:00Z`. Running that step's `find … touch` locally from the repository root rewrites the gitignored `sdc-s` tree too. That is how the local tree lost its dates on 2026-12-05 (directory times show a re-materialization at 01:33 that day).
  - Never read or tune on `test` (ADR-0047). Every arm config carries an explicit `ranking` object (D9 of the funnel plan): without one, `seeky-bench` evaluates the frozen v1 path.
  - A ranking-config change changes the engine config snapshot hash, so every arm needs its own `seeky-bench index` data directory (about 2 minutes for `sdc-s` on the dev machine).
  - ADR number: `ADR-0084` is drafted on the unmerged branch `plan/2026-12-06-preview-rendering-and-highlights`, so this plan uses `ADR-0085`. Re-check the next free number against `main` and the open plan branches in S2.1 and again before S2.4.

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

- In scope: `tools/sdc-generator` (`stamp-mtimes`), `tools/seeky-bench` (`index` mtime check, test fixtures), `.github/workflows/smoke-gate.yml`, `SPEC-0003` R40, `SPEC-0004` §4.1 and R14; the `Navigational` row of `FusionConfig::default()` (`seeky-core`), `DEFAULT_CONFIG_HASH`, ADR-0085, SPEC-0010 R42 text; benchmark reports; `CHANGELOG.md` entries proposed in the PR description (AGENTS.md §4.6).
- Not in scope:
  - Any other class row (`Conceptual`, `Identifier`, `Mixed`), RRF `k`, candidate depths, the filename scorer, the analyzer's class rules, the document layer, dedupe, and reranking. The `cross_language` gap (27.44) stays a separate follow-up.
  - The frozen v1 path (`baseline_config`, SPEC-0010-R1): unchanged, so the SPEC-0002 goldens do not move.
  - Re-publishing the ADR-0083 reports. Their numbers stay as measured; each gets a dated erratum note that links the corrected baseline (§7 "never hand-edit benchmark numbers").
  - A per-retriever `k` or score-aware filename fusion (see rejected alternatives): only if the weight sweep fails.

## Approach and rejected alternatives

### Wave 1 — declared mtimes

- `python -m sdc_generator stamp-mtimes --output <tree>`, run from the repository root with `PYTHONPATH=tools/sdc-generator` (the generator has no build system). It reads `corpus.jsonl` and validates every row before it touches any file: `metadata.relative_path` must be a relative POSIX path inside the tree, and `metadata.modified_at` must be present and parseable with a UTC offset; a bad row fails with `SdcError` `SCHEMA_INVALID` (file, line, field) and no file is touched. It then stamps each existing file whose mtime differs with `materialize_modified_at` (the same function `build` uses) and prints a JSON summary (rows, stamped, already declared, missing). A row whose file is missing is listed, and the command exits 1 (`IO_ERROR`) after stamping the files that exist; it never creates a file. Offline and standard library only, like the rest of the generator.
- `seeky-bench index` for an SDC corpus compares each indexed root's files (rows of `corpus.jsonl` under the selected root labels) with their declared `modified_at`, before the engine opens and before the data directory or `--output` is created, in whole seconds with a 2-second tolerance (FAT-class filesystems). Any mismatch fails with exit 3 (`Failure::dataset`, SPEC-0003 §5.7): `CORPUS_MTIME_MISMATCH: <n> of <m> files do not carry their declared modified_at; run PYTHONPATH=tools/sdc-generator python -m sdc_generator stamp-mtimes --output bench/corpora/sdc/<id>`. A row whose `modified_at` is missing or unparseable, or whose file is missing, fails the same way (exit 3, typed, no panic), both when a judgment set is published and in the manifest-only path (`sdc_index_manifest_hash`, which today never opens the files). BEIR datasets have no declared dates and are untouched. The `perf` fresh-index suites (`indexing`, `interference`) are not checked: they measure cost, not ranking, and every quality number and every `perf --suite search` run reads an index that `index` built (D3).
- The smoke gate keeps "Pin corpus mtimes", which still gives every other file under `bench/corpora` one instant in both checkouts, and adds "Stamp declared SDC mtimes" after it, over `bench/corpora/sdc/sdc-smoke` of both checkouts. The step uses `candidate/tools/sdc-generator` when `PYTHONPATH=<dir> python3 -m sdc_generator stamp-mtimes --help` succeeds there, `baseline/tools/sdc-generator` otherwise, and fails closed if neither has the command. On `pull_request` the workflow file comes from the merge ref while `candidate` is the PR head, so the PR that introduces the command has it only in `candidate`, and a PR opened before that PR merges has it only in `baseline`. The tool is standard library only, and `ubuntu-24.04`'s `python3` is 3.12, the generator's minimum. The declared dates come from the committed `corpus.jsonl`, so baseline and candidate still index identical signatures (the pin's original purpose), and the date-filtered smoke queries become answerable.
- The `seeky-bench` test fixtures that write an SDC tree stamp the `modified_at` they declare.

Rejected: (a) a warning in the run record instead of a failure — the defect was silent for three days and an ADR was decided over it; a warning in a JSON field is the same silence. (b) `seeky-bench index` stamping the tree itself — the harness would mutate its input; the generator owns the tree. (c) Keeping the constant and dropping date filters from the smoke set — it hides a category instead of measuring it. (d) Running the candidate's `stamp-mtimes` unconditionally in the smoke gate — it breaks every PR opened before Wave 1 merges (D3).

### Wave 2 — `Navigational` filename weight

One factor: the `Navigational` row's `filename` weight `w`, with `lexical = 1`, `dense = 1`, `k = 60`, and every other knob at the shipped default. RRF order is invariant to a common scale, so this is the ratio that matters.

- **Grid (pre-registered):** `w ∈ {2, 4, 8, 16, 32}` against the shipped `w = 1`. 32 makes the filename channel decide the order with lexical and dense as tie-breakers, the regime the "filename only" column above suggests; 2 is the smallest change.
- **Class membership is pinned before any arm runs.** The class depends on the analyzer and on the index's extension registry (the known-item `<name> <ext>` rule). S2.1 builds the E1 index of every set, reads its distinct `files.ext`, runs `crates/seeky-search/examples/query-classes.rs` with that set, and commits one class TSV per set and configuration with ADR-0085. G1, G3, and G5 are defined by those TSVs, never recomputed after an arm runs. Counts measured with each corpus's indexed extensions (to be re-confirmed from the E1 indexes in S2.1): `sdc-v3` default 29 of 168, `sdc-v3` `code_enabled` 7 of 38, `sdc-smoke-v1` default 10 of 40 and `code_enabled` 3 of 5, `code-semantic-distill-v1` 4 of 28 (`gerar relatórios mensais e exportar em PDF` is `Navigational` only when `pdf` is in the registry, and that corpus has no `.pdf`), `sdc-context-dev` 0 of 48. The funnel plan's published smoke count (8) used a different extension list.
- **Tuning set:** `sdc-v3` dev, default configuration (168 queries).
- **Confirmation set, never tuned on:** `sdc-smoke-v1` dev, default configuration (40; 10 `Navigational`: 5 `filename_partial`, 5 `mixed_semantic_metadata`).
- **Guard sets (risk population; not independent confirmation):** the `code_enabled` configuration of `sdc-v3` dev (shares the tuning corpus and qrels), of `sdc-smoke-v1` dev, and `code-semantic-distill-v1` dev. Their `Navigational` queries are snake_case or camelCase code terms: `Navigational` by token shape, not by intent, exactly where a large filename weight can let weak name matches outrank strong content matches.
- **Invariance set:** `sdc-context-dev` (48; 0 `Navigational`), and every non-`Navigational` query of every set, must be identical in every metric, because the change is a class row.
- **Determinism control:** E1 runs twice (`e1`, `e1b`), each from a fresh index, on every set and configuration the gates read: `sdc-v3` dev default and `code_enabled`, `sdc-smoke-v1` dev default and `code_enabled`, `code-semantic-distill-v1` dev (`code_enabled`), and `sdc-context-dev-v1` dev default. It compares the nine per-query metrics `seeky-bench eval` writes (`ndcg_10`, `condensed_ndcg_10`, `unjudged_rate_10`, `mrr_10`, `recall_100`, `success_1`, `duplicate_rate_10`, `collapsible_duplicate_rate_10`, `family_recall_10`). A value *differs* when the absolute difference exceeds `1e-9` (the repeat tolerance of SPEC-0003 §5.6); a metric reported unavailable on both sides is equal. Every differing (query, metric) pair is reported and excluded from G3. If `ndcg_10` or `success_1` differs for any query, S2.2 stops, and the cause is investigated before any arm counts (D2).
- **G3 adjudication:** when an arm is compared with `e1`, a non-`Navigational` query whose `ndcg_10` or `success_1` differs fails G3 for that arm, unconditionally. A non-`Navigational` (query, metric) pair that differs only in one of the other seven metrics, and is not on the `e1`/`e1b` list, is adjudicated once per set and configuration: build a third fresh E1 index (`e1c`) and a second fresh index of the arm. The pair is an index-build tie-break if either repeat gives a value different from its own first index for that pair; otherwise the configuration caused it, and the arm fails G3. Each adjudicated pair is reported with the query's `run.trec` rows from every index. (`class_weights.navigational` is read only for `QueryClass::Navigational` in `fuse()`, so a confirmed difference would be a defect, not an effect.)
- **Significance (G1):** `seeky-bench compare --baseline <e1> --candidate <nav-w2> … --candidate <nav-w32>` on `sdc-v3` dev default gives each arm's two-sided paired randomization p-value for `ndcg_10` and its Holm adjustment across the five-arm family (SPEC-0003-R11, methodology §6). `compare` has no query-subset option, so it runs on all 168 queries. G3 holds every non-`Navigational` `ndcg_10` difference at exactly zero, and a zero difference carries no sign in the randomization test, so the test is on the `Navigational` differences (up to Monte Carlo error).
- **Selection rule:** let `b` be the arm that passes G1–G5 with the highest `sdc-v3` dev `Navigational`-subset nDCG@10 (a tie goes to the smaller `w`). An arm is *eligible* if it passes G1–G5 and its subset nDCG@10 is within 1.0 point of `b`'s, **or** the paired 95% bootstrap CI of `b − arm` on that subset includes 0 (a difference inside the CI is a tie, methodology §6; ADR-0083 §4 sends ties to the arm closest to the current default). The smallest eligible `w` is selected. G6 is then measured on it; if it fails (after the re-measurement below), the next eligible arm by increasing `w` is measured, and if none passes G6, nothing is adopted. If no arm passes G1–G5, nothing is adopted; the report says so, and the alternatives below become the next plan.
- **Latency protocol (G6):** `seeky-bench perf --corpus sdc-s --config <config> --data-dir <index> --output <dir> --suite search --stage hybrid --query-cache cold --tier T1-emulated --cpus 0-7 --memory-limit 12884901888 --repetitions 30` (the T1-emulated profile of ADR-0083; 30 repetitions per methodology §6), E1 and the arm back to back with no other build or benchmark on the machine. The weight adds no work, so a miss is first treated as noise: it triggers one re-measurement, interleaved E1, arm, E1, arm, in a quiet window the report records, and the arm fails G6 only if the re-measurement also misses.
- **Opt-in rerank path (informational):** `Navigational` queries are reranked when reranking is on (`rerank_allowed`, `skip_margin = None`), and the weight changes the prefix the reranker sees. S2.2 runs the `rr512` configuration of the ADR-0083 bake-off (`rerank.enabled`, `token_budget = 512`) for E1 and the selected arm on `sdc-v3` dev default and reports the paired Δ with its CI. It is not a gate, because reranking is opt-in; a loss whose CI excludes 0 is stated in ADR-0085's consequences.

**Gates** (paired bootstrap, 10,000 resamples, seed `20261208`, against E1 with declared mtimes):

| Gate | Set | Criterion |
|---|---|---|
| G1 | `sdc-v3` dev `Navigational` subset (29) | Δ nDCG@10 > 0, the subset's 95% CI lower bound > 0, and Holm-adjusted p < 0.05 across the five arms (Significance above) |
| G2 | `sdc-v3` dev, all 168 | Δ macro nDCG@10 ≥ 0; no category **or language slice** drops more than 2.0 points (methodology §5.5 Q2, as applied in ADR-0083 §4) |
| G3 | the six sets and configurations of the determinism control | 0 non-`Navigational` queries change in `ndcg_10` or `success_1`; in the other seven metrics, none after the determinism control and the adjudication above |
| G4 | `sdc-smoke-v1` dev, default | Δ macro nDCG@10 ≥ 0; `filename_partial` and `mixed_semantic_metadata` each drop at most 2.0 (5 queries each: deliberately stricter than ADR-0083, which only reported smoke deltas; ADR-0085 states the departure) |
| G5 | `Navigational` subset of each guard set (`sdc-v3` `code_enabled` 7, `sdc-smoke-v1` `code_enabled` 3, `code-semantic-distill-v1` 4) | per set, subset Δ nDCG@10 ≥ −2.0; and per query, no subset query loses Success@1 or more than 0.10 nDCG@10 |
| G6 | `sdc-s` Hybrid latency, CPU, cold query cache, selected arm only | p95 not worse than E1 by more than 10 % (Latency protocol above; the change adds no work, this checks that) |

G1 is a subset gate, unlike ADR-0083's tuning-lever rule (CI lower bound on the overall score), because the lever acts on 29 of 168 queries by construction and G3 holds the other 139 fixed: the overall Δ is the subset Δ scaled by 29/168, so an overall CI would mostly measure the untouched queries. The report still gives the overall paired CI and the weighted primary score (methodology §3.1) for every arm.

Small samples: 29, 10, 7, 3, and 4 `Navigational` queries. Per-query results are reported for every `Navigational` query and the numbers are labeled exploratory. The `sdc-v3` and `sdc-smoke-v1` `Navigational` queries are template-generated (complete names of byte copies; `<title> in <ext>`), so a gain there may not carry over to free-form navigational queries; G5, the tie rule, and per-query results are the mitigations. Disclosure (ADR-0047): decided on `dev` only; no held-out confirmation (ADR-0047).

Rejected for now: (a) a separate RRF `k` per retriever (small `k` for filename in `Navigational`) — new config field and fusion code for an effect the weight can show first; (b) pinning an exact-stem filename hit to rank 1 — helps only complete-name queries, adds a rule outside fusion, and bypasses the content check that `mixed_semantic_metadata` needs; (c) ordering non-reranked emissions by `document.score` — measured and rejected by the funnel plan (D18: `sdc-context-dev` −4.88); (d) re-tuning `Conceptual` or `Mixed` rows in the same sweep — confounds the attribution and touches the cross-lingual queries the funnel plan already protected.

## Waves

### Wave 1 — Declared-mtime integrity (no product change)

- [x] S1.1 `stamp-mtimes`: add `SPEC-0003-R40` (status `Open`, plan link; exit 3, nothing created on failure, missing files, the `PYTHONPATH` hint, `perf` fresh-index suites out of scope) with SPEC-0003 version 0.8 in the header and changelog (0.7 is already used by two earlier rows), and list `stamp-mtimes` as an offline command in SPEC-0004 §4.1 and R14 (version 0.9, changelog); implement `python -m sdc_generator stamp-mtimes --output <tree>` and document it in `tools/sdc-generator/README.md` and `bench/corpora/sdc/README.md`. Tests first in `tools/sdc-generator/tests/test_mtime.py`: `test_stamp_mtimes_restores_declared_dates_after_a_pin`, `test_stamp_mtimes_is_idempotent`, `test_stamp_mtimes_reports_missing_files_without_creating_them` (exit 1, the other files stamped), `test_stamp_mtimes_rejects_missing_or_unparseable_modified_at` (typed `SdcError`, no file touched). Both amendments cite decision D-0095 (SPEC-0004 has no requirement that the generator stamps mtimes) and are reviewed under ADR-0029 like an ADR.
- [x] S1.2 `seeky-bench index` check and fixtures: tests first in `tools/seeky-bench/tests/eval_fixture.rs` — `index_rejects_sdc_tree_without_declared_mtimes` (exit 3; names the count and the restamp command with `PYTHONPATH`; creates neither data directory content nor `--output`), `index_accepts_sdc_tree_with_declared_mtimes`, `index_does_not_check_mtimes_for_beir_datasets`, `index_rejects_sdc_row_with_missing_or_unparseable_modified_at` (exit 3, typed, no panic), `index_rejects_sdc_tree_with_a_missing_declared_file` (exit 3, no panic, manifest-only path); the SDC test fixture stamps its declared `modified_at`; flip R40 to `Implemented` with these test names.
- [x] S1.3 Smoke gate: keep "Pin corpus mtimes" and add "Stamp declared SDC mtimes" to `.github/workflows/smoke-gate.yml` as the approach describes (the candidate's generator if it has the command, the baseline's otherwise, fail closed if neither; `PYTHONPATH` set; `sdc-smoke` of both checkouts); record the reasoning, including the merge-ref case, in the workflow comment. Check: the workflow still loads as YAML, and the step's script, run locally against two checkouts, stamps both `sdc-smoke` trees with the command only in `candidate` and with it only in `baseline`, and fails when neither has it.
- [x] S1.4 Report `docs/benchmarks/results/2026-12-08-declared-mtime-baseline/report.md`: E0 against E1 (tables above, per-category, per-language-slice, per-query for changed queries), the per-retriever table, the retroactive Q2 check of Open question 2, raw JSON and configs. A dated erratum note (text only, no number edited) links it from all nine 2026-12-07 reports, which all ran on the pinned tree: the eight of plan `2026-12-07-search-relevance-funnel-bottlenecks` and `rerank-reagg-token-budget`. The report lists the 2026-12-05 and 2026-12-06 reports that evaluated an SDC tree as possibly affected, without editing them: their raw results carry no run time to date them against the pin. The `CHANGELOG.md` entry is proposed in the PR description (AGENTS.md §4.6).

**Acceptance:** `seeky-bench index` on a pinned copy of `sdc-smoke` fails with exit 3 and `CORPUS_MTIME_MISMATCH`; after `stamp-mtimes` it indexes; E1 is reproduced from the committed configs; the S1.3 step stamps both checkouts in both fallback cases.
**Tests:** the nine named tests above; `python -m unittest discover -s tools/sdc-generator/tests`; `cargo test -p seeky-bench`; `python tools/spec-tests/spec_tests.py --check`.

### Wave 2 — `Navigational` filename weight

- [x] S2.1 Pre-registration: confirm the next free ADR number against `main` and every open plan branch (`0085` when this plan was written); ADR-0085 (`Proposed`) with the grid, sets, gates, determinism control and adjudication, significance test, selection rule, latency protocol, and informational rerank check above, copied verbatim; build the E1 indexes of every set and configuration, derive each index's extension set, and commit the class TSVs (`docs/benchmarks/results/2026-12-08-navigational-filename-weight/classes/`), the configs (E1, the five arms, the two `rr512` configs), and the exact `index`, `eval`, `compare`, and `perf` command lines with the ADR, before any arm runs; SPEC-0010 R42 text names ADR-0085 as the ADR that pre-registers the `Navigational` row sweep (amendment reviewed under ADR-0029). No code.
- [x] S2.2 Run `e1` and `e1b` on the six sets and configurations (determinism control) and the five arms, under the same binary, mtime-stamped trees, and procedure (`seeky-bench index` + `eval` per set and configuration); `compare` for the Holm family; the adjudication indexes only if a pair needs them; `perf` per the latency protocol for E1 and the selected arm; the informational `rr512` pair. Report `docs/benchmarks/results/2026-12-08-navigational-filename-weight/report.md` with every gate, raw and Holm-adjusted p-values, per-category and per-language-slice tables, per-query results for every `Navigational` query, and every adjudicated pair; record the selection in **Decisions**. No default changes in this step.
- [x] S2.3 Only if an arm passes: set the `Navigational` row in `FusionConfig::default()` (`crates/seeky-core/src/ranking.rs`) with an ADR-0085 citation; update `DEFAULT_CONFIG_HASH` and `defaults_match_the_spec_initial_values`. Tests first: in `seeky-core`, `navigational_class_weights_emphasize_filename`; in the `seeky-search` `fuse` tests, `navigational_filename_rank_one_outranks_lexical_dense_pair_at_default_weights` (a hermetic rank fixture derived from the selected `w`: a filename rank-1 unit absent from lexical and dense against a unit at filename, lexical, and dense ranks the selected `w` provably overturns; the `q-sdc-v1-000406` pattern needs `w` above about 19, so it is used only if `w = 32` is selected), `default_navigational_row_leaves_other_classes_unchanged` (for `Conceptual`, `Identifier`, and `Mixed`, the fused order and scores of one rank fixture are identical under the new default and under the pre-change row), and `baseline_config_keeps_equal_navigational_weights`. ADR-0085's decision section is filled and sent for delegated acceptance (ADR-0029). If no arm passes: ADR-0085 records "not adopted", status `Accepted` with the evidence, and the plan closes with the alternatives as follow-ups.
- [x] S2.4 Full §5 green suite; re-check the ADR number against `main` (renumber if it was taken); PR from `plan/declared-mtimes-and-navigational-fusion`, with the shared-file edits proposed in its description (`CHANGELOG.md` entries for both waves, the ADR index, the spec index rows for SPEC-0003, SPEC-0004, and SPEC-0010, and the maintainer queue item for the physical-T1 S2 confirmation); if S2.3 adopted a weight, the PR carries the `smoke-rebaseline` label and a `smoke-rebaseline: ADR-0085` line (the smoke gate's config-hash change, as in ADR-0083's PR).

**Acceptance:** the S2.2 report shows G1–G5 for every arm, G6 for the measured arm(s), and the selected arm (or none); if adopted, the shipped default reproduces the selected arm's `sdc-v3` dev result from a fresh index.
**Tests:** the four named S2.3 tests; `cargo test --workspace`; quality evidence only from `seeky-bench`.

## Affected files and modules

- `tools/sdc-generator/sdc_generator/{cli.py,build.py}`, `tools/sdc-generator/tests/test_mtime.py`, `tools/sdc-generator/README.md`, `bench/corpora/sdc/README.md`.
- `tools/seeky-bench/src/{corpus.rs,lib.rs}`, `tools/seeky-bench/tests/{eval_fixture.rs,support/sdc.rs}`.
- `.github/workflows/smoke-gate.yml`.
- `crates/seeky-core/src/ranking.rs` (`Navigational` row, hash test), `crates/seeky-search/src/fuse.rs` (tests).
- `docs/specs/SPEC-0003-evaluation-harness.md` (R40, header, changelog, §6.1), `docs/specs/SPEC-0004-sdc-corpus-and-judgments.md` (§4.1, R14, header, changelog), `docs/specs/SPEC-0010-ranking-pipeline.md` (R42 text, changelog), `docs/adr/0085-*.md`, `docs/benchmarks/results/2026-12-08-*`, erratum notes in the nine `docs/benchmarks/results/2026-12-07-*/report.md`. `CHANGELOG.md` and the ADR and spec indexes are proposed in the PR description, not edited on the branch (AGENTS.md §4.6).
- **Public contracts (§4.2):** the `seeky-bench index` CLI gains one failure mode (`CORPUS_MTIME_MISMATCH`) for SDC corpora; callers that index an SDC tree must stamp it first (CI: S1.3; local scripts: the README command). `sdc_generator` gains one subcommand. If S2.3 adopts, the `RankingConfig` default (a persisted-format-adjacent value hashed into run records) changes one row: existing settings files carry no ranking config, so an install sees the new default. In `tools/seeky-bench/configs/`, the 20 full configs with an explicit `ranking` object and the 16 `*.ranking.json` ranking objects keep their behavior and hash; the 9 full configs without a `ranking` object (`ci-smoke-lexical.json` among them) keep the frozen v1 behavior, but their schema-2 snapshot `config_hash` covers `RankingConfig::default()` and changes, hence `smoke-rebaseline` (S2.4). The v1 path is unchanged.

## Risks and rollback

- An agent or script that indexes a pinned or copied SDC tree now fails instead of producing wrong numbers. That is the intent; the error names the one-line fix.
- The smoke gate runs the merge ref's workflow against the PR head: the PR that adds `stamp-mtimes` has it only in `candidate`, and a PR opened before that PR merges has it only in `baseline`. S1.3 uses whichever checkout has it and fails closed if neither does.
- A large `w` makes weak partial filename matches outrank strong content matches for queries that are `Navigational` only by token shape. G5 measures exactly that population; the selection rule prefers the smallest sufficient `w`.
- Rollback: Wave 1 is tooling only (revert the commits; the workflow returns to the constant). Wave 2 is one row of `FusionConfig::default()` (revert S2.3; ADR-0085 is then superseded by a reverting ADR).

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | Physical-T1 confirmation of G6 | run on T1 / accept T1-emulated | queue it in `maintainer-queue.md` with the funnel plan's T1 item | nothing (S2.4 queues it) |
| 2 | ADR-0083's adopted defaults were also judged with no valid dates on `mixed_semantic_metadata` | retroactive Q2 check of the pre-ADR-0083 `prog` config against the shipped default on the declared-date tree / leave as is | S1.4 runs it (one extra index and eval) and reports it; a regression found there becomes its own follow-up plan, not part of this one | nothing |

## Decisions

### D7 — Sweep outcome: no arm selected (S2.2, 2026-12-08)

All five arms pass G1–G4 and fail G5 (report `2026-12-08-navigational-filename-weight`). On the `sdc-smoke-v1` `code_enabled` guard subset, `q-sdc-smoke-v1-000002` loses Success@1 at every `w`, and `q-sdc-smoke-v1-000005` too from `w = 4`. Both are snake_case code identifiers that embed the file's number (`…_2_002Sum`); the filename channel alone ranks a same-stem sibling first (relevant file third), and any `w ≥ 2` lets that rank overturn the lexical+dense margin. No arm is eligible under the selection rule, so nothing is selected; G6 and the `rr512` pair are defined for the selected arm and are not run. Per S2.3, ADR-0085 records "not adopted". The engine-side follow-up (embedded numbers in filename scoring, or the `Navigational` shape rule for code identifiers) is out of this plan's scope and becomes the next plan; the arms can then be re-run against the same gates.

### D6 — `eval --code-enabled` scores both configurations (S2.2, 2026-12-08)

`seeky-bench eval --code-enabled` lists the queries of both configurations (`sdc-v3`: 206 = 168 default + 38 `code_enabled`; smoke: 45 = 40 + 5); the other configuration's queries carry all nine metrics at 0 in every run. The pre-registered populations are the TSVs of S2.1 (one per set and configuration), so every gate reads only those queries; the others are reported as informational (unchanged in every arm). The determinism control compared all scored queries and found no difference.

### D5 — Class membership measured from the E1 indexes (S2.1, 2026-12-08)

The pinned TSVs (`classes/`) give `sdc-v3` default 29 of 168, `code_enabled` 7 of 38, `sdc-smoke-v1` default **8** of 40 (not 10), `code_enabled` 3 of 5, `code-semantic-distill-v1` 4 of 28, `sdc-context-dev` 0 of 48. The two smoke queries the planning estimate counted, `q-sdc-smoke-v1-000027` and `-000029`, name `.png` files; the bench indexes no images, so `png` is not in the index's extension registry and the analyzer classes them `Conceptual`. That is the engine's behavior on that index, which is what the pre-registration pins, so the TSVs stand: the smoke `Navigational` subset is 3 `filename_partial` and 5 `mixed_semantic_metadata`, and those two queries join the G3 invariance population. G4 reads categories (5 queries each), so its definition is unchanged. ADR-0085 records the same counts.

### D4 — Retroactive Q2 check of ADR-0083 (2026-12-08)

- By: claude-opus-5-5
- Finding (`S1.4` report §4): on declared-date trees ADR-0083 still passes Q2 on `sdc-v3` dev (+8.05 [+4.92, +11.58], worst slice −0.69), but its `sdc-context-dev` confirmation turns from +0.13 to −1.28 [−3.09, +0.00] (a tie by methodology §6; its literal "Δ ≥ 0" criterion is not met; `pt` slice −2.31 on one query: `q-ctx-003`, `q-ctx-033`, `q-ctx-045` changed).
- Options: act on it in this plan; report it and make it its own follow-up (Open question 2's recommendation)
- Chosen: report and follow up separately. Wave 2 does not touch the classes involved (`sdc-context-dev` has no `Navigational` query) and is measured against E1, the shipped default, either way.
- Revert: n/a

### D3 — External acceptance review 1 (2026-12-08)

- By: claude-opus-5-5 (author), after review by `llm:gemini-4-neon@revision-unavailable` (separate session, different model family, requested by the maintainer; verdict `CHANGES REQUIRED`: 3 blocking findings, 6 non-blocking, 1 question)
- Options: contest the findings; apply them
- Chosen: apply all of them, each checked against the repository first:
  1. Smoke gate (blocking): confirmed. `smoke-gate.yml` checks out the PR head as `candidate` while the workflow comes from the merge ref, and `tools/sdc-generator/pyproject.toml` has no build system. The new step uses whichever checkout has the command, sets `PYTHONPATH`, fails closed, and the existing pin stays for the rest of `bench/corpora`.
  2. Holm and CI ties (blocking): confirmed (methodology §6, AGENTS.md §6; SPEC-0003-R11 and `seeky-bench compare` already compute Holm families). G1 adds Holm-adjusted p < 0.05 over the five arms; selection treats a CI tie with the best arm like the 1.0-point band.
  3. G3 determinism (blocking): confirmed. `e1` and `e1b` cover the six sets and configurations, the nine metrics and the `1e-9` tolerance are named, and a difference in a secondary metric only is adjudicated with repeat indexes; an `ndcg_10` or `success_1` difference on a non-`Navigational` query stays an unconditional G3 fail.
  4. R40 details: exit 3, nothing created on failure, missing files (a fifth S1.2 test), `PYTHONPATH` in the hint.
  5. SPEC-0004 §4.1 and R14 list `stamp-mtimes` (v0.9); SPEC-0003 uses 0.8, because 0.7 is already taken.
  6. G6 flags pinned (`--suite search`; T1-emulated `--cpus 0-7 --memory-limit 12884901888`, as in ADR-0083; `--repetitions 30`), and a quiet-window re-measurement before a miss disqualifies an arm.
  7. `CHANGELOG.md` is proposed in the PR description (AGENTS.md §4.6). The ADR becomes `ADR-0085`, because `ADR-0084` is drafted on `plan/2026-12-06-preview-rendering-and-highlights`.
  8. The methodology citation is §3.1. The public-contract text names the 9 full configs without a `ranking` object: behavior unchanged, snapshot hash changed. (The review's "25 of 45" also counts the 16 `*.ranking.json` files, which are ranking objects themselves; the substance holds.) The erratum covers all nine 2026-12-07 reports. S2.3 adds a test that the other classes are unchanged.
  9. An informational `rr512` pair in S2.2.
  - Question (`perf` fresh-index suites): out of scope for R40, and the requirement says so: those suites measure cost, and every quality number and every `perf --suite search` run reads an index that `index` built.
- Approval: the D2 approval (same model family) is withdrawn, and the plan returns to `draft` for the external reviewer's second round. This is the plan's second rejection (review 1 and this one); ADR-0029 routes such an item to the maintainer, who requested this review and asked for its findings to be applied (2026-12-08).
- Revert: n/a (pre-approval change)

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
- 2026-12-08 — claude-opus-5-5 — external acceptance review 1 (`llm:gemini-4-neon@revision-unavailable`, requested by the maintainer) required changes: 3 blocking, 6 non-blocking, 1 question; all applied (D3); the D2 approval is withdrawn, status `draft`, resubmitted.
- 2026-12-08 — claude-opus-5-5 — approved by the maintainer after D3 (no second external round); status `in progress`, starting S1.1.
- 2026-12-08 — claude-opus-5-5 — S1.1 done: `stamp-mtimes` (validate-then-stamp, JSON summary, exit 1 on missing files) with four tests; SPEC-0003 0.8 adds R40 (`Open`), SPEC-0004 0.9 lists the command; both READMEs. Generator suite 122 tests OK; on the dev machine `sdc-smoke` 200/200 and `sdc-s` 10,000/10,000 already declared.
- 2026-12-08 — claude-opus-5-5 — S1.2 done: `corpus::check_sdc_declared_mtimes` runs in `index` after the corpus validates and before anything is created (exit 3; every row's `modified_at` validated; files under the selected roots must exist and match within 2 s); SDC fixture stamps its declared date; five tests; R40 `Implemented`. Acceptance on the dev machine: a pinned `sdc-smoke` copy fails with `CORPUS_MTIME_MISMATCH: 180 of 180 files` (exit 3), and after `stamp-mtimes` it indexes (174 documents). `cargo test -p seeky-bench` and clippy green.
- 2026-12-08 — claude-opus-5-5 — S1.3 done: smoke gate keeps the pin and adds "Stamp declared SDC mtimes" (candidate's generator, else the baseline's, else fail closed). Checked locally by running the step's script from the parsed workflow against two checkouts: command only in `candidate` → both trees 200/200 declared; only in `baseline` → 200/200; in neither → exit 1, nothing stamped.
- 2026-12-08 — claude-opus-5-5 — S1.4 done: report `2026-12-08-declared-mtime-baseline` (E0 70.48 → E1 80.09 on `sdc-v3` dev, +9.61 [+5.77, +14.07]; smoke 60.96 → 70.96; per-retriever table; retroactive Q2 check, D4); erratum notes in the nine 2026-12-07 reports; CHANGELOG text in `changelog-proposal.md` for the PR. Wave 1 accepted: the pinned `sdc-smoke` copy fails with exit 3, stamps, then indexes (S1.2 log line); E1 reproduced from `configs/base.json`.
- 2026-12-08 — claude-opus-5-5 — S2.1 done: ADR-0085 `Proposed` (pre-registration copied from §Approach; 0085 free on `main` and every remote branch); six E1 indexes built; class TSVs from each index's `files.ext` (D5: smoke 8, not 10); configs (E1, five arms, `rr512` for E1 and every arm, of which only E1 and the selected arm run); `commands.md`; SPEC-0010 0.8 names ADR-0085 in R42. No code.
- 2026-12-08 — claude-opus-5-5 — S2.2 done: `e1` = `e1b` on all six sets (0 differing pairs); five arms run per `commands.md`; every arm passes G1–G4 (`sdc-v3` `Navigational` subset +4.13 to +12.15, overall +0.71 to +2.10, Holm p ≤ 0.0076; G3 exact) and fails G5 (smoke `code_enabled`: `q-sdc-smoke-v1-000002`, and `-000005` from `w = 4`, lose Success@1). No arm selected (D7); G6 and `rr512` not run; D6 records the population rule. Report `2026-12-08-navigational-filename-weight`.
- 2026-12-08 — claude-opus-5-5 — S2.3 done (no-adoption path): ADR-0085 `Accepted`, outcome "not adopted" with the S2.2 evidence and the follow-up (embedded numbers in filename scoring, or the `Navigational` shape rule for code identifiers); `FusionConfig::default()` unchanged, so none of the four adoption tests applies.
- 2026-12-08 — claude-opus-5-5 — S2.4 done: full §5 suite green in the plan worktree (fmt, clippy with and without `hw-tests`, `cargo test --workspace`, `cargo deny`, spec-tests, plan-status, three Python suites, npm build/format/theme/i18n/unit); ADR-0085 still free on every other branch; PR opened with the shared-file edits in its description (`pr-description.md`). Plan done: Wave 1 adopted, Wave 2 not adopted (D7).
- 2026-12-08 — claude-opus-5-5 — D4 follow-up closed after merge: component ablation ([`2026-12-08-fusion-followups-diagnosis`](../../benchmarks/results/2026-12-08-fusion-followups-diagnosis/report.md) §2) attributes the whole `sdc-context-dev` difference to the `Scored` filename mode (3 queries, year token vs compact `202610`); reverting it costs `sdc-v3` −0.94 [−1.99, −0.08], so ADR-0083 stands. The G5 cause and the `cross_language` screen are in the same report.
