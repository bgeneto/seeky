# 2026-11-30 — SDC mtime fix: the date-filter category becomes answerable (`sdc-v1` dev)

| Field | Value |
|---|---|
| Work package / spec | WP-1.7 / SPEC-0004 (corpus metadata truth), SPEC-0003 (R21, R25) |
| Hypothesis | If every rendered SDC file carries its declared `metadata.modified_at`, the 42 `mixed_semantic_metadata` queries stop returning zero documents and the pipeline can be measured on date-windowed retrieval |
| Gate(s) | Informs Q1/Q2/Q3; **no gate is claimed** (dev split, sparse judgments, 62 % extraction coverage). No default, budget or ranking change |
| Decision | The fix works: the date-filtered category goes from 0.0000 to 0.4243 (BM25-only) / 0.4177 (PoC). 18 of 42 queries still return nothing, exclusively because the matching documents are in formats the extractor does not index (WP-3.4), not because of the dates. Corpus `corpus_hash` is unchanged |
| Commit evaluated | `4a020a6a6f807944942aaf87d50e4969fbce18f1` (clean; `commit.dirty = false` in both `results.json`) |
| Config hash | lexical `120db767ef47db28520120e54570998069edf937a4c7bdf3b6c1e2d523d5d43f`; dense `ff833d6a32776079c1193b252eb3dbaa6c1e5e9e396d5e04dced6ccc6ac1b3a6` (identical to B0) |
| Corpus hash | `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4` — **identical before and after** (only file mtimes changed) |
| Hardware tier | `not measured` / `T2` — `eval` is a correctness run; the metrics are deterministic (§2.6) |

## 1. Setup

### 1.1 The defect this closes

`docs/benchmarks/results/2026-11-30-baseline-b0/quality-dev.md` §3 item 3 found that
all 42 `mixed_semantic_metadata` queries returned zero documents for both systems,
although 1–12 documents matched every query against the declared
`metadata.modified_at` in `corpus.jsonl`. The cause was in the generator, not the
engine: `tools/sdc-generator` wrote the declared date into the sidecar but never
stamped it on the rendered file, so the indexer filled `files.modified_ns` from the
filesystem mtime — the generation time of the whole tree (12 seconds in 2026), which
matches no query window.

The fix (`4a020a6`, decision log D-0095) calls `os.utime(path, (t, t))` with the
declared instant after each file is written, converted to integer epoch nanoseconds
from the seed (never a clock), so a rebuild is repeatable. Tests:
`tools/sdc-generator/tests/test_mtime.py` (every rendered file carries the declared
date; byte copies carry their own date; a rebuild in place preserves it; a regression
test that the mtime is not the generation clock).

Because `bytes` and `corpus_hash` are unaffected, this is not a corpus change and
needs no ADR. `file_key`/`modified_ns` and the document identity do change, so any
index built from the old tree must be rebuilt — which is what this report does.

### 1.2 Corpus, splits and judgments

- **Corpus:** `sdc-s`, regenerated in the worker worktree
  (`bench/corpora/sdc/sdc-s`, git-ignored, outside the diff) from the same profile
  and seed (`sdc-s-v1`). The generator printed
  `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4`, byte-identical
  to the hash `sdc-v1` was retargeted to. `verify` re-prints the same hash. 10,000
  files, 0 mtime mismatches, dates spread 2018–2025 (1,252 / 1,198 / 1,291 / 1,353 /
  1,241 / 1,233 / 1,308 / 1,124 per year).
- **Split:** `dev` only. No `test` query, qrels, exposure ledger or confirmation was
  read; the judgment set still records `test_exposure: "unexposed"`.
- **Judgment set:** `sdc-v1`, `state: frozen`, `judgment_set_hash`
  `64ae5c256bcfb688a0e39e4e1ddd7ef983967f9cf46421f3a76435a5497a0c9b`, dataset
  fingerprint `a248e7c541cf704b27df2b6a1a91d6cf508fa5cb7767f10ea2f2ced1228b2660` —
  unchanged from B0.
- **Queries:** 322 of 360 `dev` queries (the 38 `code_search` queries need
  `--code-enabled`, ADR-0024). Identical query set to B0.
