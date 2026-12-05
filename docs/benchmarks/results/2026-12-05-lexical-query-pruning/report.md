# 2026-12-05 — lexical: query-time high-DF pruning and NFC

| Field | Value |
|---|---|
| Work package / spec | S1 / Q1 / Q2 (ADR-0070, SPEC-0010-R63, SPEC-0006-R44/R45) |
| Hypothesis | Omitting high-document-frequency function words from a natural-language FTS5 `OR` query cuts the instant-stage postings walk without changing top-10 quality; `0.50` is the conservative default. |
| Gate(s) | S1 p50/p95 warm; Q1/Q2 quality non-regression (lexical arm) |
| Decision | **Adopt `df_ratio = 0.50`**. `0.30` prunes more but costs 0.108 nDCG@10 points on `sdc-s` and 0.250 on `mldr-pt`; `0.50` is exactly equal to off on `mldr-pt` and `beir-scifact`, and `0.70` prunes too little to move latency. |
| Commit | `35984e8cad32635fd3bd914dcc05b1b841a2b5d2` |
| Config hash | `41ae981a1ed5a4a477aefdf28fe6fcd05a15d60ec2aa049b947860058b64c160` |
| Hardware tier | Not budget-eligible (T2 workstation, Windows, 20 logical CPUs, CPU-only, lexical configuration) |

## 1. Setup

- **Corpora.** `sdc-smoke` dev (40 queries, 174 committed documents / 162
  chunks, corpus hash `365511dd…`, judgment set `sdc-smoke-v1`), `sdc-s`
  dev (322 queries, 8,950 documents / 8,344 chunks, corpus hash `3dbc2e22…`,
  judgment set `sdc-v1`), **`mldr-pt` dev** (200 queries, 6,569 Portuguese
  documents / **213,655 chunks**, corpus hash `4ebb4f42…`, judgment set
  `mldr-pt-dev`), and **`beir-scifact` dev** (809 queries, 5,183 English
  documents / 9,188 chunks, corpus hash `52fd2923…`, judgment set
  `beir-scifact-dev`). `mldr-pt` is the 213k-passage scale corpus; no
  synthetic stand-in is used for its quality result.
- **Configuration.** The committed lexical configuration
  `tools/seeky-bench/configs/ci-smoke-lexical.json` (`semantic: false`,
  backend `cpu`). This isolates the lexical path the change owns; it is not
  the deployed hybrid stack, so Q1/Q2 are the **lexical arm**, not the full
  multilingual semantic gate.
- **High-DF overrides.** `SEEKY_HIGH_DF_RATIO` selected the variant
  (`1.0` = off, `0.30`, `0.50`, `0.70`). `sdc-smoke` is below the shipped
  1,000-passage floor, so its sweep also set `SEEKY_HIGH_DF_MIN_PASSAGES=50`
  to exercise the mechanism; `sdc-s` used the shipped floor.
- **Commands.**

  ```text
  python -m dataset_fetch prepare --dataset mldr-pt --cache <cache>
  python -m dataset_fetch prepare --dataset beir-scifact --cache <cache>
  python -m dataset_fetch verify --dataset mldr-pt
  python -m dataset_fetch verify --dataset beir-scifact
  seeky-bench index --corpus sdc-smoke --config tools/seeky-bench/configs/ci-smoke-lexical.json --data-dir <data-dir> --output <out> --fresh
  seeky-bench index --corpus sdc-s     --config tools/seeky-bench/configs/ci-smoke-lexical.json --data-dir <data-dir> --output <out> --fresh
  seeky-bench index --corpus mldr-pt --config tools/seeky-bench/configs/ci-smoke-lexical.json --data-dir <data-dir> --output <out> --fresh
  seeky-bench index --corpus beir-scifact --config tools/seeky-bench/configs/ci-smoke-lexical.json --data-dir <data-dir> --output <out> --fresh
  SEEKY_HIGH_DF_RATIO=<r> seeky-bench eval --corpus <id> --split dev --config tools/seeky-bench/configs/ci-smoke-lexical.json --data-dir <data-dir> --output <out>
  SEEKY_HIGH_DF_RATIO=<r> seeky-bench perf --corpus sdc-s --config tools/seeky-bench/configs/ci-smoke-lexical.json --data-dir <data-dir> --output <out> --suite search --stage instant --queries 322 --repetitions 10 --tier T2
  cargo test --release -p seeky-store --lib high_df_pruning_microbenchmark -- --ignored --nocapture
  ```

