# 2026-11-30 — baseline-b0 quality variants: dense-only and filename-only on `sdc-v1` dev

| Field | Value |
|---|---|
| Work package / spec | WP-1.7 / SPEC-0003 (R21, R25), SPEC-0010 (§4.2, R3, R4), methodology §2.1/§3.1 |
| Hypothesis | None — this is the ablative decomposition of the B0 hybrid. Dense-only should concentrate the semantic gain (conceptual, exploratory, cross-lingual) and lose identifier/known-item ranking; filename-only should be small on a corpus whose file names are synthetic IDs |
| Gate(s) | Informs Q1/Q2/Q3; no gate is claimed (dev split, sparse judgments, 62.1 % extraction coverage) |
| Decision | Variants recorded, **no default or budget change**. Dense-only is inconclusive against the PoC re-baseline and a tie against BM25 on the weighted primary, a significant loss on macro nDCG/MRR/Recall/Success, and a large cross-lingual gain; filename-only is not a viable retriever on this corpus. The Gety 0.2/0.8 reference is not expressible and was not faked |
| Commit | Variants and re-baselines `cba0d67f2548b2f967debe935516690b7f2cba3c` (clean); control `53dc54a81b59` (clean; `git diff cba0d67 53dc54a` adds only `tools/seeky-bench/configs/b0-lexical-control.json`, so the evaluated source is identical) |
| Config hash | Combined hashes and ranking digests in §1.3; the two variants have distinct `ranking.sha256` values (requirement of SPEC-0010-R4) |
| Hardware tier | `not measured` / `T2` — `eval` captures the environment but no quiet window; quality does not depend on it (numbers are deterministic, §2.6) |

## 1. Setup

### 1.1 Corpus, split, and the index-generation caveat

- **Corpus:** `sdc-s`, manifest `corpus_hash` `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4`. The generated tree is git-ignored and external; it was materialised at `<repo>/bench/corpora/sdc/sdc-s` by a directory junction for these runs. It indexes 5,589 documents / 5,829 chunks (the same supported-format subset as B0: txt, md, html, docx, pptx, xlsx).
- **Split:** `dev` only. No `test` query, qrels file, exposure ledger, or confirmation was read; the judgment set records `test_exposure: "unexposed"`.
- **Judgment set:** `sdc-v1` (frozen); recorded `judgment_set_hash` `64ae5c256bcfb688a0e39e4e1ddd7ef983967f9cf46421f3a76435a5497a0c9b`. The 322 evaluated queries are the non-`code_search` dev set; the 38 `code_search` queries need `--code-enabled` and are out of scope (ADR-0024).
- **The pre-WP-4.3 indexes are unusable here, so the indexes were rebuilt.** `index.metadata.json` binds the engine snapshot hash; WP-4.3 changed the snapshot to schema 2 (it now embeds the `RankingConfig`), so `eval` refuses the schema-1 B0 indexes with `INDEX_INCOMPATIBLE: semantic configuration differs from the index`. Both variants were therefore indexed at `cba0d67` from the same corpus manifest, with each variant's own ranking document (so the sidecar and the run name the same configuration). The counts match B0 exactly (5,589 / 5,829).
- **The rebuilt index is not the B0 index.** The BM25-only re-run on the rebuilt index scores 0.2380 weighted nDCG@10 against 0.2264 in `quality-dev.md`, and per-category differences are material (`exact_identifier` 0.5616 vs 0.6235). The B0 binary (`%LOCALAPPDATA%\seeky-dev\wp17\bin\seeky-bench.exe`, built at `2cd9f68`) on the current tree reproduces **the new numbers exactly** (weighted 0.237978, 279/279 identical query orderings and scores to the HEAD re-baseline), so the difference is the corpus tree/build inputs, not the ranking path or the evaluated source. The manifest `corpus_hash` is not content-addressed (several generated trees share it), and the sidecar records no chunker profile, so the B0 tree cannot be reconstructed from the record. **Consequence:** the B0 numbers in §2.4 are a cross-collection reference only; the attributable comparison is against the same-index re-baselines in §2.5.

### 1.2 Systems (baseline first in each comparison)

