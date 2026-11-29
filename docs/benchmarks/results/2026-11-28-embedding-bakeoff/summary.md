# 2026-11-28 — embedder: WP-2.6 Stage 0 paper screen and Stage A quality screen

| Field | Value |
|---|---|
| Work package / spec | WP-2.6 / SPEC-0005 (R29 Stage A cache + screen, R30 deploy/confirm reuse) |
| Hypothesis | A compact multilingual encoder (97M–311M) can match the `multilingual-e5-small` baseline on Portuguese and English desktop-style retrieval at a smaller deployment size; the ceiling models bound the remaining headroom. |
| Gate(s) | Stage A kill rule (methodology §8.2): primary metric below the leader with non-overlapping 95 % CIs, or a failed hard gate. Budget gates (S1–S3, I1–I5, D1–D3) and Q1/Q2 are **not** evaluated here; they need Stage B on T1 and SDC. |
| Decision | **No default model selected.** Inconclusive by design: Stage A names finalists per tier, the default is decided in Stage C on SDC `test` with an ADR. No ADR is written now. |
| Commit | `8083c33` plus the report commit (see `git log -- docs/benchmarks/results/2026-11-28-embedding-bakeoff`) |
| Config hash | n/a: Stage A runs the reference runtime, not `RankingConfig`/`EngineConfig`. The screening configuration is the candidate document itself (`candidates-*.json`). |
| Hardware tier | T2 workstation, CPU reference runtime only (Stage B needs T1/T1-emulated). |

## 1. Setup

### 1.1 Datasets (dev only, never `test`)

| Slice | Dataset | Revision / fingerprint | Queries | Documents | Notes |
|---|---|---|---:|---:|---|
| `pt` | `mldr-pt` (Shitao/MLDR v1.0-pt) | source `d67138e`; fingerprint `471e4f47af3cca3559de978c77736ee5ffdbf4ac5618893fb340b97eb96bb7c9` | 200 | 6,569 | Portuguese Wikipedia long documents, document-level judgments, category `conceptual` |
| `en` | `beir-scifact` (mteb/scifact mirror of BEIR SciFact) | fingerprint `07305042eaf2792854974f90bf553d6529a0126d130a93922aed896ec7e3387f` | 809 | 5,183 | `dev` = the source's own train claims; English scientific abstracts |

Both are the **full pinned `dev` split** of datasets already in `bench/datasets/`
(manifest, lock and NOTICE reviewed under SPEC-0003 R23–R24), prepared offline
from the local download cache with `dataset_fetch prepare --offline`. No new
pinned screening subset was invented (decision D-0006).

Why these two: the product ranks both Portuguese and English first (P5), MLDR
is a long-document task closest to desktop content, and SciFact is the pinned
English sanity slice in methodology §2.3. Spanish, French and German slices are
**not run**: the pinned alternatives (`miracl-es` 10.4M passages, `mldr-en`
200k documents, `mmarco-*` 8.8M passages) do not fit the external workspace and
the per-candidate timebox of methodology §8.2 on a CPU reference runtime. That
gap is a threat to validity (§3.2), not a silent omission.

The screening set is fixed by the dataset manifests: any change to the corpus
or query text changes `input_sha256`, and the Stage A cache is keyed by
`(candidate, revision, variant, input_sha256)`.

### 1.2 Systems compared

Ten reference-runtime bundles survived the Stage 0 paper screen and fit the
Stage A timebox. Weights are pinned by repository commit and hashed in
[`model-lock.json`](model-lock.json); the bundles, pooling modes and prompts
are in [`reference_embedder.py`](reference_embedder.py). Documents and queries
are truncated to 512 tokens for every candidate (decision D-0008).

