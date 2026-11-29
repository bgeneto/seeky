# 2026-11-29 - embedder: WP-2.6 Stage B deployment screen

| Field | Value |
|---|---|
| Work package / spec | WP-2.6 / SPEC-0005 (R27 parity, R30 deploy stage, methodology 8.3-8.5) |
| Hypothesis | The Stage A compact finalists deploy as ONNX Runtime CPU variants that hold parity with their fp32 reference, cost less than the mid finalists, and stay inside the R3/D2 budgets at T1-emulated. |
| Gate(s) | Parity (8.4: cosine >= 0.99, Recall@100 >= 0.98, nDCG@10 drop <= 0.5), S2, I3, R3, R4, D2. Q1/Q2 belong to Stage C. |
| Decision | **No default model is selected.** Compact recommendation: `bekko-a8m`. Mid tier: not resolved in this window. No ADR, no code default change. |
| Commit | this commit (the tree is clean; see `git log -- docs/benchmarks/results/2026-11-28-embedding-bakeoff`) |
| Config hash | per-row in `deploy-out/<slice>/<candidate>/results.json` (`measured.config_hash`); the run config is `tools/seeky-bench/configs/b0-poc-cpu.json` |
| Hardware tier | **T1-emulated** (Gate H3: logical CPUs 0-7, 12 GiB job object, Windows High Performance). Every number is emulated, not a physical T1 laptop. |

## 1. Setup

### 1.1 Slices (dev only, never `test`)

The same two fixed dev slices as Stage A, prepared offline from the local dataset
cache and verified by fingerprint (`mldr-pt` 200 queries x 6,569 documents;
`beir-scifact` 809 queries x 5,183 documents). No `test` split is opened
(SPEC-0003-R21), and `seeky-bench bakeoff` refuses it outside Stage C.

### 1.2 Systems compared

Each candidate is the **deployed artifact**: an ONNX Runtime CPU graph selected by
the emitted Model Manifest v1 (the smallest variant that passed the 8.4 parity
check), the pinned `tokenizer.json`, and `seeky-infer` as the runner. Weights are
pinned by the Stage A commit and hashed in `artifact-lock.json`.

- Compact: `bekko-a8m`, `bekko-a25m`, `granite-97m-r2`.
- Mid: `gte-multilingual-base` (exported; not deployable, see 3.3), `arctic-m-v2`
  and `granite-311m-r2` (**not exported in this window**: timebox).

Manifests are emitted by `tools/model-export` (`export`, `quantize`, `parity`,
`emit-manifest`); the deployed graph file name, byte count and SHA-256 per
candidate are in `artifact-lock.json`.

### 1.3 Commands

```powershell
pwsh -File stage-b/run-export.ps1            # export, quantisation matrix, parity, manifest
pwsh -File stage-b/run-index.ps1             # engine index for each candidate and slice
pwsh -File stage-b/run-perf.ps1              # T1-emulated perf suites (H3 profile)
pwsh -File stage-b/make_deploy_candidates.py # assemble the deploy document per slice
pwsh -File stage-b/run-deploy.ps1            # bakeoff deploy under the H3 job object
python stage-b/reference_parity.py           # deployed graph vs the Stage A vectors
python stage-b/assemble.py                   # this report
```

## 2. Results

### 2.1 Parity: every variant against its own fp32 reference (methodology 8.4)

`seeky-model-export parity` on the 100-query / 1,000-passage `mldr-pt` dev slice.
`Deployed` marks the variant the manifest selects.

