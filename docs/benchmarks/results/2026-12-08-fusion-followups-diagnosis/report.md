# Fusion follow-ups diagnosis: ADR-0083 on `sdc-context-dev`, the G5 code guard, and `cross_language`

| Field | Value |
|---|---|
| Date | 2026-12-08 |
| Question | The three follow-ups of plan `2026-12-08-declared-mtimes-and-navigational-fusion`. (1) Which ADR-0083 component turned its `sdc-context-dev` confirmation from +0.13 to −1.28 (plan D4)? (2) What makes the two ADR-0085 G5 queries lose rank 1? (3) Is there a cheap query-time signal for the `cross_language` fusion gap? |
| Gate(s) | None. Diagnosis only; no default changes, no arm adopted. |
| Decision | ADR-0083 stands, re-confirmed by component ablation (§2). The G5 cause is a filename tokenizer rule (§3), which goes to a new plan. `cross_language`: no adequate signal found in the present sets (§4); no plan is ready. |
| Commit | Engine code `b352bd1b` (`main`). Binary: the ADR-0085 sweep build, engine code identical to `main`. |
| Config hash | Shipped default: `configs/base.json` of [`2026-12-08-declared-mtime-baseline`](../2026-12-08-declared-mtime-baseline/report.md). Each arm changes one ranking field (`configs/`). |
| Hardware tier | T2 (development machine, CPU only). Quality only, no latency claim. |

## 1. Setup

- **Trees.** Declared-mtime trees (SPEC-0003-R40), `dev` only (ADR-0047):
  - `sdc-s` with `sdc-v3` (168 queries);
  - `sdc-smoke` with `sdc-smoke-v1` (40);
  - `sdc-context-dev` with `sdc-context-dev-v1` (48).
- **`ship`.** The shipped default, evaluated on the `e1` index of [`2026-12-08-navigational-filename-weight`](../2026-12-08-navigational-filename-weight/report.md). It reproduces E1: 80.10 / 70.96 / 82.84.
- **Ablation arms.** Each arm is `ship` with one ADR-0083 component reverted to its pre-ADR-0083 value, on its own fresh index:
  - `fn-substring`: `filename_scoring = substring`;
  - `idctx-required`: `query.identifier_context = required`;
  - `idw-adr54`: `Identifier` lexical weight back to 1.0.
- **Single-retriever runs on `sdc-context-dev` and `sdc-smoke`.** `configs/only-{dense,lexical,filename}.json` of the baseline report. The `sdc-v3` single-retriever runs are the baseline report's.
- **Statistics.** Paired percentile bootstrap, 10,000 resamples, seed `20261208`. Raw per-query metrics are in `raw-results/per-query-metrics.json`.

## 2. ADR-0083 on `sdc-context-dev` (plan D4): re-confirmed

Δ is arm − `ship`. A positive Δ means the shipped component costs that much on the set.

| Arm (component reverted) | `sdc-v3` dev (tuning) | `sdc-smoke-v1` dev | `sdc-context-dev-v1` dev |
|---|---|---|---|
| `fn-substring` | **−0.94 [−1.99, −0.08]**; 24 queries changed; `mixed_semantic_metadata` −7.31 | −1.40 [−4.85, +0.58]; `filename_partial` −12.88 | +1.28 [+0.00, +3.29]; 3 queries changed |
| `idctx-required` | **−5.01 [−8.26, −2.30]**; `known_item` −12.95, `exact_identifier` −9.63 | 0 changed | 0 changed |
| `idw-adr54` | **−1.76 [−3.08, −0.66]**; `exact_identifier` −7.38 | 0 changed | 0 changed |

- **The whole `sdc-context-dev` difference comes from the `Scored` filename mode.** It is the same three queries as the declared-mtime baseline report (§4): `q-ctx-003` (0.631 with `Scored`, 1.000 with `Substring`), `q-ctx-033` (0.500 vs 0.631) and `q-ctx-045` (0.387 vs 0.500). The identifier components change no `sdc-context-dev` query.
- **Mechanism.** In `q-ctx-003` (`conta de energia elétrica outubro 2026`) and `q-ctx-033` (`energy bill october 2026`), the relevant file is `download_202610.txt`. A non-relevant statement, `stmt_2026_03.txt`, is ranked above it.
  - R57 matches a numeric term only to an equal token. The year `2026` therefore matches `stmt_2026_03` but not the compact `202610`.
  - The `Substring` mode matched both and broke the tie by recency: `download_202610` is newer.
  - `q-ctx-045` loses one rank to the same kind of year-token match on a tax-document sibling.
