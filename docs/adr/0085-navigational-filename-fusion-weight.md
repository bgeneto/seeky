# ADR-0085 — Pre-registered `Navigational` filename fusion weight sweep

- **Status:** Proposed
- **Date:** 2026-12-08
- **Amends / Supersedes:** if, and only if, an arm passes the gates below, supersedes the **Navigational** row of the [ADR-0054](0054-query-class-weighted-fusion-default.md) class-weight table (`filename 1 : lexical 1 : dense 1`). The **Conceptual**, **Identifier** ([ADR-0083](0083-relevance-funnel-filename-scoring-and-identifier-clause.md)), and **Mixed** rows, RRF `k = 60`, and the frozen v1 path are not touched.
- **Related:** [SPEC-0010](../specs/SPEC-0010-ranking-pipeline.md) R42 (a class-weight row change needs an ADR), [SPEC-0003](../specs/SPEC-0003-evaluation-harness.md) R11 and R40, [methodology](../benchmarks/methodology.md) §3.1, §5.5, §6, [ADR-0047](0047-release-1-0-decides-on-dev.md), plan [`2026-12-08-declared-mtimes-and-navigational-fusion`](../plans/2026-12-08-declared-mtimes-and-navigational-fusion/plan.md), baseline [`2026-12-08-declared-mtime-baseline`](../benchmarks/results/2026-12-08-declared-mtime-baseline/report.md)

## Context

With the SDC trees carrying their declared file dates (SPEC-0003-R40), the shipped default scores 80.09 nDCG@10 on `sdc-v3` dev. The per-retriever runs of the baseline report locate the largest remaining loss on the `Navigational` class (P4, performance-first; P7, benchmark-driven):

| Category (n) | Fused (shipped) | Filename only | Lexical only | Dense only |
|---|---:|---:|---:|---:|
| `filename_partial` (11) | 24.47 | **52.56** | 20.05 | 20.06 |
| `mixed_semantic_metadata` (18) | 91.52 | **98.73** | 67.13 | 89.20 |

In all 11 `filename_partial` queries (each a complete file name) the `Scored` filename channel ranks the named file first, and fusion places it at rank 4–57. The named file is a byte copy, so lexical and dense rank it among dozens of documents with the same body, while other renderings of the same title collect top lexical and dense ranks and a mid filename rank. With `filename 1 : lexical 1 : dense 1` and `k = 60`, a filename rank-1 hit is worth `1/61` and a lexical+dense rank-1 pair `2/61`; for `q-sdc-v1-000406` the named file wins only above a filename weight of about 19.

The class is fixed by the query analyzer, not by the benchmark category: a query is `Navigational` when it has a file-name-like token (extension, path, snake_case, camelCase), a `<name> <ext>` known-item pair for an extension in the index's registry, or one short quoted phrase. Code terms are therefore `Navigational` by shape, which is the risk this sweep guards.

## Decision

The sweep is pre-registered as follows, before any arm runs, copied from the plan's approach.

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

**Class counts measured in `S2.1`** (from each E1 index's extension set; these TSVs, not the planning estimates above, define the subsets): `sdc-v3` default 29 of 168, `code_enabled` 7 of 38; `sdc-smoke-v1` default **8** of 40 (3 `filename_partial`, 5 `mixed_semantic_metadata`), `code_enabled` 3 of 5; `code-semantic-distill-v1` 4 of 28; `sdc-context-dev` 0 of 48. The two smoke `filename_partial` queries that name `.png` files are `Conceptual`, because the bench indexes no images and `png` is not in the registry (plan D5).

**Outcome:** to be recorded here in `S2.3` (selected `w` and evidence, or "not adopted").

## Consequences

- If an arm is adopted, `FusionConfig::default()` changes one row; the engine config snapshot hash changes, so the CI smoke gate needs `smoke-rebaseline: ADR-0085`, and bench configs without a `ranking` object get a new snapshot hash (their v1 behavior is unchanged). Existing settings carry no ranking config, so installs get the new default.
- If no arm passes, the `Navigational` row stays `1 : 1 : 1`, this ADR records the evidence, and the alternatives below become the next plan.
- Forbidden by this ADR: changing the grid, sets, gates, class membership, or selection rule after an arm has run; reading or tuning on `test` (ADR-0047).

## Alternatives considered

Rejected for now: (a) a separate RRF `k` per retriever (small `k` for filename in `Navigational`) — new config field and fusion code for an effect the weight can show first; (b) pinning an exact-stem filename hit to rank 1 — helps only complete-name queries, adds a rule outside fusion, and bypasses the content check that `mixed_semantic_metadata` needs; (c) ordering non-reranked emissions by `document.score` — measured and rejected by the funnel plan (D18: `sdc-context-dev` −4.88); (d) re-tuning `Conceptual` or `Mixed` rows in the same sweep — confounds the attribution and touches the cross-lingual queries the funnel plan already protected.

## Evidence

- Baseline and per-retriever table: [`2026-12-08-declared-mtime-baseline`](../benchmarks/results/2026-12-08-declared-mtime-baseline/report.md).
- Pre-registered configurations, class membership, and command lines: [`2026-12-08-navigational-filename-weight/`](../benchmarks/results/2026-12-08-navigational-filename-weight/) (`configs/`, `classes/`, `commands.md`).
- Sweep report: `2026-12-08-navigational-filename-weight/report.md` (`S2.2`).