- **Indexes rebuilt** from the regenerated tree into two new external data
  directories: 5,589 documents / 5,829 chunks each, the same counts as B0, now with
  `files.modified_ns` between `2018-01-01T13:28:27Z` and `2025-12-31T04:18:59Z`
  (1,329 indexed rows in the 2018–2019 window that previously matched nothing).
- **Systems:** `120db767` BM25-only (`b0-poc-lexical.json`) and `ff833d6a` PoC hybrid
  (`b0-poc-cpu.json`, embedder `bekko-a8m/c721113d`, variant
  `text-published_mixed`, ONNX Runtime 1.22.0 CPU provider). Same binaries, configs
  and as-built ranking as B0: filename + lexical (+ dense) fused by RRF `k = 60`,
  equal weights, document layer/dedupe/rerank/diversity off, candidate depth 100.
  **No ranking code changed in this work.**

### 1.3 Exact commands

```powershell
# regenerate the corpus (worktree, git-ignored output)
$env:PYTHONPATH = "tools/sdc-generator"
python -m sdc_generator build --profile bench\corpora\sdc\profiles\sdc-s.json `
  --seed sdc-s-v1 --sources bench\corpora\sdc\sources `
  --cache bench\corpora\sdc\.cache --output bench\corpora\sdc\sdc-s   # prints the hash

$bench = "$env:LOCALAPPDATA\seeky-dev\wp17\bin\seeky-bench.exe"
# the prebuilt binary bakes CARGO_MANIFEST_DIR; point the root at this clean
# worktree so commit/dirty describe the evaluated source
$env:SEEKY_BENCH_ROOT = "<repo>"

# rebuild both indexes from the regenerated tree
& $bench index --corpus sdc-s --config tools\seeky-bench\configs\b0-poc-lexical.json `
  --data-dir "$env:LOCALAPPDATA\seeky-dev\wp17m\sdc-s-lexical" `
  --output "$env:LOCALAPPDATA\seeky-dev\wp17m\index-lexical"

$env:SEEKY_MODEL_DIR = "$env:LOCALAPPDATA\seeky-dev\wp17\manifests\bekko-a8m"
$env:SEEKY_ORT_LIB   = "$env:LOCALAPPDATA\seeky-dev\wp17\venv\Lib\site-packages\onnxruntime\capi\onnxruntime.dll"
& $bench index --corpus sdc-s --config tools\seeky-bench\configs\b0-poc-cpu.json `
  --data-dir "$env:LOCALAPPDATA\seeky-dev\wp17m\sdc-s-cpu" `
  --output "$env:LOCALAPPDATA\seeky-dev\wp17m\index-cpu"

& $bench eval --corpus sdc-s --split dev `
  --config tools\seeky-bench\configs\b0-poc-lexical.json `
  --data-dir "$env:LOCALAPPDATA\seeky-dev\wp17m\sdc-s-lexical" `
  --output "$env:LOCALAPPDATA\seeky-dev\wp17m\quality\lexical-dev" `
  --judgment-set sdc-v1 --work-package WP-1.7 --spec SPEC-0003 --require-clean

& $bench eval --corpus sdc-s --split dev `
  --config tools\seeky-bench\configs\b0-poc-cpu.json `
  --data-dir "$env:LOCALAPPDATA\seeky-dev\wp17m\sdc-s-cpu" `
  --output "$env:LOCALAPPDATA\seeky-dev\wp17m\quality\cpu-dev" `
  --judgment-set sdc-v1 --work-package WP-1.7 --spec SPEC-0003 --require-clean

& $bench compare --baseline ...\lexical-dev\results.json --candidate ...\cpu-dev\results.json `
  --output "$env:LOCALAPPDATA\seeky-dev\wp17m\quality\compare-poc-vs-bm25" --seed seeky-eval-v1

python tools/seeky-bench/scripts/unjudged_rate.py --run ...\lexical-dev\run.trec `
  --qrels bench\qrels\sdc\sdc-v1\qrels.dev.documents.jsonl `
  --queries bench\qrels\sdc\sdc-v1\queries.dev.jsonl --k 20 `
  --output ...\lexical-dev\unjudged-rate.json
```

### 1.4 How "before" is measured — two controls, not a guess

The committed B0 runs were taken from an index whose roots were the main checkout,
which no longer holds an `sdc-s` tree, so a straight re-run of the old index is not
possible in place. Two controls fix that (both external, none committed):