- **Reverting the mode is not an option.** It costs −0.94 on the tuning set (CI excludes 0) and −12.88 on smoke `filename_partial`. On `sdc-context-dev` the mode's cost is a tie (CI includes 0, methodology §6).
- **Conclusion.** ADR-0083 keeps every component. Q2 still holds on its tuning set (baseline report §4), and every component is net positive where its CI excludes 0. Compact date numerals in file names (`202610`, `20261103`) are a known limit of R57's whole-token numeric match. They are recorded for a future filename plan and are not acted on here: three queries on one set are not evidence for a rule.

## 3. The ADR-0085 G5 guard: one-character numeric terms are dropped

The two G5 losses of ADR-0085 have one cause:

- `q-sdc-smoke-v1-000002`: `go package main func extraction_pipeline_helper_2_002Sum`, relevant file `Extraction pipeline helper 2.go`;
- `q-sdc-smoke-v1-000005`: `…index_maintenance_module_5_005Clamp`, relevant file `Index maintenance module 5.go`.

How it happens:

1. `collect_scored_terms` (`crates/seeky-store/src/db.rs`) drops every query token shorter than two characters. The `2` (or `5`) that tells the file apart from its numbered siblings never becomes a term.
2. Every `Extraction pipeline helper N` file then matches the same terms with the same score.
3. The R57 tie-break, `modified DESC`, puts `helper 8` (2025-12-12) first and `helper 2` (2019-10-31) third.

With filename weight 1 the content channels still win by a hair. With any larger `Navigational` filename weight, the sibling wins.

The fix is local: keep a one-character all-digit token as an exact whole-token term. That is a SPEC-0006-R57 amendment, a ranking-default change, and a re-run of the ADR-0085 grid, so it goes through a plan (`2026-12-08-filename-digit-terms`). This report makes no claim about its effect.

## 4. `cross_language`: the gap is consistent; no cheap signal separates it

Mean nDCG@10 per category, fused default against each retriever alone:

| Set | n | Fused | Dense only | Lexical only | Filename only |
|---|---:|---:|---:|---:|---:|
| `sdc-v3` dev | 13 | 27.44 | 48.67 | — | — |
| `sdc-context-dev-v1` dev | 16 | 73.92 | 79.85 | 52.16 | 14.90 |
| `sdc-smoke-v1` dev | 5 | 34.72 | 55.77 | 11.41 | 5.02 |

(`sdc-v3` single-retriever values are from the baseline report.)

On all three sets, dense alone beats fusion on `cross_language`: 34 queries in total, with a consistent direction.

**Mechanism.** In the inspected `sdc-v3` cases (`q-sdc-v1-000947`, `-000971`, `-000973`, `-000994`):

- every lexical top-8 document is in the query's language and none is relevant;
- the relevant documents are in the other language, at dense ranks 1–8;
- RRF lets lexical + dense support for a same-language non-relevant document outrank a dense-only hit.

This is the case ADR-0083 §3 describes. The global remedy, `Conceptual` lexical 0.5, was rejected by ADR-0083 (D16: `sdc-context-dev` −1.06).

**Two query-time gates were screened offline**, from the single-retriever runs, to see if either could limit a lexical reduction to cross-language queries:

| Candidate signal | `cross_language` flagged | other queries flagged |
|---|---|---|
| Lexical/dense top-10 document overlap = 0 | 6 of 34 | 80 of 222 |
| Majority language of the dense top-10 ≠ that of the lexical top-10 (corpus languages) | 15 of 34 | 31 of 222 |

Neither separates the classes well enough to justify a gated weight on 34 queries:

- the overlap signal fires on a third of the ordinary queries;
- the language signal misses more than half of the target queries.

The language signal also needs per-file language, which the index stores (`files.language`), but the screen used the corpus's declared languages, so it is an upper bound.

**Conclusion.** No plan is written. A credible remedy first needs a larger verified cross-language `dev` set (ADR-0026: LLM-drafted, verified by a different model or a person), and then a pre-registered comparison of:

- a language-mismatch gate;
- the opt-in reranker's depth on cross-language queries;
- the baseline.

## 5. Threats to validity

- Every set is `dev` (ADR-0047), and the samples are small: 3 changed queries in §2; 2 in §3; 34 in §4. The numbers are exploratory.
- The `ship` and arm indexes were built separately. The ADR-0085 determinism control found 0 differing (query, metric) pairs between two fresh E1 indexes of these trees.
- The §4 screens are offline approximations over document-level runs, not the engine's passage-level fusion.

## 6. Reproduction

1. Stamp the trees: `PYTHONPATH=tools/sdc-generator python -m sdc_generator stamp-mtimes --output bench/corpora/sdc/<id>`.
2. For each arm, build its index: `seeky-bench index --corpus <corpus> --data-dir <dir> --config configs/<arm>.json --output <out>`.
3. Then evaluate it: `seeky-bench eval --corpus <corpus> --split dev [--judgment-set sdc-v3] --config configs/<arm>.json --data-dir <dir> --output <out>`.
4. The single-retriever runs use `../2026-12-08-declared-mtime-baseline/configs/only-*.json` the same way.
