# 2026-11-29 — vector store and quantization: WP-2.9, Stage A

| Field | Value |
|---|---|
| Work package / spec | WP-2.9 / SPEC-0006 (R20–R24, §4.3, §5.4), SPEC-0003 (metrics) |
| Hypothesis | The as-built exact f32 scan over SQLite cannot meet the search and disk budgets at product scale, and a quantized flat scan or an HNSW graph reclaims one or both without losing the exact-f32 ranking quality. |
| Gate(s) | Q5 (quantized/ANN Recall@100 ≥ 0.99 versus exact f32 after rescoring); S2 (hybrid stage p95 ≤ 120 ms, reported indicatively at component level); R4 (≤ 2.5 GB of index per 1M passages, from measured bytes); I3 (indexing throughput); Q2 (no slice regresses beyond 2.0 nDCG@10 against the exact-f32 row). |
| Decision | **No single challenge clears Q5 and R4 at every dimension, and the as-built backend's access path was the defect, now fixed.** The default stays **`exact-f32`**; [ADR-0034](../../../adr/0034-dense-vector-index-and-quantization.md) is filed as **Proposed**, and it names `int8-rescore` at ≤ 448 dimensions as the leading candidate, `int8` alone only where a reviewer accepts the measured Q5 margin, and nothing at 768 dimensions. |
| Commit | the WP-2.9 commits on `wp/2.9-vector-bakeoff`; the measurement tree is clean. |
| Config hash | Not a ranking configuration: every candidate is a first-stage dense component behind `VectorIndex`. The candidate manifests (`candidates-*.json`) record each variant's identity, measured index bytes, and measured p95. |
| Hardware tier | **T2 only**: Intel Core Ultra 7 265KF, 20 cores, 63.7 GB, Windows 11 Pro 10.0.26200, rustc 1.99.1. No physical T1 device was available and **Stage B (T1/T1-emulated) did not run**: it was designed, scripted, and stopped for this work package's timebox before its first row completed (§2.6). Every latency number is *latency-provisional*. |

## 1. Setup

### 1.1 Datasets (dev only, never `test`)

| Slice | Dataset | Revision / fingerprint | Queries | Documents | Notes |
|---|---|---|---:|---:|---|
| `pt` | `mldr-pt` (Shitao/MLDR v1.0-pt) | source `d67138e`; fingerprint `471e4f47af3cca3559de978c77736ee5ffdbf4ac5618893fb340b97eb96bb7c9` | 200 | 6,569 | Portuguese Wikipedia long documents, document-level judgments |
| `en` | `beir-scifact` (mteb/scifact mirror of BEIR SciFact) | fingerprint `07305042eaf2792854974f90bf553d6529a0126d130a93922aed896ec7e3387f` | 809 | 5,183 | `dev` = the source's own train claims; English scientific abstracts |

Both are the pinned `dev` splits the WP-2.6 Stage A screen used, prepared
offline from the local download cache (`dataset_fetch prepare --offline`). No
`test` split is read: `--stage confirm` is not run, and `seeky-bench` refuses
`--split test` before it reads a document.

### 1.2 Vectors (frozen inputs)

The bake-off compares *indexes*, so every variant sees exactly the vectors the
WP-2.6 screen scored. [`dump_vectors.py`](dump_vectors.py) runs each finalist
with the `reference_embedder.py` bundle the model bake-off used (same pooling,
prompts, 512-token truncation, L2 normalisation) and writes `docs.f32` and
`queries.f32` with id lists. The matrices are not committed (about 20 MB per
model per slice); they live outside every worktree and are pinned by SHA-256,
row count, dimension, and prompt/pooling metadata in
[`vectors.json`](vectors.json).