1. **B0 index replay.** The B0 data directories were copied, the stored absolute
   paths rebased from `<main checkout>` to this worktree (paths are part of the
   index; nothing else touched), and re-evaluated with the current binary:
   BM25-only reproduces B0 **exactly** — weighted nDCG@10 `0.226442` vs the
   committed `0.226448` (both round to 0.2264), all eight per-category nDCG@10
   values identical to `quality-dev.md`, and 26,510 result rows. The PoC replay gives `0.242863` vs the
   committed `0.2432` (only `exploratory` moves, 0.5641 vs 0.5675) — a 0.0004
   difference, attributed to the earlier index build's residual state; both are
   quoted where they differ.
2. **Date-only control on the new index.** The rebuilt index was copied and
   `files.modified_ns` was set to a single 2026 generation instant (what the old
   tree carried) while keeping the new document identities. Every non-dated
   category is byte-for-byte the metrics of the new run; only
   `mixed_semantic_metadata` falls back to 0.0000. That isolates the date fix from
   everything else.

## 2. Results

### 2.1 The date-filtered category: before → after

`mixed_semantic_metadata`, 42 queries, document level. "Before" is the B0 index
(§1.4 control 1); "isolated" is the same rebuilt index with generation-time mtimes
(§1.4 control 2) — both give the same answer for this category.

| Metric | BM25-only before | BM25-only after | PoC before | PoC after |
|---|---:|---:|---:|---:|
| nDCG@10 | 0.0000 | **0.4243** | 0.0000 | **0.4177** |
| Recall@100 | 0.0000 | **0.5714** | 0.0000 | **0.5714** |
| MRR@10 | 0.0000 | 0.3718 | 0.0000 | 0.3567 |
| Success@1 | 0.0000 | 0.2381 | 0.0000 | 0.2143 |
| Zero-hit queries | 42 / 42 | **18 / 42** | 42 / 42 | **18 / 42** |

The 18 remaining zero-hit queries are **not** a date problem: applying their
`extensions` + `folder_prefix` + `modified_after/before` filters to `corpus.jsonl`
returns 4–12 matching documents each, and every match is in a format the as-built
extractor does not index — odt (3 queries), eml (4), epub (4), rtf (4), pdf
including scanned pdf (3). That is the WP-3.4 extraction gap, unchanged by this fix.
The other 24 queries now return results.

Whole-corpus zero-hit queries fall from 43 to 19 (BM25-only; the extra one is the
`exploratory` query that was already empty) and from 42 to 18 (PoC).

### 2.2 Overall quality

| System | Weighted nDCG@10 B0 | Weighted nDCG@10 after | Δ (points) | pt (after) | en (after) | cross-lingual (after) | other (after) |
|---|---:|---:|---:|---:|---:|---:|---:|
| BM25-only (`120db767`) | 0.2264 | **0.2527** | +2.63 | 0.2230 | 0.3202 | 0.0118 | 0.4054 |
| PoC hybrid (`ff833d6a`) | 0.2432 | **0.2939** | +5.07 | 0.3124 | 0.3503 | 0.0245 | 0.3883 |

Macro view and secondary metrics:

| System | nDCG@10 macro | non-Latin nDCG@10 | Recall@100 | MRR@10 | Success@1 | duplicate_rate@10 | collapsible_duplicate_rate@10 | family_recall@10 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| BM25-only | 0.2674 | 0.2519 | 0.4272 | 0.2883 | 0.1988 | 0.0843 | 0.0374 | 0.3069 |
| PoC hybrid | 0.3111 | 0.3912 | 0.4519 | 0.3254 | 0.2578 | 0.0710 | 0.0474 | 0.2717 |

### 2.3 Per category, and why non-dated categories moved at all

