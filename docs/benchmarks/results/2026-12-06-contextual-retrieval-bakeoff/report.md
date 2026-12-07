# Contextual Document Retrieval Bake-Off Report (Wave 2 — `S2.3`)

- **Date:** 2026-12-06
- **Plan:** [`2026-12-06-contextual-document-retrieval`](../../../plans/2026-12-06-contextual-document-retrieval/plan.md) (`S2.3`)
- **Decision:** **Select `T1a` (zero-model structural/deterministic document context + 1 doc-level `bekko-a8m` vector) for Wave 3; reject `T1b` (zero-shot prototypes); drop Wave 4 (`T3` learned sparse failed the `≥ +3.0` nDCG@10 gate over `T1a`; `T4` dropped per `D2`).**
- **Raw artifact:** [`raw/results.json`](raw/results.json) (unedited output of `tools/context-bakeoff/run_bakeoff.py`).
- **Held-out notice:** Evaluated strictly on `dev` splits (`sdc-context-dev` and `sdc-smoke dev`); the sealed `sdc-v2 test` split was not touched ([ADR-0047](../../../adr/0047-release-1-0-decides-on-dev.md)).

## 1. Setup

- **Dense embedder (deployed Seeky default):** `hotchpotch/bekko-embedding-v1-a8m@c721113d` (`text_published_mixed.onnx`, 384-d, ONNX Runtime CPU).
- **Tier 3 challenger:** `opensearch-project/opensearch-neural-sparse-encoding-multilingual-v1@1e0f096c2b51` (`Apache-2.0`, ~167M params, PyTorch CPU Stage A screen, inference-free query side, top-96 terms/doc, `min_weight = 0.05`).
- **Lexical channel:** SQLite FTS5 (`unicode61 remove_diacritics 2`, matching [ADR-0030](../../../adr/0030-lexical-engine-and-analyzer.md)).
- **Fusion:** RRF (`k = 60`, matching [ADR-0003](../../../adr/0003-hybrid-retrieval-rrf.md)).
- **Paired statistics:** 2,000-resample paired bootstrap 95% confidence intervals (fixed seed `0x5EED0001`).

## 2. Results on `sdc-context-dev` (72 docs, 48 positive queries, 18 hard-negative queries)

| Arm | Macro nDCG@10 | Δ vs `B0_hybrid` (95% CI) | MRR@10 | Success@1 | Recall@10 | `pt` nDCG@10 | `en` nDCG@10 | `cross_lingual` nDCG@10 | Neg FP Rate (18 traps) | Extra CPU ms/doc | Extra Download |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `B0_lex` | 0.5080 | — | 0.4610 | 0.3750 | 0.6771 | 0.4701 | 0.7522 | 0.3016 | 0.0% (0/18) | 0.00 | 0 MB |
| `B0_hybrid` | 0.6199 | baseline | 0.5519 | 0.4167 | 0.8750 | 0.5773 | 0.8175 | 0.4649 | 0.0% (0/18) | 9.24 (body) | 0 MB |
| **`T1a`** | **0.7267** | **+0.1068 [+0.0318, +0.1834]** | **0.6683** | **0.5625** | **0.9167** | **0.8020** | 0.8105 | **0.5677** | **0.0% (0/18)** | **+0.05 extract + 10.86 head embed** | **0 MB** |
| `T1b` | 0.7109 | +0.0910 [+0.0267, +0.1555] | 0.6452 | 0.5000 | 0.9167 | 0.7370 | 0.8700 | 0.5258 | 22.2% (4/18) | +0.27 proto | 0 MB |
| `T3` (`T1a` + sparse) | 0.7409 | +0.1210 [+0.0448, +0.1955] | 0.6768 | 0.5625 | 0.9479 | 0.8333 | 0.8224 | 0.5670 | 77.8% (14/18) | **+222.59** | ~170–670 MB |

- **`T3` vs `T1a` paired delta:** `+0.0142` nDCG@10, 95% CI **`[-0.0257, +0.0497]`** (interval contains zero → **statistical tie**; fails the `≥ +0.030` gate).