| Candidate | Revision | Tier | Dims | Pooling | Prompts | fp32 weights (MB) | Deployed ONNX (MB) | ONNX path |
|---|---|---|---:|---|---|---:|---:|---|
| `e5-small` (baseline) | `614241f6` | T1 | 384 | mean | `query:` / `passage:` | 470 | 118 | official fp32/O4/int8 |
| `granite-97m-r2` | `835ad140` | T1 | 384 | CLS | none | 390 | 98 | official fp32/quint8 |
| `bekko-a25m` | `44f0b8af` | T0/T1 | 384 | mean | none | 493 | 124 | official int8/fp16/fp32 |
| `bekko-a8m` | `c721113d` | T0 | 384 | mean | none | 424 | 106 | official int8/fp16/fp32 |
| `e5-base` | `d1287505` | T1 | 768 | mean | `query:` / `passage:` | 1110 | 279 | official fp32/O4/int8 |
| `granite-278m` | `a9cb5338` | T1 | 768 | CLS | none | 1112 | 1112 | official fp32 only |
| `granite-311m-r2` | `44399559` | T1 | 768 | CLS | none | 1247 | 313 | official fp32/quint8 |
| `arctic-m-v2` | `95c27414` | T1 | 768 | CLS | `query:` | 1226 | 311 | official int8/fp16/q4 |
| `gte-multilingual-base` | `6dde5e2e` | T1 | 768 | CLS | none | 611 | — | **no published ONNX**; exportable via transformers `GteModel` |
| `potion-128m` | `73908c34` | T0 | 256 | static mean | none | 512 | 512 | official fp32 (static) |

Both ceilings (`BAAI/bge-m3`, `Qwen/Qwen3-Embedding-0.6B`) were screened out on
cost, not on quality: at ~1 s/doc and ~2 s/doc on this CPU reference runtime
they need ~1.8 h and ~3.6 h for the Portuguese slice alone, past the "≤ 1 h per
candidate" timebox of methodology §8.2 (decision D-0009). They remain
`ceiling` rows in the registry and can bound Stage B offline.

"Deployed ONNX" is the smallest *published* ONNX file (what Stage B would try
first, subject to the §8.4 parity tolerance); it is a size estimate, **not** a
measured deployment cost. `granite-278m` publishes no quantized variant and
`gte-multilingual-base` publishes no ONNX at all.

### 1.3 Stage 0 paper screen