- Results were produced from the clean commit above (`dirty: false` in every
  `results.json`). Raw run folders are local scratch, not committed.

## 2. Results

### Quality (`sdc-s` dev, 322 paired queries)

| System | Weighted nDCG@10 | Δ nDCG@10 vs off | 95 % CI (points) | Recall@100 | MRR@10 |
|---|---:|---:|---:|---:|---:|
| off (`1.0`) | 0.263291 | — | — | 0.350203 | 0.285430 |
| `0.30` | 0.262303 | −0.108 | [−0.354, +0.058] | 0.350185 | 0.284567 |
| **`0.50`** | **0.262867** | **−0.035** | **[−0.104, 0.000]** | **0.350220** | **0.284912** |
| `0.70` | 0.263291 | 0.000 | [0.000, 0.000] | 0.350203 | 0.285430 |

No paired difference is significant (`p = 1.0` at `0.50`; `p = 0.38` at
`0.30`). `0.50` preserves `condensed_ndcg_10` exactly.

### Quality (`mldr-pt` dev, 200 paired queries, 213,655 chunks)

| System | nDCG@10 | Δ nDCG@10 vs off | 95 % CI (points) | Recall@100 | MRR@10 |
|---|---:|---:|---:|---:|---:|
| off (`1.0`) | 0.663705 | — | — | 0.950000 | 0.583964 |
| `0.30` | 0.661205 | −0.250 | [−0.750, 0.000] | 0.950000 | 0.580631 |
| **`0.50`** | **0.663705** | **0.000** | **[0.000, 0.000]** | **0.950000** | **0.583964** |
| `0.70` | 0.663705 | 0.000 | [0.000, 0.000] | 0.950000 | 0.583964 |

`0.50` and `0.70` are byte-identical to off on this 213k-passage Portuguese
corpus. `0.30` is inside its paired CI (`p = 1.0`) but moves MRR down.

### Quality (`beir-scifact` dev, 809 paired queries, 9,188 chunks)

| System | nDCG@10 | Δ nDCG@10 vs off | 95 % CI (points) | Recall@100 | MRR@10 |
|---|---:|---:|---:|---:|---:|
| off (`1.0`) | 0.570087 | — | — | 0.766687 | 0.540676 |
| `0.30` | 0.569226 | −0.086 | [−0.246, +0.033] | 0.766687 | 0.539824 |
| **`0.50`** | **0.570087** | **0.000** | **[0.000, 0.000]** | **0.766687** | **0.540676** |
| `0.70` | 0.570087 | 0.000 | [0.000, 0.000] | 0.766687 | 0.540676 |

Again `0.50` is exactly equal to off; the only nonzero candidate (`0.30`) is
inside its paired CI (`p = 0.29`).

### Quality (`sdc-smoke` dev, 40 paired queries, test-floor threshold)

| System | pt | en | cross-lingual | Recall@100 | MRR@10 |
|---|---:|---:|---:|---:|---:|
| off (`1.0`) | 0.360493 | 0.433280 | 0.200000 | 0.585783 | 0.434712 |
| `0.30` | 0.360493 | 0.433280 | **0.246744** | **0.588908** | **0.439712** |
| **`0.50`** | **0.360493** | **0.433280** | **0.200000** | **0.585783** | **0.434712** |
| `0.70` | 0.360493 | 0.433280 | 0.200000 | 0.585783 | 0.434712 |

`0.50` is byte-identical to off on the smoke top-10. `0.30` happens to improve
the small cross-lingual slice; `sdc-s` is the larger decision set and it does
not repeat that gain.

### Performance (`sdc-s` instant, 322 queries × 10 repetitions = 3,220 samples)

| System | p50 ms (95 % CI) | p95 ms (95 % CI) | p99 ms |
|---|---:|---:|---:|
| off (`1.0`) | 15.473 [15.249, 15.644] | 22.759 [22.460, 23.045] | 25.696 |
| `0.30` | 14.560 [13.987, 15.006] | 22.918 [22.710, 23.206] | 26.229 |
| **`0.50`** | **13.969 [13.726, 14.749]** | **22.658 [22.421, 22.870]** | **25.123** |
| `0.70` | 15.485 [15.273, 15.634] | 22.949 [22.720, 23.264] | 25.860 |