| Category | n | BM25-only B0 | BM25-only after | Δ | PoC B0 | PoC after | Δ |
|---|---:|---:|---:|---:|---:|---:|---:|
| conceptual | 37 | 0.1304 | 0.1737 | +4.33 | 0.3477 | 0.3616 | +1.39 |
| exploratory | 35 | 0.2641 | 0.3320 | +6.79 | 0.5675 | 0.5990 | +3.15 |
| cross_language | 34 | 0.0000 | 0.0118 | +1.18 | 0.0249 | 0.0245 | −0.04 |
| exact_identifier | 40 | 0.6235 | 0.3442 | **−27.93** | 0.3740 | 0.3015 | −7.25 |
| known_item | 44 | 0.3601 | 0.2393 | **−12.08** | 0.2630 | 0.2221 | −4.09 |
| needle_in_haystack | 50 | 0.5023 | 0.4783 | −2.40 | 0.4501 | 0.4454 | −0.47 |
| filename_partial | 40 | 0.0439 | 0.0403 | −0.36 | 0.0869 | 0.0836 | −0.33 |
| **mixed_semantic_metadata** | 42 | 0.0000 | **0.4243** | **+42.43** | 0.0000 | **0.4177** | **+41.77** |

Recall@100 is unchanged on every non-dated category (e.g. `exact_identifier`
0.7250 → 0.7250, `known_item` 0.7045 → 0.7045), so the candidate sets did not move;
only the order among equal-scoring documents did. The cause is document identity,
not ranking:

- `files.doc_id` is `hash_key(path)` over the **absolute** path
  (`crates/seeky-store/src/writer.rs:709`), and equal fused scores are broken by
  `doc_id` ascending (`crates/seeky-search/src/outcome.rs:340-348`). Indexing the
  same bytes from a different checkout directory therefore changes the tie order.
  This run indexed from the worker worktree instead of the main checkout, which is
  exactly that situation, and the control in §1.4 (2) shows the mtime values
  themselves move nothing outside the date filters.
- This is why the overall Δ is a mixture: on the new document identities the date
  fix alone is **+5.94 points** (BM25-only: 0.1933 → 0.2527) and **+5.81 points**
  (PoC: 0.2358 → 0.2939), while the identity/tie-order churn between the B0 index
  and the rebuilt one accounts for −3.3 and −0.7 points respectively. Neither
  component is a ranking change; the second is environmental and would shift on any
  machine, checkout path or reindex.

`exact_identifier` and `known_item` are the tie-heavy categories (same document
recalled, many documents with equal scores), so they absorb most of that churn in
both directions. The B0 caveat stands: on this split they are not stable to a
hundredth of a point.

### 2.4 Paired comparison (10,000-resample paired randomization, seed `seeky-eval-v1`, 322 paired queries)

Candidate = PoC hybrid; baseline = BM25-only. Positive Δ favours the PoC; all values
from the committed `quality-mtime-compare-poc-vs-bm25/results.json`.

| Metric | Δ (points) | 95 % CI (points) | p | B0 Δ (points) |
|---|---:|---|---:|---:|
| weighted nDCG@10 (primary) | **+4.12** | [+1.25, +6.99] | 0.0051 | +1.67 |
| nDCG@10 (macro) | **+4.37** | [+1.41, +7.35] | 0.0043 | +1.35 |
| MRR@10 | **+3.71** | [+0.38, +7.02] | 0.0280 | +1.21 |
| Recall@100 | **+2.48** | [+1.56, +3.55] | < 0.0001 | +2.68 |
| Success@1 | **+5.90** | [+1.55, +10.25] | 0.0092 | +5.28 |
| duplicate_rate@10 | **−1.34** (better) | [−2.20, −0.47] | 0.0044 | −1.96 |
| collapsible_duplicate_rate@10 | **+0.99** (worse) | [+0.34, +1.68] | 0.0061 | +1.80 |
| family_recall@10 | **−3.53** (worse) | [−7.07, −0.17] | 0.0382 | −4.61 |

Where B0 recorded a primary tie (+1.67 points, p = 0.379), the rebuilt evaluation
separates the two systems at +4.12 points. That difference is not evidence of a
better dense pipeline: it is produced by the date-filtered category, where both
systems were previously returning nothing and the PoC's ordering now happens to be
slightly worse than BM25-only's (+41.77 vs +42.43). The direction of the primary
change is therefore dominated by a category that just became measurable, and by
tie-order churn elsewhere; **no gate is claimed and no default is selected.**

### 2.5 Judgment sparsity — unjudged top-20 rate

Same method as B0 (`tools/seeky-bench/scripts/unjudged_rate.py`, document level,
k = 20, missing row = unjudged, explicit grade 0 is judged). Raw output:
`quality-mtime-unjudged-{lexical,cpu}.json`.

