# 2026-11-30 — baseline-b0 quality half: PoC (hybrid) vs BM25-only on `sdc-v1` dev

| Field | Value |
|---|---|
| Work package / spec | WP-1.7 / SPEC-0003 (R21, R25), SPEC-0004, methodology §2.1/§3.1 |
| Hypothesis | None — this is the quality half of the B0 reference series; it records where the as-built pipeline stands before any budget is locked |
| Gate(s) | Informs Q1/Q2/Q3; no gate is claimed (dev split, sparse judgments, 62 % extraction coverage) |
| Decision | Baseline recorded, no default change. PoC is **not** significantly better than BM25-only on the weighted primary; the variant set the plan asks for is **blocked** on missing engine API (§4.2) |
| Commit | `1b8aaf423b9224bff15bc62b79c6b1ceae200466` (clean; `commit.dirty = false` in both `results.json`). The binary was built at `2cd9f68`; `git diff 2cd9f68 1b8aaf4` touches only `docs/`, `CHANGELOG.md` and these result files, so the evaluated source is identical |
| Config hash | lexical `120db767ef47db28520120e54570998069edf937a4c7bdf3b6c1e2d523d5d43f`; dense `ff833d6a32776079c1193b252eb3dbaa6c1e5e9e396d5e04dced6ccc6ac1b3a6` (identical to the perf half) |
| Hardware tier | `not measured` / `T2` — `eval` captures the environment but no quiet window; quality does not depend on it (numbers are deterministic, §2.4) |

## 1. Setup

- **Corpus:** `sdc-s` at corpus hash `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4`, the hash `sdc-v1` was retargeted to. The tree stays git-ignored and outside the repository.
- **Split:** `dev` only. No `test` query, qrels file, exposure ledger, or confirmation was read; the judgment set records `test_exposure: "unexposed"`. A system is not formally selected yet, so `eval` on `test` would require a selection confirmation we do not have.
- **Judgment set:** `sdc-v1`, `state: frozen`; recorded `judgment_set_hash` `64ae5c256bcfb688a0e39e4e1ddd7ef983967f9cf46421f3a76435a5497a0c9b`; dataset fingerprint `a248e7c541cf704b27df2b6a1a91d6cf508fa5cb7767f10ea2f2ced1228b2660`.
- **Queries:** 322 of the 360 committed `dev` queries. The 38 `code_search` queries are `configuration: code_enabled` and this run did not pass `--code-enabled`, so they are out of scope (ADR-0024). Per category: conceptual 37, cross_language 34, exact_identifier 40, exploratory 35, filename_partial 40, known_item 44, mixed_semantic_metadata 42, needle_in_haystack 50. Per language slice: pt 92, en 146, cross_lingual 34, other 38 (es 12, de 12, fr 14), non_latin_non_regression 12.
- **Systems (baseline first):**
  - `120db767` — **BM25-only** (`tools/seeky-bench/configs/b0-poc-lexical.json`: `backend: cpu`, `semantic: false`), no model. Still runs the filename retriever and RRF; it is *BM25-only*, not *lexical-only*.
  - `ff833d6a` — **PoC / hybrid** (`b0-poc-cpu.json`: `semantic: true`), embedder `bekko-a8m/c721113d`, variant `text-published_mixed`, SHA-256 `5f9c543bc1ca125809c7f17e7b0a1a8e9cb7905390aeef0f533c04590982a4f8`, ONNX Runtime 1.22.0 CPU provider.
- **As-built ranking, both systems:** filename + lexical (+ dense for the PoC) fused by RRF `k = 60`, equal weights; document layer **off**, dedupe **off**, rerank **off**, diversity **off**, snippets on (`config.snapshot.json`). Evaluation mode sets each candidate depth to `max(limit, …)` = 100 and returns 100 hits, so Recall@100 is exact rather than truncated; the 40/80/80 values in `config.snapshot.json` are the interactive defaults the snapshot records, not the depths this run used.

### Coverage of the as-built extractor — the main limitation