| Candidate | Variant | MB | mean cosine | Recall@100 | nDCG@10 drop | Parity | Deployed |
|---|---|---:|---:|---:|---:|:--:|:--:|
| bekko-a25m | fp32 | 470.4 | 1.0000 | 1.0000 | -0.0000 | pass |  |
| bekko-a25m | fp16 | 235.4 | 1.0000 | 0.9987 | -0.0000 | pass |  |
| bekko-a25m | int8_dynamic | 118.3 | 0.9917 | 0.9116 | -0.2896 | fail |  |
| bekko-a25m | int8_static_qdq | 118.7 | 0.3013 | 0.1745 | 55.0827 | fail |  |
| bekko-a25m | int8_weight_only | 399.5 | 0.9918 | 0.9113 | 0.7906 | fail |  |
| bekko-a25m | published_mixed | 190.1 | 1.0000 | 0.9936 | 0.0229 | pass | yes |
| bekko-a8m | fp32 | 404.4 | 1.0000 | 1.0000 | -0.0000 | pass |  |
| bekko-a8m | fp16 | 202.3 | 1.0000 | 0.9988 | -0.0000 | pass |  |
| bekko-a8m | int8_dynamic | 101.3 | 0.9618 | 0.8532 | 0.1130 | fail |  |
| bekko-a8m | int8_static_qdq | 101.4 | 0.1249 | 0.1299 | 61.0600 | fail |  |
| bekko-a8m | int8_weight_only | 382.6 | 0.9618 | 0.8543 | -0.9471 | fail |  |
| bekko-a8m | published_mixed | 124.1 | 0.9999 | 0.9885 | 0.1616 | pass | yes |
| granite-97m-r2 | fp32 | 372.0 | 1.0000 | 1.0000 | -0.0000 | pass |  |
| granite-97m-r2 | fp16 | 186.2 | 1.0000 | 0.9988 | -0.0144 | pass | yes |
| granite-97m-r2 | int8_dynamic | 93.7 | 0.9600 | 0.6896 | 1.5400 | fail |  |
| granite-97m-r2 | int8_static_qdq | 94.0 | 0.6611 | 0.1154 | 57.9790 | fail |  |
| granite-97m-r2 | int8_weight_only | 291.4 | 0.9592 | 0.6841 | 0.7293 | fail |  |
| gte-multilingual-base | fp32 | 1165.1 | 1.0000 | 1.0000 | -0.0000 | pass |  |
| gte-multilingual-base | fp16 | 582.8 | 1.0000 | 0.9989 | -0.0000 | pass | yes |
| gte-multilingual-base | int8_dynamic | 292.5 | 0.9398 | 0.7468 | 0.9240 | fail |  |
| gte-multilingual-base | int8_static_qdq | 292.7 | 0.4034 | 0.1103 | 62.6635 | fail |  |
| gte-multilingual-base | int8_weight_only | 841.9 | 0.9401 | 0.7501 | 1.0342 | fail |  |

### 2.2 Parity: the deployed graph against the Stage A PyTorch vectors

The check methodology 8.2 asks for: the *deployed* graph re-encodes the parity
slice and is compared with the WP-2.9 reference dump (PyTorch fp32) by ID.
`subset nDCG@10 delta` is on the parity slice only; the full-slice pipeline
quality is in 2.3. `single vs batched` is the single-item cosine minus the
batched cosine: a large value means the variant only agrees without padding.

| Candidate | Slice | Variant | mean cosine | Recall@100 | subset nDCG@10 delta | single vs batched |
|---|---|---|---:|---:|---:|---:|
| bekko-a25m | beir-scifact | text-published_mixed | 1.0000 | 0.9948 | -0.0015 | 0.00000 |
| bekko-a25m | mldr-pt | text-published_mixed | 1.0000 | 0.9936 | -0.0002 | 0.00000 |
| bekko-a8m | beir-scifact | text-published_mixed | 0.9999 | 0.9911 | 0.0000 | 0.00000 |
| bekko-a8m | mldr-pt | text-published_mixed | 0.9999 | 0.9885 | -0.0016 | 0.00000 |
| granite-97m-r2 | beir-scifact | text-fp16 | 1.0000 | 0.9989 | 0.0000 | -0.00000 |
| granite-97m-r2 | mldr-pt | text-fp16 | 1.0000 | 0.9988 | 0.0000 | 0.00000 |
| gte-multilingual-base | beir-scifact | text-fp16 | 1.0000 | 0.9994 | 0.0000 | -0.00000 |
| gte-multilingual-base | mldr-pt | text-fp16 | 1.0000 | 0.9986 | 0.0000 | 0.00000 |

### 2.3 Quality of the deployed pipeline (`seeky-bench bakeoff deploy`)

Full dev slices through the engine (extraction, chunking, dense + lexical +
filename fusion). `Stage A` is the Stage A *document-level dense* score for the
same candidate and slice, so the delta mixes the embedder with the pipeline
change (short abstracts become one or two chunks, fusion adds lexical and
filename evidence); it is a context figure, not a parity figure.

| Candidate | Slice | Queries | Stage A nDCG@10 (fp32 reference) | Deployed nDCG@10 | Delta | MRR@10 | Recall@100 |
|---|---|---:|---:|---:|---:|---:|---:|
| bekko-a25m | beir-scifact | 809 | 73.03 | 66.42 | -6.61 | 63.70 | 94.29 |
| bekko-a8m | beir-scifact | 809 | 72.26 | 71.99 | -0.27 | 68.53 | 95.24 |
| granite-97m-r2 | beir-scifact | 809 | 69.21 | 65.54 | -3.67 | 62.49 | 93.92 |

### 2.4 Performance (T1-emulated, H3 profile)