| System | Config | What it is |
|---|---|---|
| BM25-only (B0) | `b0-poc-lexical.json` | Frozen v1.1 path, schema-1 index; the B0 reference |
| PoC hybrid (B0) | `b0-poc-cpu.json` | Frozen v1.1 path, schema-1 index; the B0 reference |
| BM25 re-baseline | `b0-poc-lexical.json` | Frozen v1.1 path on the rebuilt index (filename + lexical, RRF) |
| PoC re-baseline | `b0-poc-cpu.json` | Frozen v1.1 path on the rebuilt index (filename + lexical + dense, RRF) |
| Lexical control | `b0-lexical-control.json` | Same retrievers and depths as the frozen BM25 path, run through the **session** path: the path-fidelity check |
| **Dense-only** | `b0-dense-only.json` | Session path, `candidate.dense = 200`, filename/lexical 0 |
| **Filename-only** | `b0-filename-only.json` | Session path, `candidate.filename = 200`, lexical/dense 0 |

All variant configs keep the B0 PoC backend (`cpu`) and model channel (`semantic: true`), and disable the optional stages the as-built path does not run (`document`, `dedupe`, `rerank`, `diversity` all off; `snippets` stay on as in `baseline_config`). Only the retriever mix differs from the frozen path. Dense default depth is 200, so it is kept; the filename default of 40 is starved at the evaluation limit of 100, so it is raised to 200 and stated here. The control uses the frozen path's evaluation depths (filename 100, lexical 100, dense 0) and `semantic: false`.

### 1.3 Configuration provenance

| System | `system.config_hash` | Snapshot schema | `ranking.version` | `ranking.sha256` |
|---|---|---|---|---|
| BM25-only (B0) | `120db767ef47db28520120e54570998069edf937a4c7bdf3b6c1e2d523d5d43f` | 1 | — | — |
| PoC hybrid (B0) | `ff833d6a32776079c1193b252eb3dbaa6c1e5e9e396d5e04dced6ccc6ac1b3a6` | 1 | — | — |
| BM25 re-baseline | `ebd070f13a11d8b018d1697c2a0a65340112286963d718e66ba36c88abce3346` | 2 | 2 | `7a461a3465d0bacd62d4d761d535e2a802947afddb7433abee3033640ca019a0` |
| PoC re-baseline | `92af5e1885fb5f8db3296460098f311846b757a53023e1981e89ac00c9f331e8` | 2 | 2 | `7a461a3465d0bacd62d4d761d535e2a802947afddb7433abee3033640ca019a0` |
| Lexical control | `0d3bab32601c03d1036852541d27262c021c817ac105de6091b7343f65105425` | 2 | 2 | `eb7a32d871772c5870c46bc0e594dbc9d58df95c820ae71d69e9da26c6e68cc7` |
| Dense-only | `51a7794c1352182951cb6518dcb05bb1ac3b763361d0d195c081a0da11d3cffc` | 2 | 2 | `d40d7fd306e5da40b8705419efb1d9a3332a18083eea34c93e3a07cd026e4b8f` |
| Filename-only | `a9bc2b73fbdd58675995a9d3efc400e542519317175c68da9486cc645a0642ad` | 2 | 2 | `532fe0965b75cd13d70560fc2fffa5a4cfc0bb7bf2357ec04e6e1bd01fc467fc` |

The re-baselines carry the **default** ranking document because they keep `search_with`; the frozen path ignores that document and uses its as-built depths, the snapshot-vs-actual gap already recorded in `quality-dev.md` §1. The variants carry their explicit document, and every session update's `config_hash` is checked against it at run time (`EngineAdapter::search_for_eval`); a mismatch aborts the run instead of producing a silent comparison. The control's document is explicit (filename 100 / lexical 100 / dense 0), which is why its digest differs from the default while its ranking is identical.

### 1.4 Exact commands