The engine indexes 5,589 of the 9,000 `sdc-s` documents (5,829 chunks): txt 1,478, md 1,328, html 803, docx 771, pptx 613, xlsx 596. `pdf` 840, `rtf` 634, `odt` 629, `epub` 631, `eml` 627 and `png` 50 are outside the legacy `supported_ext` and have judgments but no indexed document (WP-3.4 engine wiring, PDFium). Both systems are therefore scored on **62.1 % of the documents and 5.3 % of the 109,689 canonical passages**; every recall number is a lower bound on the production corpus. Extracting the missing formats is out of scope here and was not attempted.

### Exact commands

```powershell
$bench = "$env:LOCALAPPDATA\seeky-dev\wp17\bin\seeky-bench.exe"
# The prebuilt binary bakes CARGO_MANIFEST_DIR of the checkout it was built in;
# point the bench root at this clean worktree so commit/dirty describe the
# evaluated source (see §1.1).
$env:SEEKY_BENCH_ROOT = "<repo>"

& $bench eval --corpus sdc-s --split dev `
  --config tools\seeky-bench\configs\b0-poc-lexical.json `
  --data-dir "$env:LOCALAPPDATA\seeky-dev\b0-perf\sdc-s-lexical" `
  --output "$env:LOCALAPPDATA\seeky-dev\wp17\quality\lexical-dev" `
  --judgment-set sdc-v1 --work-package WP-1.7 --spec SPEC-0003 --require-clean

$env:SEEKY_MODEL_DIR = "$env:LOCALAPPDATA\seeky-dev\wp17\manifests\bekko-a8m"
$env:SEEKY_ORT_LIB   = "$env:LOCALAPPDATA\seeky-dev\wp17\venv\Lib\site-packages\onnxruntime\capi\onnxruntime.dll"
& $bench eval --corpus sdc-s --split dev `
  --config tools\seeky-bench\configs\b0-poc-cpu.json `
  --data-dir "$env:LOCALAPPDATA\seeky-dev\b0-perf\sdc-s-cpu" `
  --output "$env:LOCALAPPDATA\seeky-dev\wp17\quality\cpu-dev" `
  --judgment-set sdc-v1 --work-package WP-1.7 --spec SPEC-0003 --require-clean

& $bench compare --baseline ...\lexical-dev\results.json --candidate ...\cpu-dev\results.json `
  --output "$env:LOCALAPPDATA\seeky-dev\wp17\quality\compare-poc-vs-bm25" --seed seeky-eval-v1

python tools/seeky-bench/scripts/unjudged_rate.py --run ...\lexical-dev\run.trec `
  --qrels bench\qrels\sdc\sdc-v1\qrels.dev.documents.jsonl `
  --queries bench\qrels\sdc\sdc-v1\queries.dev.jsonl --k 20 `
  --output ...\lexical-dev\unjudged-rate.json
```

### 1.1 Two provenance notes

1. **`SEEKY_BENCH_ROOT`.** `BenchPaths::discover` falls back to the compile-time `CARGO_MANIFEST_DIR`, and the prebuilt binary pins the main checkout, which was dirty with another agent's in-flight ADR at run time. Pointing the root at this worktree keeps the run clean (`dirty: false`) and makes the recorded commit the evaluated source. Every input read through that root is byte-identical to `2cd9f68`: `git diff 2cd9f68 1b8aaf4` changes no `.rs`, `.toml`, `.json`, `.py` or `bench/` file. The `sdc-s` tree is reached through an ignored directory junction, and the recorded `corpus_hash` proves the same corpus.
2. **`sdc-s` is not in the worktree.** Generated scale corpora are git-ignored; the junction only materialises the same tree at `<repo>/bench/corpora/sdc/sdc-s`, which `git check-ignore` confirms is not a tracked change.

## 2. Results

### 2.1 Overall quality (document level, 322 queries)

| System | Weighted nDCG@10 | pt | en | cross-lingual | other | Recall@100 | MRR@10 | Success@1 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| BM25-only (`120db767`) | **0.2264** | 0.1806 | 0.3132 | 0.0000 | 0.3575 | 0.3518 | 0.2716 | 0.1894 |
| PoC hybrid (`ff833d6a`) | **0.2432** | 0.2450 | 0.2997 | 0.0249 | 0.3251 | 0.3786 | 0.2837 | 0.2422 |

