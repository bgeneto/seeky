# 2026-12-08 — Benchmark integrity: declared file mtimes (`S1.4`)

| Field | Value |
|---|---|
| Work package / spec | Plan [`2026-12-08-declared-mtimes-and-navigational-fusion`](../../../plans/2026-12-08-declared-mtimes-and-navigational-fusion/plan.md) `S1.4` / SPEC-0003-R40 |
| Hypothesis | The SDC trees on the development machine carried one pinned mtime (`2020-01-01T00:00:00Z`) instead of each file's declared `metadata.modified_at`, so every date-windowed query was unanswerable and every published `mixed_semantic_metadata` number measured the tree, not the engine. Restoring the dates changes only those queries and score ties ordered by `modified`. |
| Gate(s) | None (measurement correction). Q2 retroactively re-checked for ADR-0083 (§4). |
| Decision | Corrected baseline recorded; the harness now refuses such a tree (R40, `S1.2`). No ranking change. |
| Commit | E0/E1 and per-retriever runs: `260c52dc` (`main`); comparisons and Q2 check: `8d18926a` (this plan's branch; engine code identical to `260c52dc`) |
| Config hash | `87b04c71cdb8d2571990478a90ae56b9f54ac4c44cd4bbb6e109bdeb3c708494` (shipped progressive default, `configs/base.json`) |
| Hardware tier | T2 (development machine, 20 logical cores, CPU only); quality only, no latency claim |

## 1. Setup

- **Datasets:** `sdc-s` (corpus hash `3dbc2e22…c6c4a4`) with `sdc-v3` dev (168 queries); `sdc-smoke` with `sdc-smoke-v1` dev (40); `sdc-context-dev` with `sdc-context-dev-v1` dev (48). `dev` only (ADR-0047).
- **System:** the shipped progressive default (ADR-0083), `configs/base.json` with an explicit `ranking` object; semantic on (the default embedding pack), CPU provider, no rerank.
- **E0 (pinned):** a detached checkout of `260c52dc` with every corpus file touched to `2020-01-01T00:00:00Z`, the instant the CI smoke gate used to pin.
- **E1 (declared):** the same binary, configuration, and procedure on trees whose files carry their declared `modified_at` (verified with `os.stat` against `corpus.jsonl`: 10,000 of 10,000 `sdc-s`, 200 of 200 `sdc-smoke`, 72 of 72 `sdc-context-dev` files).
- **Per-retriever runs:** E1 with one retriever's candidate depth kept and the others set to 0 (`configs/only-{filename,lexical,dense}.json`), same index procedure.
- **Statistics:** overall rows from `seeky-bench compare --seed 20261208` (paired randomization p-values and paired bootstrap 95% CIs, 10,000 resamples, SPEC-0003-R11). Category and language-slice rows: paired percentile bootstrap over the slice's queries, 10,000 resamples, seed `20261208`, computed from the per-query metrics in `raw-results/`.

Commands (per set; `<root>` is the checkout under test):

```text
seeky-bench index --corpus sdc-s --data-dir <data> --config configs/base.json --output <out>
seeky-bench eval  --corpus sdc-s --split dev --judgment-set sdc-v3 --config configs/base.json --data-dir <data> --output <out>
seeky-bench index --corpus sdc-smoke --data-dir <data> --config configs/base.json --output <out>
seeky-bench eval  --corpus sdc-smoke --split dev --config configs/base.json --data-dir <data> --output <out>
seeky-bench compare --baseline <e0>/results.json --candidate <e1>/results.json --output <out> --seed 20261208
```

## 2. Results

### Quality

| Set | Metric | E0 pinned | E1 declared | Paired Δ [95% CI] | p (randomization) |
|---|---|---:|---:|---|---:|
| `sdc-v3` dev (168) | nDCG@10 | 70.48 | **80.09** | **+9.61 [+5.77, +14.07]** | < 0.001 |
| | weighted primary (methodology §3.1) | 64.95 | **74.68** | **+9.73 [+5.71, +14.34]** | < 0.001 |
| | MRR@10 | 77.23 | 87.35 | +10.12 [+5.90, +14.98] | < 0.001 |
| | Success@1 | 75.00 | 85.12 | +10.12 [+5.36, +15.48] | < 0.001 |
| | Recall@100 | 77.27 | 84.75 | +7.48 [+3.94, +11.66] | < 0.001 |
| `sdc-smoke-v1` dev (40) | nDCG@10 | 60.96 | **70.96** | +10.00 [+2.50, +20.00] | 0.125 |
| | MRR@10 | 72.50 | 82.50 | +10.00 [+2.50, +20.00] | 0.125 |
| | Recall@100 | 79.52 | 89.52 | +10.00 [+2.50, +20.00] | 0.125 |
| `sdc-context-dev-v1` dev (48) | nDCG@10 | 82.84 (ADR-0083 `prog-final`) | 82.84 | 0 | — |

On `sdc-smoke-v1` only four queries change, all by +1.0, so the smallest attainable two-sided randomization p is 0.125; the bootstrap CI excludes 0. `sdc-context-dev` has no date-filtered queries: E1 equals the published `prog-final` value on the pinned tree exactly.

E0 reproduces the published ADR-0083 `prog-final` result on `sdc-v3` dev (`70.48`; 0 of 168 queries differ in nDCG@10 from [`2026-12-07-relevance-funnel-bakeoff`](../2026-12-07-relevance-funnel-bakeoff/report.md); one differs in `condensed_ndcg_10` only, `q-sdc-v1-000411`, 0.5024 vs 0.5008, so separately built indexes are not bit-identical on every secondary metric).

#### `sdc-v3` dev: E0 (pinned) → E1 (declared)

| Slice | n | E0 nDCG@10 | E1 nDCG@10 | Δ [95% CI] | queries changed |
|---|---:|---:|---:|---|---:|
| **all** | 168 | 70.48 | 80.09 | +9.61 [+5.72, +13.88] | 28 |
| category `conceptual` | 5 | 45.29 | 45.29 | +0.00 | 0 |
| category `cross_language` | 13 | 27.62 | 27.44 | −0.18 [−0.52, +0.00] | 2 |
| category `exact_identifier` | 35 | 100.00 | 100.00 | +0.00 | 0 |
| category `exploratory` | 3 | 47.31 | 47.31 | +0.00 | 0 |
| category `filename_partial` | 11 | 21.74 | 24.47 | +2.73 [−1.32, +8.60] | 5 |
| category `known_item` | 39 | 94.68 | 95.42 | +0.74 [+0.00, +1.93] | 3 |
| category `mixed_semantic_metadata` | 18 | 4.97 | **91.52** | **+86.56 [+79.37, +93.14]** | 18 |
| category `needle_in_haystack` | 44 | 81.64 | 81.64 | +0.00 | 0 |
| language `cross_lingual` | 13 | 27.62 | 27.44 | −0.18 [−0.52, +0.00] | 2 |
| language `en` | 81 | 76.02 | 84.59 | +8.57 [+3.66, +14.36] | 12 |
| language `non_latin_non_regression` | 7 | 100.00 | 100.00 | +0.00 | 0 |
| language `other` | 24 | 75.84 | 92.54 | +16.70 [+4.14, +32.58] | 6 |
| language `pt` | 43 | 65.22 | 77.35 | +12.13 [+4.15, +21.56] | 8 |

(The "all" row here is the slice bootstrap; the `compare` row above is the official overall CI. Both use seed `20261208`; their resampling streams differ.)

#### `sdc-smoke-v1` dev: E0 (pinned) → E1 (declared)

| Slice | n | E0 nDCG@10 | E1 nDCG@10 | Δ [95% CI] | queries changed |
|---|---:|---:|---:|---|---:|
| **all** | 40 | 60.96 | 70.96 | +10.00 [+2.50, +20.00] | 4 |
| category `mixed_semantic_metadata` | 5 | 20.00 | **100.00** | +80.00 [+40.00, +100.00] | 4 |
| every other category (7 × 5) | 35 | — | — | +0.00 | 0 |
| language `pt` | 15 | 51.85 | 78.51 | +26.67 [+6.67, +53.33] | 4 |
| language `en`, `cross_lingual` | 25 | — | — | +0.00 | 0 |

#### Per-query changes

`sdc-v3` dev, every query whose nDCG@10 or Success@1 changed (35 queries changed in at least one metric; the 7 not listed changed only in a secondary metric: `q-sdc-v1-000195`, `-000475`, `-000792`, `-000801`, `-000809`, `-000820`, `-001044`):

| Query | Category | Slice | nDCG@10 E0 → E1 | Success@1 |
|---|---|---|---|---|
| `q-sdc-v1-000406` | filename_partial | en | 0.4034 → 0.6844 | 0 → 1 |
| `q-sdc-v1-000408` | filename_partial | en | 0.2590 → 0.3623 | 1 → 1 |
| `q-sdc-v1-000411` | filename_partial | en | 0.4551 → 0.4411 | 0 → 0 |
| `q-sdc-v1-000427` | filename_partial | en | 0.5269 → 0.5180 | 1 → 1 |
| `q-sdc-v1-000467` | filename_partial | pt | 0.6640 → 0.6029 | 1 → 0 |
| `q-sdc-v1-000569` | mixed_semantic_metadata | en | 0.0000 → 1.0000 | 0 → 1 |
| `q-sdc-v1-000570` | mixed_semantic_metadata | en | 0.4377 → 1.0000 | 0 → 1 |
| `q-sdc-v1-000574` | mixed_semantic_metadata | en | 0.0000 → 0.9558 | 0 → 1 |
| `q-sdc-v1-000584` | mixed_semantic_metadata | en | 0.0000 → 0.9458 | 0 → 1 |
| `q-sdc-v1-000586` | mixed_semantic_metadata | en | 0.0000 → 1.0000 | 0 → 1 |
| `q-sdc-v1-000595` | mixed_semantic_metadata | en | 0.0000 → 0.8331 | 0 → 1 |
| `q-sdc-v1-000597` | mixed_semantic_metadata | en | 0.3562 → 1.0000 | 0 → 1 |
| `q-sdc-v1-000598` | mixed_semantic_metadata | en | 0.0999 → 0.7426 | 0 → 1 |
| `q-sdc-v1-000609` | mixed_semantic_metadata | other | 0.0000 → 0.9197 | 0 → 1 |
| `q-sdc-v1-000611` | mixed_semantic_metadata | other | 0.0000 → 1.0000 | 0 → 1 |
| `q-sdc-v1-000612` | mixed_semantic_metadata | other | 0.0000 → 0.9871 | 0 → 1 |
| `q-sdc-v1-000614` | mixed_semantic_metadata | other | 0.0000 → 0.9900 | 0 → 1 |
| `q-sdc-v1-000622` | mixed_semantic_metadata | pt | 0.0000 → 0.6053 | 0 → 0 |
| `q-sdc-v1-000624` | mixed_semantic_metadata | pt | 0.0000 → 0.9377 | 0 → 1 |
| `q-sdc-v1-000629` | mixed_semantic_metadata | pt | 0.0000 → 0.7981 | 0 → 1 |
| `q-sdc-v1-000646` | mixed_semantic_metadata | pt | 0.0000 → 0.9620 | 0 → 1 |
| `q-sdc-v1-000647` | mixed_semantic_metadata | pt | 0.0000 → 1.0000 | 0 → 1 |
| `q-sdc-v1-000649` | mixed_semantic_metadata | pt | 0.0000 → 0.7967 | 0 → 1 |
| `q-sdc-v1-000778` | known_item | other | 0.6666 → 0.7751 | 1 → 1 |
| `q-sdc-v1-000789` | known_item | other | 0.7991 → 0.8026 | 1 → 1 |
| `q-sdc-v1-000798` | known_item | pt | 0.6131 → 0.7904 | 1 → 1 |
| `q-sdc-v1-000969` | cross_language | cross_lingual | 0.3038 → 0.3012 | 0 → 0 |
| `q-sdc-v1-000973` | cross_language | cross_lingual | 0.2820 → 0.2613 | 0 → 0 |

`sdc-smoke-v1` dev: `q-sdc-smoke-v1-000036`, `-000038`, `-000039`, `-000040` (`mixed_semantic_metadata`, pt) 0 → 1.0 in nDCG@10 and Success@1; `q-sdc-smoke-v1-000026` (`filename_partial`) changes only `duplicate_rate_10`.

#### Per-retriever nDCG@10, `sdc-v3` dev, declared mtimes

| Category (n) | Fused (shipped) | Filename only | Lexical only | Dense only |
|---|---:|---:|---:|---:|
| `conceptual` (5) | 45.29 | 5.12 | 34.23 | 43.34 |
| `cross_language` (13) | 27.44 | 1.26 | 17.20 | **48.67** |
| `exact_identifier` (35) | 100.00 | 0.00 | 100.00 | 18.91 |
| `exploratory` (3) | 47.31 | 29.83 | 33.10 | 63.49 |
| `filename_partial` (11) | 24.47 | **52.56** | 20.05 | 20.06 |
| `known_item` (39) | 95.42 | 36.10 | 91.39 | 21.76 |
| `mixed_semantic_metadata` (18) | 91.52 | **98.73** | 67.13 | 89.20 |
| `needle_in_haystack` (44) | 81.64 | 0.88 | 80.69 | 41.09 |
| **all** (168) | 80.09 | 23.41 | 74.63 | 36.81 |

### Performance

Not measured: the change is to the measured tree, not to the engine.

## 3. Analysis

- **Cause.** The engine answers date filters from the filesystem mtime it indexes. The SDC generator stamps each file with its declared `modified_at` (decision D-0095), but git and plain copies do not keep mtimes, and the smoke-gate workflow's "Pin corpus mtimes" step touched every file under `bench/corpora` to `2020-01-01T00:00:00Z`. Run locally from the repository root, the same `find … touch` also rewrote the gitignored `sdc-s` tree (directory times show a re-materialization on 2026-12-05). Nothing in the harness checked: `seeky-bench index` hashes the manifest and sidecars, never the mtimes.
- **`mixed_semantic_metadata`.** The 18 `sdc-v3` queries combine a title or topic with a date window and an extension filter. On the pinned tree the date filter removes every relevant file, except where the window contains 2020-01-01: the five queries that scored in E0 are exactly those. With declared dates the category goes from 4.97 to 91.52. The ADR-0083 baseline report described the old figure as "metadata that no arm here models"; it was an artifact of the tree.
- **Ties.** The `Scored` filename channel orders equal scores by `modified DESC` (`crates/seeky-store/src/db.rs`), so ten more queries that rest on ties moved: 5 `filename_partial` (net +2.73), 3 `known_item` (+0.74), and 2 `cross_language` (−0.18, both secondary positions). They are not a ranking change; they show that on the pinned tree those orders were decided by a constant.
- **Comparisons already published** were run on one tree for every arm, so arm-to-arm differences stayed like-for-like; their absolute values and the `mixed_semantic_metadata` slice did not describe the engine. §4 re-checks the one decision whose gate read slices: ADR-0083's Q2.
- **Per-retriever.** The filename channel alone beats the fused default on both `Navigational` categories (`filename_partial` 52.56 vs 24.47; `mixed_semantic_metadata` 98.73 vs 91.52): this is the bottleneck Wave 2 of the plan measures. Dense alone also beats the fused default on `cross_language` (48.67 vs 27.44); that is outside this plan and is recorded as a follow-up.
- **Threats to validity.** The E1 and per-retriever runs used the shared checkout at `260c52dc` as the bench root; the `only-dense` run records `dirty: true` because another agent had uncommitted, unrelated files in that checkout at the time (the binary was built from `260c52dc` before the runs). Separately built indexes differ in one secondary metric of one query (above). Every set is `dev`.

## 4. Retroactive Q2 check of ADR-0083 (plan Open question 2)

ADR-0083 passed Q2 (no category or language slice drops more than 2.0 points) on the pinned tree, where `mixed_semantic_metadata` was unmeasurable. This check repeats the comparison with declared dates: the pre-ADR-0083 progressive configuration (`prog-norr`, [`2026-12-07-relevance-funnel-baseline/configs/prog-norr.json`](../2026-12-07-relevance-funnel-baseline/configs/prog-norr.json); its ranking file omits `filename_scoring` and `identifier_context`, which therefore take their pre-ADR-0083 defaults `substring` and `required`) against the shipped default (E1), same binary and trees.

| Set | pre-ADR-0083 `prog` | shipped default | Paired Δ nDCG@10 [95% CI], p | Worst category / language slice | Same comparison on the pinned tree (ADR-0083 reports) |
|---|---:|---:|---|---|---|
| `sdc-v3` dev (168) | 72.04 | 80.09 | **+8.05 [+4.92, +11.58]**, p < 0.001; weighted +6.26 [+3.62, +9.17] | `cross_language` / `cross_lingual` −0.69 (3 queries) | +7.71 [+4.62, +11.26]; worst slice −0.52 |
| `sdc-smoke-v1` dev (40) | 69.56 | 70.96 | +1.40 [−0.58, +4.85], p = 0.80 | `cross_language` / `cross_lingual` −1.61 (1 query) | +2.25 [−0.24, +5.96] |
| `sdc-context-dev-v1` dev (48) | 84.12 | 82.84 | **−1.28 [−3.09, +0.00]**, p = 0.25 | `cross_language` −1.53 (2 queries); language `pt` **−2.31** (1 of 16 queries) | +0.13 [−2.49, +2.89] |

(Overall rows from `seeky-bench compare --allow-config-change ADR-0083 --seed 20261208`; slices by paired bootstrap as in §1.)

- **Q2 for ADR-0083 still passes** on its decision set: on `sdc-v3` dev no category or language slice drops more than 2.0 points (worst −0.69), and the gain is +8.05 instead of +7.71. `mixed_semantic_metadata`, unmeasurable when ADR-0083 was decided, gains +7.24 [+1.47, +14.94] (9 queries changed).
- **The `sdc-context-dev` confirmation changes sign.** ADR-0083 confirmed on this set with "Δ ≥ 0" (+0.13 on the pinned tree). With declared dates the pre-ADR-0083 configuration scores 84.12 instead of 82.71 (the shipped default is unchanged at 82.84: the `substring` filename mode it replaced orders ties by `modified`, so the pinned dates had cost it 1.41 points), and the comparison is −1.28 [−3.09, +0.00]. The CI includes 0, so by methodology §6 it is a tie, not a measured regression; but ADR-0083's literal confirmation criterion (Δ ≥ 0) is not met, and the `pt` slice drops 2.31 on a single query. Changed queries: `q-ctx-003` (`known_item`, pt; 1.0 → 0.63, Success@1 1 → 0), `q-ctx-033` and `q-ctx-045` (`cross_language`; 0.63 → 0.50 and 0.50 → 0.39).
- Per the plan (Open question 2), this is reported here and becomes its own follow-up, not part of this plan: re-confirm ADR-0083 on `sdc-context-dev` with declared dates, starting from the three queries above.

## 5. Decision and follow-ups

- The corrected baseline for the shipped default is **`sdc-v3` dev 80.09** (weighted 74.68), **`sdc-smoke-v1` dev 70.96**, **`sdc-context-dev-v1` dev 82.84**. Every later comparison uses declared-mtime trees; `seeky-bench index` now refuses an SDC tree without them (SPEC-0003-R40), and the smoke gate stamps them (`S1.3`).
- The nine 2026-12-07 reports carry a dated erratum note linking here; no number in them is changed.
- Reports dated 2026-12-05 and 2026-12-06 that evaluated an SDC tree on the development machine may also have run on the pinned tree; their raw results record no run time to date them against the pin, so they are listed here, not edited: `2026-12-05-chunking-dense-bakeoff` (`sdc-smoke`), `2026-12-05-lexical-query-pruning` (`sdc-s`, `sdc-smoke`), `2026-12-05-rename-reuse` (`sdc-s`), `2026-12-05-sota-storage-vector` (`sdc-smoke`), `2026-12-06-code-semantic-distillation` (`code-semantic-distill`), `2026-12-06-contextual-retrieval-bakeoff` (`sdc-smoke`, `sdc-context-dev`, `sdc-v2`), `2026-12-06-search-auto-storage` (`sdc-smoke`).
- Follow-ups: the `Navigational` filename weight (Wave 2 of this plan); re-confirming ADR-0083 on `sdc-context-dev` with declared dates (§4; a tie, −1.28 [−3.09, +0.00], where the pinned tree showed +0.13); `cross_language`, where dense alone scores 48.67 against 27.44 fused (a separate plan).

## 6. Reproduction

1. Restore the declared dates: `PYTHONPATH=tools/sdc-generator python -m sdc_generator stamp-mtimes --output bench/corpora/sdc/<id>` for `sdc-s` (generated with `sdc_generator build`, see `bench/corpora/sdc/README.md`), `sdc-smoke`, and `sdc-context-dev`.
2. For E0, touch every file under `bench/corpora` of a separate checkout to `2020-01-01T00:00:00Z`; with this plan's `seeky-bench`, `index` then refuses the tree (R40), so E0 needs the `260c52dc` binary.
3. Run the commands of §1 with `configs/base.json` (and `configs/only-*.json` for the per-retriever table); compare with `seeky-bench compare --seed 20261208`.
4. Q2 check: `index` and `eval` with `../2026-12-07-relevance-funnel-baseline/configs/prog-norr.json` on the stamped trees, then `seeky-bench compare --baseline <pre> --candidate <shipped> --allow-config-change ADR-0083 --seed 20261208`.
5. Raw outputs: `raw-results/eval-*.json` (per-query metrics) and `raw-results/compare-*.json`. Run files (`run.trec`) are not committed.