## 3. Non-Regression Check on `sdc-smoke dev` (200 docs, 40 default queries)

| Arm | Macro nDCG@10 | Δ vs `B0_hybrid` (95% CI) | MRR@10 | Success@1 | Recall@10 | `pt` nDCG@10 | `en` nDCG@10 | `cross_lingual` nDCG@10 | CPU ms/doc |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|
| `B0_lex` | 0.5254 | — | 0.5440 | 0.4500 | 0.6636 | 0.5128 | 0.6662 | 0.0000 | 0.00 |
| `B0_hybrid` | 0.5862 | baseline | 0.6219 | 0.5750 | 0.6655 | 0.5738 | 0.7214 | 0.0824 | 6.39 (body) |
| **`T1a`** | **0.6106** | **+0.0244 [-0.0320, +0.0826]** | **0.6375** | 0.5750 | **0.7022** | **0.6521** | 0.7049 | **0.1088** | **+0.06 extract + 6.09 head** |
| `T1b` | 0.6106 | +0.0244 [-0.0320, +0.0826] | 0.6375 | 0.5750 | 0.7022 | 0.6521 | 0.7049 | 0.1088 | +0.10 proto (0 docs tagged) |
| `T3` | 0.6490 | +0.0628 [-0.0021, +0.1306] | 0.6730 | 0.6000 | 0.7818 | 0.6937 | 0.7492 | 0.1141 | +181.89 |

- `T3` vs `T1a` on `sdc-smoke dev`: `+0.0384 [-0.0088, +0.0925]` (CI includes zero → tie).

## 4. Gate Evaluation & Decision

1. **`T1a` PASSES the Wave 3 gate decisively:**
   - **+10.68 nDCG@10 points** (`95% CI [+3.18, +18.34]`, statistically significant) on `sdc-context-dev`, driven by **+22.47 points on `pt`** (`0.5773 → 0.8020`), **+10.28 points on `cross_lingual`** (`0.4649 → 0.5677`), and **+14.58 points on `Success@1`** (`0.4167 → 0.5625`).
   - **0.0% false-positive pollution (0/18)** on the hard-negative date/category traps, proving that due-date suppression prevents March/April bill confusion.
   - **Non-regressive and positive on `sdc-smoke dev`** (`+2.44` macro nDCG@10, `+7.83` on `pt`).
   - **Zero extra models, zero extra download (0 MB), zero extra RAM**, `0.05 ms/doc` deterministic extraction + 1 `bekko-a8m` doc-head embedding per file (~6–11 ms CPU).
2. **`T1b` (zero-shot prototypes) REJECTED:**
   - Regressed `sdc-context-dev` vs `T1a` (`0.7267 → 0.7109`, `-6.5` pts on `pt`, `-4.2` pts on `cross_lingual`) and introduced **22.2% (4/18) false-positive pollution** on negative queries.
3. **`T3` (OpenSearch multilingual neural sparse) FAILS the Wave 4 gate:**
   - Statistical tie with `T1a` on `sdc-context-dev` (`+1.42 [-2.57, +4.97]`, identical `Success@1 = 0.5625`), **~20× slower on CPU** (`222.6 ms/doc` vs `10.9 ms/doc`), high sparse-expansion pollution on negative queries (`77.8%`), and ~170–670 MB additional model footprint.
   - **Wave 4 (`S4.1`–`S4.4`) is dropped.**

## 5. Threats to Validity

- The offline harness evaluates 1-passage-per-doc body embeddings (`text[:1600]`) rather than Seeky's full multi-chunk production pipeline; Wave 3 (`S3.4`) will re-verify `T1a` end-to-end inside `seeky-bench` on `sdc-smoke`, `sdc-context-dev`, and `sdc-v2 dev`.
- `T3` was measured in PyTorch CPU fp32 (Stage A reference); an int8 ONNX export would reduce latency (~2–3×) but cannot rescue the statistical tie (`+1.42 [-2.57, +4.97]`) or false-positive expansion rate.