```powershell
$bench = "<repo>\target\release\seeky-bench.exe"
$env:SEEKY_BENCH_ROOT = "<repo>"
$env:SEEKY_MODEL_DIR  = "$env:LOCALAPPDATA\seeky-dev\wp17\manifests\bekko-a8m"
$env:SEEKY_ORT_LIB    = "$env:LOCALAPPDATA\seeky-dev\wp17\venv\Lib\site-packages\onnxruntime\capi\onnxruntime.dll"

# One index per configuration: the schema-2 sidecar binds the ranking document.
& $bench index --corpus sdc-s --data-dir <dense-only-index> `
  --config tools\seeky-bench\configs\b0-dense-only.json --output <index-out> --fresh
& $bench index --corpus sdc-s --data-dir <filename-only-index> `
  --config tools\seeky-bench\configs\b0-filename-only.json --output <index-out> --fresh

& $bench eval --corpus sdc-s --split dev `
  --config tools\seeky-bench\configs\b0-dense-only.json `
  --data-dir <dense-only-index> --output <out> --judgment-set sdc-v1 --require-clean
& $bench eval --corpus sdc-s --split dev `
  --config tools\seeky-bench\configs\b0-filename-only.json `
  --data-dir <filename-only-index> --output <out> --judgment-set sdc-v1 --require-clean

# Same-index references and the path-fidelity control.
& $bench index --corpus sdc-s --data-dir <bm25-index> --config tools\seeky-bench\configs\b0-poc-lexical.json --output <out> --fresh
& $bench eval  --corpus sdc-s --split dev --config tools\seeky-bench\configs\b0-poc-lexical.json --data-dir <bm25-index> --output <out> --judgment-set sdc-v1 --require-clean
& $bench index --corpus sdc-s --data-dir <poc-index> --config tools\seeky-bench\configs\b0-poc-cpu.json --output <out> --fresh
& $bench eval  --corpus sdc-s --split dev --config tools\seeky-bench\configs\b0-poc-cpu.json --data-dir <poc-index> --output <out> --judgment-set sdc-v1 --require-clean
& $bench index --corpus sdc-s --data-dir <control-index> --config tools\seeky-bench\configs\b0-lexical-control.json --output <out> --fresh
& $bench eval  --corpus sdc-s --split dev --config tools\seeky-bench\configs\b0-lexical-control.json --data-dir <control-index> --output <out> --judgment-set sdc-v1 --require-clean
```

`--require-clean` passes for every committed run. The repeat pass in §2.6 ran after the result directories were copied in, so only those untracked artifacts made the tree dirty; the evaluated source is the same commit.

## 2. Results

### 2.1 Overall quality (document level, 322 queries)

| System | Weighted nDCG@10 | pt | en | cross-lingual | other | Recall@100 | MRR@10 | Success@1 | nDCG@10 macro |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| BM25-only (B0) | 0.2264 | 0.1806 | 0.3132 | 0.0000 | 0.3575 | 0.3518 | 0.2716 | 0.1894 | 0.2538 |
| PoC hybrid (B0) | 0.2432 | 0.2450 | 0.2997 | 0.0249 | 0.3251 | 0.3786 | 0.2837 | 0.2422 | 0.2674 |
| BM25 re-baseline | 0.2380 | 0.2010 | 0.3229 | 0.0133 | 0.3510 | 0.3523 | 0.2833 | 0.2112 | 0.2600 |
| PoC re-baseline | 0.2445 | 0.2452 | 0.3025 | 0.0345 | 0.3175 | 0.3782 | 0.2830 | 0.2453 | 0.2645 |
| Lexical control | 0.2380 | 0.2010 | 0.3229 | 0.0133 | 0.3510 | 0.3523 | 0.2833 | 0.2112 | 0.2600 |
| **Dense-only** | **0.2195** | 0.2300 | 0.2014 | **0.2315** | 0.2252 | 0.3295 | 0.2423 | 0.1957 | 0.2125 |
| **Filename-only** | **0.0147** | 0.0016 | 0.0279 | 0.0294 | 0.0000 | 0.0129 | 0.0207 | 0.0155 | 0.0162 |

The weighted primary uses pt 0.35 / en 0.35 / cross-lingual 0.15 / other 0.15 and excludes `non_latin_non_regression`, as methodology §3.1 specifies. The control reproduces the BM25 re-baseline to the last printed digit, as required.

### 2.2 Per-category nDCG@10