Non-regression slice and macro view (`macro` weights every query equally; the weighted primary uses pt 0.35 / en 0.35 / cross-lingual 0.15 / other 0.15 and excludes `non_latin_non_regression`, as methodology §3.1 specifies):

| System | nDCG@10 macro | non-Latin nDCG@10 | duplicate_rate@10 | collapsible_duplicate_rate@10 | family_recall@10 |
|---|---:|---:|---:|---:|---:|
| BM25-only | 0.2538 | 0.4835 | 0.0814 | 0.0233 | 0.2519 |
| PoC hybrid | 0.2674 | 0.5492 | 0.0618 | 0.0413 | 0.2058 |

### 2.2 Per category

| Category | n | BM25-only nDCG@10 | PoC nDCG@10 | Δ (points) | BM25-only R@100 | PoC R@100 |
|---|---:|---:|---:|---:|---:|---:|
| conceptual | 37 | 0.1304 | 0.3477 | **+21.72** | 0.256 | 0.300 |
| exploratory | 35 | 0.2641 | 0.5675 | **+30.34** | 0.170 | 0.223 |
| cross_language | 34 | 0.0000 | 0.0249 | +2.49 | 0.013 | 0.125 |
| exact_identifier | 40 | 0.6235 | 0.3740 | **−24.95** | 0.725 | 0.725 |
| known_item | 44 | 0.3601 | 0.2630 | **−9.71** | 0.705 | 0.705 |
| needle_in_haystack | 50 | 0.5023 | 0.4501 | **−5.22** | 0.509 | 0.516 |
| filename_partial | 40 | 0.0439 | 0.0869 | +4.29 | 0.300 | 0.325 |
| mixed_semantic_metadata | 42 | 0.0000 | 0.0000 | 0.00 | 0.000 | 0.000 |

`mixed_semantic_metadata` is zero for **both** systems because no query in that category returns a single document; §3, item 3 explains why. It is not a ranking result.

### 2.3 Paired comparison (10,000-resample paired randomization, seed `seeky-eval-v1`, 322 paired queries)

Candidate = PoC hybrid; baseline = BM25-only. Positive Δ favours the PoC; `*` marks a significant difference after Holm adjustment (one candidate, so Holm equals the raw p).

| Metric | Δ (points) | 95 % CI (points) | p |
|---|---:|---|---:|
| weighted nDCG@10 (primary) | +1.67 | [−2.11, +5.31] | 0.379 |
| nDCG@10 (macro) | +1.35 | [−2.32, +5.02] | 0.465 |
| MRR@10 | +1.21 | [−2.61, +5.16] | 0.543 |
| Recall@100 | **+2.68 \*** | [+1.69, +3.80] | < 0.0001 |
| Success@1 | **+5.28 \*** | [+0.93, +9.94] | 0.029 |
| duplicate_rate@10 | **−1.96 \*** (better) | [−3.14, −0.81] | 0.001 |
| collapsible_duplicate_rate@10 | **+1.80 \*** (worse) | [+1.18, +2.42] | < 0.0001 |
| family_recall@10 | **−4.61 \*** (worse) | [−8.09, −1.31] | 0.007 |

Per-query nDCG@10: the PoC wins 82, loses 49, ties 191 of 322. The primary metric difference is **inside its interval → a tie** under methodology §6. The harness emits no slice-level paired statistics (comparison runs on macro metrics only), so the per-category deltas above are descriptive, not significance claims.

### 2.4 Determinism

Each system was evaluated twice from the same index. The second pass ran from the next commit (`91a0a1e`, which adds only the unjudged-rate helper), so a source change cannot explain the difference; both pairs are byte-identical:

| System | `run.trec` SHA-256 | `quality`, `dataset`, `system` blocks |
|---|---|---|
| BM25-only | `466f93ca18c59708fa7a58bb2e981415c591b97c529a1073820f36f72c03f12c` | identical |
| PoC hybrid | `6b3985b62630e2f496a981315290021b645be96ca4f911e9aa47d807eef56261` | identical |