The full refresh, with links and verification dates, is
[`../../candidates.md` §1](../../candidates.md#1-embedding-models). Raw Hugging
Face API metadata captured on 2026-11-28 is in
[`stage0-hf-metadata.json`](stage0-hf-metadata.json).

Included: the twelve rows above.

Excluded, with reasons:

| Candidate | Reason |
|---|---|
| `gety-embed-v0` | No public weights or license record; Gety artifacts are never copied (clean room, `NOTICE.md`). `e5-small`, its documented base, stays the baseline proxy. |
| `google/embeddinggemma-300m` | `license: gemma`, gated `manual`: use-policy license, accepts terms manually — ADR-0022 "review required", and the gate is a hard stop. |
| `google/embeddinggemma-2` | An `apache-2.0` tag over a Gemma-family use policy, no `LICENSE` file, no published ONNX. ADR-0022 "review required" → not screened, not guessed; revisit at Stage B after a maintainer review. |
| `nomic-ai/nomic-embed-text-v2-moe` | No published ONNX; the model needs remote custom code (`nomic-bert-2048`) and MoE routing, so the ONNX path is unproven — excluded rather than guessed. |
| `Snowflake/snowflake-arctic-embed-l-v2.0` | Second ceiling; the ceiling role stays with `bge-m3`, which is also not screened (D-0009). |
| `BAAI/bge-m3`, `Qwen/Qwen3-Embedding-0.6B` | Ceilings kept in the registry but **not screened**: reference-runtime cost exceeds the Stage A timebox (decision D-0009). |
| `jinaai/jina-embeddings-v3` / `v4` / `v5-text-*` | CC-BY-NC-4.0 (re-verified 2026-11-28): forbidden in shipped artifacts. |
| `Qwen3-Embedding-4B` / `8B` | GPU-class decoders; violate CPU-first (P1). |

One row was added by the refresh: `granite-embedding-311m-multilingual-r2`, the
r2 sibling the registry asked to check for.

### 1.4 Commands

```powershell
# Once: weights outside every worktree, pinned by commit, then offline.
python docs/benchmarks/results/2026-11-28-embedding-bakeoff/fetch_models.py `
    --root "$env:LOCALAPPDATA\seeky-dev\wp26\stage-a"

# Stage A: both dev slices, then an identical repeat (cache reuse), then the
# fresh-cache determinism check.
powershell -File docs/benchmarks/results/2026-11-28-embedding-bakeoff/screen.ps1
python docs/benchmarks/results/2026-11-28-embedding-bakeoff/repro_check.py ...
```

The screen itself is `tools/model-export`:

```text
python -m seeky_model_export.cli --workspace <ws> screen \
  --candidates <report>/candidates-mldr-pt.json \
  --dataset <repo>/bench/datasets/mldr-pt/data \
  --cache <ws>/cache --out <ws>/out/mldr-pt \
  --seeky-bench <repo>/target/debug/seeky-bench.exe --timeout-seconds 21600
```

which writes canonical six-column TREC runs and then calls
`seeky-bench bakeoff embedder --stage screen`. Every number in §2 comes from
`seeky-eval`; this report transcribes none of them by hand
([`assemble_matrix.py`](assemble_matrix.py) reads the machine output).

### 1.5 Environment capture

| Field | Value |
|---|---|
| OS | Windows 11 Pro 10.0.26200 |
| CPU | Intel Core Ultra 7 265KF, 20 cores / 20 threads, 3.9 GHz base |
| RAM | 63.7 GB |
| GPU | NVIDIA RTX 3090 present, **not used** (CPU-first; P1) |
| Python | 3.11, `tools/model-export` pinned copy of the WP-0.6 environment |
| PyTorch | 2.11.0+cpu |
| Transformers | 5.18.0 |
| ONNX Runtime | 1.22.0 (installed, unused at Stage A) |
| Torch threads | 8 (`SEEKY_STAGE_A_THREADS`) |
| Network | none during the screen (`HF_HUB_OFFLINE=1`, `local_files_only=True`) |

## 2. Results

### 2.1 Quality

Generated from the two `results-*.json` files by
[`assemble_matrix.py`](assemble_matrix.py); the numbers are `seeky-eval`
macro nDCG@10 over each slice's queries, and the macro column is the mean of
the Portuguese and English slices. "Deployed MB" is the smallest published
ONNX file (see §1.2), "Ref MB" the fp32 reference weights the screen loaded.

| Candidate | Tier | License | Dims | Deployed MB | Ref MB | nDCG@10 pt | nDCG@10 en | Macro nDCG@10 | MRR@10 (mean) | Recall@100 (mean) | Pareto |
|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|:--:|
| `arctic-m-v2` | T1 | Apache-2.0 | 768 | 310.9 | 1226.1 | 60.59 | 73.23 | 66.91 | 64.15 | 87.29 | no |
| `bekko-a25m` | T0/T1 | MIT | 384 | 124.0 | 493.2 | 62.04 | 73.03 | 67.54 | 64.22 | 89.64 | yes |
| `bekko-a8m` | T0 | MIT | 384 | 106.2 | 424.0 | 61.52 | 72.26 | 66.89 | 64.36 | 87.27 | yes |
| `e5-base` | T1 | MIT | 768 | 278.7 | 1110.1 | 55.72 | 70.00 | 62.86 | 59.90 | 86.92 | no |
| `e5-small` | T1 | MIT | 384 | 118.3 | 470.3 | 51.09 | 67.66 | 59.37 | 56.38 | 83.55 | no |
| `granite-278m` | T1 | Apache-2.0 | 768 | 1112.4 | 1112.4 | 58.62 | 67.38 | 63.00 | 60.03 | 87.94 | no |
| `granite-311m-r2` | T1 | Apache-2.0 | 768 | 313.4 | 1247.2 | 59.35 | 73.07 | 66.21 | 63.09 | 87.81 | no |
| `granite-97m-r2` | T1 | Apache-2.0 | 384 | 98.2 | 390.0 | 57.27 | 69.21 | 63.24 | 60.17 | 87.51 | yes |
| `gte-multilingual-base` | T1 | Apache-2.0 | 768 | 610.8 | 610.8 | 62.64 | 71.93 | 67.28 | 64.49 | 89.15 | no |
| `potion-128m` | T0 | MIT | 256 | 512.4 | 512.4 | 25.88 | 43.69 | 34.78 | 31.55 | 71.99 | no |

`e5-small` is the accepted baseline (the `gety-embed-v0` proxy). The values are
point estimates: `seeky-bench bakeoff --stage screen` emits per-metric macro
values but no per-query vectors or confidence intervals, so the §8.2 kill rule
("below the leader with non-overlapping 95 % CIs") cannot be applied
mechanically here. The observed gaps are large for the models that are clearly
out and small for the leading group (§3.1), and Stage C decides with CIs.

### 2.2 Pareto view

Frontier on macro nDCG@10 versus deployed bytes:
**`bekko-a25m` (67.54 at 124.0 MB), `bekko-a8m` (66.89 at 106.2 MB),
`granite-97m-r2` (63.24 at 98.2 MB)**.

`seeky-bench`'s own `pareto-*.json` is empty at Stage A: the frontier in
`bakeoff` uses the deployment cost measured on T1, and Stage A has no such
measurement, so this report computes the quality × bytes frontier from the
published ONNX sizes instead (`assemble_matrix.py`). It is a planning frontier,
not a shipping decision.

The shape of it: from `granite-97m-r2` to `bekko-a8m` costs +8.0 MB and buys
+3.65 macro points; from `bekko-a8m` to `bekko-a25m` costs a further +17.8 MB
for +0.65 points. Every 768-dimensional challenger sits to the right of that
frontier: `gte-multilingual-base` (67.28 at 610.8 MB), `arctic-m-v2` (66.91 at
310.9 MB) and `granite-311m-r2` (66.21 at 313.4 MB) are within 1.3 points of
`bekko-a25m` at 2.5–4.9× the bytes, and `e5-small`/`e5-base` are behind at
comparable or larger size.

### 2.3 Deployment cost available without T1

Stage B (ONNX Runtime on T1/T1-emulated) did not run, so no latency, RSS, or
parity number exists yet. What Stage A can state per row:

| Candidate | Deployment variant (planned) | Deployed bytes | Quantized variants published | Parity reference | Integration note |
|---|---|---:|---|---|---|
| `bekko-a8m` | ORT CPU, int8 avx512/arm64 | 106.2 MB | int8 avx512/arm64, fp16, fp32, ONNX default | Stage A fp32 vectors (this run) | mean pooling, no prompts, 8k context |
| `bekko-a25m` | ORT CPU, int8 avx512/arm64 | 124.0 MB | int8 avx512/arm64, fp16, fp32 | Stage A fp32 vectors | as above; MRL 256/128/64 available |
| `granite-97m-r2` | ORT CPU, quint8 avx2 | 98.2 MB | quint8 avx2, fp32 | Stage A fp32 vectors | CLS pooling, no prompts, 32k context |
| `granite-311m-r2` | ORT CPU, quint8 avx2 | 313.4 MB | quint8 avx2, fp32 | Stage A fp32 vectors | CLS pooling, no prompts, 32k context |
| `arctic-m-v2` | ORT CPU, int8 | 310.9 MB | int8, uint8, fp16, q4, q4f16, bnb4 | Stage A fp32 vectors | CLS pooling, `query: ` prompt |
| `gte-multilingual-base` | ORT CPU, **export needed** | 610.8 MB | none published | none until exported | transformers `GteModel` → `torch.onnx.export`/Optimum; export risk |
| `e5-small` | ORT CPU, int8 vnni | 118.3 MB | int8 vnni, O4, fp32 | Stage A fp32 vectors | mean pooling, prefixes |
| `e5-base` | ORT CPU, int8 vnni | 278.7 MB | int8 vnni, O4, fp32 | Stage A fp32 vectors | mean pooling, prefixes |
| `granite-278m` | ORT CPU, fp32 | 1112.4 MB | none | Stage A fp32 vectors | CLS pooling, 512-token context |
| `potion-128m` | ORT CPU, fp32 | 512.4 MB | none | n/a (static) | static model2vec; quantization needs its own export |

Every row is a *plan*: the deployed variant must still reproduce its Stage A
reference within the §8.4 tolerance (mean cosine ≥ 0.99, neighbor Recall@100
≥ 0.98, ≤ 0.5 nDCG@10 points) before its speed counts. `runtime_bytes`,
`load_ms`, `peak_rss_bytes`, `query_p95_ms` and `passages_per_second` in
`deployment-costs-*.json` are `null` by construction.

## 3. Analysis

### 3.1 What the numbers say

- **The baseline is superseded.** `multilingual-e5-small` is last but one at
  59.37 macro; `granite-97m-r2` is 3.87 points better at 20 MB *less* deployed
  bytes, and `bekko-a8m` 7.52 points better for 12 MB less than e5-small's
  int8 file. Nothing in the e5 family made the finalist list.
- **Compact models win this task.** `bekko-a8m` (8M active parameters) and
  `bekko-a25m` (25M) lead the macro score; `bekko-a25m` is within 0.6 points of
  the Portuguese leader (`gte-multilingual-base`). Mean pooling without prompt
  prefixes, 384 dimensions and MRL truncation are not paying a quality price on
  these slices.
- **The 768-dimensional challengers buy nothing on the macro score.** `gte`
  wins Portuguese by 0.6 points and loses English by 1.1; `arctic` wins
  English by 0.2 and loses Portuguese by 1.4; `granite-311m-r2` is 1.3 behind
  the macro leader. All three cost 2.5–4.9× the bytes of `bekko-a25m`.
- **`granite-278m` is priced badly**, not beaten badly: it publishes no
  quantized ONNX variant, so it ships at 1112 MB for 63.00 macro, dominated by
  `arctic-m-v2` at 310.9 MB.
- **Static embeddings are not a text-retrieval option here.** `potion-128m`
  scores 34.78 macro (25.88 Portuguese) — nearly 33 points behind, and at
  512 MB it is not even small. The static idea is only plausible if a narrower
  role is defined (instant/filename-like paths), which is outside this
  bake-off.

### 3.2 Threats to validity

1. **512-token truncation** (D-0008) means each MLDR document is represented by
   its first ~512 tokens. Models with longer native context
   (`granite-*-r2`, `arctic`, `gte`) get no credit for it, and long-document
   recall is understated for all candidates. Passage-level indexing, which is
   what ships, may reorder the mid-size tier.
2. **The slices are not SDC.** Portuguese Wikipedia long documents and English
   scientific abstracts are proxies; methodology §2.3 makes the SDC `test`
   split the deciding dataset, and this run touches neither SDC nor any `test`
   split.
3. **No confidence intervals.** `seeky-bench bakeoff --stage screen` emits
   macro point estimates only. The leading group spans 1.3 points
   (`bekko-a25m` 67.54 … `granite-311m-r2` 66.21); without per-query variance
   those five are a tie in the §8.2 sense, and the ranking above should not be
   read as an ordering inside that band.
4. **Deployed bytes are file sizes, not measured costs.** int8 losses differ by
   architecture; a variant that fails the §8.4 tolerance at int8 (and must ship
   fp16 or fp32) moves right on the frontier. Stage B decides this.
5. **The English slice is narrow** (one scientific corpus, 809 queries), the
   Portuguese slice is one domain (Wikipedia, 200 queries). Spanish, French and
   German are unmeasured (D-0006).
6. **One reference-runtime deviation:** `arctic-m-v2` ran through
   transformers' native `gte` implementation instead of its in-repo
   `trust_remote_code` module, which requires xformers (D-0008). Numerically
   close, not identical.
7. **No quantization, no ONNX, no batching hygiene at Stage A.** Timings are
   absent by design; the pass/fail gates in §5 of the methodology are Stage B
   work.

## 4. Decision and follow-ups

**No default model is selected and no ADR is written here.** Stage A only
decides what is worth deploying; the default is chosen in Stage C on the SDC
`test` split, under a predeclared confirmation, with the budget gates.

Finalists carried to Stage B (at most four per size class, Pareto-consistent):

| Class | Finalists | Why |
|---|---|---|
| Compact (≤ 128 MB deployed) | `bekko-a8m`, `bekko-a25m`, `granite-97m-r2` | the whole Pareto frontier; int8 variants published for all three |
| Mid (128–650 MB deployed) | `gte-multilingual-base`, `arctic-m-v2`, `granite-311m-r2` | within 1.3 points of the leader; `arctic` and `granite-311m-r2` have published int8/quint8 ONNX, `gte` needs an export first |

Dropped at Stage A: `e5-small`, `e5-base` (dominated by newer compact models),
`granite-278m` (same quality class at 3.5× the bytes, no quantized variant),
`potion-128m` (32 points behind).

Stage B (not run here; needs T1/T1-emulated) must, per candidate variant:
export or fetch the ONNX graph, check the §8.4 parity against the Stage A
reference vectors, measure `load_ms`, `query_p95_ms`, `passages_per_second`,
`peak_rss_bytes` and disk per 1M passages, and price the variant that passes.
`gte-multilingual-base` needs its export before it can enter. Stage C then runs
1–2 winners on SDC `test` plus the public sets and confirms Q1/Q2. Only then
does a default embedder get an ADR.

## 5. Reproduction

Everything below re-runs the exact artifacts in this directory.

```powershell
# 1. Reference weights, pinned by commit, outside every worktree (~11 GB).
python docs/benchmarks/results/2026-11-28-embedding-bakeoff/fetch_models.py `
    --root "$env:LOCALAPPDATA\seeky-dev\wp26\stage-a"

# 2. Datasets, from the local download cache, into the git-ignored data/ dirs.
$env:PYTHONPATH = "tools/dataset-fetch"
python -m dataset_fetch prepare --dataset mldr-pt --cache $cache --offline
python -m dataset_fetch prepare --dataset beir-scifact --cache $cache --offline
python -m dataset_fetch check --dataset mldr-pt
python -m dataset_fetch check --dataset beir-scifact

# 3. Both slices, then the identical repeat (cache reuse).
powershell -File docs/benchmarks/results/2026-11-28-embedding-bakeoff/screen.ps1

# 4. Verification and determinism.
python .../verify_artifacts.py --root "$env:LOCALAPPDATA\seeky-dev\wp26\stage-a"
python .../repro_check.py --workspace <ws> --repo <worktree> --python <venv> --bench <seeky-bench>
```

- **Cache layout**: `<ws>/cache/stage-a/<candidate>/<revision>/<variant>/<input_sha256>/`
  holding `run.trec` and `cache-meta.json`. The digest is
  `dataset_digest(corpus + queries.dev)`; `screen-*.json` records it per
  candidate.
- **Repeat run**: the second `screen` invocation reported `computed: 0,
  reused: 10` for both slices and identical quality and `run_trec_sha256`
  values; a fresh-cache recompute of `e5-small` on both slices reproduced its
  TREC run byte-for-byte (`repro_check.py`).
- **Not committed**: the weights, the environment, the caches, and the TREC
  runs themselves (about 1.5 MB per candidate per slice). `results-*.json`,
  `pareto-*.json`, `deployment-costs-*.json` and `screen-*.json` are the
  machine output that is committed.
- **Known pre-existing warning**: `pytest tools/model-export/tests` reports 27
  warnings, including PyTorch's legacy ONNX exporter `DeprecationWarning` in
  `export_run.py`; it predates this work package and is reported, not fixed,
  here.