| Category | n | BM25 B0 | PoC B0 | BM25 re-base | PoC re-base | Dense-only | Filename-only |
|---|---:|---:|---:|---:|---:|---:|---:|
| conceptual | 37 | 0.1304 | 0.3477 | 0.1302 | 0.3513 | 0.2723 | 0.0040 |
| exploratory | 35 | 0.2641 | 0.5675 | 0.2778 | 0.5685 | 0.5160 | 0.0606 |
| cross_language | 34 | 0.0000 | 0.0249 | 0.0133 | 0.0345 | **0.2315** | 0.0294 |
| exact_identifier | 40 | 0.6235 | 0.3740 | 0.5616 | 0.3565 | 0.1983 | 0.0000 |
| known_item | 44 | 0.3601 | 0.2630 | 0.4196 | 0.2480 | 0.1351 | 0.0000 |
| needle_in_haystack | 50 | 0.5023 | 0.4501 | 0.5303 | 0.4519 | 0.3177 | 0.0390 |
| filename_partial | 40 | 0.0439 | 0.0869 | 0.0320 | 0.0831 | 0.0667 | 0.0000 |
| mixed_semantic_metadata | 42 | 0.0000 | 0.0000 | 0.0000 | 0.0000 | 0.0000 | 0.0000 |

`mixed_semantic_metadata` is zero for every system for the reason recorded in `quality-dev.md` §3 item 3 (the SDC generator writes `metadata.modified_at` but the indexed files carry generation mtime, D-0095). It is not a ranking result and must not be read as a regression.

### 2.3 Per-category Recall@100

| Category | n | BM25 B0 | PoC B0 | BM25 re-base | PoC re-base | Dense-only | Filename-only |
|---|---:|---:|---:|---:|---:|---:|---:|
| conceptual | 37 | 0.2559 | 0.2996 | 0.2516 | 0.2931 | 0.2734 | 0.0106 |
| exploratory | 35 | 0.1697 | 0.2230 | 0.1719 | 0.2243 | 0.2173 | 0.0269 |
| cross_language | 34 | 0.0131 | 0.1247 | 0.0161 | 0.1242 | 0.1908 | 0.0045 |
| exact_identifier | 40 | 0.7250 | 0.7250 | 0.7250 | 0.7250 | **0.5250** | 0.0250 |
| known_item | 44 | 0.7045 | 0.7045 | 0.7045 | 0.7045 | **0.5682** | 0.0227 |
| needle_in_haystack | 50 | 0.5087 | 0.5155 | 0.5113 | 0.5174 | 0.4981 | 0.0134 |
| filename_partial | 40 | 0.3000 | 0.3250 | 0.3000 | 0.3250 | 0.2750 | 0.0000 |
| mixed_semantic_metadata | 42 | 0.0000 | 0.0000 | 0.0000 | 0.0000 | 0.0000 | 0.0000 |

### 2.4 Deltas against the B0 reference series (cross-collection; descriptive only)

Points of nDCG@10; positive favours the variant. **These deltas mix a different index generation with the retriever change** (§1.1), so they are not attributable to the retriever; they are shown because the B0 series is the reference the plan asked to extend.

| Variant | vs | weighted | conceptual | exploratory | cross_lang | exact_id | known_item | needle | filename_partial |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| dense-only | PoC B0 | −2.36 | −7.54 | −5.16 | **+20.65** | −17.57 | −12.79 | −13.24 | −2.02 |
| dense-only | BM25 B0 | −0.69 | +14.19 | +25.18 | **+23.15** | −42.52 | −22.50 | −18.46 | +2.28 |
| filename-only | PoC B0 | −22.84 | −34.36 | −50.70 | +0.45 | −37.40 | −26.30 | −41.11 | −8.69 |
| filename-only | BM25 B0 | −21.17 | −12.64 | −20.36 | +2.94 | −62.35 | −36.01 | −46.33 | −4.39 |

### 2.5 Attributable comparison: same-index re-baselines and paired statistics

Candidate minus baseline, points; 95 % CI from the 10,000-resample paired randomization, seed `seeky-eval-v1`, 322 paired queries. `*` marks a significant difference after Holm adjustment; the harness's `significance` field is used verbatim. The comparisons are in `quality-compare-variants/` (vs PoC) and `quality-compare-variants-vs-bm25/` (vs BM25).