### 2.5 Warnings and unavailable metrics

- `quality.warnings` is `[]` for both runs; `queries_without_positive` is 0 (every evaluated query has at least one relevant judgment, so a zero-hit query scores 0 legitimately); `unmapped_chunks` is 0, which carries no information without a passage run.
- **No passage metrics.** `artifacts.passage_run` is `null`: `chunk_offsets_address_canonical_text` (SPEC-0003 §5.1) requires every retrieved file to hold the canonical text, and the mapped set includes rendered formats (docx/html/pptx/xlsx), so the passage run is unsupported by design rather than failing. Passage nDCG@10, passage MRR@10 and passage Recall@100 are unmeasured for this corpus/extractor pair.
- **Zero-hit queries:** 43 for BM25-only, 42 for the PoC. 42 are the whole `mixed_semantic_metadata` category; the BM25-only run additionally returned nothing for one `exploratory` query.

### 2.6 Judgment sparsity — unjudged top-20 rate

Method (document level; `tools/seeky-bench/scripts/unjudged_rate.py`, raw output `quality-unjudged-{lexical,cpu}.json`):

- denominator = one row per **returned** result in ranks 1–20 (a query that returns nothing adds no rows and is counted separately, so the rate is never diluted by zero-hit queries);
- *unjudged* = no row at all for that `(query_id, document_id)` pair in `qrels.dev.documents.jsonl`;
- *explicit zero* = a judgment row with grade 0 (judged and judged irrelevant) — deliberately **not** counted as unjudged;
- *relevant* = grade 1–3.

The qrels hold 19,236 document judgments for the 322 evaluated queries (59.7 per query) against 5,589 indexed documents, i.e. about 1 % of the collection is judged for any given query. Grade distribution (all 360 dev queries): 3 → 12,042, 2 → 6,054, 1 → 793, 0 → 761.

| System | top-20 rows | unjudged | **unjudged rate** | explicit zero | relevant |
|---|---:|---:|---:|---:|---:|
| BM25-only | 5,507 | 4,921 | **89.36 %** | 18 | 568 |
| PoC hybrid | 5,600 | 4,587 | **81.91 %** | 39 | 974 |

Per language slice (unjudged rate):

| Slice | BM25-only | PoC |
|---|---:|---:|
| pt | 89.66 % | 75.88 % |
| en | 84.29 % | 76.88 % |
| cross_lingual | 100.00 % | 96.47 % |
| other | 96.52 % | 96.41 % |
| non_latin_non_regression | 93.60 % | 92.92 % |

Per category (unjudged rate):

| Category | BM25-only | PoC |
|---|---:|---:|
| conceptual | 86.49 % | 71.89 % |
| exploratory | 67.65 % | 41.00 % |
| exact_identifier | 96.01 % | 96.75 % |
| known_item | 95.91 % | 95.23 % |
| filename_partial | 97.62 % | 96.63 % |
| needle_in_haystack | 81.80 % | 72.70 % |
| mixed_semantic_metadata | n/a (0 rows) | n/a (0 rows) |

Interpretation: four of five top-20 results per system are unjudged, so the evaluator's missing-as-grade-0 convention dominates nDCG@10 and Recall@100 on this split. The metrics are a defensible lower bound for *pooled* relevance, but they are not a measurement of result quality, and a 1.7-point primary difference built on 59.7 judgments per query is well inside that noise. This is the main reason the quality half does not claim Q1 either way.

## 3. Analysis