| System | top-20 rows | unjudged | **unjudged rate** | queries without results | B0 unjudged rate |
|---|---:|---:|---:|---:|---:|
| BM25-only | 5,658 | 4,987 | **88.14 %** | 19 | 89.36 % |
| PoC hybrid | 5,751 | 4,676 | **81.31 %** | 18 | 81.91 % |

Per category for the newly measurable slice: `mixed_semantic_metadata` 89 of 151
rows unjudged (58.94 %) for **both** systems, against 62 judged-relevant rows — the
only category where most top-20 results are judged. The 18 empty queries add no
rows, so the rate is not diluted by them. Per language slice (BM25-only / PoC):
pt 87.26 / 75.24 %, en 83.81 / 76.64 %, cross_lingual 99.41 / 96.32 %, other 94.03
/ 94.05 %, non-Latin 94.09 / 92.92 %.

The B0 conclusion is unchanged: four of five top-20 results per system are unjudged,
so nDCG@10 and Recall@100 on this split are a defensible *lower bound*, not a
measurement of quality.

### 2.6 Determinism

Each system was evaluated twice from the same index; the second pass ran after the
result files had been copied into the repository (so the worktree was dirty and
`--require-clean` was omitted). Both pairs of `run.trec` are byte-identical:

| System | `run.trec` SHA-256 (both passes) |
|---|---|
| BM25-only | `6692b378d05b80b7c68a57d19ecc84319392b337f8c06a00e9ee34cb8a915804` |
| PoC hybrid | `6b411111324ed697830c6f18c22ce43dbe5342f022a4fc99b0fdbcfc5bfc1d79` |

## 3. Analysis

1. **The defect is closed and the category is now answerable.** 24 of 42 date-window
   queries return documents; nDCG@10 0.0000 → 0.4243 (BM25-only) and 0.4177 (PoC),
   Recall@100 0.0000 → 0.5714 for both. Since the two systems were returning nothing
   before, no previous `mixed_semantic_metadata` number was a ranking result; the old
   zeros must be read as "unmeasurable", and the new values are the first measurement.
2. **The remaining 18 are an extraction gap, not a metadata gap.** Each of them has
   4–12 declared matches and all of them are odt/rtf/eml/epub/pdf, which the current
   `supported_ext` set does not index (WP-3.4). This is a clean, checkable statement:
   the date predicate is no longer the limiting factor anywhere in the category.
3. **The corpus hash is unchanged, so `sdc-v1` qrels and the test split stay valid.**
   Only mtimes changed; documents, passages, sidecars and `corpus_hash` are
   byte-identical. An index must be rebuilt because `modified_ns`, `file_key` and
   `doc_id` change — not because the corpus did.
4. **Document identity is not stable across checkout paths.** `doc_id` hashes the
   absolute path, and it is the final tie-break for equal scores, so indexing the
   same corpus from two directories changes `exact_identifier`/`known_item` nDCG@10
   by up to 28 points while leaving Recall@100 identical. This is a pre-existing
   property of the store, not of this fix, but it means **every B0 comparison that
   spans a directory change has a tie-order confound**, and the first three B0
   questions (Q1/Q2) should not be decided on point deltas of tie-heavy categories
   until identity is path-independent or slice-level CIs exist (quality-dev.md §4.3
   item 6).
5. **The paired comparison now separates the systems, but not for the reason the
   gate cares about.** +4.12 points with CI [+1.25, +6.99]. The movement comes from a
   category that only just became measurable plus tie churn; the qualitative B0
   reading (conceptual/exploratory up, exact_identifier/known_item down) is unchanged
   and still points to WP-4.2/WP-4.7 per-class weighting as the real fix.
6. **No passage metrics.** `artifacts.passage_run` is still `null` for the reason B0
   documented (rendered formats do not hold the canonical text), so passage nDCG/MRR/
   Recall remain unmeasured for this corpus/extractor pair.
7. **Coverage still bounds everything.** 5,589 of 10,000 documents are indexed
   (62 %), unchanged; 38 % of the corpus can never be recalled by either system.

## 4. Decision and follow-ups

### 4.1 Decision

- **The mtime fix is accepted as the correction of a corpus-metadata defect** (D-0095).
  It changes no engine, ranking, budget or default, and no corpus content.