| Candidate | Baseline | weighted nDCG@10 | nDCG@10 macro | MRR@10 | Recall@100 | Success@1 |
|---|---|---:|---:|---:|---:|---:|
| dense-only | PoC re-base | −2.50 [−4.80, −0.16] (inconclusive) | **−5.20 \*** [−7.74, −2.66] | **−4.07 \*** [−7.09, −1.12] | **−4.87 \*** [−7.51, −2.47] | **−4.97 \*** [−8.70, −1.24] |
| dense-only | BM25 re-base | −1.85 [−6.11, +2.34] (tie) | **−4.75 \*** [−9.03, −0.31] | −4.11 [−8.76, +0.60] | −2.28 [−5.21, +0.53] | −1.55 [−6.52, +3.42] |
| filename-only | PoC re-base | **−22.97 \*** [−26.95, −18.98] | **−24.83 \*** [−28.86, −20.87] | **−26.23 \*** [−30.69, −21.88] | **−36.53 \*** [−41.12, −31.83] | **−22.98 \*** [−27.64, −18.32] |
| filename-only | BM25 re-base | **−22.32 \*** [−26.15, −18.64] | **−24.38 \*** [−28.27, −20.43] | **−26.26 \*** [−30.50, −22.04] | **−33.94 \*** [−38.66, −29.21] | **−19.57 \*** [−23.91, −15.22] |
| BM25 re-base | PoC re-base | −0.65 [−4.14, +3.01] (tie) | −0.45 [−4.05, +3.18] | +0.03 [−3.91, +3.87] | **−2.59 \*** [−3.70, −1.63] | −3.42 [−8.07, +0.94] |

**Same-index per-category deltas (points), the attributable view:**

| Variant | vs | conceptual | exploratory | cross_lang | exact_id | known_item | needle | filename_partial |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| dense-only | PoC re-base | −7.90 | −5.26 | **+19.69** | −15.82 | −11.29 | −13.42 | −1.64 |
| dense-only | BM25 re-base | +14.21 | +23.82 | **+21.82** | −36.33 | −28.46 | −21.27 | +3.46 |
| filename-only | PoC re-base | −34.73 | −50.79 | −0.51 | −35.65 | −24.80 | −41.29 | −8.31 |
| filename-only | BM25 re-base | −12.62 | −21.72 | +1.61 | −56.16 | −41.96 | −49.14 | −3.20 |

The `filename_partial` category name is misleading: its query text is the document **title**, while the corpus file name is a synthetic ID (`doc-<genre>-<lang>-<n>`). The lexical and dense channels can match the title inside the document; the filename channel sees only the synthetic path, so the category cannot exercise it well. §3 item 3 explains why filename-only still fails even on the title terms it can see in `files.title`.

### 2.6 Determinism

Each variant was evaluated twice from the same index and configuration; the second pass ran from the same commit with only the untracked result directories in the tree. `run.trec` is byte-identical:

| System | `run.trec` SHA-256 (both passes) |
|---|---|
| Dense-only | `6f1d9963bbcbc90c30f87b6e98a051626ed10f8f228d162ea0b59d25d1087fef` |
| Filename-only | `ff1e82d2ee342b1fa04d29a5ff04a63c01fec09c9e994fb5a5472317d7539175` |