1. **The PoC is a tie on the primary metric and loses three slices badly.** Weighted nDCG@10 +1.67 points with a 95 % CI of [−2.11, +5.31]; the wins are conceptual (+21.7) and exploratory (+30.3), the losses are exact_identifier (−25.0), known_item (−9.7) and needle_in_haystack (−5.2). If this pipeline were proposed as the default, Q1 ("beats BM25-only … statistically significant") would **not pass**, and Q2 ("no category regresses by more than 2.0 points") would **fail three categories**. No gate is claimed here: the default does not exist yet and this is dev-split evidence. The mechanism is visible: dense candidate depth 100 competes with lexical depth 100 under equal-weight RRF, so exact-string matches are diluted in the fused order, while conceptual/exploratory queries gain. A per-class weighting or a lexical override for identifier-shaped queries is the obvious follow-up (WP-4.2/WP-4.7), not a model change.
2. **Cross-lingual retrieval does not work yet.** 0.0000 (BM25-only) and 0.0249 (PoC) nDCG@10 on 34 queries; Recall@100 rises only 0.013 → 0.125. The single vector space plus a bilingual-only embedder is not a cross-lingual retriever, and ADR-0013's hierarchical multilingual retrieval is not implemented on this commit. This slice must not be used to rank models until that lands; it is a pipeline gap.
3. **`mixed_semantic_metadata` is structurally unanswerable — a corpus/index mismatch.** All 42 queries carry `extensions` + `folder_prefix` + a `modified_after/before` window, and every one has 1–12 matching documents in `corpus.jsonl` (checked against declared `metadata.modified_at`), yet both systems return **zero** documents for all 42. The filter is pushed down (`filter_mode: pushdown`) onto `files.modified_ns` (`crates/seeky-store/src/db.rs:519-524`), which the indexer fills from the **filesystem** mtime (`crates/seeky-engine/src/indexer.rs:174-181`). The regenerated `sdc-s` tree carries generation time on every file: reading the index shows all 5,589 rows between `2026-11-29T23:49:11Z` and `2026-11-29T23:49:23Z`, and 0 pptx contracts in the 2018–2019 window the query asks for, while 32 exist. `tools/sdc-generator` writes `metadata.modified_at` into `corpus.jsonl` but never calls `os.utime` on the rendered file. So the date predicate excludes everything, for every system, by construction. The extension and folder predicates are untestable in isolation on this commit because no query uses them alone.
4. **Duplicates are visible in the fused output** (`duplicate_rate@10` 6.2–8.1 %, `collapsible_duplicate_rate@10` 2.3–4.1 %) because the document layer and dedupe are disabled in the B0 configs; e.g. a byte-copy document is returned at rank 3 in the BM25-only run. The PoC collapses fewer collapsible duplicates (worse by 1.8 points) but ends with a lower overall duplicate rate. Q4 is not evaluated here (dedupe off by design).
5. **The judgment pool is the dominant threat to validity.** §2.6: 82–89 % unjudged at depth 20, and the pool is not exhaustive over the collection (`pools.dev.jsonl` is empty; judgments were drafted and model-verified per query, ADR-0026). Any quality comparison on `sdc-v1` dev is a sparse-pool comparison; the honest reading of §2.3 is "no detectable difference" plus "the PoC's gains and losses are in the expected slices". Deepening the pool to depth 20 from both systems is the fix that would make WP-1.7's quality half decisive.
6. **Candidate generation misses Q3 on the slices that gate it.** Document Recall@100 is 0.725 on `exact_identifier` and 0.705 on `known_item` for both systems, and 0.509/0.516 on `needle_in_haystack`, against Q3's ≥ 0.95. Part of the gap is extraction (a judged document in an unindexed format can never be recalled), but not all of it: the PoC's identifier recall is identical to BM25-only, so the dense channel adds no candidate coverage there while its fusion order still displaces lexical hits at depth 10 (§3, item 1). Q3 stays open and should be re-measured after WP-3.4.
7. **Coverage and passage metrics bound everything.** 38 % of documents are unindexed, so recall is capped per query by whichever judged documents are in unsupported formats; and no passage metric is available at all. Both limit what a B0 quality number can mean, and both are already known (`report.md` performance half; WP-3.4).

## 4. Decision and follow-ups

### 4.1 Decision

- **No default change, no budget change.** The quality half is recorded as evidence; PoC vs BM25-only is a tie on the weighted primary. The budget ADR still awaits the missing variants and a deeper judgment pool.
- **The plan's B0 variant set is not executable on this commit.** Only two of the five requested systems exist: BM25-only and the as-built PoC (hybrid). `dense-only`, `filename-only` and the Gety 0.2/0.8 reference are blocked, and duplicating WP-4.3 to unblock them here would be the wrong fix (§4.2).