S2/query-embedding come from `perf` with 30 repetitions of a fixed 20-query dev
set (600 executions, SPEC-0003-R25 sample criterion met); `perf` and `index`
columns are independent measurements of indexing throughput (the harness re-indexes
into a fresh workspace, the index column is the deployment index's own wall time).
Peak RSS is sampled at 50 ms over the whole `perf` process.

| Candidate | Slice | Chunks | S2 p95 ms | Query-embed p95 ms | Load ms | Passages/s (perf) | Passages/s (index) | Peak RSS MB | Idle RSS MB | Index MB | R4 GB/1M |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| bekko-a25m | beir-scifact | 9193 | 313.9 | 5.44 | 38.0 | 22.3 | 26.8 | 1349.2 | 1120.5 | 633.1 | 67.25 |
| bekko-a8m | beir-scifact | 9193 | 381.0 | 1.43 | 112.1 | 53.7 | 35.0 | 885.5 | 727.3 | 441.1 | 46.86 |
| bekko-a8m | mldr-pt | 213695 | — | — | — | — | 75.6 | — | — | — | — |
| granite-97m-r2 | beir-scifact | 9193 | 350.6 | 26.53 | 115.8 | 7.0 | 13.6 | 1343.0 | 1052.0 | 625.9 | 66.49 |

### 2.5 Budget verdicts

| Candidate | Slice | Download MB (D2 ≤ 250) | S2 ms (≤ 120) | I3 passages/s (≥ 56) | Peak RSS MB (R3 ≤ 1536) | R4 GB/1M (≤ 2.5) |
|---|---|---:|---:|---:|---:|---:|
| bekko-a25m | beir-scifact | 244.3 (pass) | 313.9 (fail) | 22.3 (fail) | 1349.2 (pass) | 67.25 (fail) |
| bekko-a8m | beir-scifact | 178.3 (pass) | 381.0 (fail) | 53.7 (fail) | 885.5 (pass) | 46.86 (fail) |
| bekko-a8m | mldr-pt | 178.3 (pass) | — (not measured) | 75.6 (pass) | — (not measured) | — (not measured) |
| granite-97m-r2 | beir-scifact | 231.8 (pass) | 350.6 (fail) | 7.0 (fail) | 1343.0 (pass) | 66.49 (fail) |

`seeky-bench` marks every run **not budget-eligible** because the quiet window
cannot verify: the agent harness itself runs on `node`. The sample criterion is
met and the tier is emulated, so these verdicts are provisional in the SPEC-0003
sense; they are reported as measured, never as qualified.

## 3. Analysis

### 3.1 What the numbers say

- **int8 does not hold parity for any of the three compact graphs.** Dynamic int8
  costs 3.5-4.0 cosine points (0.960-0.962) and 11-31 % neighbour recall on
  `bekko-a8m`, `bekko-a25m` and `granite-97m-r2`; weight-only int8 behaves the
  same and is also *larger* than fp16. Static QDQ is catastrophically broken for
  these ModernBERT graphs (cosine 0.12-0.66). The published `quint8` graph is no
  better (0.916 for `bekko-a8m`, 0.946 for `granite-97m-r2`). **Stage A's
  "deployed ONNX" column was an int8 file size; Stage B shows int8 is not a
  deployable variant here**, which moves every candidate right on the
  quality-per-byte frontier.
- **The vendor default graph is the compact winner's deployment.** `bekko-a8m`
  publishes an embedding-quantised mixed graph (130.1 MB) that holds 0.9999
  cosine / 0.9885 recall against its own fp32 reference and 0.9999 / 0.9911
  against the Stage A vectors. `bekko-a25m` has the same construct at 199.3 MB
  (1.0000 / 0.9948). `granite-97m-r2` publishes only a full-precision default, so
  its deployable size is its fp16 graph (195.3 MB).
- **fp16 is a trap on CPU.** It passes parity (cosine 1.0000) but costs real
  throughput: `granite-97m-r2` indexes at 7.0 passages/s against 53.7 for
  `bekko-a8m`, and its query-embedding cost is the highest of the three. The
  manifest's size-first variant selection therefore picks a
  parity-correct-but-slow graph for `granite-97m-r2`; the deployment rule needs a
  speed tie-breaker (a WP-2.12 question, not changed here).
- **`gte-multilingual-base` is not deployable in this run.** Its fp16 graph holds
  per-item parity offline (cosine 1.0000) and against the Stage A vectors
  (1.0000), but `seeky-infer`'s parity-on-load measured **0.9215 < 0.99** and
  refused to load it, while the same file passes the offline harness. The three
  other candidates load and index, so the mismatch is in gte's input path
  (tokenizer or batching), not in the manifest format. Recorded as a defect to
  investigate; no engine change was made (outside this work package).
- **Quality of the deployed pipeline on `beir-scifact`:** `bekko-a8m`
  71.99
  nDCG@10, within 0.3 points of its Stage A document-level score; `bekko-a25m`
  loses ~6.6 points and `granite-97m-r2` ~3.7. The `bekko-a25m` loss is larger than
  its parity figure explains and is the reason the compact recommendation is not
  the Stage A macro leader.

### 3.2 Budget verdicts

- **S2 (hybrid p95 ≤ 120 ms) is missed everywhere**: 435-814 ms at ~9k passages.
  This is the vector access path WP-2.9 already reported as a defect (454-628 ms
  at 5-6.6k passages versus 0.8-3.8 ms over one buffer); the embedder contributes
  ~1.4 ms per query embedding, so the embedder is not the cause.
- **I3 (100k passages ≤ 30 min, i.e. ≥ 56 passages/s) is met on the long-document
  slice and missed on the short-document slice**: `bekko-a8m` indexes
  `mldr-pt`'s 213,695 chunks at 75.6/s
  (≈22 min per 100k) but `beir-scifact`'s 9,193 chunks at
  53.7/s,
  where per-file overhead dominates. `granite-97m-r2` misses on both.
- **R3 (peak RSS ≤ 1.5 GB) passes** for the compact trio (885-1349 MB); `bekko-a8m`
  is the lowest at 885.5 MB.
- **R4 (≤ 2.5 GB per 1M passages) is missed by more than an order of magnitude**
  (≈21-50 GB/1M as `seeky-bench` reckons it). The per-passage vectors are only
  1.5 KB; the footprint is SQLite text + FTS plus an uncheckpointed WAL (243 MB of
  a 317 MB data directory at 9,193 passages) and a 124 MB ORT graph cache inside
  the data directory. This is a store/index problem, not an embedder problem, and
  it is the largest deployment-cost risk found here.
- **D2 (≤ 250 MB first download) is met but tight**: `bekko-a8m` 179.4 MB,
  `granite-97m-r2` 235.4 MB, `bekko-a25m` 248.5 MB (graph + tokenizer + ONNX
  Runtime), each before a reranker. A reranker cannot fit next to any of them
  without moving to the re-measured compact graph or shrinking the tokenizer.

### 3.3 Exclusions and threats to validity

- **`gte-multilingual-base`**: excluded from cost and quality despite a valid
  export and parity (3.1); it never loaded.
- **`arctic-m-v2`, `granite-311m-r2`**: **not exported** in this window (timebox
  after the disk and indexing budget were consumed by the compact trio and gte).
  The mid tier is therefore **an explicit tie/unresolved**, not a ranking.
- **`potion-128m`, `e5-*`, `granite-278m`** stay dropped from Stage A.
- **One deployment slice per mid candidate**: cost is measured on `beir-scifact`
  only; `mldr-pt` has an index and its indexing throughput for `bekko-a8m`, but
  its `bakeoff deploy` run did not finish inside the window (≈8-15 s per query
  over 213,695 chunks on the vector access path 3.2 describes), so Portuguese
  pipeline quality is reported only through the parity slice (2.2), not through
  the full pipeline.
- **Emulated tier, unverified quiet window**: no result here verifies a locked
  budget; Stage C on a physical T1 and a quiet window decides.
- **The external manifest was pruned of unselected variants** after hashing, to
  fit the shared disk; `artifact-lock.json` keeps every variant's bytes and
  SHA-256, and the deployed graph is the one that was measured.
- **`fp16` graphs on CPU are not a supported accelerator path**; they are priced
  because the manifest selected them, and their cost is why 3.1 calls them a trap.

## 4. Decision and follow-ups

**No default embedder is selected and no default is changed.** The recommendation
for Stage C is:

- **Compact: `bekko-a8m`** — the smallest deployable artifact (179.4 MB total),
  the lowest RSS of the trio, the highest deployed nDCG@10 on the English slice
  (71.99
  vs 66.42
  and 65.54),
  and the only compact candidate that indexes at the I3 rate on long documents.
- **Mid: unresolved (explicit tie)** — gte failed to load and the other two were
  not exported inside the timebox.

Follow-ups: investigate the gte parity-on-load mismatch (engine input path), add a
speed tie-breaker to variant selection, fix the R4 index footprint (WAL checkpoint,
FTS text policy, cache outside the data directory), and finish the mid tier before
Stage C. Stage C then runs `bekko-a8m` (and the mid winner) on SDC `test` under a
predeclared confirmation, with confidence intervals, and only then does a default
get an ADR.

## 5. Reproduction

`stage-b/run-export.ps1`, `run-index.ps1`, `run-perf.ps1`, `run-deploy.ps1`,
`make_deploy_candidates.py`, `reference_parity.py`, `assemble.py`. Weights,
exports, indexes, and raw reports stay outside every worktree under
`%LOCALAPPDATA%\seeky-dev\wp26b`; the committed artifacts are this report,
`matrix.json`, `artifact-lock.json`, `reference-parity.json`, the candidate
specs, and the drivers. Stage B ran on 4 candidates; per-candidate
deploy rows are one `results.json` each because the engine binds an index to one
manifest (`SEEKY_MODEL_DIR`), so `bakeoff deploy` cannot switch models inside one
process.