The lexical control is additionally identical to the frozen v1 path on the same index, row for row and score for score: 279/279 query orderings and all scores match `quality-bm25-rebaseline-dev/run.trec` (only the run and system IDs differ, because the control's `config_hash` differs). This is the evidence that the session path used by the variants reproduces the frozen path when the configuration is the same.

### 2.7 Judgment sparsity and zero-hit queries

Document level, ranks 1–20, `tools/seeky-bench/scripts/unjudged_rate.py`; raw outputs are `quality-unjudged-{dense-only,filename-only,bm25-rebaseline,poc-rebaseline}.json`.

| System | top-20 rows | unjudged | unjudged rate | queries with no result |
|---|---:|---:|---:|---:|
| PoC re-base | 5,600 | 4,580 | 81.79 % | 42 |
| BM25 re-base | 5,507 | 4,893 | 88.85 % | 43 |
| **Dense-only** | 5,600 | 4,636 | **82.79 %** | 42 |
| **Filename-only** | 5,260 | 5,142 | **97.76 %** | 59 |

The 42 zero-result queries of the PoC re-baseline are the whole `mixed_semantic_metadata` category (§2.2). Filename-only additionally returns nothing for 17 non-date queries.

### 2.8 Warnings and unavailable metrics

- `quality.warnings` is `[]` for every run; `unmapped_chunks` is 0 and carries no information without a passage run.
- **No passage metrics.** The mapped document set includes rendered formats whose engine text is not the canonical passage text (SPEC-0003 §5.1), so `artifacts.passage_run` is `null` for every run. Passage nDCG@10/MRR@10/Recall@100 are unmeasured for this corpus/extractor pair.
- **Coverage.** Both variants inherit the 5,589/9,000 document, 5,829/109,689 passage coverage of the as-built extractor; recall is a lower bound. The date-filtered category is structurally unanswerable until D-0095 is fixed and the index rebuilt.
- No comparison in §2.5 compares across the index generations; the cross-collection table is explicitly descriptive.

## 3. Analysis

1. **Dense-only buys cross-lingual and conceptual coverage, and pays for it on exact retrieval.** Against the PoC re-baseline, dense-only gains **+19.69 points** on `cross_language` (0.2315 vs 0.0345) and loses `exact_identifier` (-15.82), `known_item` (-11.29), `needle_in_haystack` (-13.42), conceptual (-7.90), and exploratory (-5.26). The weighted primary difference, -2.50 points, is **inconclusive** ([-4.80, -0.16], raw p = 0.062, Holm p = 0.124), while the macro nDCG difference, -5.20 points, is significant (raw p = 0.0001, Holm p = 0.0003): the weighted primary's language weights hide a real shift in which queries win. Both must be reported together.
2. **The hybrid's cross-lingual score is suppressed by fusion, not by the model.** The same embedder scores 0.2315 cross-lingual alone and 0.0345 inside the equal-weight RRF hybrid, while BM25 scores 0.0133. The lexical channel contributes mostly-none and some-noise candidates that displace dense hits at depth 10. This is the strongest argument for WP-4.2/WP-4.7 per-class weighting (a dense-favoured conceptual/cross-lingual class) rather than a model change.
3. **Filename-only is not a viable retriever on this corpus.** Weighted 0.0147, Recall@100 0.0129, and 0.0000 on `filename_partial`, `exact_identifier`, and `known_item`. The backend is the as-built SQL rule: every query term of at least two characters is matched with `OR` against `lower(files.title)` and `lower(files.path)`, and the matches are ordered by `files.modified DESC` (`crates/seeky-store/src/db.rs:383-422`). Generic title tokens (`contract`, `cópia`, `idêntica`, `32`) match many documents and mtime decides the 200-candidate window, so a relevant title is routinely outranked by unrelated recent copies. The channel can only help for a rare filename token; it is not a ranking signal on SDC. The `filename_partial` category does not test the filename channel well because its queries are titles, not file-name fragments.
4. **The hybrid's filename channel contributes little to the current win.** PoC re-base vs BM25 re-base is a tie on the weighted primary (−0.65, [−4.14, +3.01]) and on macro nDCG; only Recall@100 differs significantly (−2.59). The dense channel is what moves the conceptual/exploratory slices; the filename channel is neither the cause of the gain nor the main source of the exact-match loss (the lexical/dense mix is).
5. **The index generation is a first-class threat to validity for B0.** The rebuilt BM25 baseline is 1.15 points above the B0 BM25 and −6.19 points on `exact_identifier`; the B0 binary reproduces the rebuilt numbers on the current tree, so the difference is the tree/build inputs. The manifest `corpus_hash` is shared by several generated trees and the sidecar records no chunker profile or file digests. Until the generator's hash is content-addressed and the sidecar records the chunker profile, no B0 quality number can be compared across index generations. The same-index re-baselines in this report are the only attributable baselines.
6. **The ranking provenance now holds.** Both variants have their own `ranking.sha256` and combined `config_hash`; the session update's digest is checked against the configured document on every query (`EngineAdapter::search_for_eval`), so a variant that did not run the configured document fails instead of producing a silent comparison. The control proves the path is faithful when the document matches the as-built depths.
7. **Judgment sparsity remains the dominant threat.** Dense-only is 82.79 % unjudged at depth 20 (PoC 81.79 %, BM25 88.85 %); filename-only is 97.76 %. The paired CIs in §2.5 account for query variance, not for missing judgments; a difference inside the CI is a tie, and the §2.5 conclusions are stated at that strength only.

## 4. Gety 0.2/0.8: not expressible, and not faked

The Gety reference formula is

```text
score = 0.2 * (-bm25()) + 0.8 * semantic_similarity
```

over **raw** scores (`docs/research/gety/retrieval-ranking-and-reranking.md:155`). The closed `FusionKind` set (SPEC-0010-R42) is `Rrf`, `WeightedRrf`, `Convex`, and `QueryClassWeighted`:

- `Rrf` and `WeightedRrf` fuse **reciprocal ranks**, never raw scores.
- `QueryClassWeighted` is per-class RRF, also rank-based.
- `Convex` is the only score-based option, but it **min-max normalises each ranking's raw scores to [0, 1] inside that ranking before the weighted sum** (`crates/seeky-search/src/fuse.rs:44-58`). It therefore cannot carry `-bm25()`'s unbounded, corpus-dependent scale or the cosine's [−1, 1] range into a 0.2/0.8 sum; the weights apply to normalised values, not raw ones (and all-equal inputs map to 1.0, another deviation).

No Gety run was produced. The nearest expressible variant would be `fusion.kind = convex`, `weights.lexical = 0.2`, `weights.dense = 0.8` (filename 0.0), and it must be labelled **"Convex 0.2/0.8 over min-max-normalised scores, not Gety's raw-score fusion"**. For the two single-retriever variants the 0.2/0.8 question is undefined (there is no second ranking to fuse), so a Gety comparison would also require the hybrid system. Making Gety expressible needs a new closed `FusionKind` (or a raw-score fusion option) and an ADR; it is not a configuration change.

## 5. Decision and follow-ups

### 5.1 Decision

- **No default change and no budget change.** Dense-only and filename-only are ablation evidence, not candidates for the default pipeline. The B0 tie on the weighted primary persists on the rebuilt index (PoC re-base vs BM25 re-base: −0.65, [−4.14, +3.01]).
- **Dense-only is inconclusive against the PoC re-baseline (−2.50 [−4.80, −0.16], Holm p = 0.124) and a tie against BM25 (−1.85 [−6.11, +2.34]) on the weighted primary, and a significant loss on macro nDCG/MRR/Recall/Success**; it is not a replacement for the hybrid. It is a strong upper bound on what the dense channel contributes to conceptual/cross-lingual queries.
- **Filename-only is rejected as a retriever on SDC.** It is a candidate generator for rare filename tokens only; the OR + mtime backend cannot rank titles on this corpus.
- **The Gety reference is deferred.** It is not expressible in the closed fusion set; no result is claimed.

### 5.2 Follow-ups

1. **WP-4.2/WP-4.7:** add per-class fusion weights (dense-favoured conceptual/cross-lingual, lexical/filename override for identifier and known-item), and re-measure with this variant set as the upper/lower bounds. The dense-only cross-lingual 0.2315 is the target the hybrid is leaving on the table; the exact/known-item loss is the cost to control.
2. **WP-4.7 / filename backend:** replace the `OR` + `modified DESC` rule with a relevance-ordered filename/title scorer before the next filename bake-off; the current backend cannot rank titles.
3. **SDC generator / provenance (D-0095 neighbour):** content-address the manifest `corpus_hash` (several trees share it) and record the chunker profile in `index.metadata.json`. Until then, B0 cross-index comparisons are not attributable.
4. **Judgment pool:** deepen `sdc-v1` dev to depth 20 over the PoC and BM25 re-baselines; at 82–89 % unjudged the variant comparisons cannot decide Q1.
5. **WP-4.3:** `Engine::search_ranked`/`RankingDiagnostics` (SPEC-0010-R58) remains open, but this ablation did not need it: the progressive session carries the config version/hash and the bench drains the final emission. Keep it for the per-stage diagnostics the next ranking bake-off will need.
6. **Gety:** if the 0.2/0.8 reference is still wanted, write the spec change and ADR first; do not label a Convex variant as Gety.

## 6. Reproduction

- **Artifacts (committed):**
  - [`quality-dense-only-dev/`](quality-dense-only-dev/results.json) — `results.json`, `summary.md`, `config.snapshot.json`, `environment.json`, `checksums.sha256`, `run.trec` (25,856 rows).
  - [`quality-filename-only-dev/`](quality-filename-only-dev/results.json) — the same set (26,093 rows).
  - [`quality-bm25-rebaseline-dev/`](quality-bm25-rebaseline-dev/results.json) and [`quality-poc-rebaseline-dev/`](quality-poc-rebaseline-dev/results.json) — the same-index references.
  - [`quality-lexical-control-dev/`](quality-lexical-control-dev/results.json) — the session path with the as-built depths.
  - [`quality-compare-variants/`](quality-compare-variants/results.json) and [`quality-compare-variants-vs-bm25/`](quality-compare-variants-vs-bm25/results.json) — the paired statistics in §2.5.
  - `quality-unjudged-{dense-only,filename-only,bm25-rebaseline,poc-rebaseline}.json` — the raw sparsity reports.
  - Every `checksums.sha256` was re-verified after copying into the repository.
- **Not committed:** the two data directories, the model manifest, the ONNX Runtime DLL, the copied corpus tree, and the B0-binary diagnostic run stay outside the repository. The sidecars and `config.snapshot.json` pin the model variant and its SHA-256 so the indexes can be rebuilt.
- **Numbers are copied from the committed `results.json`/`run.trec` and the helper/comparison output, never hand-edited.**
- **Environment:** Windows 11 Pro 10.0.26200, Intel Core Ultra 7 265KF, `seeky-bench` 0.1.0, ONNX Runtime 1.22.0 CPU provider; `environment.json` records `tier: T2`, `quiet_window.verified: false` — expected for `eval`, which is a correctness run.

## 7. Proposed records (for the orchestrator)

- **Plan §15.3, WP-1.7:** keep **In progress**. The three-variant block (D-0096) is now reduced to two runs plus a documented "not expressible" verdict: dense-only and filename-only are recorded here; Gety 0.2/0.8 still needs a spec change (or is dropped). Remove "dense-only/filename-only blocked on `search_ranked`" and leave the Gety item explicitly open.
- **`CHANGELOG.md`:** "B0 quality variants on `sdc-v1` dev: dense-only is inconclusive against the PoC and a tie against BM25 on the weighted primary (0.2195 vs 0.2445 and 0.2380 on the same index), with +19.7 points on cross-lingual and −15.8 on exact-identifier; filename-only is not viable (0.0147); the Gety 0.2/0.8 raw-score fusion is not expressible in the closed `FusionKind` set."
- **Decision log:**
  1. The B0 variant set is decomposed: dense-only and filename-only are executed through the WP-4.3 progressive session; the two retrieval depths and the disabled optional stages are the variant definition; no default changes.
  2. The pre-WP-4.3 indexes are rejected by the schema-2 sidecar and were rebuilt; the rebuilt BM25 baseline differs from the committed B0 base, and the B0 binary reproduces the rebuilt numbers, so B0 quality numbers are not comparable across index generations. The `corpus_hash` is not content-addressed and the sidecar records no chunker profile.
  3. Gety 0.2/0.8 stays unimplemented: `Convex` min-max normalises, so the raw-score formula needs a new `FusionKind` and an ADR; the nearest expressible variant is "Convex 0.2/0.8, not Gety".
- **Audit:** no existing row is closed. The index-provenance gap in item 2 of the decision log is a candidate new row if the orchestrator wants it tracked in `docs/validation/poc-conformance-audit.md`.
- **Spec status:** no requirement text changes. The evidence supports SPEC-0010-R3 (zero depth disables a retriever) and R4 (the ranking digest reaches the run record), but the requirements were already Implemented; only evidence is added.