### 4.2 Blocked variants — the exact missing API

Dense-only and filename-only need per-retriever candidate depths of zero, which `RankingConfig` already models (`candidate.{filename,lexical,dense}`, "`0` disables a retriever", SPEC-0010 §4.2 / R3). The blocker is the entry point, not the type:

1. `seeky_engine::SearchOptions` carries only `{ mode, filters, telemetry }` (`crates/seeky-core/src/evaluation.rs:24-31`); there is no field for a `RankingConfig`.
2. `Engine::search_with` derives the depths itself (`crates/seeky-engine/src/engine.rs:1588-1603`) and calls `seeky_search::search_first_stage` (`engine.rs:1614`), which rebuilds the configuration with `config::baseline_config(params.candidate_depths)` (`crates/seeky-search/src/pipeline.rs:105-110`). `baseline_config` also forces document/dedupe/rerank/diversity off (`crates/seeky-search/src/config.rs`), so a caller cannot reach any other knob either.
3. **Missing API: `Engine::search_ranked(&self, request, options) -> Result<RankedOutcome, EngineError>`** — SPEC-0010-R58, currently **Open**. It is the evaluation-only entry point that returns `RankingDiagnostics` (config version and hash, stage events, dedupe/rerank reports). SPEC-0002 v2's request-level `ranking_config` (WP-4.3) is the product-level sibling and its spec is **not yet written**. Either unblocks the three variants; both belong to WP-4.3, so this report stops here.
4. **Provenance gap that must land with it.** SPEC-0010-R4 requires the ranking config version and hash to be a component of the harness `config_hash`, but the record shown in `config.snapshot.json` is the frozen v1 `EngineConfigSnapshot` (`search.*` keys only) and no `ranking_config_hash` appears anywhere in `tools/seeky-bench` or `seeky-eval` today. A variant wired by hand outside that snapshot therefore risks sharing one `config_hash` with the baseline — a silent-comparison bug — which is the second reason to wait for WP-4.3 instead of duplicating it.
5. **Gety 0.2/0.8 has a second, independent gap.** The reference formula is `0.2 * (-bm25()) + 0.8 * semantic_similarity` over raw scores (`docs/research/gety/retrieval-ranking-and-reranking.md:155`). The closed `FusionKind` set (SPEC-0010-R42) offers `Rrf`, `WeightedRrf`, `Convex` and `QueryClassWeighted`; `Convex` min-max normalises each ranking before the weighted sum (`crates/seeky-search/src/fuse.rs:4,40-58`), so it is **not** the Gety formula. Even with `search_ranked`, the exact reference needs a spec change; the nearest expressible variant must be labelled "Convex 0.2/0.8 (normalised), not Gety's raw-score fusion".
6. **Harness side.** The bench run configuration is `{ schema_version, name, backend, semantic }` (`tools/seeky-bench/src/environment.rs:17-35`); `--system-id` labels a run but cannot change ranking. Expressing a variant therefore needs a `ranking` config path in that schema *and* the v2 snapshot hash above.

### 4.3 Follow-ups (owner suggestions; none is in this PR)

1. **WP-3.4 / PDFium:** index the remaining formats, then re-run this quality half at full coverage; recall is currently capped by extraction, not ranking.
2. **SDC generator:** call `os.utime` per file from the declared `metadata.modified_at` so date filters mean what the queries ask (the corpus hash and frozen qrels stay valid; the index must be rebuilt because `file_key`/`modified_ns` change). Until then `mixed_semantic_metadata` scores 0.0 for every system and must be reported as unmeasurable, not as a regression.
3. **Judgment pool:** deepen `sdc-v1` dev to depth 20 over both systems (methodology §2.2 pooling). At 82–89 % unjudged the current split cannot decide Q1.
4. **WP-4.2/WP-4.7:** per-class fusion weights (or a lexical override for identifier-shaped queries) to recover `exact_identifier` without losing the conceptual gain.
5. **WP-4.3:** `Engine::search_ranked` + the v2 snapshot's ranking hash; then run dense-only, filename-only and Gety-style variants.
6. **Harness:** slice-level paired statistics (per category/language) so Q2 can be checked with CIs instead of point deltas.