- **`mixed_semantic_metadata` is now measurable on `sdc-v1` dev** and must be reported
  with its 18-query extraction caveat rather than as a zero.
- **No gate is claimed.** These are dev-split numbers on a sparse pool; they replace
  the "unmeasurable" reading of this category, not the B0 conclusions about Q1/Q2/Q3.

### 4.2 Follow-ups (owner suggestions; none is in this PR)

1. **WP-3.4 / PDFium:** index odt, rtf, eml, epub, pdf; that alone would make the
   remaining 18 date-window queries answerable, then re-run this evaluation.
2. **Store identity:** make `doc_id` independent of the absolute checkout path (or
   stop using it as the final tie-break). Until then, tie-heavy category numbers are
   not comparable across machines, worktrees or index rebuilds — this report's own
   decomposition quantifies the size of that effect.
3. **Judgment pool:** deepen `sdc-v1` dev to depth 20 over both systems; the new
   category is the one place where the pool is already dense (58.9 % unjudged).
4. **Harness:** slice-level paired statistics so Q2 can be checked with CIs.
5. **Corpus:** any existing `sdc-s`/`sdc-m` index is stale after this generator
   change; rebuild, do not reuse.

## 5. Reproduction

- **Artifacts (committed, new files only — B0's `quality-*.md`/JSON are untouched):**
  - [`quality-mtime-lexical-dev/`](quality-mtime-lexical-dev/results.json) —
    `results.json`, `summary.md`, `config.snapshot.json`, `environment.json`,
    `checksums.sha256`, `run.trec` (26,702 rows).
  - [`quality-mtime-cpu-dev/`](quality-mtime-cpu-dev/results.json) — the same set
    (26,451 rows).
  - [`quality-mtime-compare-poc-vs-bm25/`](quality-mtime-compare-poc-vs-bm25/results.json)
    — paired comparison record with the CIs above.
  - [`quality-mtime-unjudged-lexical.json`](quality-mtime-unjudged-lexical.json),
    [`quality-mtime-unjudged-cpu.json`](quality-mtime-unjudged-cpu.json) — raw
    unjudged-rate reports.
  - Every `checksums.sha256` was re-verified after copying into the repository.
- **Not committed:** the two data directories, the two control indexes, the model
  manifest, the ONNX Runtime DLL and the regenerated `sdc-s` tree stay outside the
  repository; `config.snapshot.json` and `results.json` pin the model variant, its
  SHA-256, the corpus hash and the query-set hash so the indexes can be rebuilt.
- **Numbers are copied from the committed `results.json`/`run.trec` and the helper
  output, never hand-edited.**
- **Environment:** Windows 11 Pro 10.0.26200, Intel Core Ultra 7 265KF,
  `seeky-bench` 0.1.0, ONNX Runtime 1.22.0 CPU provider; `environment.json` records
  `tier: T2`, `quiet_window.verified: false` (expected for `eval`).

## 6. Proposed records (for the orchestrator)

- **Plan §15.3, WP-1.7:** keep **In progress**. The `sdc` mtime follow-up
  (quality-dev.md §4.3 item 2) is done and proven here; the remaining items stay the
  blocked variants (WP-4.3), the deeper judgment pool and WP-3.4 coverage.
- **Decision log:** extend D-0095 with the measured outcome — the generator now
  stamps the declared date, the corpus hash is unchanged, the category moves
  0.0000 → 0.4243 / 0.4177 with 24 of 42 queries answered, and a reindex is required.
  Add a new entry for the finding that `doc_id` hashes the absolute path and is the
  final tie-break, so tie-heavy category metrics are not stable across checkouts.
- **`CHANGELOG.md`:** "SDC generator stamps each rendered file's mtime with its
  declared `metadata.modified_at`; `mixed_semantic_metadata` on `sdc-v1` dev becomes
  answerable (nDCG@10 0.0000 → 0.4243 BM25-only, 0.4177 PoC, 24 of 42 queries) at an
  unchanged corpus hash. Existing SDC indexes must be rebuilt."
- **Audit:** this closes the finding that the suggested audit row in quality-dev.md
  §6 would track (date-filter/metadata truth), if the orchestrator added it.
- **Spec status:** SPEC-0004-R4 gains no new requirement; the behavior is covered by
  `tools/sdc-generator/tests/test_mtime.py`. No spec index change is needed.