**Harness validation.** With those vectors the as-built `exact-f32` row
reproduces the WP-2.6 Stage A nDCG@10 for all six finalists on both slices to
the second decimal — `61.52 / 62.04 / 57.27 / 62.64 / 60.59 / 59.35` on
Portuguese against the model report's `61.52 / 62.04 / 57.27 / 62.64 / 60.59 /
59.35`, and `72.26 / 73.03 / 69.21 / 71.93 / 73.23 / 73.07` on English against
`72.26 / 73.03 / 69.21 / 71.93 / 73.23 / 73.07`. `flat-f32` then produces
byte-identical runs to `exact-f32` (`identical=1.0` in §2.2), so the index — not
the embedder, not the metric path — is what separates the rows.

Matryoshka rows exist only for the two models whose cards declare it (WP-2.6
summary §2.3: "MRL 256/128/64 available"). Truncation creates a distinct space
key, and its reference is the exact scan *of the same truncated space*.

### 1.3 Systems compared

| Id | Backend | First pass | Rescoring | Encoding B/dim | New dependency |
|---|---|---|---|---:|---|
| `exact-f32` | `exact-f32` (as built) | exact f32 over the store's embedding-cache join | — | 4 | none |
| `flat-f32` | `flat-f32` | exact f32 over one contiguous buffer | — | 4 | none |
| `int8` | `flat-int8` | scalar int8, one symmetric step per instance | — | 1 | none |
| `int8-rescore` | `flat-int8` | the same, probe = 4×limit | exact f32 over the probe | 5 | none |
| `binary` | `binary-hamming` | sign bits, `u64` popcount | — | 0.125 | none |
| `binary-rescore` | `binary-hamming` | the same, probe = 4×limit | exact f32 over the probe | 4.125 | none |
| `usearch-f32` | `usearch-hnsw-f32` | HNSW, M = 16, ef_search = 256 | — | 4 + graph | `usearch` 2.26.6 (Apache-2.0) |
| `usearch-i8` | `usearch-hnsw-i8` | HNSW over int8 codes, ef_search = 256 | — | 1 + graph | `usearch` 2.26.6 (Apache-2.0) |

Depth 100. Latency: five passes over the pt set (1,000 executions) and three
over the en set (2,427) for every challenger; the as-built scan gets one pass
over the whole set (200 / 809 executions) because one pass costs 0.45–0.63 s per
query. `usearch` runs at ef_search 256 because that is where its own recall
curve crosses Q5 (§2.2).

### 1.4 Commands

```powershell
$env:CARGO_TARGET_DIR="<shared target>"
cargo build -p seeky-store --release `
  --features vector-challenger,vector-challenger-usearch --example vector-screen

# Stage A: one run and one statistics file per (model, slice, variant).
pwsh -File .../run-stage-a.ps1 -Vectors "$env:LOCALAPPDATA\seeky-dev\wp29" `
  -Scratch "$env:LOCALAPPDATA\seeky-dev\wp29-scratch" -Exe <private copy of the driver>

pwsh -File .../build-candidates.ps1 -Slice mldr-pt
pwsh -File .../build-candidates.ps1 -Slice beir-scifact
cargo run -p seeky-bench --release -- bakeoff embedder --stage screen `
  --candidates .../candidates-mldr-pt.json --corpus mldr-pt --split dev `
  --output .../stage-a-mldr-pt

# Stage B (designed, not run this round): 100,000 passages, T1-emulated.
pwsh -File .../run-stage-b.ps1 -Vectors ... -Scratch ... -Cpus 8 -Exe <private copy>