## 5. Reproduction

- **Artifacts (committed):**
  - [`quality-lexical-dev/`](quality-lexical-dev/results.json) — `results.json`, `summary.md`, `config.snapshot.json`, `environment.json`, `checksums.sha256`, `run.trec` (TREC run, 26,510 rows).
  - [`quality-cpu-dev/`](quality-cpu-dev/results.json) — the same set (26,294 rows).
  - [`quality-compare-poc-vs-bm25/`](quality-compare-poc-vs-bm25/results.json) — paired comparison record with the CIs above.
  - [`quality-unjudged-lexical.json`](quality-unjudged-lexical.json), [`quality-unjudged-cpu.json`](quality-unjudged-cpu.json) — raw unjudged-rate reports (per query, per slice).
  - Every `checksums.sha256` was re-verified after copying into the repository; the `run.trec` files match `quality-lexical-dev/checksums.sha256` and `quality-cpu-dev/checksums.sha256`.
- **Not committed:** the two data directories, the model manifest, the ONNX Runtime DLL and the regenerated `sdc-s` tree stay outside the repository; the sidecars and `config.snapshot.json` pin the model variant and its SHA-256 so the index can be rebuilt.
- **Numbers are copied from the committed `results.json`/`run.trec` and the helper output, never hand-edited.**
- **Helper:**
  `python tools/seeky-bench/scripts/unjudged_rate.py --run <run.trec> --qrels bench/qrels/sdc/sdc-v1/qrels.dev.documents.jsonl --queries bench/qrels/sdc/sdc-v1/queries.dev.jsonl --k 20`
  (document level; prints the overall rate and the per-slice JSON).
- **Environment:** Windows 11 Pro 10.0.26200, Intel Core Ultra 7 265KF, `seeky-bench` 0.1.0, ONNX Runtime 1.22.0 CPU provider; `environment.json` records `tier: T2`, `quiet_window.verified: false` — expected for `eval`, which is a correctness run, not a latency sample.

## 6. Proposed records (for the orchestrator)

- **Plan §15.3, WP-1.7:** keep **In progress**; the quality half now exists for the two executable systems (this file), and the remaining items are the blocked variants (§4.2), the `sdc` mtime fix, and the deeper judgment pool. Remove "run the B0 quality evaluations" once the orchestrator accepts this report; leave dense-only/filename-only/Gety explicitly blocked on WP-4.3.
- **`CHANGELOG.md`:** "B0 quality baseline recorded on `sdc-v1` dev: PoC (hybrid) and BM25-only are a statistical tie on weighted nDCG@10 (0.2432 vs 0.2264, 95 % CI of the difference [−2.1, +5.3] points); 82–89 % of top-20 results are unjudged; SDC date filters match nothing because generated files carry generation mtime."
- **Decision log (three entries):**
  1. B0 quality half recorded; no default or budget change; PoC vs BM25-only is a tie, and the PoC loses `exact_identifier`/`known_item`/`needle_in_haystack` by more than Q2's 2.0 points.
  2. Dense-only, filename-only and Gety 0.2/0.8 are deferred to WP-4.3 (`Engine::search_ranked`, SPEC-0010-R58) rather than hand-wired; the reason includes the shared `config_hash` provenance collision until the v2 snapshot exists.
  3. SDC declares `modified_at` but does not materialise it on the filesystem, so date-filtered queries are structurally unanswerable; the fix belongs to the generator and requires a reindex, not a judgment change.
- **Audit:** no existing row is closed by this change. Finding 3 is a candidate new row for `docs/validation/poc-conformance-audit.md` (date-filter/metadata truth) if the orchestrator wants it tracked there rather than only in the decision log.
- **Spec status:** no requirement changes state. R21 (dev-only run, no test exposure) and R25 are already `Implemented (WP-1.2/WP-1.6)`; this report only supplies evidence.