At `0.50`, p50 falls **1.50 ms (−9.7 %)** with non-overlapping CIs; p95 is
flat within noise (−0.10 ms, −0.4 %, CIs overlap) and remains far inside the
`S1 ≤ 30 ms` budget. `0.30` buys another 0.29 ms of p50 but pays the larger
quality delta. `0.70` keeps quality but does not move latency.

### Synthetic multi-term microbenchmark (190k passages)

```text
high_df_pruning_microbenchmark: 190k passages, unpruned p50 50805 us, pruned p50 553 us, ratio 91.87x
```

The 190k synthetic corpus puts the function word in every passage and the
content term in 1 %; the unpruned query walks 190k postings, while the pruned
query walks only the content postings. This isolates the effect ADR-0070
claims; the end-to-end `sdc-s` run is diluted by fixed pipeline and query
analysis costs and by queries that are not eligible (single term, identifiers,
strict Boolean/phrase forms).

## 3. Analysis

- The quality cost of `0.50` is inside the paired CI and inside the Q2
  tolerance. `0.30` crosses the 0.1-point mark on `sdc-s` and `mldr-pt` and is
  rejected as the default.
- On the 213,655-chunk `mldr-pt` corpus and the 809-query `beir-scifact`
  corpus, `0.50` is **exactly equal** to off on every reported metric; the
  pruning removes only terms whose postings the top-10 never needed.
- The end-to-end median gain confirms the postings walk is a material part of
  the instant stage on a 8.3k-chunk corpus; the p95 is dominated by query
  classes the rule intentionally does not touch. The 213k multilingual corpus
  is the scale evidence for the quality half.
- `0.70` is effectively off on these corpora: few function words sit above a
  70 % document-frequency threshold, so it removes little and changes nothing.
- Threats to validity: T2 workstation (not budget-eligible), lexical-only
  stack, and `sdc-smoke` run below the production floor solely to exercise the
  rule. The synthetic 190k microbenchmark covers the postings-walk shape; the
  real multilingual/semantic Q1/Q2 semantic arm is queued.
- Not run here: the deployed `bekko-a8m` hybrid Q1/Q2 (no model assets). It is
  in `docs/plans/maintainer-queue.md` and does not change the shipped `0.50`
  default.

## 4. Decision and follow-ups

- **Adopt `df_ratio = 0.50`**, the shipped default in ADR-0070. It preserves
  smoke quality exactly, is exactly equal to off on `mldr-pt` (213,655
  chunks) and `beir-scifact`, keeps the `sdc-s` delta inside the CI, and
  improves instant p50 by 9.7 % with p95 flat and inside `S1`.
- Keep the 1,000-passage floor and the four-character prefix rule; the
  microbenchmark and the unit/property tests own the mechanism.
- The semantic/model-dependent Q1/Q2 hybrid arm remains queued for a
  T1-emulated host with model assets; the lexical third of the original S4.1
  sweep is now complete on both multilingual corpora.

## 5. Reproduction

- Code: `35984e8cad32635fd3bd914dcc05b1b841a2b5d2` (clean tree for every
  result).
- Config: `tools/seeky-bench/configs/ci-smoke-lexical.json`, hash
  `41ae981a1ed5a4a477aefdf28fe6fcd05a15d60ec2aa049b947860058b64c160`.
- Datasets: `mldr-pt` fingerprint `471e4f47af3cca3559de978c77736ee5ffdbf4ac5618893fb340b97eb96bb7c9`;
  `beir-scifact` fingerprint `07305042eaf2792854974f90bf553d6529a0126d130a93922aed896ec7e3387f`.
  Both were materialized and `dataset_fetch verify`-checked offline.
- The commands in §1 regenerate every table. `results.json`, `run.trec`,
  `config.snapshot.json`, and `checksums.sha256` live under each local run
  folder; the synthetic microbenchmark is `#[ignore]` in
  `crates/seeky-store/src/bm25.rs`.