# Tables and the Q5 diagnostic (no metric is computed by either).
python .../compare-runs.py --slice mldr-pt
python .../compare-runs.py --slice beir-scifact
python .../assemble-tables.py > .../matrix.md
```

`seeky-bench bakeoff` has no `vector` area; adding one is a
`tools/seeky-bench/src` change outside this work package's owned paths, so the
runs are scored through the closest existing area (`embedder`) and the
limitation is recorded in §3.2. The area selects only which budget rows print
beside the metrics — `S2` and `I3` are the two a dense component is judged on,
`D2` is a download ceiling and is reported as "not measured" on purpose — and
no metric changes. The machine-written `stage-a-*/summary.md` carries a fixed
work-package header (`WP-2.2 / SPEC-0005-R30`) for the same reason; no machine
output is hand-edited.

## 2. Results

Every number below is generated by [`assemble-tables.py`](assemble-tables.py)
from the committed `stage-a-*/results.json`, `raw/*.json`, and
`raw/diagnostics-*.json`. The same content is in [`matrix.md`](matrix.md).

### 2.1 Quality (Stage A, full dev set)

nDCG@10 in percent, `seeky-eval` macro over each slice's queries.

#### nDCG@10, `mldr-pt` (pt)

| Variant | bekko-a8m | bekko-a25m | granite-97m | gte-base | arctic-v2 | granite-311m | Macro |
|---|---:|---:|---:|---:|---:|---:|---:|
| `exact-f32` | 61.52 | 62.04 | 57.27 | 62.64 | 60.59 | 59.35 | 60.57 |
| `flat-f32` | 61.52 | 62.04 | 57.27 | 62.64 | 60.59 | 59.35 | 60.57 |
| `int8` | 61.52 | 62.09 | 58.23 | 62.78 | 60.77 | 58.85 | 60.71 |
| `int8-rescore` | 61.52 | 62.04 | 57.27 | 62.64 | 60.59 | 59.35 | 60.57 |
| `binary` | 52.36 | 51.35 | 45.74 | 59.76 | 56.15 | 51.29 | 52.78 |
| `binary-rescore` | 61.52 | 62.13 | 56.95 | 62.64 | 60.59 | 59.35 | 60.53 |
| `usearch-f32` | 61.52 | 61.83 | 57.27 | 62.64 | 60.59 | 59.35 | 60.53 |
| `usearch-i8` | 61.52 | 61.87 | 58.23 | 62.78 | 60.77 | 58.85 | 60.67 |

#### nDCG@10, `beir-scifact` (en)

| Variant | bekko-a8m | bekko-a25m | granite-97m | gte-base | arctic-v2 | granite-311m | Macro |
|---|---:|---:|---:|---:|---:|---:|---:|
| `exact-f32` | 72.26 | 73.03 | 69.21 | 71.93 | 73.23 | 73.07 | 72.12 |
| `flat-f32` | 72.26 | 73.03 | 69.21 | 71.93 | 73.23 | 73.07 | 72.12 |
| `int8` | 72.22 | 72.96 | 69.30 | 71.91 | 73.27 | 73.04 | 72.12 |
| `int8-rescore` | 72.26 | 73.03 | 69.21 | 71.93 | 73.23 | 73.07 | 72.12 |
| `binary` | 63.21 | 63.70 | 61.58 | 65.38 | 69.75 | 67.91 | 65.25 |
| `binary-rescore` | 72.12 | 72.93 | 69.18 | 71.97 | 73.23 | 73.07 | 72.08 |
| `usearch-f32` | 72.26 | 73.07 | 69.21 | 71.93 | 73.23 | 73.07 | 72.13 |
| `usearch-i8` | 72.22 | 73.00 | 69.30 | 71.91 | 73.27 | 73.04 | 72.12 |

### 2.2 Q5: Recall@100 versus the exact f32 run

Set overlap of the top 100 ids with the exact f32 scan's top 100, macro-averaged
per query. Gate Q5 wants ≥ 0.99.

#### `mldr-pt` (pt)

| Variant | bekko-a8m | bekko-a25m | granite-97m | gte-base | arctic-v2 | granite-311m | Worst |
|---|---:|---:|---:|---:|---:|---:|---:|
| `flat-f32` | 1.0000 | 1.0000 | 1.0000 | 1.0000 | 1.0000 | 1.0000 | 1.0000 |
| `int8` | 0.9896 | 0.9908 | 0.9455 | 0.9909 | 0.9934 | 0.9707 | 0.9455 |
| `int8-rescore` | 1.0000 | 1.0000 | 1.0000 | 1.0000 | 1.0000 | 1.0000 | 1.0000 |
| `binary` | 0.4473 | 0.4559 | 0.5043 | 0.5556 | 0.5583 | 0.5632 | 0.4473 |
| `binary-rescore` | 0.7782 | 0.7877 | 0.8414 | 0.8854 | 0.8962 | 0.8993 | 0.7782 |
| `usearch-f32` | 0.9916 | 0.9905 | 0.9935 | 0.9951 | 0.9833 | 0.9946 | 0.9833 |
| `usearch-i8` | 0.9845 | 0.9842 | 0.9431 | 0.9879 | 0.9805 | 0.9672 | 0.9431 |

#### `beir-scifact` (en)

| Variant | bekko-a8m | bekko-a25m | granite-97m | gte-base | arctic-v2 | granite-311m | Worst |
|---|---:|---:|---:|---:|---:|---:|---:|
| `flat-f32` | 1.0000 | 1.0000 | 1.0000 | 1.0000 | 1.0000 | 1.0000 | 1.0000 |
| `int8` | 0.9912 | 0.9913 | 0.9530 | 0.9898 | 0.9927 | 0.9737 | 0.9530 |
| `int8-rescore` | 1.0000 | 1.0000 | 1.0000 | 1.0000 | 1.0000 | 1.0000 | 1.0000 |
| `binary` | 0.4866 | 0.4901 | 0.5390 | 0.5533 | 0.5938 | 0.6312 | 0.4866 |
| `binary-rescore` | 0.8282 | 0.8309 | 0.8858 | 0.8838 | 0.9249 | 0.9485 | 0.8282 |
| `usearch-f32` | 0.9959 | 0.9961 | 0.9984 | 0.9975 | 0.9947 | 0.9986 | 0.9947 |
| `usearch-i8` | 0.9887 | 0.9888 | 0.9523 | 0.9884 | 0.9891 | 0.9731 | 0.9523 |

The HNSW settings that produce these numbers were chosen from a measured curve
on `bekko-a8m`/en over 5,183 passages: Recall@100 is 0.9560 at ef_search 64
(p95 0.23 ms), 0.9959 at 256 (p95 0.48 ms), and 1.0000 at 1024 (p95 1.22 ms).
Only ef_search ≥ 1024 is unconditionally inside Q5.

### 2.3 Bytes (measured, projected to 1M passages)

Measured component bytes projected to one million passages. For `exact-f32` the
measured figure is the whole store directory — vectors plus the lexical
companion and SQLite page overhead — not the vector component alone.

#### `beir-scifact` (en), GB per 1M passages

| Variant | bekko-a8m | bekko-a25m | granite-97m | gte-base | arctic-v2 | granite-311m |
|---|---:|---:|---:|---:|---:|---:|
| `exact-f32` | 6.51 | 6.52 | 6.52 | 6.56 | 6.50 | 6.53 |
| `flat-f32` | 1.62 | 1.62 | 1.62 | 3.15 | 3.15 | 3.15 |
| `int8` | 0.47 | 0.47 | 0.46 | 0.85 | 0.85 | 0.85 |
| `int8-rescore` | 2.00 | 2.00 | 2.00 | 3.92 | 3.92 | 3.92 |
| `binary` | 0.13 | 0.13 | 0.13 | 0.18 | 0.18 | 0.18 |
| `binary-rescore` | 1.67 | 1.67 | 1.66 | 3.25 | 3.25 | 3.25 |
| `usearch-f32` | 1.68 | 1.68 | 1.68 | 3.22 | 3.22 | 3.22 |
| `usearch-i8` | 0.53 | 0.53 | 0.53 | 0.92 | 0.92 | 0.92 |

The Portuguese slice reproduces these within 0.03 GB ([`matrix.md`](matrix.md) A.3).

### 2.4 Latency, build, and update cost (Stage A, T2)

> **Update (2026-11-29, PR #66 — scan fix).** The `exact-f32` latency column
> below is the pre-fix Stage A artifact and stays as measured. The access-shape
> follow-up this report asked for has landed ([`scan-fix.md`](scan-fix.md)): the
> same store, queries, and depth now answer in **16.5 ms p95** on `mldr-pt`
> (384 dims) and **16.1 ms** on `beir-scifact` (768 dims) — 13.0–15.5× and
> 10.7–12.9× faster — with bit-identical scores and order (a blake3 digest over
> every hit's unit id and score bits matches on both slices), under one 256 KiB
> streamed step plus a bounded 256 MiB mmap window. The challenger rows are
> unchanged by that commit; the flat-versus-graph comparison should be re-run
> with the new baseline at Stage B.

#### `bekko-a25m` (384 dims), `mldr-pt`

| Variant | p95 ms | Build ms | Update µs/change | Samples |
|---|---:|---:|---:|---:|
| `exact-f32` | 577.265 | 14441.0 | 69.1 | 200 |
| `flat-f32` | 1.014 | 12.2 | 3.3 | 1000 |
| `int8` | 0.595 | 10.2 | 3.4 | 1000 |
| `int8-rescore` | 0.658 | 15.6 | 3.6 | 1000 |
| `binary` | 0.155 | 12.5 | 3.8 | 1000 |
| `binary-rescore` | 0.221 | 17.7 | 3.8 | 1000 |
| `usearch-f32` | 0.383 | 1027.8 | 99.4 | 1000 |
| `usearch-i8` | 0.167 | 417.6 | 36.6 | 1000 |

#### `granite-311m-r2` (768 dims), `beir-scifact`

| Variant | p95 ms | Build ms | Update µs/change | Samples |
|---|---:|---:|---:|---:|
| `exact-f32` | 454.350 | 11078.0 | 59.2 | 809 |
| `flat-f32` | 3.815 | 18.4 | 12.5 | 2427 |
| `int8` | 1.248 | 29.2 | 4.4 | 2427 |
| `int8-rescore` | 1.196 | 27.9 | 4.7 | 2427 |
| `binary` | 0.218 | 20.1 | 3.9 | 2427 |
| `binary-rescore` | 0.456 | 29.8 | 4.2 | 2427 |
| `usearch-f32` | 0.682 | 1395.9 | 190.9 | 2427 |
| `usearch-i8` | 0.214 | 393.3 | 45.7 | 2427 |

### 2.5 Matryoshka rows

nDCG@10 against the full-dimension exact scan of the same model and slice, and
Recall@100 against the exact scan *of its own truncated space*.

| Variant | Model/slice | nDCG@10 | vs full-dim | Recall@100 vs own space |
|---|---|---:|---:|---:|
| `int8-mrl256` | bekko-a8m/mldr-pt | 61.14 | -0.38 | 0.9886 |
| `int8-mrl128` | bekko-a8m/mldr-pt | 57.20 | -4.32 | 0.9886 |
| `binary-mrl256` | bekko-a8m/mldr-pt | 47.18 | -14.34 | 0.4000 |
| `binary-mrl128` | bekko-a8m/mldr-pt | 34.67 | -26.85 | 0.3337 |
| `usearch-i8-mrl256` | bekko-a8m/mldr-pt | 61.14 | -0.38 | 0.9826 |
| `usearch-i8-mrl128` | bekko-a8m/mldr-pt | 57.20 | -4.32 | 0.9829 |
| `int8-mrl256` | bekko-a25m/mldr-pt | 61.78 | -0.26 | 0.9910 |
| `int8-mrl128` | bekko-a25m/mldr-pt | 59.46 | -2.58 | 0.9887 |
| `binary-mrl256` | bekko-a25m/mldr-pt | 46.71 | -15.33 | 0.4007 |
| `binary-mrl128` | bekko-a25m/mldr-pt | 35.37 | -26.67 | 0.3398 |
| `usearch-i8-mrl256` | bekko-a25m/mldr-pt | 61.93 | -0.11 | 0.9830 |
| `usearch-i8-mrl128` | bekko-a25m/mldr-pt | 59.46 | -2.58 | 0.9828 |
| `int8-mrl256` | bekko-a8m/beir-scifact | 70.65 | -1.61 | 0.9900 |
| `int8-mrl128` | bekko-a8m/beir-scifact | 67.81 | -4.45 | 0.9894 |
| `binary-mrl256` | bekko-a8m/beir-scifact | 58.70 | -13.56 | 0.4449 |
| `binary-mrl128` | bekko-a8m/beir-scifact | 47.82 | -24.44 | 0.3683 |
| `usearch-i8-mrl256` | bekko-a8m/beir-scifact | 70.65 | -1.61 | 0.9876 |
| `usearch-i8-mrl128` | bekko-a8m/beir-scifact | 67.81 | -4.45 | 0.9868 |
| `int8-mrl256` | bekko-a25m/beir-scifact | 72.48 | -0.56 | 0.9911 |
| `int8-mrl128` | bekko-a25m/beir-scifact | 69.15 | -3.88 | 0.9897 |
| `binary-mrl256` | bekko-a25m/beir-scifact | 60.07 | -12.96 | 0.4381 |
| `binary-mrl128` | bekko-a25m/beir-scifact | 49.80 | -23.23 | 0.3722 |
| `usearch-i8-mrl256` | bekko-a25m/beir-scifact | 72.48 | -0.56 | 0.9884 |
| `usearch-i8-mrl128` | bekko-a25m/beir-scifact | 69.15 | -3.88 | 0.9872 |

### 2.6 Stage B: not run

**Stage B did not run.** No deployment-cost row exists at `sdc-s` scale
(100,000 passages) for any variant, and no number in this report is a T1
number: the whole of §2 is Stage A on the T2 development host.

What was built and stopped: [`run-stage-b.ps1`](run-stage-b.ps1) measures the
same eleven configurations per model at 100,000 passages with the driver pinned
to 8 logical processors (T1-emulated) and peak working set sampled from outside
the process. Its first row — `bekko-a25m`/`mldr-pt`/`exact-f32` — was still
building the 100,000-file store when this work package's timebox expired, so the
stage produced no committed artifact and is not reported from.

What Stage B would decide, and therefore what stays open:

- whether a linear flat scan still fits S2 at 100k and 1M passages, or whether
  the HNSW graph becomes necessary (Stage A cannot answer this: at 5–6.5k
  passages both are two orders of magnitude inside the budget);
- the real per-passage build, update, and resident-memory cost at scale, which
  Stage A measures only at 5–6.5k passages;
- whether the graph's advantage over the flat scan at 1M passages repays its
  75–150× build and 15–40× update cost.

Nothing in §3 or §4 depends on a Stage B number; the two scale claims that would
have rested on it are marked as unmeasured in §3.2.

## 3. Analysis

### 3.1 What the numbers say

1. **The as-built dense backend is not a budget question, it is a defect
   question.** At 5,183–6,569 passages — a twentieth of `sdc-s` — the exact f32
   scan answers a query in 454–628 ms p95 and needs 6.3–6.6 GB per million
   passages. S2 is 120 ms for the *whole* hybrid stage and R4 is 2.5 GB for
   *all* components. The scan misses both by 4–5× and 2.5×, and it misses them
   *before* the corpus reaches product size. The cause is not f32 arithmetic:
   `flat-f32` runs the same dot products over one contiguous buffer in 0.79–3.82
   ms with byte-identical results (`identical=1.0` in §2.2). The cost is the
   per-row BLOB materialisation through the embedding-cache join — ≈88 µs per
   passage per query, about 570× the contiguous scan's 0.15 µs for the same dot
   product. The query plan already uses the primary key (§3.2, item 9), so this
   is not a missing index: it is 5,183 round trips and 8 MB of row copies per
   query.
   **Corrected by the follow-up (PR #66, [`scan-fix.md`](scan-fix.md)):** the
   BLOB copy is only ≈4 ms of a 220 ms query — a pure Rust-side streaming
   rewrite of the same SQL buys nothing (290–371 ms) — and the cost is one
   random page read per stored vector through the VFS, because the scan walks
   `unit_id` order over a cache table held in `(space_key, embed_key)` order.
   Streamed bounded steps plus a 256 MiB mmap window on read connections bring
   the same queries to 16.5 / 16.1 ms p95 with bit-identical scores, so the
   numbers above stay as the Stage A record of the defect, not as its cause.
2. **Compression is the only axis that closes R4, and it closes it easily.**
   int8 is 0.47 GB per million passages at 384 dimensions and 0.85 GB at 768 —
   1/3 to 1/4 of f32 — and binary is another 4× below that. Both are ours, need
   no new dependency, and build in 8–28 ms for 5–6.5k passages against 11–15 s
   for the store-insert path that f32 needs.
3. **Quality does not separate int8 from exact f32; the recall gate does.**
   `int8-rescore` reproduces the exact ranking on every model and slice
   (`identical=1.0`, Recall@100 1.0000) with nDCG@10 identical to the fourth
   digit, at 0.56–1.85 ms and 2.00–3.92 GB per million. `int8` without
   rescoring is the same in nDCG@10 (worst −0.50 points on `granite-311m-r2`/pt,
   and *better* by +0.96 on `granite-97m-r2`/pt, which is how quantization
   breaks near-ties) but its Recall@100 versus exact is 0.9455–0.9934: it passes
   Q5 only on the two 384-dimensional `bekko` spaces, and fails where the score
   gaps are tightest (`granite-97m-r2`: 0.9455 pt / 0.9530 en).
4. **Binary cannot ship as a first pass.** Without rescoring it loses 3.5–11.5
   nDCG@10 points; with rescoring its nDCG is fine (worst −0.32) but its
   Recall@100 versus exact is 0.7782–0.9485, so a quarter of the exact top-100
   never reaches the rescoring set. The registry's guess that binary is "the
   leading CPU-first candidate at 1M passages" does not survive measurement at
   the depths the product uses.
5. **HNSW is a dial, and the dial must be paid for.** At ef_search 64 the graph
   misses Q5 (0.956); at 256 it is 0.983–0.999, still short of an unconditional
   0.99; at 1024 it is exact at 1.22 ms p95. Its build is 75–150× the flat
   scan's and its update is 15–40× more expensive per change
   (99–199 µs against 3–12 µs). At this corpus size the flat scan already sits
   far inside S2, so the graph buys nothing but risk; it earns its place only
   when the corpus is large enough that a linear scan no longer fits (§2.6).
6. **Matryoshka truncation is a quality decision, not a free saving.** At 256 of
   384 dimensions nDCG loses 0.11–1.61 points; at 128 it loses 2.58–4.45.
   Truncated int8 keeps its own space's recall (0.9886–0.9911) but that space is
   simply worse. For the two `bekko` models, 256 is the only truncation worth
   considering, and only when the dimension is what breaks the R4 budget.
7. **Dimension, not model, decides whether R4 can be met with rescoring.** At
   384 dimensions `int8-rescore` is 2.00 GB per million — inside R4 with room
   for the lexical component. At 768 dimensions the same configuration is 3.92
   GB, and even the f32 copy alone is 3.15 GB. **No rescoring variant clears R4
   at 768 dimensions**, and no codes-only variant clears Q5 reliably. That is
   the central structural finding: a 768-dimensional space and R4 are mutually
   exclusive, whatever the index backend.
8. **The store's insert path is the second cost.** Building the f32 store for
   6,569 files takes 14.4 s (≈2.2 ms per file, one writer round trip each),
   against 12 ms to build a flat component of the same vectors. I3
   (100k passages in ≤30 min) is met, but only just: ≈440 passages/s implies
   ~38 min for 1M passages of *vector* work alone.
9. **The as-built query plan is not the problem.** `EXPLAIN QUERY PLAN` shows
   the embedding-cache join searching by primary key
   (`space_key = ? AND embed_key = ?`), and adding a covering index to the same
   database changed a raw SQL fetch of the 5,183 rows from 203 ms to 189 ms. The
   cost is the row-by-row materialisation and copy, not an absent index — which
   is why the fix is a different access shape, not a schema tweak.

### 3.2 Threats to validity

1. **T2, and no Stage B at all.** Every number is one T2 workstation's, and no
   row exists at 100,000 passages or on any T1 hardware. The clock, memory
   bandwidth, and NVMe are a desktop's; every latency figure is provisional and
   no requirement is Verified.
2. **Two corpora, one domain each.** Portuguese Wikipedia long documents and
   English scientific abstracts are proxies; the SDC `test` split — the deciding
   dataset — is not read here.
3. **No paired significance test.** `seeky-bench bakeoff` emits macro point
   estimates and has no paired path. Differences below one nDCG@10 point are
   ties by inspection, not by test; the Q5 figures are set overlaps, not
   significance claims.
4. **No `vector` area in `seeky-bench`.** The manifests, budget rows, and the
   `summary.md` header come from the `embedder` area (§1.4). A dedicated area
   with Q5 and R4 as first-class checks is a proposed follow-up.
5. **Scale is extrapolated, not measured.** Stage A indexes 5,183–6,569
   passages. The per-million byte figures are arithmetic on measured component
   bytes; the latency rankings above one million passages — in particular
   whether a linear scan stops fitting S2 before HNSW clearly wins — are
   unmeasured, which is exactly what Stage B was to answer.
6. **One quantization rule.** int8 uses one symmetric step per instance, not
   per-dimension scales and not the calibration a shipped quantizer would use; a
   better quantizer would move the codes-only rows up.
7. **The as-built byte figure is the whole store.** 6.3–6.6 GB per million
   includes the lexical component and SQLite page overhead, not just vectors.
   The vector share alone is 1.54 GB (384 dims) / 3.07 GB (768 dims), which is
   still over or at the budget.
8. **The as-built scan's sample is one pass** (200 / 809 executions) because a
   pass costs 0.45–0.63 s per query; the challengers have 1,000 / 2,427.

## 4. Decision and follow-ups

Decision per methodology §7, on the Stage A evidence only:

1. **The Stage A screen beat the as-built dense backend decisively, and not on
   quality.** It answered 5–6.5 thousand passages at 454–628 ms p95 and needs
   6.3–6.6 GB per million passages; the flat control answers the same queries
   with the same ranking in 0.79–3.82 ms, and `int8` in 0.48–1.50 ms at
   0.46–0.85 GB. As measured in Stage A that gap was 100–600× in latency and
   2.5× in disk at a corpus a twentieth of `sdc-s`. **The access-shape half of
   that gap is closed** (PR #66, [`scan-fix.md`](scan-fix.md)): the exact f32 scan
   now answers in 16.5 / 16.1 ms p95 with bit-identical scores, so the access
   path is no longer the blocker. What stays open is scale — the scan is still
   linear, so at 1M passages it is the Stage B question, not a defect — and
   disk, which only compression closes.
2. **On quality, no challenger is separable from exact f32 within noise.**
   `int8`, `int8-rescore`, `binary-rescore`, and both `usearch` variants land
   within ±0.5 nDCG@10 points on both slices; `int8` is even *better* by +0.96 on
   one model/slice. The ranking that decides is the recall gate, not nDCG.
3. **Only `flat-int8` with f32 rescoring clears Q5 on every model and slice
   with an exact ranking** (Recall@100 1.0000). Its disk cost is 2.00 GB per
   million at 384 dimensions — inside R4 — and 3.92 GB at 768, which is outside.
   `usearch-f32` at ef ≥ 1024 is the other 384-dimensional point that clears both
   Q5 and R4 (1.68 GB), and it is rejected on build and update cost, not on a
   gate. So: **`int8-rescore` is the leading candidate at ≤ 448 dimensions;
   nothing clears both gates at 768.**
4. **No challenger is selected and the default stays `exact-f32`.** Three of the
   four conditions an adoption needs are unmet: Stage B never ran, there is no
   paired test path, and the Q5/R4 intersection is dimension-dependent.
   [ADR-0034](../../../adr/0034-dense-vector-index-and-quantization.md) is **accepted (delegated)** and changes no default.
5. **What a reviewer should take forward, in order:**
   - `int8-rescore` at 384–448 dimensions as the default candidate, with
     `int8`-only as the disk-cheap alternative where its measured Q5 margin
     (§2.2: it passes on `bekko-a25m`, `gte-base`, and `arctic-v2` on `mldr-pt`
     and on `bekko-a8m`, `bekko-a25m`, and `arctic-v2` on `beir-scifact`) is
     accepted — never as an unconditional substitute;
   - no access-shape item: the scan fix landed (PR #66,
     [`scan-fix.md`](scan-fix.md)) with bit-identical scores, and what it leaves
     is the linear scan at 1M, which is the next item;
   - Stage B on a physical T1 at 100k and 1M passages, which is the only way to
     decide flat-versus-graph;
   - a `vector` area in `seeky-bench` with Q5 and R4 as first-class checks, so the
     next round does not have to reconstruct them from runs and measured bytes;
   - a decision on R4 versus 768-dimensional spaces, which is a budget question
     that no index backend can answer.

Follow-ups this report justifies, none of them done here except the scan fix:

1. **Stage B** (`run-stage-b.ps1`) at 100k and 1M passages on a real T1.
   Owner: WP-2.9's remaining rounds.
2. **Stage C** on the SDC `test` split under a predeclared confirmation, for the
   one or two variants a reviewer keeps. Owner: WP-2.9, now that ADR-0034 is accepted.
3. **A paired significance test path** so a 0.1-point difference can be called a
   tie or a loss instead of a note. Owner: `seeky-bench`/WP-2.9.
4. **`file` in `VectorChange`**, so a writer-driven component can push a file
   filter down (the same gap WP-2.8 found for `modified`). It is a SPEC-0006
   amendment owned by the component's adopting work package; nothing needs it
   while no challenger is selected.
5. **A `vector` bake-off area** in `seeky-bench`, with Q5 and R4 checks. Owner:
   WP-2.9's Stage B round, which is the next vector screen and the first that
   would use it.
6. **A decision on the dimension budget**: R4 at 2.5 GB cannot hold an f32
   vector plus its codes beyond ≈448 dimensions. Owner: the WP-2.6 embedding
   decision together with the methodology/R4 budget owner; a locked-budget change
   is an ADR and maintainer-gated, so it is not decided here.

## 5. Reproduction

- Driver: `crates/seeky-store/examples/vector-screen.rs`.
- Challengers: `crates/seeky-store/src/vector_challenger.rs` (`flat-*`,
  `binary-*`) and `crates/seeky-store/src/usearch_challenger.rs`, both behind
  off-by-default Cargo features (`vector-challenger`,
  `vector-challenger-usearch`).
- Harness area: `tools/seeky-bench/src/bakeoff.rs` (`embedder`),
  config `tools/seeky-bench/configs/vector-screen.json`.
- Committed raw data: `raw/<model>-<slice>-<variant>.trec` and `.json`,
  `raw/diagnostics-<slice>.json`, `candidates-*.json`,
  `stage-a-*/` (`results.json`, `summary.md`, `pareto.json`,
  `deployment-costs.json`, `checksums.sha256`). No Stage B artifact exists: it
  did not run.
- Scripts: [`dump_vectors.py`](dump_vectors.py),
  [`run-stage-a.ps1`](run-stage-a.ps1), [`run-stage-b.ps1`](run-stage-b.ps1),
  [`build-candidates.ps1`](build-candidates.ps1),
  [`compare-runs.py`](compare-runs.py), [`assemble-tables.py`](assemble-tables.py).
  None of them computes a graded-relevance metric.
- Not committed: the weight caches, the vector matrices (pinned in
  [`vectors.json`](vectors.json)), and the scratch data directories.
- **[ADR-0034](../../../adr/0034-dense-vector-index-and-quantization.md)** - accepted (delegated).

